use super::*;
use mono_agents::vault::KeyringError;
use zeroize::Zeroizing;

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_store_that_matches_the_migrations_has_no_drift_and_a_stray_table_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mono.db");
    let store = Store::open(&path).unwrap();
    assert!(store_drift(&store).is_empty());
    store
        .conn()
        .execute_batch("CREATE TABLE stray (x)")
        .unwrap();
    assert_eq!(store_drift(&store), ["stray: not in the migrations"]);
}

#[test]
fn quick_sends_its_words_to_the_running_app() {
    let Ok(Command::Call(c)) = parse(args(&["quick", "are", "proxies", "up?"])) else {
        panic!("not a call");
    };
    assert_eq!(c.method, "app.quick");
    assert_eq!(c.params, json!({"text": "are proxies up?"}));
    let Ok(Command::Call(bare)) = parse(args(&["quick"])) else {
        panic!("not a call");
    };
    assert_eq!(bare.params, json!({"text": ""}));
}

#[test]
fn tool_wrappers_parse_their_pairs_or_print_the_helper_usage() {
    let id = "0192f0a0-0000-7000-8000-000000000000";
    let exec = [
        "tool-exec",
        "--session",
        id,
        "--env",
        "T=k8s",
        "--",
        "/usr/bin/acme",
    ];
    let Ok(Command::ToolExec(w)) = parse(args(&exec)) else {
        panic!("not a tool-exec");
    };
    assert_eq!((w.pairs.len(), w.argv.len()), (1, 1));
    let headers = [
        "tool-headers",
        "--session",
        id,
        "--header",
        "Authorization=zbx",
    ];
    assert!(matches!(parse(args(&headers)), Ok(Command::ToolHeaders(_))));
    for bad in [&["tool-exec"][..], &["tool-headers", "--session", "acme"]] {
        assert_eq!(parse(args(bad)), Err(HELPER_USAGE.into()), "{bad:?}");
    }
}

#[test]
fn paths_open_the_app_and_subcommand_words_are_reserved() {
    assert_eq!(parse(args(&[])), Ok(Command::App(vec![])));
    assert_eq!(
        parse(args(&["/src/acme", "rel"])),
        Ok(Command::App(vec!["/src/acme".into(), "rel".into()]))
    );
    for word in ["secret", "skill"] {
        assert_eq!(
            parse(args(&[word, "x"])),
            Ok(Command::Pending(word)),
            "{word}"
        );
    }
    assert_eq!(parse(args(&["mcp"])), Ok(Command::Mcp(None)));
    assert_eq!(parse(args(&["mcp", "x"])), Err(USAGE.into()));
    let id = "0192f0a0-0000-7000-8000-000000000000";
    assert_eq!(
        parse(args(&["mcp", "--session", id])),
        Ok(Command::Mcp(Some(id.into())))
    );
    let bad = parse(args(&["mcp", "--session", "acme"]));
    assert_eq!(bad, Err(USAGE.into()));
    for word in CALLS {
        assert_eq!(parse(args(&[word, "x"])), Err(USAGE.into()), "{word}");
        assert_eq!(parse(args(&[word])), Err(USAGE.into()), "{word}");
    }
    assert_eq!(
        parse(args(&["./task"])),
        Ok(Command::App(vec!["./task".into()])),
        "a directory named like a subcommand is spelled as a path"
    );
    assert_eq!(
        parse(args(&["--help"])),
        Err("unknown option: --help".into())
    );
    assert_eq!(
        parse(args(&["help"])),
        Err(USAGE.into()),
        "help prints the usage and never opens a second app"
    );
}

#[test]
fn cli_calls_name_their_method_params_and_printer() {
    let call = |a: &[&str]| match parse(args(a)) {
        Ok(Command::Call(c)) => (c.method, c.params, c.show),
        other => panic!("{a:?}: {other:?}"),
    };
    assert_eq!(
        call(&["task", "list"]),
        ("task.list", json!({}), Show::Tasks)
    );
    assert_eq!(
        call(&["task", "get", "abc"]),
        ("task.get", json!({"id": "abc"}), Show::Task)
    );
    assert_eq!(
        call(&["infra", "find", "prod", "db"]),
        ("infra.find", json!({"query": "prod db"}), Show::Nodes)
    );
    assert_eq!(
        call(&["git", "state", "."]),
        ("git.state", json!({"repo": "."}), Show::Json)
    );
    assert_eq!(parse(args(&["task", "get"])), Err(USAGE.into()));
    assert_eq!(parse(args(&["task", "list", "x"])), Err(USAGE.into()));
}

