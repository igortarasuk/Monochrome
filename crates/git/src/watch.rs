use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mono_core::events::{Bus, Event};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::repo::RepoHandle;
use crate::run::Git;
use crate::snapshot::{SnapshotError, common_dir, git_dir, snapshot};

const DEBOUNCE: Duration = Duration::from_millis(150);
const MAX_DELAY: Duration = Duration::from_secs(1);

pub struct Watcher {
    notifier: Option<RecommendedWatcher>,
    worker: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl Watcher {
    pub fn start(handle: Arc<RepoHandle>, git: Git, bus: Bus) -> Result<Self, WatchError> {
        let root = handle
            .path()
            .canonicalize()
            .map_err(|e| WatchError::Snapshot(snapshot_io(handle.path(), e)))?;
        let gdir = git_dir(&root)?;
        let gdir = gdir.canonicalize().unwrap_or(gdir);
        let cdir = common_dir(&gdir);
        let cdir = cdir.canonicalize().unwrap_or(cdir);
        let mut dirs = vec![gdir];
        if dirs[0] != cdir {
            dirs.push(cdir);
        }
        let (tx, rx) = mpsc::channel::<()>();

        let (r, g, cb_tx) = (root.clone(), dirs.clone(), tx.clone());
        let mut watcher =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if wants_snapshot(&res, &r, &g) {
                    let _ = cb_tx.send(());
                }
            })?;
        watcher.watch(&root, RecursiveMode::Recursive)?;
        for d in dirs.iter().filter(|d| !d.starts_with(&root)) {
            watcher.watch(d, RecursiveMode::Recursive)?;
        }
        let _ = tx.send(());

        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let worker = std::thread::Builder::new()
            .name("mono-git-watch".into())
            .spawn(move || worker(&rx, &handle, &git, &bus, &flag))
            .map_err(|e| WatchError::Snapshot(snapshot_io(&root, e)))?;
        Ok(Self {
            notifier: Some(watcher),
            worker: Some(worker),
            stop,
        })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        drop(self.notifier.take());
        if let Some(w) = self.worker.take() {
            let end = Instant::now() + Duration::from_millis(100);
            while !w.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(2));
            }
            if w.is_finished() {
                let _ = w.join();
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error(transparent)]
    Notify(#[from] notify::Error),
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
}

fn snapshot_io(path: &Path, source: std::io::Error) -> SnapshotError {
    SnapshotError::GitDir {
        path: path.to_owned(),
        source,
    }
}

