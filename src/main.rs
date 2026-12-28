mod invite;
#[cfg(test)]
mod tests;
mod transport;

use invite::Invite;
use multiplayer_sdk::{
    Commands, Request, Result, Role,
    capabilities::Purpose,
    room::{self, overlay},
};
use std::{env, fs, path::PathBuf};
use tokio::{net::TcpStream, sync::mpsc};

async fn session(transport: &transport::Tsnet, request: Request, commands: Commands) -> Result<()> {
    if request.plugin != "tailscale" {
        return Err("protocol");
    }
    let request = &request;
    match request.role {
        Role::Host => {
            let (tcp, udp, address) = overlay::sockets().await?;
            let (bridge, remote, node) = transport.open("host", address).await?;
            let invite = Invite::new(remote, request.lan)?;
            let (connections, incoming) = mpsc::channel(room::MAX_PEERS);
            let peers = node.clone();
            let identify = async move |socket: &mut TcpStream| {
                let port = socket.peer_addr().map_err(|_| "transport")?.port();
                peers.identify(port).await
            };
            let display = remote.ip().to_string();
            let host = room::run(request, commands, &display, async move |commands| {
                room::host(node, invite.code(), incoming, request, commands).await
            });
            tokio::select! {
                result = bridge => result,
                result = overlay::host(tcp, udp, invite.key, request.lan, connections, identify) => result,
                result = host => result,
            }
        }
        Role::Join => {
            let field = request.purpose(Purpose::InviteCode).ok_or("invite")?;
            let invite = Invite::parse(request.value(field).map_err(|_| "invite")?, request.lan)?;
            let (bridge, local, node) = transport.open("join", invite.address).await?;
            let peers = node.clone();
            let identify = async move |socket: &mut TcpStream| {
                let port = socket.local_addr().map_err(|_| "transport")?.port();
                peers.identify(port).await
            };
            let guest = async move |host, connection| {
                room::run(request, commands, "", async move |commands| {
                    room::join(node, host, invite.code(), connection, request, commands).await
                })
                .await
            };
            tokio::select! {
                result = bridge => result,
                result = overlay::join(local, invite.key, request.lan, identify, guest) => result,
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
    let transport = transport::Tsnet::default();
    multiplayer_sdk::run_plugin(&transport, |request, commands| {
        session(&transport, request, commands)
    });
}