#[test]
fn a_repo_path_becomes_absolute_and_an_id_stays() {
    let state = |repo: &str| Call {
        method: "git.state",
        params: json!({"repo": repo}),
        show: Show::Json,
    };
    let dir = tempfile::tempdir().unwrap();
    let canonical = dir.path().canonicalize().unwrap();
    let inside = dir.path().join(".");
    let got = resolve(state(inside.to_str().unwrap()));
    assert_eq!(got.params["repo"], json!(canonical.to_str().unwrap()));
    let id = "0192f0a0-0000-7000-8000-000000000000";
    assert_eq!(resolve(state(id)).params["repo"], json!(id));
    let other = Call {
        method: "task.get",
        params: json!({"id": "."}),
        show: Show::Task,
    };
    assert_eq!(resolve(other).params["id"], json!("."), "only git.state");
}

#[test]
fn results_render_as_rows_or_json() {
    let tasks = json!([{"id": "t1", "stage": "doing", "title": "Root"}]);
    assert_eq!(render(Show::Tasks, &tasks).unwrap(), "t1  doing  Root");
    assert_eq!(render(Show::Tasks, &json!([])).unwrap(), "");
    let nodes = json!([
        {"id": "n1", "kind": "host", "name": "db", "location": "db.example.com"},
        {"id": "n2", "kind": "domain", "name": "web", "location": 3},
    ]);
    assert_eq!(
        render(Show::Nodes, &nodes).unwrap(),
        "n1  host  db  db.example.com\nn2  domain  web  3"
    );
    assert_eq!(render(Show::Task, &Value::Null), Err("no such task".into()));
    assert_eq!(
        render(Show::Json, &json!({"a": 1})).unwrap(),
        "{\n  \"a\": 1\n}"
    );
}

#[test]
fn the_socket_lives_in_an_absolute_runtime_dir() {
    assert_eq!(
        socket_path(Some("/run/user/1000".into())),
        Ok(PathBuf::from("/run/user/1000/monochrome.sock"))
    );
    assert!(socket_path(Some("run".into())).is_err());
    assert!(socket_path(None).is_err());
}

#[test]
fn the_cli_talks_to_a_running_app_and_fails_in_one_line_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("monochrome.sock");
    let list = Call {
        method: "task.list",
        params: json!({}),
        show: Show::Tasks,
    };
    let err = run_call(&socket, &list).unwrap_err();
    assert!(err.starts_with("monochrome is not running"), "{err}");
    assert!(!err.contains('\n'));
    let git = Git::new(PathBuf::from("/bin/false"));
    let bus = Bus::new();
    let rpc = start_rpc(
        socket.clone(),
        Some(dir.path().join("m.db")),
        git,
        bus.clone(),
        Services::default(),
    )
    .unwrap();
    assert_eq!(run_call(&socket, &list), Ok(String::new()));
    let get = Call {
        method: "task.get",
        params: json!({"id": "0192f0a0-0000-7000-8000-000000000000"}),
        show: Show::Task,
    };
    assert_eq!(run_call(&socket, &get), Err("no such task".into()));
    drop(rpc);
    assert!(!socket.exists(), "the socket goes with the app");
    let no_db = start_rpc(
        socket,
        None,
        Git::new(PathBuf::from("/bin/false")),
        bus,
        Services::default(),
    );
    assert!(no_db.is_err());
}

#[tokio::test]
#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
async fn mcp_refuses_to_start_when_the_app_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let err = run_mcp(dir.path().join("monochrome.sock"), None, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not running"), "{err}");
}

#[derive(Default)]
struct MemKeyring {
    entries: Mutex<std::collections::HashMap<String, String>>,
    garbage: bool,
}

