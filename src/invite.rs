use multiplayer_sdk::Result;
use std::net::{Ipv4Addr, SocketAddr};

const LAN_PREFIX: &str = "TSL2";
const PORTS_PREFIX: &str = "TS2";

#[derive(Clone, Copy)]
pub struct Invite {
    pub address: SocketAddr,
    pub key: [u8; 16],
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
