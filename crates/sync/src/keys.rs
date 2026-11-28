use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use signature::Signer as _;
use zeroize::Zeroizing;

const IDENTITIES: u8 = 11;
const IDENTITIES_ANSWER: u8 = 12;
const SIGN: u8 = 13;
const SIGN_ANSWER: u8 = 14;
const RSA_SHA2_512: u32 = 4;
const AGENT_WAIT: Duration = Duration::from_secs(30);
const MESSAGE_MAX: usize = 256 * 1024;
pub const WRONG_PASSPHRASE: &str = "the passphrase does not open this key";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Agent(PathBuf),
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub source: Source,
    pub blob: Vec<u8>,
    pub locked: bool,
    pub refused: Option<String>,
}

impl Found {
    pub fn usable(&self) -> bool {
        self.refused.is_none()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("ssh-agent: {0}")]
    Agent(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("key {name}: {why}")]
    Key { name: String, why: String },
    #[error("key {0} needs its passphrase")]
    Passphrase(String),
}

pub fn fingerprint(blob: &[u8]) -> String {
    let digest = Sha256::digest(blob);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    )
}

pub fn refusal(algorithm: &str) -> Option<String> {
    if algorithm.starts_with("sk-") {
        return Some(
            "a hardware (sk-) key signs with a counter, so its signature never repeats".into(),
        );
    }
    if algorithm.starts_with("ecdsa-") {
        return Some("an ECDSA signature is randomised, so it never repeats".into());
    }
    match algorithm {
        "ssh-ed25519" | "ssh-rsa" => None,
        other => Some(format!("{other} keys are not supported")),
    }
}

fn put_string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&u32::try_from(s.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(s);
}

fn take_u32(b: &mut &[u8]) -> Option<u32> {
    let (head, rest) = b.split_at_checked(4)?;
    *b = rest;
    Some(u32::from_be_bytes(head.try_into().ok()?))
}

fn take_string<'a>(b: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = usize::try_from(take_u32(b)?).ok()?;
    let (head, rest) = b.split_at_checked(n)?;
    *b = rest;
    Some(head)
}

fn algorithm_of(blob: &[u8]) -> String {
    let mut b = blob;
    take_string(&mut b)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .unwrap_or_default()
}

fn ask_agent(socket: &Path, request: &[u8]) -> Result<Vec<u8>, KeyError> {
    let mut s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(AGENT_WAIT))?;
    s.set_write_timeout(Some(AGENT_WAIT))?;
    let mut framed = Vec::with_capacity(request.len() + 4);
    put_string(&mut framed, request);
    s.write_all(&framed)?;
    let mut len = [0u8; 4];
    s.read_exact(&mut len)?;
    let n = usize::try_from(u32::from_be_bytes(len)).unwrap_or(usize::MAX);
    if n == 0 || n > MESSAGE_MAX {
        return Err(KeyError::Agent("an answer of a bad size".into()));
    }
    let mut answer = vec![0u8; n];
    s.read_exact(&mut answer)?;
    Ok(answer)
}

pub fn agent_keys(socket: &Path) -> Result<Vec<Found>, KeyError> {
    let answer = ask_agent(socket, &[IDENTITIES])?;
    let (kind, mut rest) = answer
        .split_first()
        .ok_or_else(|| KeyError::Agent("an empty answer".into()))?;
    if *kind != IDENTITIES_ANSWER {
        return Err(KeyError::Agent("the agent refused to list keys".into()));
    }
    let n = take_u32(&mut rest).ok_or_else(|| KeyError::Agent("a short answer".into()))?;
    let mut out = Vec::new();
    for _ in 0..n {
        let bad = || KeyError::Agent("a short key list".into());
        let blob = take_string(&mut rest).ok_or_else(bad)?.to_vec();
        let comment = String::from_utf8_lossy(take_string(&mut rest).ok_or_else(bad)?).into_owned();
        let algorithm = algorithm_of(&blob);
        out.push(Found {
            name: if comment.is_empty() {
                fingerprint(&blob)
            } else {
                comment
            },
            refused: refusal(&algorithm),
            algorithm,
            fingerprint: fingerprint(&blob),
            source: Source::Agent(socket.to_owned()),
            blob,
            locked: false,
        });
    }
    Ok(out)
}

