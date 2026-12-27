use super::*;
use multiplayer_sdk::{
    Backend, Command, PROTOCOL, Packet, Transport,
    capabilities::{Forwarding, Implementation},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::oneshot,
    task::JoinHandle,
    time::{Duration, timeout},
};

#[test]
fn invite_mode_is_checked_before_connecting() {
    for (lan, prefix) in [(false, "TS1"), (true, "TSL1")] {
        let code = format!("{prefix}-100.87.1.9-00112233445566778899aabbccddeeff");
        let invite = room::Invite::parse(&code, lan).unwrap();
        assert_eq!(invite.code(), code);
        assert_eq!(invite.address, "100.87.1.9:45542".parse().unwrap());
        assert!(matches!(
            room::Invite::parse(&code, !lan),
            Err("modeMismatch")
        ));
        assert!(matches!(
            room::Invite::parse(&code.replace("100.87", "127.0"), lan),
            Err("invite")
        ));
    }
}

fn lan_guest(
    address: SocketAddr,
    invite: room::Invite,
) -> (oneshot::Receiver<Link>, JoinHandle<Result<()>>) {
    let (tx, rx) = oneshot::channel();
    let task = tokio::spawn(room::join(address, invite, |link| async move {
        assert!(tx.send(link).is_ok());
        std::future::pending().await
    }));
    (rx, task)
}

