use multiplayer_sdk::{AccountAction, Event, Identity, MAX_LINE, Provider, Result, emit};
use serde::Deserialize;
use std::{env, net::SocketAddr, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
};

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum Message {
    Transport {
        address: SocketAddr,
    },
    #[serde(untagged)]
    Plugin(Event),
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

pub struct Tsnet;

impl Provider for Tsnet {
    async fn account(&self, action: AccountAction) -> Result<Identity> {
        let (mut child, mut reader) = start(action.as_str())?;
        loop {
            match next(&mut reader).await? {
                Message::Plugin(event @ Event::Authorize { .. })
                    if action == AccountAction::Login =>
                {
                    emit(event);
                }
                Message::Plugin(Event::Account { online, name }) => {
                    if !child.wait().await.map_err(|_| "transport")?.success() {
                        return Err("transport");
                    }
                    return Ok(Identity { online, name });
                }
                _ => return Err("transport"),
            }
        }
    }
}

pub async fn open(mode: &str, target: SocketAddr) -> Result<(Child, SocketAddr)> {
    let (mut child, mut reader) = start(mode)?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{target}\n").as_bytes())
        .await
        .map_err(|_| "transport")?;
    match next(&mut reader).await? {
        Message::Transport { address } => Ok((child, address)),
        Message::Plugin(Event::Account { online: false, .. }) => Err("offline"),
        Message::Plugin(Event::Error { code }) if code == "unreachable" => Err("unreachable"),
        _ => Err("transport"),
    }
}