impl Keyring for MemKeyring {
    fn read(&self, user: &str) -> Result<Option<Zeroizing<String>>, KeyringError> {
        if self.garbage {
            return Ok(Some(Zeroizing::new("not-a-key".into())));
        }
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(user)
            .cloned()
            .map(Zeroizing::new))
    }
    fn write(&self, user: &str, secret: &str) -> Result<(), KeyringError> {
        self.entries
            .lock()
            .unwrap()
            .insert(user.into(), secret.into());
        Ok(())
    }
}

const WAIT: Duration = Duration::from_secs(10);

fn install_vault(
    db: Option<PathBuf>,
    keyring: Box<dyn Keyring>,
    wait: Duration,
    slot: &VaultSlot,
) -> Result<(), String> {
    lazy_vault(db, keyring, wait, slot)
        .open()
        .map(drop)
        .map_err(|e| e.to_string())
}

struct Counting {
    inner: MemKeyring,
    reads: Arc<std::sync::atomic::AtomicUsize>,
}

impl Keyring for Counting {
    fn read(&self, user: &str) -> Result<Option<Zeroizing<String>>, KeyringError> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.read(user)
    }
    fn write(&self, user: &str, secret: &str) -> Result<(), KeyringError> {
        self.inner.write(user, secret)
    }
}

#[test]
fn boot_wiring_reads_no_keyring_and_the_first_need_reads_it_once() {
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data").join("m.db");
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let keyring = Box::new(Counting {
        inner: MemKeyring::default(),
        reads: reads.clone(),
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let slot = VaultSlot::default();
    let vault = lazy_vault(Some(db.clone()), keyring, WAIT, &slot);
    let config = broker_config(&Launch::default());
    let broker = Broker::new(vault.clone(), Arc::new(broker::DenySink), config);
    let resolve: Arc<Resolve> = Arc::new(|_| Err("no settings".into()));
    let hub = Hub::new(rt.handle().clone(), None, resolve).with_vault(vault);
    let gate = Gatekeeper::new(None).with_proxy(Arc::new(hub));
    assert!(format!("{broker:?}").contains("vault_open: false"));
    assert_eq!(
        reads.load(Ordering::SeqCst),
        0,
        "boot never reads the keyring"
    );
    assert!(!db.with_file_name("secrets.vault").exists());
    assert!(gate.vault().is_some(), "the first need opens the vault");
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert!(gate.open_vault().is_ok());
    assert!(format!("{broker:?}").contains("vault_open: true"));
    assert_eq!(reads.load(Ordering::SeqCst), 1, "later needs use the cache");
    assert!(slot.get().is_some());
}

struct Shared(Arc<MemKeyring>);

impl Keyring for Shared {
    fn read(&self, user: &str) -> Result<Option<Zeroizing<String>>, KeyringError> {
        self.0.read(user)
    }
    fn write(&self, user: &str, secret: &str) -> Result<(), KeyringError> {
        self.0.write(user, secret)
    }
}

#[test]
fn a_secret_read_before_anything_opened_the_vault_opens_it_and_finds_the_value() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data").join("m.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let keyring = Arc::new(MemKeyring::default());
    let store = Store::open(&db).unwrap();
    secrets::set_value(store.conn(), "linear.token", "tok-acme").unwrap();
    let first = VaultSlot::default();
    install_vault(
        Some(db.clone()),
        Box::new(Shared(keyring.clone())),
        WAIT,
        &first,
    )
    .unwrap();
    assert!(
        secrets::plain_names(store.conn()).unwrap().is_empty(),
        "moved into the vault"
    );
    assert!(secrets::remove_source(&db), "the app quits");
    let slot = VaultSlot::default();
    let _vault = lazy_vault(Some(db.clone()), Box::new(Shared(keyring)), WAIT, &slot);
    assert!(slot.get().is_none(), "boot opens nothing");
    let again = Store::open(&db).unwrap();
    let read = secrets::value(again.conn(), "linear.token").unwrap();
    assert_eq!(read.as_deref(), Some("tok-acme"));
    assert!(slot.get().is_some(), "the read opened the vault");
    secrets::remove_source(&db);
}

fn garbage() -> Box<dyn Keyring> {
    Box::new(MemKeyring {
        garbage: true,
        ..MemKeyring::default()
    })
}

struct Blocking(Mutex<std::sync::mpsc::Receiver<()>>);

impl Keyring for Blocking {
    fn read(&self, _: &str) -> Result<Option<Zeroizing<String>>, KeyringError> {
        let _ = self.0.lock().unwrap().recv();
        Ok(None)
    }
    fn write(&self, _: &str, _: &str) -> Result<(), KeyringError> {
        Ok(())
    }
}

#[test]
fn a_keyring_that_does_not_answer_lets_boot_go_on_and_installs_later() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    {
        let s = Store::open(&db).unwrap();
        secrets::set_value(s.conn(), "linear.token", "tok-late-value").unwrap();
    }
    let (release, held) = std::sync::mpsc::channel();
    let keyring = Box::new(Blocking(Mutex::new(held)));
    let started = std::time::Instant::now();
    let slot = VaultSlot::default();
    let wait = Duration::from_millis(50);
    let err = install_vault(Some(db.clone()), keyring, wait, &slot).unwrap_err();
    assert_eq!(err, "vault: keyring did not answer in time");
    assert!(started.elapsed() < Duration::from_secs(2));
    let s = Store::open(&db).unwrap();
    let plain = secrets::value(s.conn(), "linear.token").unwrap();
    assert_eq!(plain.as_deref(), Some("tok-late-value"));

    secrets::set_value(s.conn(), "linear.token", "tok-newer-value").unwrap();
    release.send(()).unwrap();
    let deadline = std::time::Instant::now() + WAIT;
    while !secrets::plain_names(s.conn()).unwrap().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "late install never ran"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    while !db.with_file_name("secrets.vault").exists() {
        assert!(std::time::Instant::now() < deadline, "no vault file");
        std::thread::sleep(Duration::from_millis(10));
    }
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        let got = secrets::value(s.conn(), "linear.token").unwrap();
        if secrets::plain_names(s.conn()).unwrap().is_empty() && got.is_some() {
            assert_eq!(got.as_deref(), Some("tok-newer-value"));
            break;
        }
        assert!(std::time::Instant::now() < deadline, "never installed");
        std::thread::sleep(Duration::from_millis(10));
    }
    while slot.get().is_none() {
        assert!(std::time::Instant::now() < deadline, "slot never filled");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(secrets::remove_source(&db));
}