fn agent_sign(socket: &Path, key: &Found, data: &[u8]) -> Result<Vec<u8>, KeyError> {
    let mut req = vec![SIGN];
    put_string(&mut req, &key.blob);
    put_string(&mut req, data);
    let flags = if key.algorithm == "ssh-rsa" {
        RSA_SHA2_512
    } else {
        0
    };
    req.extend_from_slice(&flags.to_be_bytes());
    let answer = ask_agent(socket, &req)?;
    let (kind, mut rest) = answer
        .split_first()
        .ok_or_else(|| KeyError::Agent("an empty answer".into()))?;
    if *kind != SIGN_ANSWER {
        return Err(KeyError::Agent(format!(
            "the agent refused to sign with {}",
            key.name
        )));
    }
    let sig = take_string(&mut rest).ok_or_else(|| KeyError::Agent("a short signature".into()))?;
    let mut sig = sig;
    let _alg = take_string(&mut sig);
    let raw = take_string(&mut sig).ok_or_else(|| KeyError::Agent("a short signature".into()))?;
    Ok(raw.to_vec())
}

fn public_file(path: &Path) -> Option<(String, Vec<u8>)> {
    let text = std::fs::read_to_string(path.with_extension("pub")).ok()?;
    let mut parts = text.split_whitespace();
    let algorithm = parts.next()?.to_owned();
    let blob = base64::engine::general_purpose::STANDARD
        .decode(parts.next()?)
        .ok()?;
    (algorithm_of(&blob) == algorithm).then_some((algorithm, blob))
}

pub fn file_keys(ssh_dir: &Path) -> Vec<Found> {
    let Ok(all) = std::fs::read_dir(ssh_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = all.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
        .into_iter()
        .filter(|p| p.extension().is_none() && p.is_file())
        .filter_map(|p| {
            let (algorithm, blob) = public_file(&p)?;
            let private = std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| ssh_key::PrivateKey::from_openssh(t).ok());
            let refused = refusal(&algorithm)
                .or_else(|| {
                    (algorithm == "ssh-rsa").then(|| {
                        "an RSA key file is read only through ssh-agent; add it with ssh-add".into()
                    })
                })
                .or_else(|| {
                    private
                        .is_none()
                        .then(|| "the key file could not be read".into())
                });
            Some(Found {
                name: p.display().to_string(),
                locked: private
                    .as_ref()
                    .is_some_and(ssh_key::PrivateKey::is_encrypted),
                refused,
                algorithm,
                fingerprint: fingerprint(&blob),
                source: Source::File(p),
                blob,
            })
        })
        .collect()
}

pub fn discover(agent: Option<&Path>, ssh_dir: Option<&Path>) -> Vec<Found> {
    let mut out: Vec<Found> = agent.and_then(|a| agent_keys(a).ok()).unwrap_or_default();
    for f in ssh_dir.map(file_keys).unwrap_or_default() {
        if !out.iter().any(|k| k.fingerprint == f.fingerprint) {
            out.push(f);
        }
    }
    out
}

pub fn sign(
    key: &Found,
    data: &[u8],
    passphrase: Option<&Zeroizing<String>>,
) -> Result<Zeroizing<Vec<u8>>, KeyError> {
    if let Some(why) = &key.refused {
        return Err(KeyError::Key {
            name: key.name.clone(),
            why: why.clone(),
        });
    }
    match &key.source {
        Source::Agent(socket) => Ok(Zeroizing::new(agent_sign(socket, key, data)?)),
        Source::File(path) => {
            let bad = |why: String| KeyError::Key {
                name: key.name.clone(),
                why,
            };
            let text = Zeroizing::new(std::fs::read_to_string(path)?);
            let mut private = ssh_key::PrivateKey::from_openssh(text.as_bytes())
                .map_err(|e| bad(e.to_string()))?;
            if private.is_encrypted() {
                let pass = passphrase.ok_or_else(|| KeyError::Passphrase(key.name.clone()))?;
                private = private
                    .decrypt(pass.as_bytes())
                    .map_err(|_| bad(WRONG_PASSPHRASE.into()))?;
            }
            let sig: ssh_key::Signature = private.try_sign(data).map_err(|e| bad(e.to_string()))?;
            Ok(Zeroizing::new(sig.as_bytes().to_vec()))
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod testing;

#[cfg(test)]
mod tests;
