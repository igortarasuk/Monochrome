use std::path::Path;

use super::*;
use crate::keys::testing::{ECDSA, ED, RSA, add, agent, keygen};
use crate::keys::{agent_keys, discover, file_keys};

const WHO: Who<'static> = Who {
    tenant: "personal:alice/work",
    user: "alice/work",
};

fn none(_: &Found) -> Option<Zeroizing<String>> {
    None
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn ready(o: Opened) -> Ring {
    match o.state {
        State::Ready(r) => r,
        State::Locked(w) => panic!("locked: {w:?}"),
    }
}

fn copy(from: &Store, to: &Store) {
    for w in logkeys::wraps(from.conn(), WHO.tenant).unwrap() {
        logkeys::put(to.conn(), &w).unwrap();
    }
}

#[test]
fn the_first_open_makes_a_log_key_wrapped_once_per_usable_key_and_the_next_finds_it() {
    let a = agent();
    let keys = tempfile::tempdir().unwrap();
    for (n, k) in [
        ("id_ed25519", &ED[..]),
        ("id_rsa", &RSA[..]),
        ("id_ecdsa", &ECDSA[..]),
    ] {
        add(&a, &keygen(keys.path(), n, k, ""));
    }
    let found = agent_keys(&a.socket).unwrap();
    let store = Store::open_in_memory().unwrap();
    let first = open(&store, &WHO, &found, &none, now()).unwrap();
    assert_eq!(first.new_wraps.len(), 2, "ed25519 and rsa, not ecdsa");
    let ring = ready(first);
    let again = open(&store, &WHO, &found, &none, now()).unwrap();
    assert!(again.new_wraps.is_empty());
    assert_eq!(ready(again), ring);
    let wraps = logkeys::wraps(store.conn(), WHO.tenant).unwrap();
    assert!(
        wraps
            .iter()
            .all(|w| !w.wrapped.windows(8).any(|x| x == &ring.all[0].key[..8])),
        "never in the clear"
    );
}

#[test]
fn another_device_with_the_same_key_file_opens_the_same_log_key() {
    let a = agent();
    let keys = tempfile::tempdir().unwrap();
    let ed = keygen(keys.path(), "id_ed25519", &ED, "");
    add(&a, &ed);
    let here = Store::open_in_memory().unwrap();
    let ring = ready(open(&here, &WHO, &agent_keys(&a.socket).unwrap(), &none, now()).unwrap());
    let there = Store::open_in_memory().unwrap();
    copy(&here, &there);
    let only_file = file_keys(keys.path());
    let theirs = ready(open(&there, &WHO, &only_file, &none, now()).unwrap());
    assert_eq!(
        theirs.current, ring.current,
        "agent here, key file there: one PSK"
    );
    let sealed = ring.seal("s-1|7", b"{\"type\":\"user\"}");
    assert_eq!(
        &**theirs.open("s-1|7", &sealed).unwrap(),
        b"{\"type\":\"user\"}"
    );
    assert!(
        theirs.open("s-1|8", &sealed).is_none(),
        "bound to its place"
    );
    let mut broken = sealed.clone();
    broken.pop();
    broken.push(if sealed.ends_with('A') { 'B' } else { 'A' });
    assert!(theirs.open("s-1|7", &broken).is_none());
    let other_user = Who {
        tenant: WHO.tenant,
        user: "bob/work",
    };
    let stranger = Store::open_in_memory().unwrap();
    copy(&here, &stranger);
    let o = open(&stranger, &other_user, &only_file, &none, now()).unwrap();
    assert!(
        matches!(o.state, State::Locked(_)),
        "the user is in the signed context"
    );
}

#[test]
fn without_a_usable_key_the_log_stays_locked_and_says_why_per_key() {
    let keys = tempfile::tempdir().unwrap();
    keygen(keys.path(), "id_ecdsa", &ECDSA, "");
    keygen(keys.path(), "id_locked", &ED, "correct horse");
    let found = discover(None, Some(keys.path()));
    let store = Store::open_in_memory().unwrap();
    let o = open(&store, &WHO, &found, &none, now()).unwrap();
    let State::Locked(why) = o.state else {
        panic!("not locked");
    };
    let reason = |end: &str| {
        why.iter()
            .find(|w| w.name.ends_with(end))
            .unwrap()
            .reason
            .clone()
    };
    assert!(reason("id_ecdsa").contains("ECDSA"));
    assert_eq!(reason("id_locked"), "needs its passphrase");
    assert!(
        logkeys::wraps(store.conn(), WHO.tenant).unwrap().is_empty(),
        "nothing made"
    );
    let empty = open(&store, &WHO, &[], &none, now()).unwrap();
    let State::Locked(why) = empty.state else {
        panic!("not locked");
    };
    assert!(why[0].reason.contains("no SSH key"));
    let pass = |_: &Found| Some(Zeroizing::new("correct horse".to_owned()));
    let ring = ready(open(&store, &WHO, &found, &pass, now()).unwrap());
    assert_eq!(
        ring.all.len(),
        1,
        "the passphrase opened it; it was used, not kept"
    );
}

#[test]
fn rotation_wraps_a_new_key_to_the_kept_keys_only_and_old_rows_still_open() {
    let a = agent();
    let keys = tempfile::tempdir().unwrap();
    add(&a, &keygen(keys.path(), "id_ed25519", &ED, ""));
    add(&a, &keygen(keys.path(), "id_rsa", &RSA, ""));
    let found = agent_keys(&a.socket).unwrap();
    let store = Store::open_in_memory().unwrap();
    let ring = ready(open(&store, &WHO, &found, &none, now()).unwrap());
    let old_row = ring.seal("s-1|1", b"before");
    let keep: Vec<Found> = found
        .iter()
        .filter(|k| k.algorithm == "ssh-ed25519")
        .cloned()
        .collect();
    let later = now() + time::Duration::seconds(1);
    let (rotated, wraps) = rotate(&store, &WHO, (&ring, &keep), &none, later).unwrap();
    assert_eq!(wraps.len(), 1);
    assert_ne!(rotated.current.id, ring.current.id);
    let reopened = ready(open(&store, &WHO, &keep, &none, later).unwrap());
    assert_eq!(reopened.current, rotated.current);
    assert_eq!(&**reopened.open("s-1|1", &old_row).unwrap(), b"before");
    let removed: Vec<Found> = found
        .iter()
        .filter(|k| k.algorithm == "ssh-rsa")
        .cloned()
        .collect();
    let o = open(&store, &WHO, &removed, &none, later).unwrap();
    assert!(
        matches!(o.state, State::Locked(_)),
        "a removed key does not get the new log key"
    );
    assert!(rotate(&store, &WHO, (&reopened, &[]), &none, later).is_err());
}

#[test]
fn a_wrap_travels_as_a_row_and_lands_on_the_other_device() {
    let a = agent();
    let keys = tempfile::tempdir().unwrap();
    add(&a, &keygen(keys.path(), "id_ed25519", &ED, ""));
    let found = agent_keys(&a.socket).unwrap();
    let here = Store::open_in_memory().unwrap();
    let opened = open(&here, &WHO, &found, &none, now()).unwrap();
    let sync = tempfile::tempdir().unwrap();
    assert_eq!(
        publish(&here, sync.path(), &opened.new_wraps, now()).unwrap(),
        1
    );
    let q = Queue::open(sync.path()).unwrap();
    let rows = q.pending(10).unwrap();
    assert_eq!(rows[0].tenant, WHO.tenant);
    assert_eq!(rows[0].row.kind, WRAP_KIND);
    let body = &rows[0].row.body;
    let (head, _) = body.split_once("---\n").unwrap();
    let fields: std::collections::BTreeMap<&str, &str> =
        head.lines().filter_map(|l| l.split_once(": ")).collect();
    let there = Store::open_in_memory().unwrap();
    assert!(take_wrap(&there, WHO.tenant, &fields, "later").unwrap());
    let theirs = ready(open(&there, &WHO, &found, &none, now()).unwrap());
    assert_eq!(theirs.current, ready(opened_again(&here, &found)).current);
    assert!(!Path::new(&rows[0].row.body).exists());
}

fn opened_again(store: &Store, found: &[Found]) -> Opened {
    open(store, &WHO, found, &none, now()).unwrap()
}