#[test]
fn boot_installs_the_vault_and_moves_plain_secrets_in() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data").join("m.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    {
        let s = Store::open(&db).unwrap();
        secrets::set_value(s.conn(), "linear.token", "tok-boot-value").unwrap();
    }
    let slot = VaultSlot::default();
    install_vault(
        Some(db.clone()),
        Box::new(MemKeyring::default()),
        WAIT,
        &slot,
    )
    .unwrap();
    assert!(slot.get().is_some(), "the broker sees the vault");
    let s = Store::open(&db).unwrap();
    assert!(secrets::plain_names(s.conn()).unwrap().is_empty());
    let got = secrets::value(s.conn(), "linear.token").unwrap();
    assert_eq!(got.as_deref(), Some("tok-boot-value"));
    assert!(db.with_file_name("secrets.vault").exists());
    assert!(secrets::remove_source(&db));
}

#[test]
fn a_failed_install_names_its_step_and_leaves_the_plain_table() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    {
        let s = Store::open(&db).unwrap();
        secrets::set_value(s.conn(), "linear.token", "tok-plain-value").unwrap();
    }
    let slot = VaultSlot::default();
    let err = install_vault(Some(db.clone()), garbage(), WAIT, &slot).unwrap_err();
    assert!(slot.get().is_none());
    assert!(err.starts_with("vault open: keyring"), "{err}");
    assert!(!err.contains("tok-plain-value") && !err.contains("not-a-key"));
    let s = Store::open(&db).unwrap();
    let got = secrets::value(s.conn(), "linear.token").unwrap();
    assert_eq!(got.as_deref(), Some("tok-plain-value"));
    assert_eq!(
        install_vault(None, garbage(), WAIT, &slot),
        Err("vault: no store path".into())
    );
    let blocked = dir.path().join("m.db").join("x").join("y.db");
    let err = install_vault(Some(blocked), garbage(), WAIT, &slot).unwrap_err();
    assert!(err.starts_with("vault: data dir"), "{err}");
}

