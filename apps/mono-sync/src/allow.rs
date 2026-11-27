use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::store::Directory;

const FRESH: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Net {
    addr: IpAddr,
    bits: u8,
}

impl Net {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (ip, bits) = match text.split_once('/') {
            Some((ip, bits)) => (ip, Some(bits)),
            None => (text, None),
        };
        let addr: IpAddr = ip
            .parse()
            .map_err(|_| format!("{text} is not an IP address or network"))?;
        let addr = addr.to_canonical();
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            None => max,
            Some(b) => b
                .parse::<u8>()
                .ok()
                .filter(|b| *b <= max)
                .ok_or_else(|| format!("{text}: the prefix is 0 to {max}"))?,
        };
        Ok(Self {
            addr: base(addr, bits),
            bits,
        })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        ip.is_ipv4() == self.addr.is_ipv4() && base(ip, self.bits) == self.addr
    }
}

impl std::fmt::Display for Net {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.addr, self.bits)
    }
}

fn base(ip: IpAddr, bits: u8) -> IpAddr {
    match ip {
        IpAddr::V4(v) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0);
            IpAddr::V4((u32::from(v) & mask).into())
        }
        IpAddr::V6(v) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(bits)).unwrap_or(0);
            IpAddr::V6((u128::from(v) & mask).into())
        }
    }
}

pub fn admits(nets: &[Net], ip: IpAddr) -> bool {
    nets.is_empty() || nets.iter().any(|n| n.contains(ip))
}

#[derive(Clone)]
pub struct Gate {
    cached: Arc<Mutex<(Instant, Vec<Net>)>>,
}

impl std::fmt::Debug for Gate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gate")
    }
}

impl Gate {
    pub fn new(dir: &Directory) -> Self {
        let nets = dir.allow_list().unwrap_or_default();
        if nets.is_empty() {
            tracing::warn!(
                "no IP allow list: every address may connect; set one with mono-sync allow --add"
            );
        }
        Self {
            cached: Arc::new(Mutex::new((Instant::now(), nets))),
        }
    }

    pub fn admits(&self, dir: &Directory, ip: IpAddr) -> bool {
        let mut c = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
        if c.0.elapsed() >= FRESH {
            match dir.allow_list() {
                Ok(nets) => *c = (Instant::now(), nets),
                Err(e) => tracing::warn!("IP allow list not read, the last one stays: {e}"),
            }
        }
        admits(&c.1, ip)
    }
}

#[cfg(test)]
mod tests;
