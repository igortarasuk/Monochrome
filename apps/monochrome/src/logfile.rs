use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use mono_core::redact::redact_text;
use mono_core::settings::LogLevel;
use time::{Date, OffsetDateTime, UtcOffset};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer as _};

pub(crate) const FILE: &str = "monochrome.log";
pub(crate) const KEEP: usize = 5;
pub(crate) const DAY_CAP: u64 = 64 * 1024 * 1024;
const OWN: [&str; 5] = [
    "monochrome",
    "mono_core",
    "mono_git",
    "mono_agents",
    "mono_ui",
];

pub(crate) fn dir(state: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let abs = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    abs(state)
        .or_else(|| abs(home).map(|h| h.join(".local/state")))
        .map(|d| d.join("monochrome"))
}

pub(crate) trait Sink: Send + Sync {
    fn put(&self, line: &[u8]);
}

struct Stderr;

impl Sink for Stderr {
    fn put(&self, line: &[u8]) {
        let _ = std::io::stderr().lock().write_all(line);
    }
}

pub(crate) struct Line {
    buf: Vec<u8>,
    sink: Arc<dyn Sink>,
}

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let clean = redact_text(&String::from_utf8_lossy(&self.buf));
        self.sink.put(clean.as_bytes());
    }
}

pub(crate) fn lines(sink: Arc<dyn Sink>) -> impl Fn() -> Line + Send + Sync + 'static {
    move || Line {
        buf: Vec::new(),
        sink: sink.clone(),
    }
}

struct Open {
    day: Date,
    file: File,
    written: u64,
}

pub(crate) struct Daily {
    dir: PathBuf,
    offset: UtcOffset,
    now: fn() -> OffsetDateTime,
    cap: u64,
    open: Mutex<Option<Open>>,
}

impl Daily {
    pub(crate) fn new(dir: &Path, offset: UtcOffset, now: fn() -> OffsetDateTime) -> Self {
        Self {
            dir: dir.to_owned(),
            offset,
            now,
            cap: DAY_CAP,
            open: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_cap(mut self, cap: u64) -> Self {
        self.cap = cap;
        self
    }

    fn today(&self) -> Date {
        (self.now)().to_offset(self.offset).date()
    }

    fn reopen(&self, day: Date, prev: Option<Date>) -> std::io::Result<Open> {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))?;
        let path = self.dir.join(FILE);
        if let Ok(meta) = std::fs::metadata(&path) {
            let written = prev.unwrap_or_else(|| {
                meta.modified()
                    .map(|t| OffsetDateTime::from(t).to_offset(self.offset).date())
                    .unwrap_or(day)
            });
            if written < day {
                let old = self.dir.join(format!("{FILE}.{written}"));
                keep_as(&path, &old)?;
            }
        }
        prune(&self.dir, KEEP - 1)?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        let written = file.metadata()?.len();
        Ok(Open { day, file, written })
    }
}

impl Sink for Daily {
    fn put(&self, line: &[u8]) {
        let day = self.today();
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if open.as_ref().is_none_or(|o| o.day != day) {
            let prev = open.take().map(|o| o.day);
            *open = self.reopen(day, prev).ok();
        }
        if let Some(o) = open.as_mut() {
            write_capped(o, line, self.cap);
        }
    }
}

fn write_capped(o: &mut Open, line: &[u8], cap: u64) {
    if o.written >= cap {
        return;
    }
    let len = u64::try_from(line.len()).unwrap_or(u64::MAX);
    let out: std::borrow::Cow<'_, [u8]> = if o.written.saturating_add(len) > cap {
        format!(
            "log cap of {cap} bytes reached for {}; later lines dropped\n",
            o.day
        )
        .into_bytes()
        .into()
    } else {
        line.into()
    };
    if o.file.write_all(&out).is_ok() {
        o.written = if out.len() == line.len() {
            o.written + len
        } else {
            cap
        };
    }
}

fn keep_as(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    if !to.exists() {
        return std::fs::rename(from, to);
    }
    let mut dated = OpenOptions::new().append(true).mode(0o600).open(to)?;
    std::io::copy(&mut File::open(from)?, &mut dated)?;
    std::fs::remove_file(from)
}

fn prune(dir: &Path, keep: usize) -> std::io::Result<()> {
    let prefix = format!("{FILE}.");
    let mut dated: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix))
        })
        .collect();
    dated.sort();
    let extra = dated.len().saturating_sub(keep);
    for old in dated.into_iter().take(extra) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

fn file_filter(level: LogLevel, env: Option<&str>) -> EnvFilter {
    env.and_then(|e| EnvFilter::try_new(e).ok())
        .unwrap_or_else(|| EnvFilter::new(directives(level)))
}

fn directives(level: LogLevel) -> String {
    let base = if level == LogLevel::Error {
        "error"
    } else {
        "warn"
    };
    let own: Vec<String> = OWN
        .iter()
        .map(|c| format!("{c}={}", level.as_str()))
        .collect();
    format!("{base},{}", own.join(","))
}

pub(crate) fn subscriber(
    file: Option<Arc<Daily>>,
    level: LogLevel,
    env: Option<&str>,
) -> impl tracing::Subscriber + Send + Sync {
    let to_file = file.map(|d| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(lines(d))
            .with_filter(file_filter(level, env))
    });
    let to_stderr = tracing_subscriber::fmt::layer()
        .with_writer(lines(Arc::new(Stderr)))
        .with_filter(LevelFilter::WARN);
    tracing_subscriber::registry().with(to_file).with(to_stderr)
}

pub(crate) fn init_app(file: Option<Arc<Daily>>, level: LogLevel, env: Option<&str>) {
    subscriber(file, level, env).init();
}

pub(crate) fn init_helper() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(lines(Arc::new(Stderr)))
        .init();
}

#[cfg(test)]
mod tests;