#[tokio::test]
async fn lan_retries_udp_registration_and_carries_large_packets_on_the_stream() {
    timeout(Duration::from_secs(5), async {
        // Relay only the UDP handshake. Anything larger than tsnet's MTU must arrive via TCP.
        let (tcp, bridge, address) = sockets().await.unwrap();
        let udp = UdpSocket::bind((LOCAL, 0)).await.unwrap();
        let remote = udp.local_addr().unwrap();
        let invite = room::Invite::new("100.87.1.9:45542".parse().unwrap(), true).unwrap();
        let (connections, mut links) = mpsc::channel(1);
        let server = tokio::spawn(room::host(tcp, udp, invite, connections));
        let (mut joined, client) = lan_guest(address, invite);
        let mut token = [0; 16];
        let (n, peer) = bridge.recv_from(&mut token).await.unwrap();
        assert_eq!(n, token.len());
        token[0] ^= 1;
        bridge.send_to(&token, peer).await.unwrap();
        assert_eq!(bridge.recv_from(&mut token).await.unwrap(), (16, peer));
        assert!(matches!(
            joined.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        loop {
            bridge.send_to(&token, remote).await.unwrap();
            let (n, from) = bridge.recv_from(&mut token).await.unwrap();
            assert_eq!(n, token.len());
            if from == remote {
                break;
            }
        }
        bridge.send_to(&token, peer).await.unwrap();

        let guest = joined.await.unwrap();
        let mut host = links.recv().await.unwrap();
        let full_mtu = vec![0x45; 1500];
        guest
            .tx
            .send(Packet::Datagram(full_mtu.clone()))
            .await
            .unwrap();
        assert_eq!(host.rx.recv().await.unwrap(), full_mtu);
        drop(host);
        assert_eq!(client.await.unwrap(), Err("unreachable"));
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn lan_links_receive_host_broadcasts_before_sending_and_disconnect_independently() {
    timeout(Duration::from_secs(8), async {
        let (tcp, udp, address) = sockets().await.unwrap();
        let invite = room::Invite::new("100.87.1.9:45542".parse().unwrap(), true).unwrap();
        let (connections, mut links) = mpsc::channel(2);
        let server = tokio::spawn(room::host(tcp, udp, invite, connections));
        let (first, first_task) = lan_guest(address, invite);
        let mut first = first.await.unwrap();
        let mut host_first = links.recv().await.unwrap();
        let (second, second_task) = lan_guest(address, invite);
        let mut second = second.await.unwrap();
        let mut host_second = links.recv().await.unwrap();

        for (id, host, guest) in [(2, &host_first, &mut first), (3, &host_second, &mut second)] {
            let mut broadcast = vec![0x45; 1200];
            broadcast[16..20].fill(255);
            broadcast[28] = id;
            host.tx
                .send(Packet::Datagram(broadcast.clone()))
                .await
                .unwrap();
            assert_eq!(guest.rx.recv().await.unwrap(), broadcast);
        }
        first_task.abort();
        assert!(first_task.await.unwrap_err().is_cancelled());
        assert!(host_first.rx.recv().await.is_none());
        let reply = vec![0x45; 1200];
        second
            .tx
            .send(Packet::Datagram(reply.clone()))
            .await
            .unwrap();
        assert_eq!(host_second.rx.recv().await.unwrap(), reply);
        drop(host_second);
        assert_eq!(second_task.await.unwrap(), Err("unreachable"));
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn room_remaps_conflicting_tcp_and_udp_then_revokes_both() {
    timeout(Duration::from_secs(8), async {
        let (game, datagrams, target) = sockets().await.unwrap();
        let (channel, packets, address) = sockets().await.unwrap();
        let mapped = sockets().await.unwrap().2;
        let invite = room::Invite::new("100.87.1.9:45542".parse().unwrap(), false).unwrap();
        let ports = [Transport::Tcp, Transport::Udp].map(|protocol| Backend {
            protocol,
            address: target.ip().to_string(),
            port: target.port().try_into().unwrap(),
            exposed: target.port().try_into().unwrap(),
        });
        let (selection, commands) = mpsc::channel(1);
        let (connections, incoming) = mpsc::channel(1);
        let initial = ports.to_vec();
        let server = tokio::spawn(async move {
            tokio::select! {
                result = room::host(channel, packets, invite, connections) => result,
                result = share_ports(initial, incoming, commands) => result,
            }
        });
        let request = Request {
            protocol: PROTOCOL,
            plugin: "tailscale".into(),
            role: Role::Join,
            ports: vec![],
            room: None,
            lan: false,
            forwarding: Some(Forwarding {
                implementation: Implementation::Core,
                tcp: true,
                udp: true,
                approval: true,
                remapping: true,
            }),
            purposes: Default::default(),
            config: [("autoApprove".into(), "true".into())].into(),
        };
        let wrong = room::Invite::new(invite.address, false).unwrap();
        let guest = Guest::new(&request, mpsc::channel(1).1).unwrap();
        assert_eq!(
            room::join(address, wrong, |link| guest.run(link, || {}, None)).await,
            Err("unreachable")
        );
        let joined = room::Invite::parse(&invite.code(), false).unwrap();
        let (tx, commands) = mpsc::channel(8);
        let guest = Guest::new(&request, commands).unwrap();
        let client = tokio::spawn(room::join(address, joined, |link| {
            guest.run(link, || {}, None)
        }));

        // The game already owns both offered ports. Retry on a different port in the same room.
        for backend in ports {
            tx.send(Command::Bind {
                endpoint: backend.endpoint(),
                local: Some(mapped.port().try_into().unwrap()),
            })
            .await
            .unwrap();
        }
        let mut player = loop {
            if let Ok(conn) = TcpStream::connect(mapped).await {
                break conn;
            }
            tokio::task::yield_now().await;
        };
        let (mut backend, _) = game.accept().await.unwrap();
        player.write_all(b"join").await.unwrap();
        player.shutdown().await.unwrap();
        let mut data = Vec::new();
        backend.read_to_end(&mut data).await.unwrap();
        assert_eq!(data, b"join");
        backend.write_all(b"ready").await.unwrap();
        backend.shutdown().await.unwrap();
        data.clear();
        player.read_to_end(&mut data).await.unwrap();
        assert_eq!(data, b"ready");

        let first = UdpSocket::bind((LOCAL, 0)).await.unwrap();
        let second = UdpSocket::bind((LOCAL, 0)).await.unwrap();
        // The first request plus forwarding headers cannot fit in a single UDP packet.
        // The host must still deliver a small reply before learning a UDP return address.
        let request = vec![0x5a; 65507];
        first.send_to(&request, mapped).await.unwrap();
        let mut received = vec![0; request.len()];
        let (size, sender) = datagrams.recv_from(&mut received).await.unwrap();
        assert_eq!(&received[..size], request);
        datagrams.send_to(b"ok", sender).await.unwrap();
        let (size, _) = first.recv_from(&mut received).await.unwrap();
        assert_eq!(&received[..size], b"ok");

        for user in [&first, &second] {
            let message = user.local_addr().unwrap().port().to_be_bytes();
            user.send_to(&message, mapped).await.unwrap();
            let mut packet = [0; 2];
            let (_, sender) = datagrams.recv_from(&mut packet).await.unwrap();
            assert_eq!(packet, message);
            datagrams.send_to(&packet, sender).await.unwrap();
            user.recv_from(&mut packet).await.unwrap();
            assert_eq!(packet, message);
        }
        selection
            .send(Command::Ports { ports: vec![] })
            .await
            .unwrap();
        while TcpListener::bind(mapped).await.is_err() || UdpSocket::bind(mapped).await.is_err() {
            tokio::task::yield_now().await;
        }
        assert!(!server.is_finished() && !client.is_finished());
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
        assert_eq!(client.await.unwrap(), Err("unreachable"));
    })
    .await
    .unwrap();
}
