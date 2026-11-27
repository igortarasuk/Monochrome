use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use time::OffsetDateTime;

use super::{Store, sessions};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Swept {
    Closed(usize),
    Shared,
    Failed(String),
}

#[derive(Debug)]
pub struct Claim {
    _file: File,
    pub held: bool,
    pub swept: Swept,
}

fn lock_path(db: &Path) -> PathBuf {
    let mut name = db.file_name().unwrap_or_default().to_owned();
    name.push(".instance");
    db.with_file_name(name)
}

fn sweep(db: &Path, now: OffsetDateTime) -> anyhow::Result<usize> {
    let store = Store::open(db)?;
    Ok(sessions::close_orphans(store.conn(), now)?)
}

pub fn claim(db: &Path, now: OffsetDateTime) -> std::io::Result<Claim> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(lock_path(db))?;
    let swept = match file.try_lock() {
        Ok(()) => sweep(db, now).map_or_else(|e| Swept::Failed(format!("{e:#}")), Swept::Closed),
        Err(TryLockError::WouldBlock) => Swept::Shared,
        Err(TryLockError::Error(e)) => return Err(e),
    };
    let held = match file.try_lock_shared() {
        Ok(()) => true,
        Err(TryLockError::WouldBlock) => false,
        Err(TryLockError::Error(e)) => return Err(e),
    };
    Ok(Claim {
        _file: file,
        held,
        swept,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Session, SessionId};
    use time::macros::datetime;

    const NOW: OffsetDateTime = datetime!(2026-03-01 00:00:00 UTC);

    fn crashed(db: &Path) -> SessionId {
        let store = Store::open(db).unwrap();
        let s = Session {
            id: SessionId::new(),
            workstream: None,
            harness: "harness-a".into(),
            model: "model-a".into(),
            started_at: datetime!(2026-01-02 03:04:05 UTC),
            ended_at: None,
            transcript_path: db.with_file_name("gone.jsonl"),
        };
        sessions::insert(store.conn(), &s).unwrap();
        s.id
    }

    fn open_rows(db: &Path) -> usize {
        sessions::running(Store::open(db).unwrap().conn())
            .unwrap()
            .len()
    }

    #[test]
    fn an_app_alone_on_the_store_closes_open_rows_and_holds_it_shared() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("mono.db");
        crashed(&db);
        let c = claim(&db, NOW).unwrap();
        assert_eq!(c.swept, Swept::Closed(1));
        assert!(c.held);
        assert_eq!(open_rows(&db), 0);
        let other = File::open(lock_path(&db)).unwrap();
        assert!(other.try_lock_shared().is_ok(), "a second app may share");
        other.unlock().unwrap();
        assert!(
            matches!(other.try_lock(), Err(TryLockError::WouldBlock)),
            "but never sweep while this one lives"
        );
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(lock_path(&db)).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_second_app_leaves_the_first_ones_running_rows_alone() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("mono.db");
        let first = claim(&db, NOW).unwrap();
        assert_eq!(first.swept, Swept::Closed(0));
        crashed(&db);
        let second = claim(&db, NOW).unwrap();
        assert_eq!(second.swept, Swept::Shared);
        assert!(second.held);
        assert_eq!(open_rows(&db), 1, "the first app's row is live");
        drop(first);
        let third = claim(&db, NOW).unwrap();
        assert_eq!(third.swept, Swept::Shared, "the second app still lives");
        drop((second, third));
        assert_eq!(claim(&db, NOW).unwrap().swept, Swept::Closed(1));
    }

    #[test]
    fn an_app_that_finds_a_sweep_under_way_holds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("mono.db");
        let sweeping = File::create(lock_path(&db)).unwrap();
        sweeping.try_lock().unwrap();
        let c = claim(&db, NOW).unwrap();
        assert_eq!((c.swept, c.held), (Swept::Shared, false));
    }

    #[test]
    fn a_store_that_does_not_open_is_named_and_the_claim_still_held() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("mono.db");
        std::fs::create_dir(&db).unwrap();
        let c = claim(&db, NOW).unwrap();
        assert!(matches!(c.swept, Swept::Failed(ref e) if !e.is_empty()));
        assert!(c.held);
        let none = claim(&dir.path().join("absent").join("mono.db"), NOW);
        assert!(none.is_err(), "no directory for the lock file");
    }
}