#[test]
fn the_broker_gets_boot_path_and_home_and_nothing_else() {
    let run = tempfile::tempdir().unwrap();
    let c = broker_config(&Launch {
        path: Some("/usr/bin:/bin".into()),
        home: Some("/home/acme".into()),
        runtime_dir: Some(run.path().as_os_str().to_owned()),
        temp_dir: "/boot/temp".into(),
        ..Launch::default()
    });
    assert_eq!(c.secret_dir, run.path());
    let env: Vec<(&str, &str)> = c
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        env,
        vec![
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/home/acme"),
            ("LC_ALL", "C.UTF-8")
        ]
    );
    assert_eq!(c.cwd, PathBuf::from("/home/acme"));
    let bare = broker_config(&Launch {
        home: Some("relative".into()),
        temp_dir: "/boot/temp".into(),
        ..Launch::default()
    });
    assert_eq!(bare.secret_dir, PathBuf::from("/boot/temp"));
    assert_eq!(bare.env.len(), 2, "{:?}", bare.env);
    assert_eq!(bare.cwd, PathBuf::from("/"));
}

#[test]
fn exec_clean_takes_an_absolute_command_after_its_separator() {
    assert_eq!(
        parse(args(&["exec-clean", "--", "/usr/bin/claude", "-p", "--"])),
        Ok(Command::ExecClean(vec![
            "/usr/bin/claude".into(),
            "-p".into(),
            "--".into()
        ]))
    );
    for bad in [
        &["exec-clean", "--", "claude"][..],
        &["exec-clean", "/usr/bin/claude"][..],
        &["exec-clean"][..],
    ] {
        assert_eq!(parse(args(bad)), Err(HELPER_USAGE.into()), "{bad:?}");
    }
}

#[test]
fn session_ids_are_uuids() {
    assert!(is_uuid("0192f0a0-0000-7000-8000-000000000000"));
    assert!(!is_uuid("acme"));
}

#[test]
fn an_injected_absolute_socket_wins_over_the_runtime_dir() {
    assert_eq!(
        session_socket(Some("/run/acme/m.sock".into()), Some("/run/user/1".into())),
        Ok(PathBuf::from("/run/acme/m.sock"))
    );
    assert_eq!(
        session_socket(Some("rel.sock".into()), Some("/run/user/1".into())),
        Ok(PathBuf::from("/run/user/1/monochrome.sock"))
    );
    assert!(session_socket(None, None).is_err());
}

#[test]
fn the_archive_opens_next_to_the_store_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let bus = Bus::new();
    let archive = open_audit(Some(&dir.path().join("monochrome.db")), &bus).unwrap();
    assert!(dir.path().join("audit.db").exists());
    drop(archive);
    assert!(open_audit(None, &bus).is_none());
    let file = dir.path().join("plain");
    std::fs::write(&file, "x").unwrap();
    assert!(open_audit(Some(&file.join("m.db")), &bus).is_none());
}

#[test]
fn a_migration_that_cannot_write_the_vault_file_names_its_step() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    {
        let s = Store::open(&db).unwrap();
        secrets::set_value(s.conn(), "linear.token", "tok-plain-value").unwrap();
    }
    let blocker = db.with_file_name("secrets.vault.tmp");
    std::fs::create_dir(&blocker).unwrap();
    std::fs::write(blocker.join("x"), b"x").unwrap();
    let slot = VaultSlot::default();
    let keyring = Box::new(MemKeyring::default());
    let err = install_vault(Some(db), keyring, WAIT, &slot).unwrap_err();
    assert!(err.starts_with("vault migrate:"), "{err}");
    assert!(!err.contains("tok-plain-value"), "{err}");
    assert!(slot.get().is_none());
}

#[test]
fn boot_reads_the_log_level_hooks_and_projects_or_falls_back() {
    assert_eq!(read_boot(None), Boot::default());
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/monochrome.db");
    let fresh = read_boot(Some(&db));
    assert_eq!((fresh.level, fresh.error), (LogLevel::Info, None));
    let s = Settings::open_at(&db).unwrap();
    let set = |setting: mono_core::settings::Setting, text: &str| {
        let parsed = setting.parse(text).unwrap();
        s.write(&mono_core::settings::Scope::Global, setting, &parsed)
            .unwrap();
    };
    set(mono_core::settings::Setting::LogLevel, "debug");
    set(mono_core::settings::Setting::AuditRetentionDays, "14");
    let b = read_boot(Some(&db));
    assert_eq!(b.level, LogLevel::Debug);
    assert_eq!(b.audit.retention_days, 14);
    let blocked = dir.path().join("file");
    std::fs::write(&blocked, "").unwrap();
    let bad = read_boot(Some(&blocked.join("x.db")));
    assert!(bad.error.is_some() && bad.level == LogLevel::Info);
}

