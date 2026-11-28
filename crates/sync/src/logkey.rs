use std::path::Path;

use base64::Engine as _;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use mono_core::store::Store;
use mono_core::store::logkeys::{self, Wrap};
use mono_core::store::shares::{self, Out};
use time::OffsetDateTime;
use zeroize::Zeroizing;

use crate::keys::{self, Found, KeyError};
use crate::proto::Row;
use crate::queue::Queue;

pub const CONTEXT: &str = "monochrome-log-psk/v1";
pub const WRAP_KIND: &str = "log-wrap";
const NONCE: usize = 24;
const SEALED: &str = "v1";

pub fn context(user: &str, fingerprint: &str) -> String {
    format!("{CONTEXT}/{user}/{fingerprint}")
}

pub fn psk(signature: &[u8], context: &str) -> Zeroizing<[u8; 32]> {
    let hk = hkdf::Hkdf::<sha2::Sha256>::new(Some(CONTEXT.as_bytes()), signature);
    let mut out = Zeroizing::new([0u8; 32]);
    let _ = hk.expand(context.as_bytes(), out.as_mut());
    out
}

#[derive(Clone)]
pub struct LogKey {
    pub id: String,
    key: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for LogKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogKey")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl PartialEq for LogKey {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.key[..] == other.key[..]
    }
}

impl LogKey {
    fn fresh() -> Self {
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(&XChaCha20Poly1305::generate_key(&mut OsRng));
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            key,
        }
    }
}

fn seal_with(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let mut out = nonce.to_vec();
    out.extend(
        cipher
            .encrypt(&nonce, Payload { msg: plain, aad })
            .unwrap_or_default(),
    );
    out
}

fn open_with(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let (nonce, body) = sealed.split_at_checked(NONCE)?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    cipher
        .decrypt(XNonce::from_slice(nonce), Payload { msg: body, aad })
        .ok()
        .map(Zeroizing::new)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub current: LogKey,
    pub all: Vec<LogKey>,
}

impl Ring {
    pub fn seal(&self, aad: &str, plain: &[u8]) -> String {
        let blob = seal_with(&self.current.key, aad.as_bytes(), plain);
        format!(
            "{SEALED}.{}.{}",
            self.current.id,
            base64::engine::general_purpose::STANDARD.encode(blob)
        )
    }

