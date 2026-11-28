use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const PREFIX: &str = "mono-secret-";
const VALUE: &str = "value";
const SWEEP_GRACE: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub(crate) struct SecretFile {
    dir: PathBuf,
    file: PathBuf,
    len: usize,
    _held: File,
}

pub(crate) fn base(runtime: Option<&std::ffi::OsStr>, temp: &Path) -> PathBuf {
    runtime
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(|| temp.to_owned())
}

impl SecretFile {
    pub(crate) fn create(base: &Path, value: &str) -> std::io::Result<Self> {
        let dir = base.join(format!("{PREFIX}{}", uuid::Uuid::now_v7().simple()));
        DirBuilder::new().mode(0o700).create(&dir)?;
        let file = dir.join(VALUE);
        let opened = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file);
        let mut held = match opened {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_dir(&dir);
                return Err(e);
            }
        };
        let written = held
            .try_lock()
            .map_err(std::io::Error::from)
            .and_then(|()| held.write_all(value.as_bytes()))
            .and_then(|()| held.sync_all());
        let out = Self {
            dir,
            file,
            len: value.len(),
            _held: held,
        };
        written.map(|()| out)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.file
    }
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        if let Ok(mut f) = OpenOptions::new().write(true).open(&self.file) {
            let _ = f.write_all(&vec![0u8; self.len]);
            let _ = f.sync_all();
        }
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

pub(crate) fn sweep(base: &Path) -> usize {
    sweep_older_than(base, SWEEP_GRACE)
}

fn sweep_older_than(base: &Path, grace: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(base) else {
        return 0;
    };
    let Some(uid) = own_uid() else {
        return 0;
    };
    let now = SystemTime::now();
    entries
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(PREFIX))
        })
        .filter(|e| {
            std::fs::symlink_metadata(e.path()).is_ok_and(|m| {
                let age = m.modified().ok().and_then(|t| now.duration_since(t).ok());
                m.is_dir() && m.uid() == uid && age.is_some_and(|a| a >= grace)
            })
        })
        .filter(|e| remove_stale(&e.path()))
        .count()
}

#[cfg(target_os = "linux")]
#[allow(
    clippy::unnecessary_wraps,
    reason = "the other platforms can fail to read it"
)]
fn own_uid() -> Option<u32> {
    Some(nix::sys::socket::UnixCredentials::new().uid())
}

#[cfg(not(target_os = "linux"))]
fn own_uid() -> Option<u32> {
    use nix::sys::socket::{getsockopt, sockopt::LocalPeerCred};
    let (a, _b) = std::os::unix::net::UnixStream::pair().ok()?;
    getsockopt(&a, LocalPeerCred).ok().map(|c| c.uid())
}

fn remove_stale(dir: &Path) -> bool {
    let file = dir.join(VALUE);
    let opened = OpenOptions::new()
        .write(true)
        .custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits())
        .open(&file);
    match opened {
        Ok(mut f) => {
            match f.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => return false,
                Err(TryLockError::Error(e)) => {
                    tracing::warn!(dir = %dir.display(), "stale secret file not locked: {e}");
                    return false;
                }
            }
            let len = f.metadata().map_or(0, |m| m.len());
            let zeros = vec![0u8; usize::try_from(len).unwrap_or(0)];
            let _ = f.write_all(&zeros);
            let _ = f.sync_all();
            if std::fs::remove_file(&file).is_err() {
                return false;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    std::fs::remove_dir(dir).is_ok()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn the_value_lives_in_a_private_file_until_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let f = SecretFile::create(tmp.path(), "Vault-pass-123").unwrap();
        let path = f.path().to_owned();
        let dir = path.parent().unwrap().to_owned();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Vault-pass-123");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&path)), (0o700, 0o600));
        drop(f);
        assert!(!path.exists() && !dir.exists());
    }

    #[test]
    fn the_base_is_the_runtime_dir_when_it_is_one() {
        let tmp = tempfile::tempdir().unwrap();
        let boot = Path::new("/boot/temp");
        assert_eq!(base(Some(tmp.path().as_os_str()), boot), tmp.path());
        assert_eq!(base(Some("relative".as_ref()), boot), boot);
        assert_eq!(base(None, boot), boot);
        assert!(SecretFile::create(&tmp.path().join("missing"), "x").is_err());
    }

    fn crashed(base: &Path, name: &str) -> PathBuf {
        let dir = base.join(format!("{PREFIX}{name}"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(VALUE), "Vault-pass-123").unwrap();
        dir
    }

    #[test]
    fn a_sweep_removes_only_unheld_secret_dirs_of_this_user() {
        let tmp = tempfile::tempdir().unwrap();
        let stale = crashed(tmp.path(), "stale");
        let empty = tmp.path().join(format!("{PREFIX}empty"));
        std::fs::create_dir(&empty).unwrap();
        let live = SecretFile::create(tmp.path(), "Vault-pass-456").unwrap();
        let other = tmp.path().join("acme-secret-x");
        std::fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, tmp.path().join(format!("{PREFIX}link"))).unwrap();
        assert_eq!(sweep_older_than(tmp.path(), Duration::ZERO), 2);
        assert!(!stale.exists() && !empty.exists());
        assert_eq!(
            std::fs::read_to_string(live.path()).unwrap(),
            "Vault-pass-456",
            "a running command's file stays"
        );
        assert!(other.exists());
        assert!(tmp.path().join(format!("{PREFIX}link")).exists());
        drop(live);
        assert_eq!(sweep_older_than(tmp.path(), Duration::ZERO), 0);
    }

    #[test]
    fn a_sweep_leaves_a_dir_younger_than_the_grace_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let fresh = crashed(tmp.path(), "fresh");
        assert_eq!(sweep(tmp.path()), 0);
        assert!(fresh.exists());
        assert_eq!(sweep(&tmp.path().join("missing")), 0);
    }
}