#[test]
fn retention_removes_old_rows_of_each_project_and_zero_keeps_all() {
    use mono_agents::audit::{Entry, Filters, Kind};
    let dir = tempfile::tempdir().unwrap();
    let audit = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let now = time::macros::datetime!(2026-10-20 12:00 UTC);
    for (repo, days_ago) in [("r1", 40), ("r1", 1), ("r2", 40)] {
        let mut e = Entry::new(Kind::Command, "agent", "ls", "allowed");
        e.repo = Some(repo.into());
        e.at = now - time::Duration::days(days_ago);
        audit.append(e).unwrap();
    }
    audit.flush().unwrap();
    assert_eq!(retain_all(&audit, 0, now), 0);
    assert_eq!(retain_all(&audit, 30, now), 2);
    let left = audit.search("", &Filters::default()).unwrap();
    assert_eq!(left.len(), 1);
    assert!(audit.close());
    assert_eq!(
        retain_all(&audit, 30, now),
        0,
        "a closed store is only warned"
    );
}

#[test]
fn boot_names_every_stored_value_it_cannot_read_and_keeps_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/monochrome.db");
    let s = Settings::open_at(&db).unwrap();
    drop(s);
    let store = mono_core::store::Store::open(&db).unwrap();
    for (setting, json) in [
        (mono_core::settings::Setting::LogLevel, "\"loud\""),
        (mono_core::settings::Setting::AuditRetentionDays, "\"many\""),
    ] {
        setting.plant(store.conn(), json).unwrap();
    }
    let b = read_boot(Some(&db));
    assert_eq!(
        (b.level, b.audit),
        (LogLevel::Info, AuditSettings::default())
    );
    let why = b.error.unwrap();
    assert_eq!(why.matches("; ").count(), 1, "one note per value: {why}");
}

#[test]
fn the_inherited_base_url_fills_the_upstream_once() {
    assert_eq!(
        prefill_upstream(None, Some("https://gw.example.com")),
        Ok(false)
    );
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.db");
    assert_eq!(prefill_upstream(Some(&db), None), Ok(false));
    assert_eq!(
        prefill_upstream(Some(&db), Some("https://gw.example.com")),
        Ok(true)
    );
    assert_eq!(
        prefill_upstream(Some(&db), Some("https://other.example.com")),
        Ok(false)
    );
    let blocked = dir.path().join("file");
    std::fs::write(&blocked, "").unwrap();
    assert!(prefill_upstream(Some(&blocked.join("x.db")), Some("https://gw.example.com")).is_err());
}

#[test]
fn a_session_reads_its_projects_audit_settings_from_the_store() {
    assert!(proxy_resolver(None)(Path::new("/srv/acme")).is_err());
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.db");
    let fresh = proxy_resolver(Some(db.clone()))(Path::new("/srv/acme")).unwrap();
    assert_eq!(fresh.1.upstream, mono_core::settings::DEFAULT_UPSTREAM);
    prefill_upstream(Some(&db), Some("https://gw.example.com")).unwrap();
    let (repo, audit) = proxy_resolver(Some(db))(Path::new("/srv/acme")).unwrap();
    assert_eq!(repo, None);
    assert!(audit.proxy);
    assert_eq!(audit.upstream, "https://gw.example.com");
    let rt = proxy_runtime().unwrap();
    rt.shutdown_timeout(Duration::from_millis(100));
}