    pub fn open(&self, aad: &str, sealed: &str) -> Option<Zeroizing<Vec<u8>>> {
        let rest = sealed.strip_prefix(SEALED)?.strip_prefix('.')?;
        let (id, b64) = rest.split_once('.')?;
        let key = self.all.iter().find(|k| k.id == id)?;
        let blob = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
        open_with(&key.key, aad.as_bytes(), &blob)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Why {
    pub name: String,
    pub fingerprint: String,
    pub reason: String,
}

#[derive(Debug, PartialEq)]
pub enum State {
    Ready(Ring),
    Locked(Vec<Why>),
}

pub type Ask<'a> = &'a dyn Fn(&Found) -> Option<Zeroizing<String>>;

#[derive(Default)]
pub struct Unlocked(std::collections::BTreeMap<String, Zeroizing<[u8; 32]>>);

impl std::fmt::Debug for Unlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Unlocked {
    pub fn has(&self, fingerprint: &str) -> bool {
        self.0.contains_key(fingerprint)
    }

    pub fn keep(&mut self, fingerprint: &str, psk: Zeroizing<[u8; 32]>) {
        self.0.insert(fingerprint.to_owned(), psk);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

pub fn unlock(
    user: &str,
    key: &Found,
    passphrase: &Zeroizing<String>,
) -> Result<Zeroizing<[u8; 32]>, KeyError> {
    let ctx = context(user, &key.fingerprint);
    let sig = keys::sign(key, ctx.as_bytes(), Some(passphrase))?;
    Ok(psk(&sig, &ctx))
}

#[derive(Debug, thiserror::Error)]
pub enum LogKeyError {
    #[error("store: {0}")]
    Store(#[from] mono_core::store::Error),
    #[error("{0}")]
    Key(#[from] KeyError),
    #[error("queue: {0}")]
    Queue(#[from] crate::queue::Error),
    #[error("{0}")]
    Refused(String),
}

pub struct Who<'a> {
    pub tenant: &'a str,
    pub user: &'a str,
}

fn psk_of(who: &Who<'_>, key: &Found, ask: Ask<'_>) -> Result<Zeroizing<[u8; 32]>, KeyError> {
    let ctx = context(who.user, &key.fingerprint);
    let pass = if key.locked { ask(key) } else { None };
    if key.locked && pass.is_none() {
        return Err(KeyError::Passphrase(key.name.clone()));
    }
    let sig = keys::sign(key, ctx.as_bytes(), pass.as_ref())?;
    Ok(psk(&sig, &ctx))
}

fn aad(who: &Who<'_>, key_id: &str, fingerprint: &str) -> String {
    format!("{}|{key_id}|{fingerprint}", who.tenant)
}

fn wrap_for(who: &Who<'_>, lk: &LogKey, key: &Found, psk: &[u8; 32], now: &str) -> Wrap {
    Wrap {
        tenant: who.tenant.to_owned(),
        key_id: lk.id.clone(),
        fingerprint: key.fingerprint.clone(),
        algorithm: key.algorithm.clone(),
        wrapped: seal_with(
            psk,
            aad(who, &lk.id, &key.fingerprint).as_bytes(),
            lk.key.as_ref(),
        ),
        at: now.to_owned(),
        retired: false,
    }
}

fn unwrap(who: &Who<'_>, w: &Wrap, psk: &[u8; 32]) -> Option<LogKey> {
    let plain = open_with(
        psk,
        aad(who, &w.key_id, &w.fingerprint).as_bytes(),
        &w.wrapped,
    )?;
    let mut key = Zeroizing::new([0u8; 32]);
    if plain.len() != 32 {
        return None;
    }
    key.copy_from_slice(&plain);
    Some(LogKey {
        id: w.key_id.clone(),
        key,
    })
}

fn why(k: &Found, reason: impl Into<String>) -> Why {
    Why {
        name: k.name.clone(),
        fingerprint: k.fingerprint.clone(),
        reason: reason.into(),
    }
}

pub struct Opened {
    pub state: State,
    pub new_wraps: Vec<Wrap>,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("state", &self.state)
            .field("new_wraps", &self.new_wraps.len())
            .finish()
    }
}

pub fn open(
    store: &Store,
    who: &Who<'_>,
    found: &[Found],
    ask: Ask<'_>,
    now: OffsetDateTime,
) -> Result<Opened, LogKeyError> {
    open_unlocked(store, who, (found, &Unlocked::default()), ask, now)
}

pub fn open_unlocked(
    store: &Store,
    who: &Who<'_>,
    (found, unlocked): (&[Found], &Unlocked),
    ask: Ask<'_>,
    now: OffsetDateTime,
) -> Result<Opened, LogKeyError> {
    let conn = store.conn();
    let stamp = crate::queue::stamp(now);
    let wraps = logkeys::wraps(conn, who.tenant)?;
    let mut reasons = Vec::new();
    let mut psks: Vec<(&Found, Zeroizing<[u8; 32]>)> = Vec::new();
    for k in found {
        if let Some(r) = &k.refused {
            reasons.push(why(k, r.clone()));
            continue;
        }
        if let Some(p) = unlocked.0.get(&k.fingerprint) {
            psks.push((k, p.clone()));
            continue;
        }
        match psk_of(who, k, ask) {
            Ok(p) => psks.push((k, p)),
            Err(KeyError::Passphrase(_)) => reasons.push(why(k, "needs its passphrase")),
            Err(e) => reasons.push(why(k, e.to_string())),
        }
    }
    let mut all: Vec<LogKey> = Vec::new();
    for w in &wraps {
        if all.iter().any(|k| k.id == w.key_id) {
            continue;
        }
        let opened = psks
            .iter()
            .filter(|(k, _)| k.fingerprint == w.fingerprint)
            .find_map(|(_, p)| unwrap(who, w, p));
        all.extend(opened);
    }
    let live: Vec<&Wrap> = wraps.iter().filter(|w| !w.retired).collect();
    let current_id = live
        .iter()
        .max_by(|a, b| (a.at.as_str(), a.key_id.as_str()).cmp(&(b.at.as_str(), b.key_id.as_str())))
        .map(|w| w.key_id.clone());
    let current = match &current_id {
        Some(id) => all.iter().find(|k| &k.id == id).cloned(),
        None if psks.is_empty() => None,
        None => {
            let fresh = LogKey::fresh();
            all.push(fresh.clone());
            Some(fresh)
        }
    };
    let Some(current) = current else {
        for k in found.iter().filter(|k| k.usable()) {
            if psks.iter().any(|(p, _)| p.fingerprint == k.fingerprint)
                && !wraps.iter().any(|w| w.fingerprint == k.fingerprint)
            {
                reasons.push(why(k, "the log key was never wrapped for this key"));
            }
        }
        if reasons.is_empty() {
            reasons.push(Why {
                name: String::new(),
                fingerprint: String::new(),
                reason: "no SSH key was found in ssh-agent or ~/.ssh".into(),
            });
        }
        return Ok(Opened {
            state: State::Locked(reasons),
            new_wraps: Vec::new(),
        });
    };
    let mut new_wraps = Vec::new();
    for (k, p) in &psks {
        let has = wraps
            .iter()
            .any(|w| w.key_id == current.id && w.fingerprint == k.fingerprint);
        if !has {
            let w = wrap_for(who, &current, k, p, &stamp);
            if logkeys::put(conn, &w)? {
                new_wraps.push(w);
            }
        }
    }
    Ok(Opened {
        state: State::Ready(Ring { current, all }),
        new_wraps,
    })
}

pub fn rotate(
    store: &Store,
    who: &Who<'_>,
    (ring, keep): (&Ring, &[Found]),
    ask: Ask<'_>,
    now: OffsetDateTime,
) -> Result<(Ring, Vec<Wrap>), LogKeyError> {
    let conn = store.conn();
    let stamp = crate::queue::stamp(now);
    let fresh = LogKey::fresh();
    let mut new_wraps = Vec::new();
    for k in keep.iter().filter(|k| k.usable()) {
        let p = psk_of(who, k, ask)?;
        let w = wrap_for(who, &fresh, k, &p, &stamp);
        logkeys::put(conn, &w)?;
        new_wraps.push(w);
    }
    if new_wraps.is_empty() {
        return Err(LogKeyError::Refused(
            "a new log key needs at least one usable SSH key to wrap it".into(),
        ));
    }
    for old in &ring.all {
        logkeys::retire(conn, who.tenant, &old.id, now)?;
    }
    let mut all = ring.all.clone();
    all.push(fresh.clone());
    Ok((
        Ring {
            current: fresh,
            all,
        },
        new_wraps,
    ))
}

pub fn wrap_body(w: &Wrap) -> String {
    format!(
        "{}\nkind: {WRAP_KIND}\nid: {}\nat: {}\nfingerprint: {}\nalgorithm: {}\nretired: {}\nwrap: {}\n---\n",
        crate::share::MAGIC,
        w.key_id,
        w.at,
        w.fingerprint,
        w.algorithm,
        w.retired,
        base64::engine::general_purpose::STANDARD.encode(&w.wrapped)
    )
}

pub fn publish(
    store: &Store,
    dir: &Path,
    wraps: &[Wrap],
    now: OffsetDateTime,
) -> Result<usize, LogKeyError> {
    let q = Queue::open(dir)?;
    let mut n = 0;
    for w in wraps {
        let out = Out {
            tenant: w.tenant.clone(),
            item_kind: WRAP_KIND.to_owned(),
            item_key: format!("{}/{}", w.key_id, w.fingerprint),
            body: wrap_body(w),
        };
        let id = shares::record_out(store.conn(), &out, now)?;
        let row = Row {
            actor: id.actor,
            clock: id.clock,
            kind: WRAP_KIND.to_owned(),
            body: out.body,
            origin: None,
        };
        n += q.enqueue(&w.tenant, None, &[row])?;
    }
    Ok(n)
}

pub fn take_wrap(
    store: &Store,
    tenant: &str,
    fields: &std::collections::BTreeMap<&str, &str>,
    at: &str,
) -> Result<bool, LogKeyError> {
    let get = |k: &str| fields.get(k).copied().unwrap_or_default();
    let Ok(wrapped) = base64::engine::general_purpose::STANDARD.decode(get("wrap")) else {
        return Ok(false);
    };
    let w = Wrap {
        tenant: tenant.to_owned(),
        key_id: get("id").to_owned(),
        fingerprint: get("fingerprint").to_owned(),
        algorithm: get("algorithm").to_owned(),
        wrapped,
        at: fields
            .get("at")
            .map_or_else(|| at.to_owned(), |a| (*a).to_owned()),
        retired: get("retired") == "true",
    };
    Ok(logkeys::put(store.conn(), &w)?)
}

#[cfg(test)]
mod tests;
