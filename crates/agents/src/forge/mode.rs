use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mono_core::domain::RepoId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Direct,
    Mr,
}

pub trait ModeSource: Send + Sync {
    fn can_push_default(&self, repo: &Path, default: &str) -> Option<bool>;
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    mode: Mode,
    read_at: Option<Instant>,
    reread: bool,
}

#[derive(Default)]
pub struct ModeCache {
    projects: Mutex<HashMap<RepoId, Entry>>,
}

impl ModeCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<RepoId, Entry>> {
        self.projects
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn mode(&self, repo: RepoId, allow_direct: bool) -> Mode {
        if allow_direct {
            return Mode::Direct;
        }
        self.lock().get(&repo).map_or(Mode::Direct, |e| e.mode)
    }

    pub fn direct_allowed(&self, repo: RepoId, allow_direct: bool) -> bool {
        self.mode(repo, allow_direct) == Mode::Direct
    }

    pub fn knows(&self, repo: RepoId) -> bool {
        self.lock().contains_key(&repo)
    }

    pub fn restore(&self, repo: RepoId, mr: bool) {
        self.lock().entry(repo).or_insert(Entry {
            mode: if mr { Mode::Mr } else { Mode::Direct },
            read_at: None,
            reread: false,
        });
    }

    pub fn wants_read(&self, repo: RepoId, now: Instant, ttl: Duration) -> bool {
        match self.lock().get(&repo) {
            None => true,
            Some(e) if e.reread => true,
            Some(e) => e
                .read_at
                .is_none_or(|t| now.saturating_duration_since(t) >= ttl),
        }
    }

    pub fn read(
        &self,
        repo: RepoId,
        path: &Path,
        default: &str,
        source: &dyn ModeSource,
        now: Instant,
    ) -> Mode {
        let answer = source.can_push_default(path, default);
        let mut map = self.lock();
        let entry = map.entry(repo).or_insert(Entry {
            mode: Mode::Direct,
            read_at: None,
            reread: false,
        });
        entry.read_at = Some(now);
        entry.reread = false;
        if let Some(can) = answer {
            entry.mode = if can { Mode::Direct } else { Mode::Mr };
        }
        entry.mode
    }

    pub fn push_refused(&self, repo: RepoId) {
        let mut map = self.lock();
        let entry = map.entry(repo).or_insert(Entry {
            mode: Mode::Direct,
            read_at: None,
            reread: false,
        });
        entry.mode = Mode::Mr;
        entry.reread = true;
    }
}

pub fn shared() -> &'static std::sync::Arc<ModeCache> {
    static SHARED: std::sync::OnceLock<std::sync::Arc<ModeCache>> = std::sync::OnceLock::new();
    SHARED.get_or_init(Default::default)
}

#[cfg(test)]
mod tests;
