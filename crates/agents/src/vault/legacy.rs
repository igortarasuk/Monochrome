use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD as B64;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const INTRO: &[u8] = b"age-encryption.org/v1\n";
const IDENTITY_HRP: &str = "age-secret-key-";
const X25519_LABEL: &[u8] = b"age-encryption.org/v1/X25519";
const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
const LINE: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LegacyError {
    Corrupt,
    Foreign,
    BadIdentity,
}

pub(crate) struct Identity(StaticSecret);

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Identity([redacted])")
    }
}

impl Identity {
    pub(crate) fn parse(text: &str) -> Result<Self, LegacyError> {
        let (hrp, data) = bech32::decode(text.trim()).map_err(|_| LegacyError::BadIdentity)?;
        let data = Zeroizing::new(data);
        if !hrp.as_str().eq_ignore_ascii_case(IDENTITY_HRP) {
            return Err(LegacyError::BadIdentity);
        }
        let bytes: [u8; 32] = data
            .as_slice()
            .try_into()
            .map_err(|_| LegacyError::BadIdentity)?;
        Ok(Self(StaticSecret::from(bytes)))
    }

    fn unwrap(&self, share: &[u8], body: &[u8]) -> Option<Zeroizing<[u8; 16]>> {
        let share: [u8; 32] = share.try_into().ok()?;
        let ephemeral = PublicKey::from(share);
        let shared = self.0.diffie_hellman(&ephemeral);
        if !shared.was_contributory() {
            return None;
        }
        let mut salt = [0u8; 64];
        salt[..32].copy_from_slice(&share);
        salt[32..].copy_from_slice(PublicKey::from(&self.0).as_bytes());
        let mut wrap = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes())
            .expand(X25519_LABEL, &mut *wrap)
            .ok()?;
        let key = ChaCha20Poly1305::new(Key::from_slice(&*wrap));
        let plain = Zeroizing::new(key.decrypt(Nonce::from_slice(&[0; 12]), body).ok()?);
        let file_key: [u8; 16] = plain.as_slice().try_into().ok()?;
        Some(Zeroizing::new(file_key))
    }
}

struct Stanza<'a> {
    kind: &'a str,
    args: Vec<&'a str>,
    body: Vec<u8>,
}

struct Header<'a> {
    stanzas: Vec<Stanza<'a>>,
    covered: &'a [u8],
    mac: Vec<u8>,
    payload: usize,
}

fn line(bytes: &[u8], at: usize) -> Result<(&str, usize), LegacyError> {
    let rest = bytes.get(at..).ok_or(LegacyError::Corrupt)?;
    let end = rest
        .iter()
        .position(|b| *b == b'\n')
        .ok_or(LegacyError::Corrupt)?;
    let text = std::str::from_utf8(&rest[..end]).map_err(|_| LegacyError::Corrupt)?;
    Ok((text, at + end + 1))
}

fn header(bytes: &[u8]) -> Result<Header<'_>, LegacyError> {
    if !bytes.starts_with(INTRO) {
        return Err(LegacyError::Corrupt);
    }
    let mut at = INTRO.len();
    let mut stanzas = Vec::new();
    loop {
        let start = at;
        let (text, next) = line(bytes, at)?;
        if let Some(mac) = text.strip_prefix("--- ") {
            let mac = B64.decode(mac).map_err(|_| LegacyError::Corrupt)?;
            return Ok(Header {
                stanzas,
                covered: &bytes[..start + 3],
                mac,
                payload: next,
            });
        }
        let head = text.strip_prefix("-> ").ok_or(LegacyError::Corrupt)?;
        let mut words = head.split(' ');
        let kind = words.next().filter(|k| !k.is_empty());
        let kind = kind.ok_or(LegacyError::Corrupt)?;
        let args: Vec<&str> = words.collect();
        at = next;
        let mut encoded = String::new();
        loop {
            let (body, next) = line(bytes, at)?;
            at = next;
            if body.len() > LINE {
                return Err(LegacyError::Corrupt);
            }
            encoded.push_str(body);
            if body.len() < LINE {
                break;
            }
        }
        let body = B64.decode(&encoded).map_err(|_| LegacyError::Corrupt)?;
        stanzas.push(Stanza { kind, args, body });
    }
}

fn derive(ikm: &[u8], salt: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    let _ = Hkdf::<Sha256>::new(Some(salt), ikm).expand(info, &mut *out);
    out
}

pub(crate) fn decrypt(
    bytes: &[u8],
    identity: &Identity,
) -> Result<Zeroizing<Vec<u8>>, LegacyError> {
    let h = header(bytes)?;
    let mut x25519 = false;
    let file_key = h
        .stanzas
        .iter()
        .filter(|s| s.kind == "X25519")
        .find_map(|s| {
            x25519 = true;
            let share = match s.args.as_slice() {
                [share] => B64.decode(share).ok()?,
                _ => return None,
            };
            identity.unwrap(&share, &s.body)
        });
    let Some(file_key) = file_key else {
        return Err(if x25519 {
            LegacyError::Foreign
        } else {
            LegacyError::Corrupt
        });
    };
    let mac_key = derive(&*file_key, &[], b"header");
    let mut mac =
        <Hmac<Sha256> as Mac>::new_from_slice(&*mac_key).map_err(|_| LegacyError::Corrupt)?;
    mac.update(h.covered);
    mac.verify_slice(&h.mac).map_err(|_| LegacyError::Corrupt)?;
    let payload = &bytes[h.payload..];
    let (nonce, chunks) = payload.split_at_checked(16).ok_or(LegacyError::Corrupt)?;
    let key = derive(&*file_key, nonce, b"payload");
    stream(&key, chunks)
}

fn stream(key: &[u8; 32], chunks: &[u8]) -> Result<Zeroizing<Vec<u8>>, LegacyError> {
    let aead = ChaCha20Poly1305::new(Key::from_slice(key));
    let mut plain = Zeroizing::new(Vec::with_capacity(chunks.len()));
    let mut rest = chunks;
    let mut counter: u128 = 0;
    loop {
        let take = rest.len().min(CHUNK + TAG);
        let (chunk, after) = rest.split_at(take);
        let last = after.is_empty();
        if chunk.len() < TAG {
            return Err(LegacyError::Corrupt);
        }
        let mut nonce = [0u8; 12];
        nonce[..11].copy_from_slice(&counter.to_be_bytes()[16 - 11..]);
        nonce[11] = u8::from(last);
        let open = Zeroizing::new(
            aead.decrypt(Nonce::from_slice(&nonce), chunk)
                .map_err(|_| LegacyError::Corrupt)?,
        );
        if last && open.is_empty() && counter > 0 {
            return Err(LegacyError::Corrupt);
        }
        plain.extend_from_slice(&open);
        if last {
            return Ok(plain);
        }
        counter += 1;
        rest = after;
    }
}

#[cfg(test)]
mod tests;
