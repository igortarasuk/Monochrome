use super::*;
use crate::client::{Endpoint, Identity};

fn enroll_here(data: &Path, profile: Option<&str>) -> PathBuf {
    let d = dir(data, profile);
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
    daemon::save(&d, &ep, &id, profile).unwrap();
    d
}

#[test]
fn a_session_is_registered_only_with_an_enrolled_profile_and_ended_there() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let work = Some("/home/acme/.claude-work");
    assert!(
        !live(&store, (data.path(), work), "s-1", 42).unwrap(),
        "not enrolled: nothing"
    );
    let d = enroll_here(data.path(), work);
    assert!(d.starts_with(data.path().join(SYNC)));
    assert_ne!(
        d,
        dir(data.path(), Some("/home/acme/.claude")),
        "per profile"
    );
    assert!(live(&store, (data.path(), work), "s-1", 42).unwrap());
    let st = Queue::open(&d).unwrap().status().unwrap();
    assert_eq!(st.leases.len(), 1);
    assert_eq!(st.leases[0].tenant, personal("alice/work"));
    assert_eq!(st.leases[0].owner_pid, 42);
    assert!(ended(&store, (data.path(), work), "s-1").unwrap());
    assert!(Queue::open(&d).unwrap().status().unwrap().leases[0].ended);
    assert!(!ended(&store, (data.path(), Some("/home/acme/.claude")), "s-1").unwrap());
}

#[test]
fn every_enrolled_profile_gets_a_client_started() {
    let data = tempfile::tempdir().unwrap();
    assert!(start_all(data.path(), Path::new("/nonexistent"), None).is_empty());
    let d = enroll_here(data.path(), Some("/home/acme/.claude-work"));
    std::fs::create_dir_all(data.path().join(SYNC).join("half-made")).unwrap();
    let got = start_all(data.path(), Path::new("/nonexistent/mono-sync"), None);
    assert_eq!(got.len(), 1, "only enrolled folders");
    assert_eq!(got[0].0, d);
    assert!(
        got[0].1.is_err(),
        "a missing binary is an error, not a panic"
    );
}
