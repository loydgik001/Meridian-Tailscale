use multiplayer_sdk::{
    AccountAction, Event, Identity, LinkRoute, MAX_LINE, Provider, Result, emit,
    room::{PeerKind, Platform, valid_name},
};
use serde::Deserialize;
use std::{
    cell::Cell, collections::HashMap, env, net::SocketAddr, num::NonZeroU64, process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
    sync::watch,
    task::spawn_local,
};

#[derive(Deserialize)]
struct Path {
    id: NonZeroU64,
    name: String,
    route: Option<LinkRoute>,
}

type Paths = HashMap<String, Path>;

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum Message {
    Transport {
        address: SocketAddr,
        id: NonZeroU64,
        name: String,
    },
    Paths {
        links: Paths,
    },
    #[serde(untagged)]
    Plugin(Event),
}

#[derive(Clone)]
pub struct Node {
    id: NonZeroU64,
    name: String,
    paths: watch::Receiver<Paths>,
}

impl Platform for Node {
    fn id(&self) -> u64 {
        self.id.get()
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn version(&self) -> Option<&str> {
        Some(env!("CARGO_PKG_VERSION"))
    }
    fn peer_kind(&self, id: u64) -> Option<PeerKind> {
        (id != 0).then_some(PeerKind::Account)
    }
    fn display_name(&self, id: u64) -> Option<String> {
        self.paths
            .borrow()
            .values()
            .find(|p| p.id.get() == id)
            .map(|p| p.name.clone())
    }
}

impl Node {
    /// Resolve the bridge peer by its local TCP connection, independently of
    /// the player's self-reported name. A reconnect keeps the same NodeID.
    pub async fn identify(&self, port: u16) -> Result<(u64, watch::Receiver<Option<LinkRoute>>)> {
        let port = port.to_string();
        let mut paths = self.paths.clone();
        let (id, route) = {
            let current = paths
                .wait_for(|paths| paths.contains_key(&port))
                .await
                .map_err(|_| "transport")?;
            let path = &current[&port];
            (path.id, path.route)
        };
        let (updates, routes) = watch::channel(route);
        spawn_local(async move {
            loop {
                tokio::select! {
                    _ = updates.closed() => break,
                    result = paths.changed() => {
                        if result.is_err() { break; }
                        let next = paths.borrow_and_update().get(&port)
                            .filter(|path| path.id == id).and_then(|path| path.route);
                        if *updates.borrow() != next {
                            updates.send_replace(next);
                        }
                    }
                }
            }
        });
        Ok((id.get(), routes))
    }
}

fn start(mode: &str) -> Result<(Child, BufReader<ChildStdout>)> {
    let path = env::current_exe()
        .map_err(|_| "transport")?
        .with_file_name("meridian_tsnet.exe");
    let mut cmd = Command::new(path);
    for (key, _) in env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("TS_") || name.starts_with("TSNET_") || name.starts_with("TAILSCALE_") {
            cmd.env_remove(key);
        }
    }
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .arg(mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "transport")?;
    let reader = BufReader::new(child.stdout.take().unwrap());
    Ok((child, reader))
}

async fn next(reader: &mut BufReader<ChildStdout>) -> Result<Message> {
    let mut data = Vec::new();
    reader
        .take(MAX_LINE)
        .read_until(b'\n', &mut data)
        .await
        .map_err(|_| "transport")?;
    if !data.ends_with(b"\n") {
        return Err("transport");
    }
    serde_json::from_slice(&data).map_err(|_| "transport")
}

#[derive(Default)]
pub struct Tsnet {
    bridge: Cell<Option<Child>>,
}

impl Provider for &Tsnet {
    async fn shutdown(&self) {
        if let Some(mut child) = self.bridge.take() {
            // Closing stdin stops the listener. Let tsnet finish the TCP FIN exchange
            // before the supervisor releases the process tree.
            drop(child.stdin.take());
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        }
    }

    async fn account(&self, action: AccountAction) -> Result<Identity> {
        let (mut child, mut reader) = start(action.as_str())?;
        loop {
            match next(&mut reader).await? {
                Message::Plugin(event @ Event::Authorize { .. })
                    if action == AccountAction::Login =>
                {
                    emit(event);
                }
                Message::Plugin(Event::Account(identity)) => {
                    if !child.wait().await.map_err(|_| "transport")?.success() {
                        return Err("transport");
                    }
                    return Ok(identity);
                }
                _ => return Err("transport"),
            }
        }
    }
}

impl Tsnet {
    pub async fn open(
        &self,
        mode: &str,
        target: SocketAddr,
    ) -> Result<(impl Future<Output = Result<()>> + use<>, SocketAddr, Node)> {
        let (mut child, mut reader) = start(mode)?;
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{target}\n").as_bytes())
            .await
            .map_err(|_| "transport")?;
        let (paths, updates) = watch::channel(HashMap::new());
        let (address, node) = match next(&mut reader).await? {
            Message::Transport { address, id, name } if valid_name(&name) => (
                address,
                Node {
                    id,
                    name,
                    paths: updates,
                },
            ),
            Message::Plugin(Event::Account(identity)) if !identity.online => return Err("offline"),
            Message::Plugin(Event::Error { code }) if code == "unreachable" => {
                return Err("unreachable");
            }
            _ => return Err("transport"),
        };
        self.bridge.set(Some(child));
        let monitor = async move {
            loop {
                let Message::Paths { links } = next(&mut reader).await? else {
                    return Err("transport");
                };
                if links.values().any(|path| !valid_name(&path.name)) {
                    return Err("transport");
                }
                paths.send_replace(links);
            }
        };
        Ok((monitor, address, node))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        task::LocalSet,
        time::{Duration, timeout},
    };

    #[tokio::test]
    async fn route_changes_are_bound_to_the_original_node_and_loopback_connection() {
        LocalSet::new()
            .run_until(async {
                let snapshot = |id: u64, route: &str| {
                    let line = serde_json::json!({
                        "event": "paths",
                        "links": { "1234": { "id": id, "name": "guest", "route": route } }
                    });
                    let Message::Paths { links } = serde_json::from_value(line).unwrap() else {
                        panic!()
                    };
                    links
                };
                let (publish, paths) = watch::channel(snapshot(17, "direct"));
                let me = Node {
                    id: NonZeroU64::new(23).unwrap(),
                    name: "host".into(),
                    paths,
                };
                let (id, mut route) = me.identify(1234).await.unwrap();
                assert_eq!(id, 17);
                assert_eq!(me.display_name(id).as_deref(), Some("guest"));
                assert_eq!(*route.borrow(), Some(LinkRoute::Direct));
                for (id, expected) in [(17, Some(LinkRoute::Relay)), (18, None)] {
                    publish.send_replace(snapshot(id, "relay"));
                    timeout(Duration::from_secs(1), route.changed())
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(*route.borrow(), expected);
                }
            })
            .await;
    }
}
