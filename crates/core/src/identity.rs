use std::fmt::Write as _;

use sha2::{Digest, Sha256};

const HASH_HEX: usize = 12;
const STEM_MAX: usize = 40;

pub fn normal_url(url: &str) -> String {
    let url = url.trim();
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let rest = if url.contains("://") {
        rest.to_owned()
    } else {
        rest.replacen(':', "/", 1)
    };
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    match rest.split_once('/') {
        Some((host, path)) => format!("{}/{path}", host.to_lowercase()),
        None => rest.to_lowercase(),
    }
}

pub fn key(identity: &str) -> String {
    let stem: String = identity
        .rsplit(['/', ':'])
        .find(|p| !p.is_empty())
        .unwrap_or("project")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(STEM_MAX)
        .collect();
    let hash = Sha256::digest(identity.as_bytes());
    let mut out = format!("{stem}-");
    for b in &hash[..HASH_HEX / 2] {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests;
