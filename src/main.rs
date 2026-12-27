mod room;
#[cfg(test)]
mod tests;
mod transport;

use multiplayer_sdk::{
    Commands, Link, Request, Result, Role,
    capabilities::Purpose,
    forwarding::{Guest, share_ports},
    lan::Lan,
    peers, ready,
};
use std::{env, fs, net::SocketAddr, path::PathBuf};
use tokio::{
    net::{TcpListener, UdpSocket},
    sync::mpsc,
};

const LOCAL: &str = "127.0.0.1";

async fn sockets() -> Result<(TcpListener, UdpSocket, SocketAddr)> {
    let tcp = TcpListener::bind((LOCAL, 0)).await.map_err(|_| "bind")?;
    let address = tcp.local_addr().map_err(|_| "bind")?;
    let udp = UdpSocket::bind(address).await.map_err(|_| "bind")?;
    Ok((tcp, udp, address))
}

async fn connect<F: Future<Output = Result<()>>>(
    invite: room::Invite,
    guest: impl FnOnce(Link) -> F,
) -> Result<()> {
    let (mut child, local) = transport::open("join", invite.address).await?;
    tokio::select! {
        _ = child.wait() => Err("transport"),
        result = room::join(local, invite, guest) => result,
    }
}

async fn session(request: Request, commands: Commands) -> Result<()> {
    if request.plugin != "tailscale" {
        return Err("protocol");
    }
    match request.role {
        Role::Host => {
            let lan = request.lan.then(|| Lan::new(&request)).transpose()?;
            let (tcp, udp, address) = sockets().await?;
            let (mut child, remote) = transport::open("host", address).await?;
            let invite = room::Invite::new(remote, request.lan)?;
            let (connections, incoming) = mpsc::channel(32);
            let host = async {
                if let Some(lan) = lan {
                    lan.host(invite.code(), incoming, || {}).await
                } else {
                    ready(Some(&invite.code()), &remote.ip().to_string());
                    share_ports(request.ports, incoming, commands).await
                }
            };
            tokio::select! {
                _ = child.wait() => Err("transport"),
                result = room::host(tcp, udp, invite, connections) => result,
                result = host => result,
            }
        }
        Role::Join => {
            let field = request.purpose(Purpose::InviteCode).ok_or("invite")?;
            let invite =
                room::Invite::parse(request.value(field).map_err(|_| "invite")?, request.lan)?;
            if request.lan {
                let lan = Lan::new(&request)?;
                connect(invite, |link| lan.join(link, || peers(1))).await
            } else {
                let guest = Guest::new(&request, commands)?;
                connect(invite, |link| guest.run(link, || peers(1), None)).await
            }
        }
    }
}

fn lock_node() -> Result<fs::File> {
    let dir = PathBuf::from(env::var_os("FLSL_ACCOUNT_DIR").ok_or("transport")?);
    if !dir.is_absolute() {
        return Err("transport");
    }
    fs::create_dir_all(&dir).map_err(|_| "transport")?;
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("node.lock"))
        .map_err(|_| "transport")?;
    lock.try_lock().map_err(|_| "busy")?;
    Ok(lock)
}

fn main() {
    let _lock = lock_node().unwrap_or_else(|code| multiplayer_sdk::fail(code));
    multiplayer_sdk::run_plugin(transport::Tsnet, session);
}
