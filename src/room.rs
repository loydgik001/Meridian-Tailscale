use crate::LOCAL;
use multiplayer_sdk::{Link, Packet, Result};
use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{
        TcpListener, TcpStream, UdpSocket,
        tcp::{ReadHalf, WriteHalf},
    },
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::{Instant, MissedTickBehavior, interval, timeout},
};

const MAX_CLIENTS: usize = 256;
const WAIT: Duration = Duration::from_secs(15);
type Token = [u8; 16];
// tsnet's IPv4 MTU minus the IP and UDP headers and the per-link token.
const UDP_PAYLOAD: usize = 1280 - 20 - 8 - size_of::<Token>();
// Stop using a learned return address before the bridge's 90 s UDP idle timeout.
const UDP_RETURN_WINDOW: Duration = Duration::from_secs(60);
const LAN_PREFIX: &str = "TSL1";
const PORTS_PREFIX: &str = "TS1";

#[derive(Clone, Copy)]
pub struct Invite {
    pub address: SocketAddr,
    key: [u8; 16],
    lan: bool,
}
impl Invite {
    pub fn new(address: SocketAddr, lan: bool) -> Result<Self> {
        let mut key = [0; 16];
        getrandom::getrandom(&mut key).map_err(|_| "transport")?;
        Ok(Self { address, key, lan })
    }
    pub fn code(self) -> String {
        let prefix = if self.lan { LAN_PREFIX } else { PORTS_PREFIX };
        format!(
            "{prefix}-{}-{:032x}",
            self.address.ip(),
            u128::from_be_bytes(self.key)
        )
    }
    pub fn parse(raw: &str, lan: bool) -> Result<Self> {
        let (prefix, rest) = raw.trim().split_once('-').ok_or("invite")?;
        let (ip, key) = rest.split_once('-').ok_or("invite")?;
        let ip: Ipv4Addr = ip.parse().map_err(|_| "invite")?;
        if !matches!(prefix, PORTS_PREFIX | LAN_PREFIX)
            || !matches!(ip.octets(), [100, 64..=127, _, _])
            || key.len() != 32
            || !key.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("invite");
        }
        if (prefix == LAN_PREFIX) != lan {
            return Err("modeMismatch");
        }
        let key = u128::from_str_radix(key, 16)
            .map_err(|_| "invite")?
            .to_be_bytes();
        Ok(Self {
            address: SocketAddr::from((ip, 45542)),
            key,
            lan,
        })
    }
}

// The tsnet bridge has independent TCP and UDP return paths. A fresh token sent
// on the authenticated stream associates this guest's datagrams with its Link.
async fn accept(mut socket: TcpStream, invite: Invite) -> Option<(TcpStream, Token)> {
    if invite.lan {
        let mut prefix = [0; LAN_PREFIX.len()];
        socket.read_exact(&mut prefix).await.ok()?;
        if prefix != LAN_PREFIX.as_bytes() {
            return None;
        }
    }
    let mut proof = [0; 16];
    socket.read_exact(&mut proof).await.ok()?;
    if proof != invite.key {
        return None;
    }
    let mut token = [0; 16];
    getrandom::getrandom(&mut token).ok()?;
    socket.write_all(&token).await.ok()?;
    Some((socket, token))
}

async fn dial(remote: SocketAddr, invite: Invite) -> io::Result<(TcpStream, Token)> {
    let mut socket = TcpStream::connect(remote).await?;
    if invite.lan {
        socket.write_all(LAN_PREFIX.as_bytes()).await?;
    }
    socket.write_all(&invite.key).await?;
    let mut token = [0; 16];
    socket.read_exact(&mut token).await?;
    Ok((socket, token))
}

async fn read_frame(socket: &mut ReadHalf<'_>) -> io::Result<Vec<u8>> {
    let len = socket.read_u16().await?;
    let mut frame = vec![0; usize::from(len)];
    socket.read_exact(&mut frame).await?;
    Ok(frame)
}

