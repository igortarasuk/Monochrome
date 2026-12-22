#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use super::*;

#[tokio::test]
async fn a_service_that_does_not_stop_leaves_everything_as_it_was() {
    let root = tempfile::tempdir().unwrap();
    let (dir, db) = (root.path().join("sync"), root.path().join("monochrome.db"));
    let ep = Endpoint {
        addr: "127.0.0.1:1".into(),
        name: "localhost".into(),
        ca_pem: String::new(),
    };
    let id = Identity {
        device: "dev-1".into(),
        user: "alice/work".into(),
        actor: "actor-x".into(),
        key_pem: "k".into(),
        cert_pem: "c".into(),
        tenants: vec![],
    };
    daemon::save(&dir, &ep, &id, None).unwrap();
    let place = dir.display().to_string();
    let store = Store::open(&db).unwrap();
    shares::set_cursor(store.conn(), &place, 7).unwrap();
    let _held = daemon::hold(&dir).unwrap().unwrap();
    let got = leave_within(&dir, Some(&db), STOP_STEP).await;
    assert!(matches!(got, Err(LeaveError::Busy)), "{got:?}");
    assert!(crate::local::enrolled(&dir));
    assert_eq!(shares::cursor(store.conn(), &place).unwrap(), 7);
}
