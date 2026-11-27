use std::sync::atomic::{AtomicUsize, Ordering};

use zeroize::Zeroizing;

use super::*;
use crate::vault::identity::{EntryKeyring, mock};
use crate::vault::{Keyring, KeyringError};

const WAIT: Duration = Duration::from_secs(10);

struct Counting {
    inner: EntryKeyring,
    reads: Arc<AtomicUsize>,
}

impl Keyring for Counting {
    fn read(&self, user: &str) -> Result<Option<Zeroizing<String>>, KeyringError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.inner.read(user)
    }
    fn write(&self, user: &str, secret: &str) -> Result<(), KeyringError> {
        self.inner.write(user, secret)
    }
}

fn counted(db: std::path::PathBuf) -> (LazyVault, Arc<AtomicUsize>, VaultSlot) {
    let reads = Arc::new(AtomicUsize::new(0));
    let keyring = Counting {
        inner: mock(),
        reads: reads.clone(),
    };
    let slot = VaultSlot::default();
    let lazy = LazyVault::new(slot.clone(), WAIT, move || {
        Vault::open(&db, &keyring)
            .map(Arc::new)
            .map_err(|e| e.to_string())
    });
    (lazy, reads, slot)
}

#[test]
fn the_keyring_is_not_read_until_the_vault_is_needed_and_then_once() {
    let dir = tempfile::tempdir().unwrap();
    let (lazy, reads, slot) = counted(dir.path().join("m.db"));
    let other = lazy.clone();
    assert!(lazy.peek().is_none());
    assert!(format!("{lazy:?}").contains("open: false"));
    assert_eq!(reads.load(Ordering::SeqCst), 0, "built without a read");
    let first = lazy.open().unwrap();
    assert_eq!(reads.load(Ordering::SeqCst), 1, "the first need reads once");
    let again = other.open().unwrap();
    assert!(Arc::ptr_eq(first, again));
    assert!(slot.get().is_some());
    assert_eq!(reads.load(Ordering::SeqCst), 1, "later needs use the cache");
}

#[test]
fn a_failed_first_read_is_told_to_each_asker_and_never_retried() {
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = runs.clone();
    let lazy = LazyVault::new(VaultSlot::default(), WAIT, move || {
        counted.fetch_add(1, Ordering::SeqCst);
        Err("vault open: keyring: denied".into())
    });
    let why = Shut::Failed("vault open: keyring: denied".into());
    assert_eq!(lazy.open().unwrap_err(), why);
    assert_eq!(lazy.open().unwrap_err(), why);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(lazy.peek().is_none());
}

#[test]
fn a_keyring_that_does_not_answer_times_out_the_asker_and_opens_later() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let (release, held) = std::sync::mpsc::channel::<()>();
    let slot = VaultSlot::default();
    let lazy = LazyVault::new(slot.clone(), Duration::from_millis(50), move || {
        let _ = held.recv();
        Vault::open(&db, &mock())
            .map(Arc::new)
            .map_err(|e| e.to_string())
    });
    let started = std::time::Instant::now();
    assert_eq!(lazy.open().unwrap_err(), Shut::Failed(NOT_ANSWERED.into()));
    assert!(started.elapsed() < Duration::from_secs(2));
    release.send(()).unwrap();
    let deadline = std::time::Instant::now() + WAIT;
    while slot.get().is_none() {
        assert!(std::time::Instant::now() < deadline, "never opened");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(lazy.open().is_ok());
}

#[test]
fn a_bare_slot_is_closed_until_something_fills_it() {
    let slot = VaultSlot::default();
    let lazy = LazyVault::from(slot.clone());
    assert_eq!(lazy.open().unwrap_err(), Shut::Closed);
    assert_eq!(Shut::Closed.to_string(), "the vault is not open");
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(&dir.path().join("m.db"), &mock()).unwrap();
    slot.set(Arc::new(vault)).unwrap();
    assert!(lazy.open().is_ok());
}