async fn write_frame(socket: &mut WriteHalf<'_>, frame: &[u8]) -> io::Result<()> {
    socket.write_u16(frame.len() as u16).await?;
    socket.write_all(frame).await
}

async fn relay(
    mut socket: TcpStream,
    token: Token,
    incoming: mpsc::Sender<Vec<u8>>,
    mut outgoing: mpsc::Receiver<Packet>,
    datagrams: mpsc::Sender<(Token, Vec<u8>)>,
) -> Result<()> {
    let _ = socket.set_nodelay(true);
    let (mut reader, mut writer) = socket.split();
    // Read and write independently: cancelling a partial length-prefixed read
    // when an outbound packet arrives would lose the stream boundary.
    let receive = async {
        while let Ok(Ok(frame)) = timeout(WAIT * 3, read_frame(&mut reader)).await {
            if !frame.is_empty() && incoming.send(frame).await.is_err() {
                break;
            }
        }
    };
    let send = async {
        let mut heartbeat = interval(WAIT);
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let bytes = tokio::select! {
                _ = heartbeat.tick() => Vec::new(),
                packet = outgoing.recv() => match packet {
                    // Both forwarded UDP messages and virtual IP packets can exceed tsnet's MTU.
                    Some(Packet::Datagram(data)) if data.len() > UDP_PAYLOAD => data,
                    Some(Packet::Datagram(data)) => {
                        let _ = datagrams.try_send((token, data));
                        continue;
                    }
                    Some(Packet::Reliable(data)) => data,
                    None => break,
                }
            };
            if !matches!(
                timeout(WAIT, write_frame(&mut writer, &bytes)).await,
                Ok(Ok(()))
            ) {
                break;
            }
        }
    };
    tokio::select! {
        _ = receive => (),
        _ = send => (),
    }
    Err("unreachable")
}

struct Route {
    peer: Option<(SocketAddr, Instant)>,
    stream: mpsc::WeakSender<Packet>,
    incoming: mpsc::Sender<Vec<u8>>,
    registration: Option<oneshot::Sender<()>>,
}

struct Router {
    socket: UdpSocket,
    lan: bool,
    routes: HashMap<Token, Route>,
    send: mpsc::Sender<(Token, Vec<u8>)>,
    replies: mpsc::Receiver<(Token, Vec<u8>)>,
}

impl Router {
    fn new(socket: UdpSocket, lan: bool) -> Self {
        let (send, replies) = mpsc::channel(128);
        Self {
            socket,
            lan,
            routes: HashMap::new(),
            send,
            replies,
        }
    }

    fn attach(
        &mut self,
        socket: TcpStream,
        token: Token,
        peer: Option<SocketAddr>,
    ) -> (
        impl Future<Output = Result<Link>> + use<>,
        impl Future<Output = Result<()>> + use<>,
    ) {
        let (link, incoming, outgoing) = Link::channel(128);
        let lan = self.lan;
        let (registration, registered) = oneshot::channel();
        self.routes.insert(
            token,
            Route {
                peer: peer.map(|addr| (addr, Instant::now())),
                stream: link.tx.downgrade(),
                incoming: incoming.clone(),
                registration: lan.then_some(registration),
            },
        );
        let establish = async move {
            if lan {
                timeout(WAIT, registered)
                    .await
                    .map_err(|_| "unreachable")?
                    .map_err(|_| "unreachable")?;
            }
            Ok(link)
        };
        let transport = relay(socket, token, incoming, outgoing, self.send.clone());
        (establish, transport)
    }

