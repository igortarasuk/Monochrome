use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::text::LoadError;

pub(crate) const CHUNK: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    size: u64,
    hash: u64,
}

impl DiskStamp {
    #[cfg(test)]
    pub(crate) fn of(bytes: &[u8]) -> Self {
        let mut s = Stamper::default();
        s.update(bytes);
        s.finish()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Stamper {
    size: u64,
    hash: u64,
}

impl Default for Stamper {
    fn default() -> Self {
        Self {
            size: 0,
            hash: 0xcbf2_9ce4_8422_2325,
        }
    }
}

impl Stamper {
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.size += bytes.len() as u64;
        self.hash = bytes.iter().fold(self.hash, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    }

    pub(crate) fn finish(&self) -> DiskStamp {
        DiskStamp {
            size: self.size,
            hash: self.hash,
        }
    }
}

pub(crate) struct Stamping<'a> {
    inner: &'a mut dyn Write,
    pub(crate) stamp: Stamper,
}

impl<'a> Stamping<'a> {
    pub(crate) fn new(inner: &'a mut dyn Write) -> Self {
        Self {
            inner,
            stamp: Stamper::default(),
        }
    }
}

impl Write for Stamping<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.stamp.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

pub(crate) fn open_regular(path: &Path) -> Result<(File, u64), LoadError> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(io_error)?;
    let meta = file.metadata().map_err(io_error)?;
    if !meta.is_file() {
        return Err(LoadError::NotRegular);
    }
    Ok((file, meta.len()))
}

#[allow(clippy::needless_pass_by_value, reason = "a map_err adapter")]
pub(crate) fn io_error(e: io::Error) -> LoadError {
    LoadError::Io(e.to_string())
}

pub(crate) fn read_full(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

pub(crate) fn stamp_file(path: &Path) -> Result<DiskStamp, LoadError> {
    let (mut file, _) = open_regular(path)?;
    let mut buf = vec![0; CHUNK];
    let mut stamp = Stamper::default();
    loop {
        let n = read_full(&mut file, &mut buf).map_err(io_error)?;
        stamp.update(&buf[..n]);
        if n < buf.len() {
            return Ok(stamp.finish());
        }
    }
}

pub(crate) fn stamp_now(path: &Path) -> Result<Option<DiskStamp>, String> {
    match stamp_file(path) {
        Ok(stamp) => Ok(Some(stamp)),
        Err(LoadError::Io(_)) if !path.exists() => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) fn write_atomic(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let target = match fs::canonicalize(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(e) => return Err(e),
    };
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no file name"));
    };
    let perms = fs::metadata(&target).ok().map(|m| m.permissions());
    let tmp = dir.join(format!(
        ".{}.{}-{}.monochrome-save",
        name.to_string_lossy(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let written = (|| {
        let mut out = BufWriter::new(&mut file);
        write(&mut out)?;
        out.flush()?;
        drop(out);
        if let Some(p) = perms {
            file.set_permissions(p)?;
        }
        file.sync_all()
    })();
    drop(file);
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, &target)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_a_regular_file_opens_and_reads_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, b"hello").unwrap();
        let (mut f, len) = open_regular(&file).unwrap();
        assert_eq!(len, 5);
        let mut buf = [0; 3];
        assert_eq!(read_full(&mut f, &mut buf).unwrap(), 3);
        assert_eq!(&buf, b"hel");
        assert_eq!(read_full(&mut f, &mut buf).unwrap(), 2, "short: the end");
        assert_eq!(open_regular(dir.path()).err(), Some(LoadError::NotRegular));
        let fifo = dir.path().join("pipe");
        let made = std::process::Command::new("/usr/bin/mkfifo")
            .arg(&fifo)
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(open_regular(&fifo).err(), Some(LoadError::NotRegular));
        assert_eq!(
            open_regular(Path::new("/dev/null")).err(),
            Some(LoadError::NotRegular)
        );
        assert!(matches!(
            open_regular(&dir.path().join("missing")),
            Err(LoadError::Io(_))
        ));
        assert_eq!(
            io_error(io::Error::other("boom")),
            LoadError::Io("boom".into())
        );
    }

    #[test]
    fn a_streamed_stamp_equals_the_stamp_of_all_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("big");
        let bytes: Vec<u8> = (0..CHUNK * 2 + 7)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        fs::write(&f, &bytes).unwrap();
        assert_eq!(stamp_file(&f).unwrap(), DiskStamp::of(&bytes));
        let mut s = Stamper::default();
        for part in bytes.chunks(1000) {
            s.update(part);
        }
        assert_eq!(s.finish(), DiskStamp::of(&bytes));
        let mut sink = Vec::new();
        let mut w = Stamping::new(&mut sink);
        w.write_all(b"abc").unwrap();
        w.flush().unwrap();
        assert_eq!(w.stamp.finish(), DiskStamp::of(b"abc"));
        assert_eq!(sink, b"abc");
    }

    #[test]
    fn stamps_tell_contents_apart_and_a_gone_file_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a");
        fs::write(&f, b"one").unwrap();
        assert_eq!(stamp_now(&f).unwrap(), Some(DiskStamp::of(b"one")));
        assert_ne!(DiskStamp::of(b"one"), DiskStamp::of(b"two"));
        assert_eq!(stamp_now(&dir.path().join("gone")).unwrap(), None);
        assert!(stamp_now(dir.path()).is_err(), "a directory is no file");
    }

    #[test]
    fn an_atomic_write_replaces_the_file_and_keeps_its_mode() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("run.sh");
        fs::write(&file, b"old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
        write_atomic(&file, |w| w.write_all(b"new text")).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"new text");
        let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o751);
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["run.sh"], "no temp file is left");
    }

    #[test]
    fn a_failed_write_leaves_the_original_intact() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.rs");
        fs::write(&file, b"original").unwrap();
        let err = write_atomic(&file, |w| {
            w.write_all(b"rep")?;
            Err(io::Error::other("disk full"))
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "disk full");
        assert_eq!(fs::read(&file).unwrap(), b"original");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["a.rs"], "the temp file is removed");
        write_atomic(&dir.path().join("gone.rs"), |w| w.write_all(b"x")).unwrap();
        assert_eq!(fs::read(dir.path().join("gone.rs")).unwrap(), b"x");
        assert!(write_atomic(&dir.path().join("no/dir/x.rs"), |w| w.write_all(b"x")).is_err());
    }

    #[test]
    fn a_symlink_is_followed_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.txt");
        let link = dir.path().join("link.txt");
        fs::write(&real, b"a").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_atomic(&link, |w| w.write_all(b"b")).unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&real).unwrap(), b"b");
    }
}
