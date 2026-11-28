use std::path::{Path, PathBuf};

use mono_core::store::Store;
use time::OffsetDateTime;

use crate::daemon::{self, IDENTITY, Started};
use crate::proto::personal;
use crate::queue::Queue;

pub const SYNC: &str = "sync";

/// The daemon's executable, a sibling of the app's own.
pub const BINARY: &str = "mono-sync";

/// Where the daemon's executable sits, given the running executable.
pub fn binary_beside(exe: &Path) -> PathBuf {
    exe.with_file_name(BINARY)
}
const ANY_PROFILE: &str = "default";

pub fn dir(data: &Path, profile: Option<&str>) -> PathBuf {
    let key = profile.map_or_else(|| ANY_PROFILE.to_owned(), mono_core::identity::key);
    data.join(SYNC).join(key)
}

pub fn enrolled(dir: &Path) -> bool {
    dir.join(IDENTITY).is_file()
}

fn queue_of(dir: &Path) -> std::io::Result<Option<(Queue, String)>> {
    if !enrolled(dir) {
        return Ok(None);
    }
    let (_, id) = daemon::load(dir)?;
    let q = Queue::open(dir).map_err(std::io::Error::other)?;
    Ok(Some((q, personal(&id.user))))
}

fn tell(store: &Store, dir: &Path, session: &str, state: &str) -> std::io::Result<()> {
    crate::share::session_state(store, dir, session, state, OffsetDateTime::now_utc())
        .map(drop)
        .map_err(std::io::Error::other)
}

pub fn live(
    store: &Store,
    (data, profile): (&Path, Option<&str>),
    session: &str,
    pid: u32,
) -> std::io::Result<bool> {
    let d = dir(data, profile);
    let Some((q, tenant)) = queue_of(&d)? else {
        return Ok(false);
    };
    q.live(&tenant, session, i64::from(pid))
        .map_err(std::io::Error::other)?;
    tell(store, &d, session, "live")?;
    Ok(true)
}

pub fn ended(
    store: &Store,
    (data, profile): (&Path, Option<&str>),
    session: &str,
) -> std::io::Result<bool> {
    let d = dir(data, profile);
    let Some((q, tenant)) = queue_of(&d)? else {
        return Ok(false);
    };
    let known = q.end(&tenant, session).map_err(std::io::Error::other)?;
    if known {
        tell(store, &d, session, "ended")?;
    }
    Ok(known)
}

pub fn start_all(
    data: &Path,
    binary: &Path,
    db: Option<&Path>,
) -> Vec<(PathBuf, std::io::Result<Started>)> {
    let Ok(all) = std::fs::read_dir(data.join(SYNC)) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = all
        .flatten()
        .map(|e| e.path())
        .filter(|d| enrolled(d))
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|d| {
            let started = daemon::ensure_running(binary, &d, db);
            (d, started)
        })
        .collect()
}

#[cfg(test)]
mod tests;