#[test]
fn old_hook_rows_get_the_repo_of_their_session_from_the_store() {
    use mono_agents::audit::{Entry, Filters, Kind};
    use mono_core::domain::{Repo, RepoId, RepoMeta, Session, SessionId};
    use mono_core::store::{repos, sessions};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("monochrome.db");
    let store = Store::open(&db).unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let session = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "acme-model".into(),
        started_at: time::OffsetDateTime::UNIX_EPOCH,
        ended_at: None,
        transcript_path: "/t/1.jsonl".into(),
    };
    sessions::insert(store.conn(), &session).unwrap();
    let origin = sessions::Origin {
        repo: repo.id,
        branch: None,
        title: "chat".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), session.id, &origin).unwrap();
    drop(store);
    let archive = open_audit(Some(&db), &Bus::new()).unwrap();
    let mut ids = Vec::new();
    for sid in [session.id.0.to_string(), "unknown".to_owned()] {
        let mut e = Entry::new(Kind::Command, "agent", "ls", "allowed");
        e.session = Some(sid);
        ids.push(archive.append(e).unwrap());
    }
    archive.flush().unwrap();
    assert_eq!(fill_audit_repos(&db, &archive), Ok(1));
    let hits = archive.search("", &Filters::default()).unwrap();
    let repo_of = |id| hits.iter().find(|h| h.id == id).unwrap().repo.clone();
    assert_eq!(repo_of(ids[0]), Some(repo.id.0.to_string()));
    assert_eq!(repo_of(ids[1]), None);
    assert_eq!(fill_audit_repos(&db, &archive), Ok(0), "once");
    backfill_audit_repos(None, archive.clone());
    assert!(fill_audit_repos(&dir.path().join("none/x.db"), &archive).is_err());
}

#[test]
fn redaction_is_prepared_on_its_own_thread() {
    prepare_redaction();
    assert!(mono_core::redact::prepare() > 200);
}

#[test]
fn boot_claims_the_store_and_closes_a_crashed_session() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    let row = mono_core::domain::Session {
        id: mono_core::domain::SessionId::new(),
        workstream: None,
        harness: "harness-a".into(),
        model: "model-a".into(),
        started_at: time::macros::datetime!(2026-01-02 03:04:05 UTC),
        ended_at: None,
        transcript_path: dir.path().join("gone.jsonl"),
    };
    let store = Store::open(&db).unwrap();
    mono_core::store::sessions::insert(store.conn(), &row).unwrap();
    let now = time::macros::datetime!(2026-01-03 00:00:00 UTC);
    assert!(claim_store(None, now).is_none(), "no store, no claim");
    let claim = claim_store(Some(&db), now).unwrap();
    assert_eq!((claim.swept.clone(), claim.held), (Swept::Closed(1), true));
    let got = mono_core::store::sessions::get(store.conn(), row.id).unwrap();
    assert_eq!(got.unwrap().ended_at, Some(now));
    let second = claim_store(Some(&db), now).unwrap();
    assert_eq!(second.swept, Swept::Shared, "the first app still lives");
    assert!(claim_store(Some(&dir.path().join("absent/mono.db")), now).is_none());
}

#[test]
fn every_approval_path_reaches_the_ui_inbox_at_boot() {
    use mono_agents::approver::Note;
    use mono_agents::broker::Decision;
    let Approvals { secrets, mut inbox } = approvals();
    let card = broker::Card {
        secret: "acme-token".into(),
        action: mono_core::domain::SecretAction::Run,
        argv: vec!["deploy".into()],
        env_var: Some("TOKEN".into()),
        as_file: false,
        shell: None,
        note: String::new(),
        scope: Vec::new(),
        session: None,
        repo: None,
    };
    let wait = Duration::from_secs(10);
    let ran = std::thread::spawn(move || secrets.ask(&card, wait));
    let Some(Note::Asked(p)) = inbox.blocking_recv() else {
        panic!("the broker sends its card to the inbox");
    };
    p.answer(true);
    assert_eq!(ran.join().unwrap(), Decision::Approved);
    let source = include_str!("main.rs");
    for stub in ["DenySink", "NoApprovals"] {
        assert!(!source.contains(stub), "the app never boots {stub}");
    }
}

