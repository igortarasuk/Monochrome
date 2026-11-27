use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use mono_core::domain::RepoId;
use tokio::sync::watch;

use crate::run::Git;
use crate::snapshot::{SnapshotError, snapshot};
use crate::state::Snapshot;

pub struct RepoHandle {
    id: RepoId,
    path: PathBuf,
    generation: AtomicU64,
    tx: watch::Sender<Arc<Snapshot>>,
}

impl RepoHandle {
    pub fn open(id: RepoId, path: PathBuf, git: &Git) -> Result<Arc<Self>, SnapshotError> {
        let first = snapshot(git, &path, 1)?;
        let (tx, _) = watch::channel(Arc::new(first));
        Ok(Arc::new(Self {
            id,
            path,
            generation: AtomicU64::new(1),
            tx,
        }))
    }

    pub fn plain(id: RepoId, path: PathBuf) -> Arc<Self> {
        let (tx, _) = watch::channel(Arc::new(Snapshot::no_repo(1)));
        Arc::new(Self {
            id,
            path,
            generation: AtomicU64::new(1),
            tx,
        })
    }

    pub fn tracked(&self) -> bool {
        self.tx.borrow().tracked()
    }

    pub fn id(&self) -> RepoId {
        self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn latest(&self) -> Arc<Snapshot> {
        self.tx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.tx.subscribe()
    }

    pub fn refresh(&self, git: &Git) -> Result<Option<u64>, SnapshotError> {
        if !self.tracked() {
            return Ok(None);
        }
        let generation = self.next_generation();
        let s = snapshot(git, &self.path, generation)?;
        Ok(self.publish(s).then_some(generation))
    }

    pub(crate) fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(crate) fn publish(&self, s: Snapshot) -> bool {
        self.tx.send_if_modified(|cur| {
            let newer = s.generation > cur.generation;
            if newer {
                *cur = Arc::new(s);
            }
            newer
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_accepts_only_higher_generations() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::locate().unwrap();
        git.run(
            dir.path(),
            &["init", "-q", "-b", "main"],
            std::time::Duration::from_secs(10),
        )
        .unwrap();
        let h = RepoHandle::open(RepoId::new(), dir.path().to_owned(), &git).unwrap();
        let mut s = (*h.latest()).clone();
        s.generation = 5;
        assert!(h.publish(s.clone()));
        s.generation = 3;
        assert!(!h.publish(s.clone()));
        s.generation = 5;
        assert!(!h.publish(s));
        assert_eq!(h.latest().generation, 5);
    }

    #[test]
    fn refresh_publishes_a_newer_snapshot_of_the_current_state() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::locate().unwrap();
        let run = |argv: &[&str]| {
            git.run(dir.path(), argv, std::time::Duration::from_secs(10))
                .unwrap();
        };
        run(&["init", "-q", "-b", "main"]);
        let h = RepoHandle::open(RepoId::new(), dir.path().to_owned(), &git).unwrap();
        assert!(h.latest().untracked.is_empty());
        std::fs::write(dir.path().join("f.txt"), "x\n").unwrap();
        let g = h.refresh(&git).unwrap().expect("accepted");
        assert_eq!(h.latest().generation, g);
        assert_eq!(h.latest().untracked, ["f.txt"]);
        let mut newer = (*h.latest()).clone();
        newer.generation = g + 10;
        assert!(h.publish(newer));
        assert_eq!(h.refresh(&git).unwrap(), None);
        let path = dir.path().to_owned();
        drop(dir);
        let gone = RepoHandle::open(RepoId::new(), path, &git);
        assert!(gone.is_err());
    }

    #[test]
    fn a_plain_folder_holds_one_snapshot_that_says_there_is_no_repository() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::locate().unwrap();
        let h = RepoHandle::plain(RepoId::new(), dir.path().to_owned());
        assert!(!h.tracked());
        assert_eq!(h.latest().head, crate::state::HeadState::NoRepo);
        assert_eq!(h.path(), dir.path());
        std::fs::write(dir.path().join("f.txt"), "x\n").unwrap();
        assert_eq!(h.refresh(&git).unwrap(), None);
        assert_eq!(h.latest().generation, 1);
    }
}
