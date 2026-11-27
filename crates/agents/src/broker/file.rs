use std::fs::{DirBuilder, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(crate) struct SecretFile {
    dir: PathBuf,
    file: PathBuf,
    len: usize,
}

pub(crate) fn base(runtime: Option<&std::ffi::OsStr>) -> PathBuf {
    runtime
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

impl SecretFile {
    pub(crate) fn create(base: &Path, value: &str) -> std::io::Result<Self> {
        let dir = base.join(format!("mono-secret-{}", uuid::Uuid::now_v7().simple()));
        DirBuilder::new().mode(0o700).create(&dir)?;
        let file = dir.join("value");
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)
            .and_then(|mut f| {
                f.write_all(value.as_bytes())?;
                f.sync_all()
            });
        let out = Self {
            dir,
            file,
            len: value.len(),
        };
        made.map(|()| out)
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
        assert_eq!(base(Some(tmp.path().as_os_str())), tmp.path());
        assert_eq!(base(Some("relative".as_ref())), std::env::temp_dir());
        assert_eq!(base(None), std::env::temp_dir());
        assert!(SecretFile::create(&tmp.path().join("missing"), "x").is_err());
    }
}