fn worker(rx: &mpsc::Receiver<()>, handle: &RepoHandle, git: &Git, bus: &Bus, stop: &AtomicBool) {
    while rx.recv().is_ok() {
        let first = Instant::now();
        loop {
            let left = MAX_DELAY.saturating_sub(first.elapsed()).min(DEBOUNCE);
            match rx.recv_timeout(left) {
                Ok(()) if first.elapsed() < MAX_DELAY => {}
                Ok(()) | Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        let generation = handle.next_generation();
        match snapshot(git, handle.path(), generation) {
            Ok(_) if stop.load(Ordering::SeqCst) => return,
            Ok(s) => {
                if !handle.publish(s) {
                    continue;
                }
                bus.publish(Event::RepoChanged {
                    repo: handle.id(),
                    generation,
                });
            }
            Err(e) => tracing::warn!(path = %handle.path().display(), "snapshot failed: {e}"),
        }
    }
}

fn wants_snapshot(res: &notify::Result<notify::Event>, root: &Path, git_dirs: &[PathBuf]) -> bool {
    match res {
        Err(_) => true,
        Ok(ev) if ev.need_rescan() => true,
        Ok(ev) => {
            !matches!(ev.kind, EventKind::Access(_))
                && ev.paths.iter().any(|p| is_relevant(p, root, git_dirs))
        }
    }
}

fn is_relevant(path: &Path, root: &Path, git_dirs: &[PathBuf]) -> bool {
    if let Some(rel) = git_dirs.iter().find_map(|g| path.strip_prefix(g).ok()) {
        let first = rel.components().next();
        let named = |n: &std::ffi::OsStr, list: &[&str]| list.iter().any(|d| n == *d);
        let noisy = match first {
            Some(Component::Normal(n)) if n == "info" => rel != Path::new("info/exclude"),
            Some(Component::Normal(n)) => named(n, &["objects", "logs", "hooks", "worktrees"]),
            _ => false,
        };
        let lock = path.extension().is_some_and(|e| e == "lock");
        return !noisy && !lock;
    }
    match path.strip_prefix(root) {
        Ok(rel) => !crate::worktree::is_worktree_path(rel),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vanished_work_tree_cannot_be_watched() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::locate().unwrap();
        git.run(
            dir.path(),
            &["init", "-q", "-b", "main"],
            std::time::Duration::from_secs(10),
        )
        .unwrap();
        let h = crate::repo::RepoHandle::open(
            mono_core::domain::RepoId::new(),
            dir.path().to_owned(),
            &git,
        )
        .unwrap();
        let _rx = h.subscribe();
        drop(dir);
        assert!(Watcher::start(h, git, mono_core::events::Bus::new()).is_err());
    }

    fn rel(p: &str) -> bool {
        is_relevant(
            &Path::new("/r").join(p),
            Path::new("/r"),
            &[PathBuf::from("/r/.git"), PathBuf::from("/common/.git")],
        )
    }

    #[test]
    fn info_exclude_is_relevant_but_other_info_is_not() {
        assert!(rel(".git/info/exclude"));
        assert!(!rel(".git/info/refs"));
    }

    #[test]
    fn common_dir_refs_are_relevant() {
        let p = Path::new("/common/.git/refs/heads/main");
        let dirs = [PathBuf::from("/r/.git"), PathBuf::from("/common/.git")];
        assert!(is_relevant(p, Path::new("/r"), &dirs));
    }

    #[test]
    fn worktree_files_are_relevant() {
        assert!(rel("src/main.rs"));
    }

    #[test]
    fn head_refs_index_and_markers_are_relevant() {
        for p in [
            ".git/HEAD",
            ".git/index",
            ".git/refs/heads/main",
            ".git/packed-refs",
            ".git/MERGE_HEAD",
            ".git/rebase-merge/msgnum",
            ".git/rebase-apply/next",
        ] {
            assert!(rel(p), "{p}");
        }
    }

    #[test]
    fn objects_locks_and_logs_are_noise() {
        for p in [
            ".git/objects/ab/cdef",
            ".git/index.lock",
            ".git/refs/heads/main.lock",
            ".git/logs/HEAD",
            ".git/hooks/pre-commit",
        ] {
            assert!(!rel(p), "{p}");
        }
    }

    #[allow(
        clippy::unnecessary_wraps,
        reason = "the shape notify hands to a watcher callback"
    )]
    fn ev(kind: EventKind, paths: &[&str]) -> notify::Result<notify::Event> {
        let mut e = notify::Event::new(kind);
        for p in paths {
            e = e.add_path(Path::new("/r").join(p));
        }
        Ok(e)
    }

    fn wants(res: &notify::Result<notify::Event>) -> bool {
        wants_snapshot(res, Path::new("/r"), &[PathBuf::from("/r/.git")])
    }

    #[test]
    fn an_overflow_or_an_error_means_something_may_have_been_lost() {
        use notify::event::{AccessKind, Flag, ModifyKind};
        let overflow = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert!(wants(&Ok(overflow)));
        assert!(wants(&Err(notify::Error::generic("watch failed"))));
        assert!(!wants(&ev(
            EventKind::Access(AccessKind::Any),
            &["src/a.rs"]
        )));
        assert!(wants(&ev(
            EventKind::Modify(ModifyKind::Any),
            &["src/a.rs"]
        )));
        assert!(!wants(&ev(
            EventKind::Modify(ModifyKind::Any),
            &[".git/objects/ab/c"]
        )));
        assert!(!wants(&ev(EventKind::Other, &[])), "no flag, no path");
    }

    #[test]
    fn session_worktrees_and_their_admin_dirs_are_noise() {
        assert!(!rel(".monochrome-worktrees/1a2b3c4d/src/a.rs"));
        assert!(!rel(".monochrome-worktrees"));
        assert!(!rel(".git/worktrees/1a2b3c4d/HEAD"));
        assert!(rel(".monochrome-worktrees-not/a"), "only the dir itself");
        let own = Path::new("/common/.git/worktrees/x/HEAD");
        let dirs = [
            PathBuf::from("/common/.git/worktrees/x"),
            PathBuf::from("/common/.git"),
        ];
        assert!(is_relevant(own, Path::new("/w"), &dirs), "a worktree's own");
        let other = Path::new("/common/.git/worktrees/y/HEAD");
        assert!(!is_relevant(other, Path::new("/w"), &dirs));
    }

    #[test]
    fn outside_paths_are_irrelevant() {
        assert!(!is_relevant(
            Path::new("/elsewhere/x"),
            Path::new("/r"),
            &[PathBuf::from("/r/.git")]
        ));
    }
}
