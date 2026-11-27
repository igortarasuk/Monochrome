use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use chacha20poly1305::aead::{KeyInit, OsRng};
use chacha20poly1305::{Key, XChaCha20Poly1305};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::legacy;

pub(crate) const SERVICE: &str = "monochrome";
const KEY_PREFIX: &str = "monochrome-vault-key-1:";
pub(crate) const KEY_ID: usize = 8;

#[derive(Debug, thiserror::Error)]
#[error("keyring: {0}")]
pub struct KeyringError(pub(crate) String);

pub trait Keyring: Send + Sync {
    fn read(&self, user: &str) -> Result<Option<Zeroizing<String>>, KeyringError>;
    fn write(&self, user: &str, secret: &str) -> Result<(), KeyringError>;
}

pub struct EntryKeyring {
    builder: Box<keyring::CredentialBuilder>,
    entries: Mutex<HashMap<String, Arc<keyring::Entry>>>,
}

impl EntryKeyring {
    pub fn os() -> Self {
        Self::with_builder(keyring::default::default_credential_builder())
    }

    pub fn with_builder(builder: Box<keyring::CredentialBuilder>) -> Self {
        Self {
            builder,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn entry(&self, user: &str) -> Result<Arc<keyring::Entry>, KeyringError> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(e) = entries.get(user) {
            return Ok(e.clone());
        }
        let credential = self
            .builder
            .build(None, SERVICE, user)
            .map_err(keyring_error)?;
        let entry = Arc::new(keyring::Entry::new_with_credential(credential));
        entries.insert(user.to_owned(), entry.clone());
        Ok(entry)
    }
}

impl fmt::Debug for EntryKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EntryKeyring(..)")
    }
}

impl Keyring for EntryKeyring {
    fn read(&self, user: &str) -> Result<Option<Zeroizing<String>>, KeyringError> {
        match self.entry(user)?.get_password() {
            Ok(s) => Ok(Some(Zeroizing::new(s))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keyring_error(e)),
        }
    }

    fn write(&self, user: &str, secret: &str) -> Result<(), KeyringError> {
        self.entry(user)?
            .set_password(secret)
            .map_err(keyring_error)
    }
}

fn keyring_error(e: keyring::Error) -> KeyringError {
    KeyringError(match e {
        keyring::Error::NoStorageAccess(_) => "locked or unavailable".into(),
        keyring::Error::PlatformFailure(inner) => format!("platform failure: {inner}"),
        keyring::Error::NoEntry => "no entry".into(),
        keyring::Error::BadEncoding(_) => "stored key is not text".into(),
        keyring::Error::Ambiguous(_) => "several entries match".into(),
        _ => "invalid request".into(),
    })
}

pub(crate) fn keyring_user(path: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.as_os_str().as_encoded_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("vault-{h:016x}")
}

pub(crate) struct VaultKey(Zeroizing<[u8; 32]>);

impl VaultKey {
    pub(crate) fn load(
        keyring: &dyn Keyring,
        user: &str,
        may_create: bool,
    ) -> Result<Option<Self>, KeyringError> {
        if let Some(text) = keyring.read(user)? {
            return parse_key(&text)
                .map(Some)
                .ok_or_else(|| KeyringError("stored vault key is not one".into()));
        }
        if !may_create {
            return Ok(None);
        }
        let mut bytes = Zeroizing::new([0u8; 32]);
        bytes.copy_from_slice(&XChaCha20Poly1305::generate_key(&mut OsRng));
        let key = Self(bytes);
        keyring.write(user, &key.text())?;
        Ok(Some(key))
    }

    fn text(&self) -> Zeroizing<String> {
        let mut s = Zeroizing::new(String::with_capacity(KEY_PREFIX.len() + 64));
        s.push_str(KEY_PREFIX);
        for b in self.0.iter() {
            s.push(char::from(HEX[usize::from(b >> 4)]));
            s.push(char::from(HEX[usize::from(b & 0x0f)]));
        }
        s
    }

