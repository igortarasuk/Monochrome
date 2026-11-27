use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, AeadCore, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use super::Error;
use super::identity::{KEY_ID, VaultKey};

pub(crate) const FILE_NAME: &str = "secrets.vault";
const TEMP_NAME: &str = "secrets.vault.tmp";
pub(crate) const LEGACY_NAME: &str = "vault.age";
pub(crate) const LEGACY_BACKUP: &str = "vault.age.migrated";
pub(crate) const MAGIC: &[u8] = b"monochrome-vault/1\n";
const NONCE: usize = 24;

pub(crate) type Entries = BTreeMap<String, Zeroizing<String>>;

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn read_raw(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    let symlink = || Error::Symlink {
        path: path.to_path_buf(),
    };
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => return Err(symlink()),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(path)(e)),
    }
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits())
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(code) if code == nix::errno::Errno::ELOOP as i32 => symlink(),
            _ => io_error(path)(e),
        })?;
    f.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(io_error(path))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).map_err(io_error(path))?;
    Ok(Some(bytes))
}

pub(crate) fn decode(path: &Path, plain: &[u8]) -> Result<Entries, Error> {
    let map: BTreeMap<String, String> =
        serde_json::from_slice(plain).map_err(|_| Error::Corrupt {
            path: path.to_path_buf(),
        })?;
    Ok(map
        .into_iter()
        .map(|(k, v)| (k, Zeroizing::new(v)))
        .collect())
}

pub(crate) fn read(path: &Path, key: &VaultKey) -> Result<Entries, Error> {
    let Some(bytes) = read_raw(path)? else {
        return Ok(Entries::new());
    };
    let corrupt = || Error::Corrupt {
        path: path.to_path_buf(),
    };
    let rest = bytes.strip_prefix(MAGIC).ok_or_else(corrupt)?;
    let (id, rest) = rest.split_at_checked(KEY_ID).ok_or_else(corrupt)?;
    if id != key.id() {
        return Err(Error::Foreign {
            path: path.to_path_buf(),
        });
    }
    let (nonce, sealed) = rest.split_at_checked(NONCE).ok_or_else(corrupt)?;
    let aad = &bytes[..MAGIC.len() + KEY_ID];
    let plain = Zeroizing::new(
        key.cipher()
            .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad })
            .map_err(|_| corrupt())?,
    );
    decode(path, &plain)
}

fn encode(entries: &Entries) -> Zeroizing<Vec<u8>> {
    let view: BTreeMap<&str, &str> = entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let cap = 2 + entries
        .iter()
        .map(|(k, v)| 6 * (k.len() + v.len()) + 6)
        .sum::<usize>();
    let mut buf = Zeroizing::new(Vec::with_capacity(cap));
    if serde_json::to_writer(&mut *buf, &view).is_err() {
        buf.clear();
    }
    buf
}

fn seal(plain: &[u8], key: &VaultKey) -> Option<Vec<u8>> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let mut out = Vec::with_capacity(MAGIC.len() + KEY_ID + NONCE + plain.len() + 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&key.id());
    let sealed = key
        .cipher()
        .encrypt(
            &nonce,
            Payload {
                msg: plain,
                aad: &out,
            },
        )
        .ok()?;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Some(out)
}

pub(crate) fn write(path: &Path, entries: &Entries, key: &VaultKey) -> Result<(), Error> {
    let plain = encode(entries);
    let Some(bytes) = seal(&plain, key) else {
        return Err(Error::Encrypt {
            path: path.to_path_buf(),
        });
    };
    replace(path, &bytes).map_err(io_error(path))
}

pub(crate) fn temp_path(path: &Path) -> PathBuf {
    path.with_file_name(TEMP_NAME)
}

fn create_temp(temp: &Path) -> io::Result<fs::File> {
    match fs::remove_file(temp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp)
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = temp_path(path);
    let mut f = create_temp(&temp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&temp, path)?;
    sync_dir(path)
}

pub(crate) fn sync_dir(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
