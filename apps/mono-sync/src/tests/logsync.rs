#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use mono_core::domain::{Repo, RepoMeta, Session, SessionId};
use mono_core::redact::Redacted;
use mono_core::store::events::NewEvent;
use mono_core::store::{Store, events, logs, profiles, repos, sessions, shares};
use mono_git::run::Git;
use mono_sync::client::{self, Client, Endpoint};
use mono_sync::daemon::{self, Options};
use mono_sync::keys::testing::{ED, TestAgent, add, agent, keygen};
use mono_sync::logkey::{self, Ring, State, Who};
use mono_sync::logsync::*;
use mono_sync::proto::{self, personal};
use mono_sync::queue::Queue;
use time::OffsetDateTime;

use crate::server::{Config, Running, State as Server, start};

const TWO_TURNS: &str = include_str!("../../../../tests/fixtures/claude/two-turns.jsonl");
const TRANSCRIPT_FILE: &str =
    include_str!("../../../../tests/fixtures/claude/on-disk/session.jsonl");
const FIXTURE_CWD: &str = "/home/acme/project";
const USER: &str = "alice/work";
const CONVERSATION: &str = "id_0003";
const SECRET: &str = "AKIAABCDEFGHIJKLMNOP";

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_AUTHOR_NAME", "Acme Dev")
        .with_env("GIT_AUTHOR_EMAIL", "dev@example.com")
        .with_env("GIT_COMMITTER_NAME", "Acme Dev")
        .with_env("GIT_COMMITTER_EMAIL", "dev@example.com")
}

struct Dev {
    root: tempfile::TempDir,
    store: Store,
    repo: Repo,
    sync: PathBuf,
    config: PathBuf,
    client: Client,
}

impl Dev {
    fn db(&self) -> PathBuf {
        self.root.path().join("monochrome.db")
    }

    fn profile(&self) -> String {
        self.config.display().to_string()
    }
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

async fn dev(r: &Running, data: &Path) -> Dev {
    let root = crate::tests::control::short_tempdir();
    let work = root.path().join("widget");
    std::fs::create_dir_all(&work).unwrap();
    for argv in [
        &["init", "-q", "-b", "main"][..],
        &[
            "remote",
            "add",
            "origin",
            "git@git.example.org:acme/widget.git",
        ],
    ] {
        git()
            .raw(&work, argv, std::time::Duration::from_secs(10))
            .unwrap();
    }
    let config = root.path().join("claude-config");
    std::fs::create_dir_all(&config).unwrap();
    let store = Store::open(&root.path().join("monochrome.db")).unwrap();
    let repo = Repo {
        id: mono_core::domain::RepoId::new(),
        path: work,
        name: "widget".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let now = OffsetDateTime::now_utc();
    let code = crate::cli::new_code();
    Server::open(data, now)
        .unwrap()
        .directory()
        .invite(&code, USER, None, now + time::Duration::hours(1))
        .unwrap();
    let ep = Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    };
    let actor = shares::actor(store.conn()).unwrap();
    let id = client::enroll(&ep, &code, (&actor, "work")).await.unwrap();
    let profile = config.display().to_string();
    let sync = mono_sync::local::dir(root.path(), Some(&profile));
    daemon::save(&sync, &ep, &id, Some(&profile)).unwrap();
    Dev {
        client: Client::new(ep, &id).unwrap(),
        root,
        store,
        repo,
        sync,
        config,
    }
}

fn transcript_lines(cwd: &Path) -> Vec<String> {
    let user = "\"type\":\"user\"";
    TRANSCRIPT_FILE
        .lines()
        .map(|l| {
            let l = l.replace(FIXTURE_CWD, &cwd.display().to_string());
            if l.contains(user) {
                let planted = format!("\"text\":\"the key is {SECRET}\"");
                l.replacen("\"text\":\"text\"", &planted, 1)
            } else {
                l
            }
        })
        .collect()
}

fn session_with_log(a: &Dev) -> String {
    let s = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: OffsetDateTime::now_utc(),
        ended_at: None,
        transcript_path: PathBuf::new(),
    };
    let c = a.store.conn();
    sessions::insert(c, &s).unwrap();
    let origin = sessions::Origin {
        repo: a.repo.id,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(c, s.id, &origin).unwrap();
    profiles::set_session(c, s.id, Some(&a.profile())).unwrap();
    for (n, line) in TWO_TURNS.lines().enumerate() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let kind = match (v["type"].as_str(), v["subtype"].as_str()) {
            (Some(t), Some(sub)) => format!("{t}/{sub}"),
            (Some(t), None) => t.to_owned(),
            _ => "raw".into(),
        };
        let e = NewEvent {
            session: s.id,
            line: Some(u64::try_from(n).unwrap()),
            parent: None,
            kind,
            at: OffsetDateTime::now_utc(),
            body: Redacted::archive(line),
            request_id: None,
        };
        events::append(c, &e).unwrap();
    }
    let dir = a.config.join("projects").join(encode_dir(&a.repo.path));
    std::fs::create_dir_all(&dir).unwrap();
    let lines = transcript_lines(&a.repo.path);
    assert!(lines.iter().any(|l| l.contains(SECRET)), "a planted secret");
    std::fs::write(
        dir.join(format!("{CONVERSATION}.jsonl")),
        lines.join("\n") + "\n",
    )
    .unwrap();
    s.id.0.to_string()
}