    pub(crate) fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(Key::from_slice(&*self.0))
    }

    pub(crate) fn id(&self) -> [u8; KEY_ID] {
        let mut out = [0u8; KEY_ID];
        if let Ok(mut mac) = <Hmac<Sha256> as Mac>::new_from_slice(&*self.0) {
            mac.update(b"monochrome-vault key id");
            out.copy_from_slice(&mac.finalize().into_bytes()[..KEY_ID]);
        }
        out
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn parse_key(text: &str) -> Option<VaultKey> {
    let hex = text.trim().strip_prefix(KEY_PREFIX)?.as_bytes();
    if hex.len() != 64 {
        return None;
    }
    let digit = |c: u8| {
        char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let mut bytes = Zeroizing::new([0u8; 32]);
    for (i, pair) in hex.chunks(2).enumerate() {
        bytes[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(VaultKey(bytes))
}

impl fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VaultKey([redacted])")
    }
}

pub(crate) fn legacy_identity(
    keyring: &dyn Keyring,
    user: &str,
) -> Result<Option<legacy::Identity>, KeyringError> {
    let Some(text) = keyring.read(user)? else {
        return Ok(None);
    };
    legacy::Identity::parse(&text)
        .map(Some)
        .map_err(|_| KeyringError("stored identity is not an age key".into()))
}

#[cfg(any(test, feature = "test-support"))]
pub fn mock() -> EntryKeyring {
    EntryKeyring::with_builder(keyring::mock::default_credential_builder())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_entry_reads_as_none_and_a_write_is_read_back() {
        let k = mock();
        assert!(k.read("u").unwrap().is_none());
        k.write("u", "s1").unwrap();
        assert_eq!(
            k.read("u").unwrap().as_deref().map(String::as_str),
            Some("s1")
        );
        assert!(k.read("other").unwrap().is_none());
    }

    #[test]
    fn the_os_keyring_builds_without_touching_the_platform() {
        let k = EntryKeyring::os();
        assert_eq!(format!("{k:?}"), "EntryKeyring(..)");
        assert!(k.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn the_os_keyring_keeps_the_key_past_the_process() {
        use keyring::credential::CredentialPersistence;
        let lasts = keyring::default::default_credential_builder().persistence();
        assert!(matches!(lasts, CredentialPersistence::UntilDelete));
    }

    #[test]
    fn keyring_errors_keep_the_kind_and_drop_payload_bytes() {
        let bad = keyring_error(keyring::Error::BadEncoding(b"AGE-SECRET".to_vec()));
        assert!(!format!("{bad} {bad:?}").contains("AGE-SECRET"));
        let locked = keyring_error(keyring::Error::NoStorageAccess("x".into()));
        assert_eq!(locked.to_string(), "keyring: locked or unavailable");
        assert!(
            keyring_error(keyring::Error::NoEntry)
                .0
                .contains("no entry")
        );
        let p = keyring_error(keyring::Error::PlatformFailure("dbus down".into()));
        assert!(p.0.contains("dbus down"));
        assert!(
            keyring_error(keyring::Error::Ambiguous(vec![]))
                .0
                .contains("several")
        );
        let inv = keyring_error(keyring::Error::Invalid("a".into(), "b".into()));
        assert_eq!(inv.0, "invalid request");
    }

    #[test]
    fn the_user_is_stable_and_differs_per_path() {
        let a = keyring_user(Path::new("/data/a/vault.age"));
        assert_eq!(a, keyring_user(Path::new("/data/a/vault.age")));
        assert_ne!(a, keyring_user(Path::new("/data/b/vault.age")));
        assert_eq!(keyring_user(Path::new("")), "vault-cbf29ce484222325");
        assert_eq!(a.len(), "vault-".len() + 16);
    }

    #[test]
    fn a_key_is_created_once_and_reloaded() {
        let k = mock();
        assert!(VaultKey::load(&k, "u", false).unwrap().is_none());
        let first = VaultKey::load(&k, "u", true).unwrap().unwrap();
        let again = VaultKey::load(&k, "u", false).unwrap().unwrap();
        assert_eq!(first.id(), again.id());
        let other = VaultKey::load(&mock(), "u", true).unwrap().unwrap();
        assert_ne!(first.id(), other.id(), "a fresh random key");
        let text = k.read("u").unwrap().unwrap();
        assert!(text.starts_with(KEY_PREFIX));
        assert_eq!(text.len(), KEY_PREFIX.len() + 64);
    }

    #[test]
    fn a_stored_key_that_is_not_one_is_an_error_without_it() {
        for bad in [
            "not-a-key-material",
            "monochrome-vault-key-1:abc",
            "monochrome-vault-key-1:zz00000000000000000000000000000000000000000000000000000000000000",
        ] {
            let k = mock();
            k.write("u", bad).unwrap();
            let err = VaultKey::load(&k, "u", true).unwrap_err();
            assert!(!format!("{err} {err:?}").contains(bad), "{bad}");
        }
    }

    #[test]
    fn a_key_round_trips_through_its_text_in_either_case() {
        let k = mock();
        let first = VaultKey::load(&k, "u", true).unwrap().unwrap();
        let text = first.text();
        let upper = format!("{KEY_PREFIX}{}", text[KEY_PREFIX.len()..].to_uppercase());
        assert_eq!(parse_key(&upper).unwrap().id(), first.id());
        assert_eq!(
            parse_key(&format!(" {} \n", text.as_str())).unwrap().id(),
            first.id()
        );
    }

    #[test]
    fn debug_of_the_key_shows_nothing_of_it() {
        let k = mock();
        let key = VaultKey::load(&k, "u", true).unwrap().unwrap();
        let text = k.read("u").unwrap().unwrap();
        let shown = format!("{key:?}");
        assert_eq!(shown, "VaultKey([redacted])");
        assert!(!shown.contains(&text[KEY_PREFIX.len()..]));
    }

    #[test]
    fn a_legacy_identity_is_read_from_the_keyring_or_refused_without_it() {
        let k = mock();
        assert!(legacy_identity(&k, "old").unwrap().is_none());
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/vault-age/identity.txt"
        );
        let text = std::fs::read_to_string(fixture).unwrap();
        k.write("old", &text).unwrap();
        let id = legacy_identity(&k, "old").unwrap().unwrap();
        let file = std::fs::read(fixture.replace("identity.txt", "empty.age")).unwrap();
        assert!(legacy::decrypt(&file, &id).is_ok());
        k.write("bad", "AGE-SECRET-KEY-1NOPE").unwrap();
        let err = legacy_identity(&k, "bad").unwrap_err();
        assert!(!format!("{err:?}").contains("NOPE"));
    }
}
