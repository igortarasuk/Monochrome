use std::path::Path;

use super::*;
use crate::proto::personal;

fn rows(actor: &str, clocks: std::ops::RangeInclusive<u64>) -> Vec<Row> {
    clocks
        .map(|clock| Row {
            actor: actor.into(),
            clock,
            kind: "event".into(),
            body: "{}".into(),
            origin: None,
        })
        .collect()
}

fn tenant() -> String {
    personal("alice/work")
}

#[test]
fn the_queue_is_private_and_stop_never_signals_a_pid_without_the_lock() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("sync").join("p");
    let q = Queue::open(&dir).unwrap();
    q.enqueue(&tenant(), None, &rows("actor-a", 1..=1)).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(queue::FILE)), 0o600);
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    q.set_status("pid", Some(&child.id().to_string())).unwrap();
    assert!(q.status().unwrap().running, "a live pid that is not ours");
    assert!(!stop(&dir).unwrap(), "no client holds the lock");
    assert!(child.try_wait().unwrap().is_none(), "left alone");
    child.kill().unwrap();
    child.wait().unwrap();
}