fn opts(d: &Dev, agent: Option<&TestAgent>, keys: Option<&Path>) -> Options {
    Options {
        monochrome_db: Some(d.db()),
        agent: agent.map(|a| a.socket.clone()),
        ssh_dir: keys.map(Path::to_owned),
        path: crate::tests::git_path(),
        ..Options::default()
    }
}

async fn tick(d: &Dev, o: &Options) {
    let q = Queue::open(&d.sync).unwrap();
    daemon::tick(&d.client, &q, o).await.unwrap();
}

fn ring_of(d: &Dev, keys: &Path) -> Ring {
    let tenant = personal(USER);
    let who = Who {
        tenant: &tenant,
        user: USER,
    };
    let found = mono_sync::keys::discover(None, Some(keys));
    let none = |_: &mono_sync::keys::Found| None;
    match logkey::open(&d.store, &who, &found, &none, OffsetDateTime::now_utc())
        .unwrap()
        .state
    {
        State::Ready(r) => r,
        State::Locked(w) => panic!("locked: {w:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_log_travels_sealed_and_continues_on_my_other_device_once_released() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path()).await;
    let b = dev(&r, data.path()).await;
    let ag = agent();
    let keys = tempfile::tempdir().unwrap();
    add(&ag, &keygen(keys.path(), "id_ed25519", &ED, ""));
    let session = session_with_log(&a);
    let place = (a.root.path(), Some(a.profile()));
    assert!(
        mono_sync::local::live(
            &a.store,
            (place.0, place.1.as_deref()),
            &session,
            std::process::id()
        )
        .unwrap()
    );
    let a_opts = opts(&a, Some(&ag), None);
    tick(&a, &a_opts).await;
    tick(&a, &a_opts).await;
    let st = Queue::open(&a.sync).unwrap().status().unwrap();
    assert_eq!(st.log.as_deref(), Some("ready"));
    assert_eq!(st.queued, 0);
    let raw = a
        .client
        .pull(&proto::Pull {
            tenant: personal(USER),
            ..proto::Pull::default()
        })
        .await
        .unwrap();
    let logged: Vec<&proto::Row> = raw.rows.iter().filter(|r| r.kind == LOG_KIND).collect();
    assert!(logged.len() >= 2, "events and transcript");
    for row in &logged {
        assert!(
            !row.body.contains("queue-operation") && !row.body.contains("hook_started"),
            "sealed"
        );
        assert!(!row.body.contains(SECRET));
    }
    let b_opts = opts(&b, None, Some(keys.path()));
    tick(&b, &b_opts).await;
    let sealed = logs::of_session(b.store.conn(), &personal(USER), &session, TRANSCRIPT).unwrap();
    assert_eq!(sealed.len(), 1);
    assert!(
        !sealed[0].sealed.contains("parentUuid"),
        "kept sealed at rest"
    );
    assert_eq!(
        Queue::open(&b.sync)
            .unwrap()
            .status()
            .unwrap()
            .log
            .as_deref(),
        Some("ready")
    );
    let ring = ring_of(&b, keys.path());
    let tenant = personal(USER);
    let g = git();
    let here = Here {
        store: &b.store,
        git: &g,
        client: &b.client,
        tenant: &tenant,
        config: &b.config,
    };
    let live = continue_here(&here, Some(&ring), &[], &session).await;
    assert!(
        matches!(&live, Err(LogError::Refused(w)) if w.contains("is live on device")),
        "{live:?}"
    );
    assert!(mono_sync::local::ended(&a.store, (place.0, place.1.as_deref()), &session).unwrap());
    tick(&a, &a_opts).await;
    let done = continue_here(&here, Some(&ring), &[], &session)
        .await
        .unwrap();
    assert_eq!(done.conversation, CONVERSATION);
    assert_eq!(done.cwd, b.repo.path);
    assert_eq!(
        done.path,
        b.config
            .join("projects")
            .join(encode_dir(&b.repo.path))
            .join("id_0003.jsonl")
    );
    let text = std::fs::read_to_string(&done.path).unwrap();
    let want = TRANSCRIPT_FILE.lines().count();
    assert_eq!(text.lines().count(), want);
    assert_eq!(done.lines, want);
    let prompt: serde_json::Value = serde_json::from_str(text.lines().nth(2).unwrap()).unwrap();
    assert_eq!(prompt["type"], "user");
    assert_eq!(prompt["cwd"], b.repo.path.display().to_string());
    assert!(text.contains(&format!("\"cwd\":\"{}\"", b.repo.path.display())));
    assert!(!text.contains(&a.repo.path.display().to_string()));
    assert!(!text.contains(SECRET), "masked before sealing");
    assert_eq!(
        std::fs::metadata(&done.path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_new_lines_are_sealed_again_and_a_device_without_a_key_is_locked() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path()).await;
    let c = dev(&r, data.path()).await;
    let ag = agent();
    let keys = tempfile::tempdir().unwrap();
    add(&ag, &keygen(keys.path(), "id_ed25519", &ED, ""));
    let session = session_with_log(&a);
    let a_opts = opts(&a, Some(&ag), None);
    tick(&a, &a_opts).await;
    let logged = |d: &Dev| {
        shares::shared(d.store.conn())
            .unwrap()
            .iter()
            .filter(|s| s.item_kind == LOG_KIND)
            .count()
    };
    let first = logged(&a);
    tick(&a, &a_opts).await;
    assert_eq!(logged(&a), first, "nothing new, nothing sealed");
    let file = a
        .config
        .join("projects")
        .join(encode_dir(&a.repo.path))
        .join(format!("{CONVERSATION}.jsonl"));
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str(&transcript_lines(&a.repo.path)[0]);
    text.push('\n');
    std::fs::write(&file, text).unwrap();
    tick(&a, &a_opts).await;
    assert_eq!(logged(&a), first + 1, "one more transcript part");
    let sent = logs::sent(a.store.conn(), &session, TRANSCRIPT).unwrap();
    let want = u64::try_from(TRANSCRIPT_FILE.lines().count()).unwrap() + 1;
    assert_eq!((sent.lines, sent.seq), (want, 2));
    let lonely = tempfile::tempdir().unwrap();
    keygen(
        lonely.path(),
        "id_ecdsa",
        &mono_sync::keys::testing::ECDSA,
        "",
    );
    tick(&c, &opts(&c, None, Some(lonely.path()))).await;
    let st = Queue::open(&c.sync).unwrap().status().unwrap();
    let log = st.log.unwrap();
    assert!(
        log.starts_with("locked: ") && log.contains("id_ecdsa"),
        "{log}"
    );
    let tenant = personal(USER);
    let g = git();
    let here = Here {
        store: &c.store,
        git: &g,
        client: &c.client,
        tenant: &tenant,
        config: &c.config,
    };
    let why = vec![logkey::Why {
        name: "id_ecdsa".into(),
        fingerprint: String::new(),
        reason: "an ECDSA signature is randomised".into(),
    }];
    let got = continue_here(&here, None, &why, &session).await;
    assert!(
        matches!(&got, Err(LogError::Locked(w)) if w.len() == 1),
        "{got:?}"
    );
    let said = got.unwrap_err().to_string();
    assert!(said.contains("locked: id_ecdsa: an ECDSA"), "{said}");
    r.stop().await;
}

fn opts_home(d: &Dev, agent: Option<&TestAgent>, keys: Option<&Path>) -> Options {
    Options {
        home: Some(d.root.path().display().to_string()),
        ..opts(d, agent, keys)
    }
}

fn run_here(d: &Dev, session: &str, home: &Path) {
    let id = SessionId(session.parse().unwrap());
    let c = d.store.conn();
    if sessions::get(c, id).unwrap().is_none() {
        sessions::insert(
            c,
            &Session {
                id,
                workstream: None,
                harness: "claude".into(),
                model: "m".into(),
                started_at: OffsetDateTime::now_utc(),
                ended_at: None,
                transcript_path: PathBuf::new(),
            },
        )
        .unwrap();
        let origin = sessions::Origin {
            repo: d.repo.id,
            branch: None,
            title: "t".into(),
            profile: None,
        };
        sessions::set_origin(c, id, &origin).unwrap();
        profiles::set_session(c, id, Some(&d.profile())).unwrap();
    }
    let init = TWO_TURNS
        .lines()
        .find(|l| l.contains("\"subtype\":\"init\""))
        .unwrap()
        .replace(FIXTURE_CWD, &home.display().to_string());
    let next = events::after(c, id, None).unwrap().len();
    events::append(
        c,
        &NewEvent {
            session: id,
            line: Some(u64::try_from(next).unwrap()),
            parent: None,
            kind: "system/init".into(),
            at: OffsetDateTime::now_utc(),
            body: Redacted::archive(&init),
            request_id: None,
        },
    )
    .unwrap();
}

fn here<'a>(d: &'a Dev, g: &'a Git, tenant: &'a str) -> Here<'a> {
    Here {
        store: &d.store,
        git: g,
        client: &d.client,
        tenant,
        config: &d.config,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_continued_on_b_and_back_on_a_keeps_every_line_with_the_local_cwd() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path()).await;
    let b = dev(&r, data.path()).await;
    let keys = tempfile::tempdir().unwrap();
    keygen(keys.path(), "id_ed25519", &ED, "");
    let session = session_with_log(&a);
    let a_opts = opts_home(&a, None, Some(keys.path()));
    let b_opts = opts_home(&b, None, Some(keys.path()));
    tick(&a, &a_opts).await;
    tick(&a, &a_opts).await;
    tick(&b, &b_opts).await;
    let tenant = personal(USER);
    let g = git();
    let on_b = continue_here(
        &here(&b, &g, &tenant),
        Some(&ring_of(&b, keys.path())),
        &[],
        &session,
    )
    .await
    .unwrap();
    let text = std::fs::read_to_string(&on_b.path).unwrap();
    let local = format!("\"cwd\":\"{}\"", b.repo.path.display());
    assert!(text.contains(&local), "the cwd is B's project: {text}");
    assert!(!text.contains("\"cwd\":\"~/"), "no masked cwd is left");
    let mut grown = text.clone();
    grown.push_str(&transcript_lines(&b.repo.path)[2]);
    grown.push('\n');
    std::fs::write(&on_b.path, grown).unwrap();
    run_here(&b, &session, &b.repo.path);
    tick(&b, &b_opts).await;
    tick(&b, &b_opts).await;
    let parts = |d: &Dev| {
        shares::shared(d.store.conn())
            .unwrap()
            .into_iter()
            .filter(|s| s.item_kind == LOG_KIND && s.item_key.contains(TRANSCRIPT))
            .map(|s| s.item_key)
            .collect::<Vec<_>>()
    };
    let from_b = parts(&b);
    assert_eq!(from_b.len(), 1, "only B's new line is sealed: {from_b:?}");
    assert!(
        !parts(&a).contains(&from_b[0]),
        "B's part has its own number"
    );
    tick(&a, &a_opts).await;
    let back = continue_here(
        &here(&a, &g, &tenant),
        Some(&ring_of(&a, keys.path())),
        &[],
        &session,
    )
    .await
    .unwrap();
    let text = std::fs::read_to_string(&back.path).unwrap();
    let want = TRANSCRIPT_FILE.lines().count() + 1;
    assert_eq!(text.lines().count(), want, "A's lines and B's line");
    assert_eq!(back.lines, want);
    let last: serde_json::Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(last["cwd"], a.repo.path.display().to_string());
    assert!(!text.contains(&b.repo.path.display().to_string()));
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_here_through_the_client_restores_the_log_and_makes_a_local_session_row() {
    use mono_sync::control::{self, ControlError, Zeroizing};
    const PASS: &str = "correct horse";
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path()).await;
    let b = dev(&r, data.path()).await;
    let keys = tempfile::tempdir().unwrap();
    let locked = keygen(keys.path(), "id_locked", &ED, PASS);
    let session = session_with_log(&a);
    let sid = SessionId(session.parse().unwrap());
    let title = format!("fix {}/widget/login.rs", a.root.path().display());
    let origin = sessions::Origin {
        repo: a.repo.id,
        branch: Some("main".into()),
        title,
        profile: None,
    };
    sessions::set_origin(a.store.conn(), sid, &origin).unwrap();
    let g = git();
    let project = mono_sync::share::project_of(&g, &a.repo.path);
    let (pa, pb) = place_a(&a);
    assert!(
        mono_sync::local::live(&a.store, (pa, pb.as_deref()), &session, std::process::id())
            .unwrap()
    );
    let key = mono_sync::keys::discover(None, Some(keys.path()))
        .into_iter()
        .find(|k| k.name == locked.display().to_string())
        .unwrap();
    let mut a_keys = logkey::Unlocked::default();
    a_keys.keep(
        &key.fingerprint,
        logkey::unlock(USER, &key, &Zeroizing::new(PASS.into())).unwrap(),
    );
    let a_opts = opts_home(&a, None, Some(keys.path()));
    let a_q = Queue::open(&a.sync).unwrap();
    for _ in 0..2 {
        daemon::tick_unlocked(&a.client, &a_q, &a_opts, &a_keys)
            .await
            .unwrap();
    }
    let b_opts = Options {
        tick: std::time::Duration::from_millis(100),
        ..opts_home(&b, None, Some(keys.path()))
    };
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let client = daemon::run(&b.sync, &b_opts, async {
        let _ = stop_rx.await;
    });
    let dir = b.sync.clone();
    let ask = move |f: fn(&Path, &str) -> Result<control::Continued, ControlError>, s: String| {
        let d = dir.clone();
        tokio::task::spawn_blocking(move || f(&d, &s))
    };
    let places = |d: PathBuf| tokio::task::spawn_blocking(move || control::places_here(&d));
    let body = async {
        for _ in 0..200 {
            if !shares::remote_sessions(b.store.conn()).unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let shut = places(b.sync.clone()).await.unwrap();
        assert!(
            matches!(&shut, Err(ControlError::Locked(w)) if w.contains("needs its passphrase")),
            "{shut:?}"
        );
        let on_server = a
            .client
            .pull(&proto::Pull {
                tenant: personal(USER),
                ..proto::Pull::default()
            })
            .await
            .unwrap()
            .rows;
        assert!(on_server.iter().any(|r| r.body.contains("/place/")));
        for r in &on_server {
            for plain in ["login.rs", "fix ", "branch", project.as_str()] {
                assert!(!r.body.contains(plain), "{plain} in clear: {}", r.body);
            }
        }
        let live = ask(control::continue_here, session.clone()).await.unwrap();
        assert!(
            matches!(&live, Err(ControlError::Live { device, .. }) if !device.is_empty()),
            "{live:?}"
        );
        let (pa, pb) = place_a(&a);
        assert!(mono_sync::local::ended(&a.store, (pa, pb.as_deref()), &session).unwrap());
        daemon::tick_unlocked(&a.client, &a_q, &a_opts, &a_keys)
            .await
            .unwrap();
        let shut = ask(control::continue_here, session.clone()).await.unwrap();
        assert!(
            matches!(&shut, Err(ControlError::Locked(w)) if w.contains("needs its passphrase")),
            "{shut:?}"
        );
        let d = b.sync.clone();
        let fp = key.fingerprint.clone();
        let opened = tokio::task::spawn_blocking(move || {
            control::unlock_key(&d, &fp, Zeroizing::new(PASS.into()))
        })
        .await
        .unwrap()
        .unwrap();
        assert!(opened.ready());
        let seen = places(b.sync.clone()).await.unwrap().unwrap();
        let place = &seen.iter().find(|(s, _)| *s == session).unwrap().1;
        assert_eq!(place.title.as_deref(), Some("fix ~/widget/login.rs"));
        assert_eq!(place.branch.as_deref(), Some("main"));
        assert_eq!(place.project.as_deref(), Some(project.as_str()));
        repos::delete(b.store.conn(), b.repo.id).unwrap();
        let away = ask(control::continue_here, session.clone()).await.unwrap();
        assert!(
            matches!(&away, Err(ControlError::Refused(w)) if w.contains("is not on this device")),
            "{away:?}"
        );
        repos::insert(b.store.conn(), &b.repo).unwrap();
        let got = ask(control::continue_here, session.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got.session, session);
        assert_eq!(got.conversation, CONVERSATION);
        assert_eq!(got.cwd, b.repo.path);
        assert_eq!(got.repo, b.repo.id.0.to_string());
        assert_eq!(got.title.as_deref(), Some("fix ~/widget/login.rs"));
        assert_eq!(got.branch.as_deref(), Some("main"));
        assert_eq!(got.model, "claude-haiku-5-5");
        assert_eq!(got.lines, TRANSCRIPT_FILE.lines().count());
        assert_eq!(
            got.transcript,
            b.config
                .join("projects")
                .join(encode_dir(&b.repo.path))
                .join(format!("{CONVERSATION}.jsonl"))
        );
        let text = std::fs::read_to_string(&got.transcript).unwrap();
        assert!(text.contains(&format!("\"cwd\":\"{}\"", b.repo.path.display())));
        let row = sessions::get(b.store.conn(), sid).unwrap().unwrap();
        assert_eq!(
            row.transcript_path,
            mono_core::store::sessions::transcript_path(b.root.path(), sid)
        );
        assert_eq!(row.harness, "claude");
        assert_eq!(
            profiles::of_session(b.store.conn(), sid)
                .unwrap()
                .as_deref(),
            Some(b.profile().as_str())
        );
        assert_eq!(
            sessions::repo_of(b.store.conn(), sid).unwrap(),
            Some(b.repo.id)
        );
        let again = ask(control::continue_here, session.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again.lines, got.lines, "a second continue changes nothing");
        stop_tx.send(()).unwrap();
    };
    let (done, ()) = tokio::join!(client, body);
    done.unwrap();
    r.stop().await;
}

fn place_a(a: &Dev) -> (&Path, Option<String>) {
    (a.root.path(), Some(a.profile()))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_lost_the_lease_keeps_its_new_log_parts_and_the_server_gets_none() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path()).await;
    let b = dev(&r, data.path()).await;
    let keys = tempfile::tempdir().unwrap();
    keygen(keys.path(), "id_ed25519", &ED, "");
    let session = session_with_log(&a);
    let (pa, pb) = place_a(&a);
    assert!(
        mono_sync::local::live(&a.store, (pa, pb.as_deref()), &session, std::process::id())
            .unwrap()
    );
    let a_short = Options {
        ttl_secs: 1,
        ..opts(&a, None, Some(keys.path()))
    };
    tick(&a, &a_short).await;
    tick(&a, &a_short).await;
    let a_q = Queue::open(&a.sync).unwrap();
    assert_eq!(a_q.status().unwrap().leases[0].fencing, Some(1));
    tokio::time::sleep(std::time::Duration::from_millis(1300)).await;
    let b_opts = opts(&b, None, Some(keys.path()));
    tick(&b, &b_opts).await;
    let tenant = personal(USER);
    let g = git();
    continue_here(
        &here(&b, &g, &tenant),
        Some(&ring_of(&b, keys.path())),
        &[],
        &session,
    )
    .await
    .unwrap();
    let (rb, pb2) = (b.root.path(), Some(b.profile()));
    assert!(
        mono_sync::local::live(&b.store, (rb, pb2.as_deref()), &session, std::process::id())
            .unwrap()
    );
    tick(&b, &b_opts).await;
    let b_q = Queue::open(&b.sync).unwrap();
    assert_eq!(b_q.status().unwrap().leases[0].fencing, Some(2));
    let from_a = |rows: &[proto::Row]| {
        rows.iter()
            .filter(|r| r.kind == LOG_KIND && r.actor == a_actor(&a))
            .count()
    };
    let all = |d: &Dev| {
        let c = d.client.clone();
        async move {
            c.pull(&proto::Pull {
                tenant: personal(USER),
                ..proto::Pull::default()
            })
            .await
            .unwrap()
            .rows
        }
    };
    let before = from_a(&all(&a).await);
    let file = a
        .config
        .join("projects")
        .join(encode_dir(&a.repo.path))
        .join(format!("{CONVERSATION}.jsonl"));
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str(&transcript_lines(&a.repo.path)[2]);
    text.push('\n');
    std::fs::write(&file, text).unwrap();
    let a_opts = opts(&a, None, Some(keys.path()));
    tick(&a, &a_opts).await;
    tick(&a, &a_opts).await;
    assert_eq!(
        from_a(&all(&a).await),
        before,
        "the stale writer's new part never reaches the server"
    );
    let st = a_q.status().unwrap();
    assert!(st.queued >= 1, "kept on A, not lost");
    let problem = st.leases[0].problem.clone().unwrap_or_default();
    assert!(problem.contains("stale"), "{problem}");
    assert!(mono_sync::local::ended(&b.store, (rb, pb2.as_deref()), &session).unwrap());
    tick(&b, &b_opts).await;
    assert!(b_q.status().unwrap().leases.is_empty(), "B released");
    tick(&a, &a_opts).await;
    tick(&a, &a_opts).await;
    let st = a_q.status().unwrap();
    assert_eq!(st.leases[0].fencing, None, "A does not take the lease back");
    assert!(st.queued >= 1, "still kept on A, read-only");
    assert_eq!(
        from_a(&all(&a).await),
        before,
        "nothing from A after B ended"
    );
    let a_run = Options {
        tick: std::time::Duration::from_millis(100),
        ..opts(&a, None, Some(keys.path()))
    };
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let client = daemon::run(&a.sync, &a_run, async {
        let _ = stop_rx.await;
    });
    let body = async {
        let d = a.sync.clone();
        let s2 = session.clone();
        let back = tokio::task::spawn_blocking(move || mono_sync::control::continue_here(&d, &s2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(back.session, session);
        let left = Queue::open(&a.sync).unwrap().status().unwrap().queued;
        assert_eq!(left, 0, "the divergent parts are dropped by Continue here");
        let (pa, pb) = place_a(&a);
        assert!(
            mono_sync::local::live(&a.store, (pa, pb.as_deref()), &session, std::process::id())
                .unwrap()
        );
        for _ in 0..100 {
            let st = Queue::open(&a.sync).unwrap().status().unwrap();
            if st.leases.first().and_then(|l| l.fencing).is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let st = Queue::open(&a.sync).unwrap().status().unwrap();
        assert_eq!(
            st.leases[0].fencing,
            Some(3),
            "an explicit continue takes it again"
        );
        assert_eq!(
            from_a(&all(&a).await),
            before,
            "the dropped parts never left"
        );
        stop_tx.send(()).unwrap();
    };
    let (done, ()) = tokio::join!(client, body);
    done.unwrap();
    r.stop().await;
}

fn a_actor(d: &Dev) -> String {
    shares::actor(d.store.conn()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_that_is_not_an_id_names_no_file() {
    assert!(conversation_id("0b6f3c1e-9a7d-4a51-8c3e-2f1d6b7a9e10"));
    assert!(conversation_id(CONVERSATION));
    for bad in [
        "",
        "../../.ssh/authorized_keys",
        "/etc/passwd",
        "a/b",
        "..",
        "x.y",
    ] {
        assert!(!conversation_id(bad), "{bad}");
    }
    assert_eq!(claude_transcript(Path::new("/"), "../etc/passwd"), None);
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let b = dev(&r, data.path()).await;
    let keys = tempfile::tempdir().unwrap();
    keygen(keys.path(), "id_ed25519", &ED, "");
    let ring = ring_of(&b, keys.path());
    let tenant = personal(USER);
    let session = SessionId::new().0.to_string();
    let c = serde_json::json!({
        "session": session,
        "part": TRANSCRIPT,
        "seq": 0,
        "project": "p",
        "cwd": "",
        "cwd_masked": "",
        "conversation": "../../../escaped",
        "lines": ["{}"],
    });
    let plain = serde_json::to_vec(&c).unwrap();
    let sealed = ring.seal(&aad(&tenant, &session, TRANSCRIPT, 0), &plain);
    let id = format!("{session}/{TRANSCRIPT}/0");
    assert!(take_in(&b.store, &tenant, &id, &sealed, None).unwrap());
    let g = git();
    let here = Here {
        store: &b.store,
        git: &g,
        client: &b.client,
        tenant: &tenant,
        config: &b.config,
    };
    let got = continue_here(&here, Some(&ring), &[], &session).await;
    assert!(
        matches!(&got, Err(LogError::Refused(w)) if w.contains("not an id")),
        "{got:?}"
    );
    assert!(!b.root.path().join("escaped.jsonl").exists());
    r.stop().await;
}