#[test]
fn the_boot_home_becomes_the_gateways_tilde_and_a_missing_one_masks_nothing() {
    use mono_core::redact::Home;
    let home = home_mask(Some(std::ffi::OsStr::new("/home/acme")));
    assert_eq!(home, Home::new("/home/acme"));
    let gate = Gatekeeper::new(None).with_home(home);
    let rules = gate.rules_for(None);
    let out = rules.apply("cat /home/acme/.gitconfig", &mono_core::redact::Ctx::wire());
    assert_eq!(out.text, "cat ~/.gitconfig");
    assert_eq!(home_mask(None), Home::default());
    assert_eq!(home_mask(Some(std::ffi::OsStr::new("/"))), Home::default());
}

#[test]
fn the_app_starts_its_vector_indexer_and_without_a_model_only_looks_for_one_to_pick() {
    use mono_core::store::vectors::{Embedding, set_embedding};
    use std::io::Read as _;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let ollama = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    ollama.set_nonblocking(true).unwrap();
    let host = format!("http://{}", ollama.local_addr().unwrap());
    let store = Store::open(&db).unwrap();
    let off = Embedding {
        host: Some(host.clone()),
        model: None,
    };
    set_embedding(store.conn(), &off).unwrap();
    let rpc = start_rpc(
        dir.path().join("monochrome.sock"),
        Some(db),
        Git::new(PathBuf::from("/bin/false")),
        Bus::new(),
        Services::default(),
    )
    .unwrap();
    rpc.vectors.wake();
    let until = std::time::Instant::now() + Duration::from_millis(600);
    let mut looked = 0;
    while std::time::Instant::now() < until {
        let Ok((mut s, _)) = ollama.accept() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        s.set_nonblocking(false).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut head = [0u8; 15];
        s.read_exact(&mut head).unwrap();
        assert_eq!(
            &head, b"GET /api/tags H",
            "no model: only the model list, never an embed"
        );
        let body = r#"{"models":[]}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        std::io::Write::write_all(&mut s, reply.as_bytes()).unwrap();
        looked += 1;
    }
    assert!(
        looked >= 1,
        "the indexer looks for an installed model to pick"
    );
    let kept = mono_core::store::vectors::embedding(store.conn()).unwrap();
    assert_eq!(kept.model, None, "nothing installed, nothing picked");
    let on = Embedding {
        host: Some(host),
        model: Some("bge-m3".into()),
    };
    set_embedding(store.conn(), &on).unwrap();
    rpc.vectors.wake();
    let mut asked = None;
    for _ in 0..250 {
        if let Ok((s, _)) = ollama.accept() {
            asked = Some(s);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut s = asked.expect("a model set: the indexer asks ollama for its models");
    s.set_nonblocking(false).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut head = [0u8; 15];
    s.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"GET /api/tags H");
    drop(s);
    drop(rpc);
}

#[test]
fn an_app_started_from_an_agent_session_keeps_the_sessions_proxy_out_of_the_upstream() {
    let env = |session: Option<&str>, socket: Option<&str>| environment::Environment {
        args: Vec::new(),
        launch: mono_core::environment::Launch::default(),
        db: None,
        state_home: None,
        socket: socket.map(OsString::from),
        session: session.map(OsString::from),
        proof: None,
        upstream: Some("http://127.0.0.1:38135/e01512df".into()),
        repo: None,
        rust_log: None,
    };
    assert_eq!(
        env(None, None).engineer_upstream(),
        Some("http://127.0.0.1:38135/e01512df"),
        "the engineer's own base URL is taken"
    );
    assert_eq!(env(Some("01a25bb3"), None).engineer_upstream(), None);
    assert_eq!(
        env(None, Some("/run/user/1/monochrome.sock")).engineer_upstream(),
        None
    );
}

#[test]
fn a_second_start_shows_the_running_app_instead_of_opening_another() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("monochrome.sock");
    assert!(!show_running(&socket), "nothing runs: the app starts");
    let bus = Bus::new();
    let mut seen = bus.subscribe();
    let rpc = start_rpc(
        socket.clone(),
        Some(dir.path().join("m.db")),
        Git::new(PathBuf::from("/bin/false")),
        bus,
        Services::default(),
    )
    .unwrap();
    assert!(show_running(&socket), "a running app answers");
    assert!(
        std::iter::from_fn(|| seen.try_recv().ok())
            .any(|e| matches!(e, mono_core::events::Event::Show)),
        "the running app is asked to show its window"
    );
    drop(rpc);
}
