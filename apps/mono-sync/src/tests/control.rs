#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mono_core::store::{Store, logkeys};
use mono_sync::client::{self, Endpoint};
use mono_sync::control::*;
use mono_sync::daemon::{self, Options};
use mono_sync::keys::testing::{ED, add, agent, keygen};
use mono_sync::proto::personal;
use time::OffsetDateTime;
use tokio::sync::oneshot;

use crate::server::{Config, Running, State, start};

const USER: &str = "alice/work";
const PASS: &str = "correct horse battery staple";

pub(crate) fn short_tempdir() -> tempfile::TempDir {
    tempfile::tempdir_in("/tmp").unwrap()
}

async fn up(data: &Path) -> Running {
    start(Config {
        data: data.to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: vec!["localhost".into()],
    })
    .await
    .unwrap()
}

async fn enrolled(r: &Running, data: &Path, root: &Path) -> PathBuf {
    let now = OffsetDateTime::now_utc();
    let code = crate::cli::new_code();
    State::open(data, now)
        .unwrap()
        .directory()
        .invite(&code, USER, None, now + time::Duration::hours(1))
        .unwrap();
    let ep = Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    };
    let store = Store::open(&root.join("monochrome.db")).unwrap();
    let actor = mono_core::store::shares::actor(store.conn()).unwrap();
    let id = client::enroll(&ep, &code, (&actor, "work")).await.unwrap();
    let profile = root.join("claude-config").display().to_string();
    let dir = mono_sync::local::dir(root, Some(&profile));
    daemon::save(&dir, &ep, &id, Some(&profile)).unwrap();
    dir
}

async fn ask<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.unwrap()
}

async fn running(dir: &Path) -> Keys {
    for _ in 0..200 {
        let d = dir.to_owned();
        if let Ok(k) = ask(move || keys(&d)).await {
            return k;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the client did not answer");
}

fn holds(root: &Path, needle: &[u8]) -> Vec<PathBuf> {
    let mut hits = Vec::new();
    let mut todo = vec![root.to_owned()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if std::fs::read(&p)
                .unwrap_or_default()
                .windows(needle.len())
                .any(|w| w == needle)
            {
                hits.push(p);
            }
        }
    }
    hits
}

#[tokio::test(flavor = "multi_thread")]
async fn a_passphrase_opens_the_log_key_in_the_client_only_and_lock_forgets_it() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let root = short_tempdir();
    let dir = enrolled(&r, data.path(), root.path()).await;
    let keys_dir = tempfile::tempdir().unwrap();
    let locked = keygen(keys_dir.path(), "id_locked", &ED, PASS);
    let ag = agent();
    let spare = tempfile::tempdir().unwrap();
    add(&ag, &keygen(spare.path(), "id_agent", &ED, ""));
    let opts = Options {
        tick: Duration::from_secs(3600),
        monochrome_db: Some(root.path().join("monochrome.db")),
        agent: None,
        ssh_dir: Some(keys_dir.path().to_owned()),
        path: crate::tests::git_path(),
        ..Options::default()
    };
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let client = daemon::run(&dir, &opts, async {
        let _ = stop_rx.await;
    });
    let body = async {
        let first = running(&dir).await;
        assert_eq!(
            std::fs::metadata(socket(&dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(first.keys.len(), 1);
        let k = first.keys[0].clone();
        assert_eq!(k.name, locked.display().to_string());
        assert!(k.passphrase && !k.unlocked && !k.agent && k.refused.is_none());
        let log = first.log.clone().unwrap();
        assert!(
            log.starts_with("locked: ") && log.contains("needs its passphrase"),
            "{log}"
        );
        let (d, fp) = (dir.clone(), k.fingerprint.clone());
        let wrong = ask(move || unlock_key(&d, &fp, Zeroizing::new("wrong".into()))).await;
        assert_eq!(wrong, Err(ControlError::WrongPassphrase(k.name.clone())));
        let (d, fp) = (dir.clone(), k.fingerprint.clone());
        let opened = ask(move || unlock_key(&d, &fp, Zeroizing::new(PASS.into())))
            .await
            .unwrap();
        assert!(opened.ready(), "{:?}", opened.log);
        assert!(opened.keys[0].unlocked);
        let store = Store::open(&root.path().join("monochrome.db")).unwrap();
        let wraps = logkeys::wraps(store.conn(), &personal(USER)).unwrap();
        assert_eq!(wraps.len(), 1);
        assert_eq!(wraps[0].fingerprint, k.fingerprint);
        assert!(
            holds(root.path(), PASS.as_bytes()).is_empty(),
            "the passphrase is written nowhere"
        );
        let d = dir.clone();
        let closed = ask(move || lock(&d)).await.unwrap();
        assert!(!closed.keys[0].unlocked);
        assert!(
            closed.log.as_deref().unwrap().starts_with("locked: "),
            "{:?}",
            closed.log
        );
        let (d, fp) = (dir.clone(), "SHA256:nothing".to_owned());
        let none = ask(move || unlock_key(&d, &fp, Zeroizing::new(PASS.into()))).await;
        assert_eq!(none, Err(ControlError::NoKey("SHA256:nothing".into())));
        stop_tx.send(()).unwrap();
    };
    let (done, ()) = tokio::join!(client, body);
    done.unwrap();
    assert!(!socket(&dir).exists());
    let d = dir.clone();
    assert_eq!(ask(move || keys(&d)).await, Err(ControlError::NotRunning));
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_in_the_agent_needs_no_passphrase_and_is_not_kept() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let root = short_tempdir();
    let dir = enrolled(&r, data.path(), root.path()).await;
    let ag = agent();
    let keys_dir = tempfile::tempdir().unwrap();
    add(&ag, &keygen(keys_dir.path(), "id_agent", &ED, ""));
    let opts = Options {
        tick: Duration::from_secs(3600),
        monochrome_db: Some(root.path().join("monochrome.db")),
        agent: Some(ag.socket.clone()),
        ssh_dir: None,
        path: crate::tests::git_path(),
        ..Options::default()
    };
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let client = daemon::run(&dir, &opts, async {
        let _ = stop_rx.await;
    });
    let body = async {
        let first = running(&dir).await;
        assert!(first.ready(), "{:?}", first.log);
        let k = first.keys[0].clone();
        assert!(k.agent && !k.passphrase && !k.unlocked);
        let (d, fp) = (dir.clone(), k.fingerprint.clone());
        let got = ask(move || unlock_key(&d, &fp, Zeroizing::new(PASS.into()))).await;
        assert_eq!(got, Err(ControlError::NotLocked("id_agent".into())));
        stop_tx.send(()).unwrap();
    };
    let (done, ()) = tokio::join!(client, body);
    done.unwrap();
    r.stop().await;
}