    async fn datagrams(&mut self, guest_token: Option<Token>) -> Result<()> {
        let mut buf = vec![0; 65535];
        let mut probe = interval(WAIT);
        probe.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                // The guest may only listen for broadcasts. Open the bridge's UDP path
                // before admitting the link, then refresh it within the 90 s idle limit.
                _ = probe.tick(), if self.lan && guest_token.is_some() => {
                    let token = guest_token.unwrap();
                    self.socket.send(&token).await.map_err(|_| "unreachable")?;
                    if self.routes[&token].registration.is_some() {
                        probe.reset_after(Duration::from_millis(300));
                    }
                }
                received = self.socket.recv_from(&mut buf) => {
                    let (n, peer) = received.map_err(|_| "transport")?;
                    let Some((token, data)) = buf[..n].split_first_chunk::<16>() else { continue; };
                    if let Some(route) = self.routes.get_mut(token) {
                        if self.lan && data.is_empty() {
                            if guest_token.is_none() && self.socket.send_to(token, peer).await.is_err() {
                                continue;
                            }
                            route.peer = Some((peer, Instant::now()));
                            if let Some(registered) = route.registration.take() {
                                let _ = registered.send(());
                            }
                        } else if route.registration.is_none() {
                            // The bridge can reassign the source port after its UDP idle timeout.
                            route.peer = Some((peer, Instant::now()));
                            let _ = route.incoming.try_send(data.to_vec());
                        }
                    }
                }
                Some((token, data)) = self.replies.recv() => {
                    let Some(route) = self.routes.get(&token) else { continue; };
                    if let Some((peer, seen)) = route.peer
                        && (guest_token.is_some() || seen.elapsed() < UDP_RETURN_WINDOW)
                    {
                        let packet = [token.as_slice(), data.as_slice()].concat();
                        let _ = self.socket.send_to(&packet, peer).await;
                    } else if let Some(stream) = route.stream.upgrade() {
                        // A large request may arrive over TCP before the host learns any UDP peer.
                        let _ = stream.try_send(Packet::Reliable(data));
                    }
                }
            }
        }
    }
}

pub async fn host(
    tcp: TcpListener,
    udp: UdpSocket,
    invite: Invite,
    connections: mpsc::Sender<Link>,
) -> Result<()> {
    let mut pending = JoinSet::new();
    let mut clients = JoinSet::new();
    let mut router = Router::new(udp, invite.lan);
    loop {
        tokio::select! {
            result = router.datagrams(None) => return result,
            result = tcp.accept(), if pending.len() + clients.len() < MAX_CLIENTS => {
                let (socket, _) = result.map_err(|_| "transport")?;
                pending.spawn(async move { timeout(WAIT, accept(socket, invite)).await.ok().flatten() });
            }
            Some(result) = pending.join_next(), if !pending.is_empty() => {
                let Ok(Some((socket, token))) = result else { continue; };
                let (establish, transport) = router.attach(socket, token, None);
                let connections = connections.clone();
                clients.spawn(async move {
                    tokio::pin!(transport);
                    let admit = async {
                        let link = establish.await?;
                        connections.send(link).await.map_err(|_| "transport")
                    };
                    tokio::select! {
                        _ = &mut transport => (),
                        result = admit => if result.is_ok() { let _ = transport.await; },
                    }
                    token
                });
            }
            Some(result) = clients.join_next(), if !clients.is_empty() => {
                router.routes.remove(&result.map_err(|_| "transport")?);
            }
        }
    }
}

pub async fn join<F: Future<Output = Result<()>>>(
    remote: SocketAddr,
    invite: Invite,
    guest: impl FnOnce(Link) -> F,
) -> Result<()> {
    let (socket, token) = timeout(WAIT, dial(remote, invite))
        .await
        .map_err(|_| "unreachable")?
        .map_err(|_| "unreachable")?;
    let udp = UdpSocket::bind((LOCAL, 0)).await.map_err(|_| "bind")?;
    udp.connect(remote).await.map_err(|_| "unreachable")?;
    let mut router = Router::new(udp, invite.lan);
    let (establish, transport) = router.attach(socket, token, Some(remote));
    tokio::select! {
        result = router.datagrams(Some(token)) => result,
        result = transport => result,
        result = async { guest(establish.await?).await } => result,
    }
}
