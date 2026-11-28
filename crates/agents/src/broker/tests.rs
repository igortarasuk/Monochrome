use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use mono_core::store::Store;
use mono_core::store::secrets;

use super::*;
use crate::vault::mock;

const VALUE: &str = "tok-0123456789-value";
const PATH: &str = "/usr/bin:/bin";

struct Fixed {
    decision: Decision,
    cards: Mutex<Vec<Card>>,
}

impl ApprovalSink for Fixed {
    fn ask(&self, card: &Card, _timeout: Duration) -> Decision {
        self.cards.lock().unwrap().push(card.clone());
        self.decision
    }
}

struct Rig {
    dir: tempfile::TempDir,
    db: PathBuf,
    vault: Arc<Vault>,
    sink: Arc<Fixed>,
    broker: Broker,
}

fn script(dir: &Path, name: &str, body: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

fn config(dir: &Path) -> Config {
    Config {
        env: vec![("PATH".into(), PATH.into()), ("LC_ALL".into(), "C".into())],
        cwd: dir.to_owned(),
        limits: Limits::default(),
        secret_dir: dir.to_owned(),
    }
}

fn rig_with(decision: Decision, limits: Limits) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let vault = Arc::new(Vault::open(&db, &mock()).unwrap());
    let slot: VaultSlot = Arc::new(OnceLock::new());
    slot.set(vault.clone()).unwrap();
    let sink = Arc::new(Fixed {
        decision,
        cards: Mutex::new(Vec::new()),
    });
    let mut cfg = config(dir.path());
    cfg.limits = limits;
    let broker = Broker::new(slot, sink.clone(), cfg);
    Rig {
        dir,
        db,
        vault,
        sink,
        broker,
    }
}

fn rig(decision: Decision) -> Rig {
    rig_with(decision, Limits::default())
}

impl Rig {
    fn set(&self, name: &str, value: &str, scope: Vec<RepoId>, approval: SecretApproval) {
        self.vault.set(name, value, scope, approval).unwrap();
    }

    fn rows(&self, name: &str) -> Vec<SecretAudit> {
        let store = Store::open(&self.db).unwrap();
        let secret = secrets::get_by_name(store.conn(), name).unwrap().unwrap();
        secrets::audit_for(store.conn(), secret.id).unwrap()
    }

    fn asked(&self) -> usize {
        self.sink.cards.lock().unwrap().len()
    }

    fn run(&self, argv: &[&str], caller: &Caller) -> Result<RunResult, Error> {
        self.run_until(argv, caller, &AtomicBool::new(false))
    }

    fn run_until(
        &self,
        argv: &[&str],
        caller: &Caller,
        stop: &AtomicBool,
    ) -> Result<RunResult, Error> {
        let req = RunRequest {
            name: "acme".into(),
            env_var: "ACME_TOKEN".into(),
            argv: argv.iter().map(|s| (*s).to_owned()).collect(),
            as_file: false,
        };
        self.broker.run(&req, caller, stop)
    }
}

fn caller(repo: Option<RepoId>) -> Caller {
    Caller {
        session: Some(SessionId::new()),
        repo,
        cwd: None,
        profile: None,
    }
}

#[test]
fn needs_approval_follows_the_documented_table() {
    use {SecretAction as A, SecretApproval as P};
    let table = [
        (P::AlwaysAsk, A::Run, true),
        (P::AlwaysAsk, A::Reveal, true),
        (P::RunOnly, A::Run, false),
        (P::RunOnly, A::Reveal, true),
        (P::Allow, A::Run, false),
        (P::Allow, A::Reveal, false),
    ];
    for (approval, action, want) in table {
        assert_eq!(
            needs_approval(approval, action),
            want,
            "{approval:?} {action:?}"
        );
    }
}

#[test]
fn scope_is_global_when_empty_and_per_repo_otherwise() {
    let (a, b) = (RepoId::new(), RepoId::new());
    let mut s = Secret {
        id: mono_core::domain::SecretId::new(),
        name: "acme".into(),
        scope: vec![],
        approval: SecretApproval::Allow,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        delivery: SecretDelivery::Broker,
        note: String::new(),
        allow_shell: false,
        profile: None,
    };
    assert!(in_scope(&s, &caller(None)));
    s.scope = vec![a];
    assert!(in_scope(&s, &caller(Some(a))));
    assert!(!in_scope(&s, &caller(Some(b))));
    assert!(!in_scope(&s, &caller(None)));
}

#[test]
fn a_profile_secret_is_in_scope_only_for_sessions_of_that_profile() {
    let mut s = policy("acme", vec![], SecretDelivery::Broker, "");
    let of = |p: Option<&str>| Caller {
        profile: p.map(str::to_owned),
        ..caller(None)
    };
    assert!(in_scope(&s, &of(None)) && in_scope(&s, &of(Some("/dev/work"))));
    s.profile = Some("/dev/work".into());
    assert!(in_scope(&s, &of(Some("/dev/work"))));
    assert!(!in_scope(&s, &of(Some("/dev/home"))));
    assert!(!in_scope(&s, &of(None)));
}

#[test]
fn the_policy_matrix_over_approval_action_and_scope() {
    use {SecretAction as A, SecretApproval as P};
    let cases = [
        (P::AlwaysAsk, A::Run, true),
        (P::AlwaysAsk, A::Reveal, true),
        (P::RunOnly, A::Run, false),
        (P::RunOnly, A::Reveal, true),
        (P::Allow, A::Run, false),
        (P::Allow, A::Reveal, false),
    ];
    for (approval, action, asks) in cases {
        for in_scope in [true, false] {
            for decision in [Decision::Approved, Decision::Refused] {
                let r = rig(decision);
                let (mine, other) = (RepoId::new(), RepoId::new());
                r.set("acme", VALUE, vec![mine], approval);
                let who = caller(Some(if in_scope { mine } else { other }));
                let ok = match action {
                    A::Run => r.run(&["true"], &who).map(|_| ()),
                    _ => r.broker.reveal("acme", &who).map(|_| ()),
                };
                let case = format!("{approval:?} {action:?} in={in_scope} {decision:?}");
                let rows = r.rows("acme");
                assert_eq!(rows.len(), 1, "{case}");
                assert_eq!(rows[0].session, who.session, "{case}");
                if !in_scope {
                    assert!(matches!(ok, Err(Error::Unknown)), "{case}");
                    assert_eq!(r.asked(), 0, "{case}");
                    assert_eq!(rows[0].action, A::Denied, "{case}");
                    assert!(rows[0].reason.as_deref().unwrap().ends_with("out of scope"));
                    continue;
                }
                assert_eq!(r.asked(), usize::from(asks), "{case}");
                if asks && decision == Decision::Refused {
                    assert!(matches!(ok, Err(Error::Denied(Denial::Refused))), "{case}");
                    assert_eq!(rows[0].action, A::Denied, "{case}");
                } else {
                    assert!(ok.is_ok(), "{case}: {ok:?}");
                    assert_eq!(rows[0].action, action, "{case}");
                }
            }
        }
    }
}

#[test]
fn a_card_names_the_secret_command_and_caller_and_redacts_argv() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::AlwaysAsk);
    let who = caller(Some(RepoId::new()));
    r.run(&["true", "token=hunter2"], &who).unwrap();
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.secret, "acme");
    assert_eq!(card.action, SecretAction::Run);
    assert_eq!(card.env_var.as_deref(), Some("ACME_TOKEN"));
    assert_eq!((card.session, card.repo), (who.session, who.repo));
    assert_eq!(card.argv[0], "true");
    assert!(!card.argv[1].contains("hunter2"), "{:?}", card.argv);
}

#[test]
fn the_value_is_redacted_from_stdout_stderr_and_base64() {
    let r = rig(Decision::Approved);
    r.set("acme", &format!("{VALUE}\n"), vec![], SecretApproval::Allow);
    let body = [
        r#"printf 'out:%s\n' "$ACME_TOKEN""#,
        r#"printf '%s' "$ACME_TOKEN" | base64"#,
        r#"printf '%s' "${ACME_TOKEN%?}" | base64"#,
        r#"printf 'err:%s\n' "$ACME_TOKEN" >&2"#,
        r#"printf '%s' "$ACME_TOKEN" | base64 >&2"#,
    ]
    .join("\n");
    let leak = script(r.dir.path(), "leak", &body);
    let out = r.run(&[&leak], &caller(None)).unwrap();
    let full = scrub::base64(format!("{VALUE}\n").as_bytes());
    let bare = scrub::base64(VALUE.as_bytes());
    for (name, text) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
        assert!(!text.contains(VALUE), "{name}: {text}");
        assert!(!text.contains(full.trim_end_matches('=')), "{name}: {text}");
        assert!(!text.contains(bare.trim_end_matches('=')), "{name}: {text}");
        assert!(text.contains("[redacted]"), "{name}: {text}");
    }
    assert!(out.stdout.starts_with("out:[redacted]"), "{}", out.stdout);
    assert_eq!(out.exit_code, Some(0));
}

#[test]
fn the_child_environment_is_the_injected_one_plus_the_variable() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let env = script(r.dir.path(), "print-env", "exec /usr/bin/env");
    let out = r.run(&[&env], &caller(None)).unwrap();
    let shell = |l: &&str| ["PWD=", "SHLVL=", "_="].iter().any(|p| l.starts_with(p));
    let mut lines: Vec<&str> = out.stdout.lines().filter(|l| !shell(l)).collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        vec![
            "ACME_TOKEN=****************",
            "LC_ALL=C",
            "PATH=/usr/bin:/bin"
        ]
    );
}

#[test]
fn a_cardless_run_through_a_symlink_runs_without_a_card_under_its_own_name() {
    let r = rig(Decision::Refused);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let links = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let link = links.path().join("acme-printenv");
    std::os::unix::fs::symlink("/usr/bin/printenv", &link).unwrap();
    let link = link.display().to_string();
    let out = r.run(&[&link, "ACME_TOKEN"], &caller(None)).unwrap();
    assert_eq!(r.asked(), 0, "a fixed system program runs without a card");
    assert_eq!(out.exit_code, Some(0));
    assert_eq!(out.stdout, "[redacted]\n");
}

#[test]
fn a_stopped_command_is_killed_and_audited() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let slow = script(r.dir.path(), "slow", "sleep 30");
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, Ordering::SeqCst);
    });
    let start = std::time::Instant::now();
    let out = r.run_until(&[&slow], &caller(None), &stop).unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(out.stopped);
    assert_eq!(out.exit_code, None);
    let rows = r.rows("acme");
    assert_eq!(rows[0].reason.as_deref(), Some("stopped"));
}

#[test]
fn output_past_the_cap_is_cut_and_flagged() {
    let limits = Limits {
        output: 100,
        ..Limits::default()
    };
    let r = rig_with(Decision::Approved, limits);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let loud = script(
        r.dir.path(),
        "loud",
        "head -c 100000 /dev/zero | tr '\\0' a",
    );
    let out = r.run(&[&loud], &caller(None)).unwrap();
    assert!(out.truncated);
    assert_eq!(out.stdout.len(), 100);
}

#[test]
fn the_approval_timeout_denies() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let vault = Arc::new(Vault::open(&db, &mock()).unwrap());
    vault
        .set("acme", VALUE, vec![], SecretApproval::AlwaysAsk)
        .unwrap();
    let slot: VaultSlot = Arc::new(OnceLock::new());
    slot.set(vault).unwrap();
    let (sink, _cards) = ChannelSink::new();
    let mut cfg = config(dir.path());
    cfg.limits.approval = Duration::from_millis(50);
    let broker = Broker::new(slot, Arc::new(sink), cfg);
    let err = broker.reveal("acme", &Caller::default()).unwrap_err();
    assert!(matches!(err, Error::Denied(Denial::TimedOut)), "{err:?}");
    let store = Store::open(&db).unwrap();
    let id = secrets::get_by_name(store.conn(), "acme")
        .unwrap()
        .unwrap()
        .id;
    let rows = secrets::audit_for(store.conn(), id).unwrap();
    assert_eq!(
        rows[0].reason.as_deref(),
        Some("reveal: approval timed out")
    );
}

#[test]
fn every_outcome_writes_one_audit_row() {
    use SecretAction as A;
    let r = rig(Decision::Unavailable);
    r.set("acme", VALUE, vec![], SecretApproval::RunOnly);
    let who = caller(None);
    assert_eq!(r.run(&["true"], &who).unwrap().exit_code, Some(0));
    assert_eq!(r.run(&["false"], &who).unwrap().exit_code, Some(1));
    assert!(matches!(
        r.broker.reveal("acme", &who),
        Err(Error::Denied(Denial::NoApprover))
    ));
    assert!(matches!(
        r.run(&["acme-no-such-tool"], &who),
        Err(Error::NotRunnable(_))
    ));
    r.vault.remove("acme").unwrap();
    assert!(matches!(
        r.run(&["true"], &who),
        Err(Error::Denied(Denial::NoValue))
    ));
    let rows: Vec<_> = r
        .rows("acme")
        .into_iter()
        .map(|a| (a.action, a.exit_code, a.reason, a.argv))
        .collect();
    let argv = |s: &str| Some(format!("[\"{s}\"]"));
    assert_eq!(
        rows,
        vec![
            (A::Run, Some(0), None, argv("true")),
            (A::Run, Some(1), None, argv("false")),
            (
                A::Denied,
                None,
                Some("reveal: no approval UI attached".into()),
                None
            ),
            (
                A::Denied,
                None,
                Some("run: command not runnable".into()),
                argv("acme-no-such-tool")
            ),
            (
                A::Denied,
                None,
                Some("run: no value stored".into()),
                argv("true")
            ),
        ]
    );
}

#[test]
fn malformed_requests_and_unknown_names_write_nothing() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let who = caller(None);
    let bad = |env_var: &str, argv: Vec<String>| RunRequest {
        name: "acme".into(),
        env_var: env_var.into(),
        argv,
        as_file: false,
    };
    for req in [
        bad("ACME_TOKEN", vec![]),
        bad("ACME_TOKEN", vec![String::new()]),
        bad("1BAD", vec!["true".into()]),
        bad("A-B", vec!["true".into()]),
        bad("", vec!["true".into()]),
        bad("PATH", vec!["true".into()]),
    ] {
        assert!(
            matches!(
                r.broker.run(&req, &who, &AtomicBool::new(false)),
                Err(Error::Invalid(_))
            ),
            "{req:?}"
        );
    }
    assert!(matches!(r.broker.reveal("nope", &who), Err(Error::Unknown)));
    assert!(r.rows("acme").is_empty());
}

#[test]
fn an_app_internal_secret_is_unknown_to_run_and_reveal_and_audited() {
    let r = rig(Decision::Approved);
    let name = "linear.token";
    assert!(mono_core::settings::is_secret_name(name));
    r.set(name, VALUE, vec![], SecretApproval::Allow);
    let who = caller(None);
    let req = RunRequest {
        name: name.into(),
        env_var: "ACME_TOKEN".into(),
        argv: vec!["printenv".into(), "ACME_TOKEN".into()],
        as_file: false,
    };
    let ran = r.broker.run(&req, &who, &AtomicBool::new(false));
    assert!(matches!(ran, Err(Error::Unknown)), "{ran:?}");
    assert!(matches!(r.broker.reveal(name, &who), Err(Error::Unknown)));
    assert_eq!(r.asked(), 0);
    let reasons: Vec<Option<String>> = r.rows(name).into_iter().map(|a| a.reason).collect();
    assert_eq!(
        reasons,
        [
            Some("run: read by the app only".to_owned()),
            Some("reveal: read by the app only".to_owned()),
        ]
    );
    let store = Store::open(&r.db).unwrap();
    let gets = secrets::vault_audit_list(store.conn())
        .unwrap()
        .into_iter()
        .filter(|a| a.actor == VaultActor::Broker && a.action == secrets::VaultAction::Get)
        .count();
    assert_eq!(gets, 0);
}

#[test]
fn a_broker_without_a_vault_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let broker = Broker::new(
        Arc::new(OnceLock::new()),
        Arc::new(DenySink),
        config(dir.path()),
    );
    assert!(matches!(
        broker.reveal("acme", &Caller::default()),
        Err(Error::NoVault)
    ));
    assert!(format!("{broker:?}").contains("vault_open: false"));
}

#[test]
fn a_command_that_cannot_start_is_audited() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let who = Caller {
        cwd: Some(r.dir.path().join("missing")),
        ..caller(None)
    };
    assert!(matches!(r.run(&["true"], &who), Err(Error::Spawn(_))));
    let rows = r.rows("acme");
    assert!(
        rows[0]
            .reason
            .as_deref()
            .unwrap()
            .starts_with("cannot start")
    );
}

#[test]
fn a_revealed_value_is_exposed_once_and_never_in_debug() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let echo = script(r.dir.path(), "echo", r#"printf '%s' "$ACME_TOKEN""#);
    let shown = r.broker.reveal("acme", &caller(None)).unwrap();
    assert_eq!(shown.expose(), VALUE);
    let ran = r.run(&[&echo, VALUE], &caller(None)).unwrap();
    let rows = r.rows("acme");
    let debug = [
        format!("{shown:?}"),
        format!("{ran:?}"),
        format!("{:?}", r.broker),
        format!("{:?}", Error::Denied(Denial::Refused)),
        format!("{rows:?}"),
    ];
    for d in debug {
        assert!(!d.contains(VALUE), "{d}");
    }
    assert_eq!(
        rows[1].argv.as_deref().map(|a| a.contains(VALUE)),
        Some(false)
    );
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.argv[1], VALUE);
}

#[test]
fn a_refused_card_never_reads_the_value() {
    use mono_core::store::secrets::{VaultAction, VaultActor};
    let r = rig(Decision::Refused);
    r.set("acme", VALUE, vec![], SecretApproval::AlwaysAsk);
    assert!(r.run(&["true"], &caller(None)).is_err());
    assert!(r.broker.reveal("acme", &caller(None)).is_err());
    let store = Store::open(&r.db).unwrap();
    let gets = secrets::vault_audit_list(store.conn())
        .unwrap()
        .into_iter()
        .filter(|a| a.actor == VaultActor::Broker && a.action == VaultAction::Get)
        .count();
    assert_eq!(gets, 0);
}

#[test]
fn reasons_and_action_words_read_as_audited() {
    assert_eq!(action_word(SecretAction::Denied), "denied");
    assert_eq!(exit_reason(Exit::Signal), Some("ended by a signal"));
    assert_eq!(exit_reason(Exit::Code(1)), None);
    assert_eq!(Denial::OutOfScope.reason(), "out of scope");
    assert_eq!(Denial::AppOnly.reason(), "read by the app only");
    let e = Error::from(crate::vault::Error::Store("x".into()));
    assert_eq!(e.to_string(), "vault: vault store: x");
}

#[test]
fn a_command_the_session_could_replace_needs_a_card_even_under_allow() {
    for approval in [SecretApproval::Allow, SecretApproval::RunOnly] {
        let r = rig(Decision::Refused);
        r.set("acme", VALUE, vec![], approval);
        r.vault
            .change_policy("acme", |s| s.allow_shell = true)
            .unwrap();
        let own = script(r.dir.path(), "own", "true");
        for argv in [vec![own.as_str()], vec!["sh", "-c", "true"], vec!["env"]] {
            let got = r.run(&argv, &caller(None));
            assert!(
                matches!(got, Err(Error::Denied(Denial::Refused))),
                "{approval:?} {argv:?}: {got:?}"
            );
        }
        assert_eq!(r.asked(), 3, "{approval:?}");
        assert!(r.run(&["true"], &caller(None)).is_ok(), "system binary");
        assert_eq!(r.asked(), 3, "no card for /usr/bin/true");
    }
}

struct Silent;

impl ApprovalSink for Silent {
    fn ask(&self, _card: &Card, _timeout: Duration) -> Decision {
        loop {
            std::thread::park();
        }
    }
}

#[test]
fn a_sink_that_never_answers_times_out_in_the_broker() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let vault = Arc::new(Vault::open(&db, &mock()).unwrap());
    vault
        .set("acme", VALUE, vec![], SecretApproval::AlwaysAsk)
        .unwrap();
    let slot: VaultSlot = Arc::new(OnceLock::new());
    slot.set(vault).unwrap();
    let mut cfg = config(dir.path());
    cfg.limits.approval = Duration::from_millis(50);
    let broker = Broker::new(slot, Arc::new(Silent), cfg);
    let start = std::time::Instant::now();
    let err = broker.reveal("acme", &Caller::default()).unwrap_err();
    assert!(matches!(err, Error::Denied(Denial::TimedOut)), "{err:?}");
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn every_decision_is_also_a_secret_use_in_the_archive() {
    let mut r = rig(Decision::Refused);
    let archive =
        Arc::new(crate::audit::AuditStore::open(&r.dir.path().join("audit.db"), None).unwrap());
    r.broker = std::mem::replace(
        &mut r.broker,
        Broker::new(
            Arc::new(OnceLock::new()),
            Arc::new(DenySink),
            config(r.dir.path()),
        ),
    )
    .with_audit(archive.clone());
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let echo = "/usr/bin/true";
    let who = caller(None);
    r.run(&[echo], &who).unwrap();
    r.set("acme", VALUE, vec![], SecretApproval::AlwaysAsk);
    assert!(r.broker.reveal("acme", &who).is_err());
    archive.flush().unwrap();
    let hits = archive
        .search("acme", &crate::audit::Filters::default())
        .unwrap();
    let outcomes: Vec<&str> = hits.iter().map(|h| h.outcome.as_str()).collect();
    assert_eq!(outcomes, ["denied", "exit:0"]);
    assert!(
        hits.iter()
            .all(|h| h.kind == "secret_use" && h.excerpt.is_none())
    );
    assert_eq!(
        hits[0].policy_rule.as_deref(),
        Some("denied: reveal: approval refused")
    );
    assert_eq!(hits[1].session, who.session.unwrap().0.to_string());
    assert!(!format!("{hits:?}").contains(VALUE));
    archive.close();
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    assert!(r.run(&[echo], &who).is_ok(), "a closed archive only logs");
}

#[test]
fn the_injected_home_is_used_only_when_it_is_absolute() {
    let dir = tempfile::tempdir().unwrap();
    let sink = Arc::new(Fixed {
        decision: Decision::Refused,
        cards: Mutex::new(Vec::new()),
    });
    let with = |home: Option<&str>| {
        let mut cfg = config(dir.path());
        cfg.env
            .extend(home.map(|h| ("HOME".to_owned(), h.to_owned())));
        Broker::new(Arc::new(OnceLock::new()), sink.clone(), cfg).home()
    };
    assert_eq!(with(Some("/home/acme")), Some(PathBuf::from("/home/acme")));
    assert_eq!(with(Some("relative/home")), None);
    assert_eq!(with(None), None);
}

#[test]
fn as_file_hands_the_child_a_private_file_that_is_removed_after() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let seen = r.dir.path().join("seen");
    std::fs::create_dir(&seen).unwrap();
    let d = seen.display();
    let mode = if cfg!(target_os = "macos") {
        "stat -f %Lp"
    } else {
        "stat -c %a"
    };
    let body = format!(
        "F=\"$ANSIBLE_VAULT_PASSWORD_FILE\"\nprintf '%s' \"$F\" > {d}/path\n{mode} \"$F\" > {d}/mode\ncat \"$F\" > {d}/content\ncat \"$F\""
    );
    let reader = script(r.dir.path(), "reader", &body);
    let req = RunRequest {
        name: "acme".into(),
        env_var: "ANSIBLE_VAULT_PASSWORD_FILE".into(),
        argv: vec![reader],
        as_file: true,
    };
    let out = r
        .broker
        .run(&req, &caller(None), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(out.exit_code, Some(0));
    assert!(!out.stdout.contains(VALUE), "{}", out.stdout);
    let read = |n: &str| std::fs::read_to_string(seen.join(n)).unwrap();
    assert_eq!(read("content"), VALUE, "the child read the value");
    assert_eq!(read("mode").trim(), "600");
    let path = read("path");
    assert!(
        path.ends_with("/value") && path.contains("mono-secret-"),
        "{path}"
    );
    assert!(
        !std::path::Path::new(&path).exists(),
        "removed after the run"
    );
}

#[test]
fn a_file_secret_runs_only_as_a_file_and_a_refusal_is_audited() {
    let r = rig(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    r.vault
        .change_policy("acme", |s| s.delivery = SecretDelivery::File)
        .unwrap();
    let echo = script(r.dir.path(), "echo-it", "printf '%s' \"$ACME_TOKEN\"");
    let refused = r.run(&[&echo], &caller(None)).unwrap_err();
    assert!(
        matches!(refused, Error::Denied(Denial::FileOnly)),
        "{refused}"
    );
    let rows = r.rows("acme");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, SecretAction::Denied);
    assert_eq!(
        rows[0].reason.as_deref(),
        Some("run: given only as a file (as_file)")
    );
    let req = RunRequest {
        name: "acme".into(),
        env_var: "ACME_TOKEN".into(),
        argv: vec![echo],
        as_file: true,
    };
    let out = r
        .broker
        .run(&req, &caller(None), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(out.exit_code, Some(0));
    assert!(!out.stdout.contains(VALUE), "a path, never the value");
}

#[test]
fn every_action_has_its_word() {
    let words: Vec<&str> = [
        SecretAction::Run,
        SecretAction::Reveal,
        SecretAction::Denied,
        SecretAction::Copy,
        SecretAction::Env,
    ]
    .into_iter()
    .map(action_word)
    .collect();
    assert_eq!(words, ["run", "reveal", "denied", "copy", "env"]);
}

fn policy(name: &str, scope: Vec<RepoId>, delivery: SecretDelivery, note: &str) -> Secret {
    Secret {
        id: mono_core::domain::SecretId::new(),
        name: name.into(),
        scope,
        approval: SecretApproval::RunOnly,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        delivery,
        note: note.into(),
        allow_shell: false,
        profile: None,
    }
}

fn env_row(name: &str, entry: Option<&str>) -> mono_core::settings::EnvRow {
    mono_core::settings::EnvRow {
        name: name.into(),
        vault: entry.map(Into::into),
        value: entry.is_none().then(|| "public".into()),
        kind: mono_core::settings::EnvKind::Masked,
        branches: mono_core::settings::Branches::Any,
        short: false,
        invalid: None,
    }
}

#[test]
fn the_listing_shows_env_then_broker_secrets_in_scope_with_how_to_use_each() {
    let (mine, theirs) = (RepoId::new(), RepoId::new());
    let mut limited = env_row("DEPLOY_TOKEN", Some("deploy"));
    limited.branches = mono_core::settings::Branches::Only {
        default: true,
        globs: vec![],
    };
    let mut broken = env_row("BROKEN", Some("x"));
    broken.invalid = Some("bad".into());
    let rows = vec![limited, broken, env_row("LOG_LEVEL", None)];
    let policies = vec![
        policy(
            "deploy",
            vec![],
            SecretDelivery::Broker,
            "acme deploy token",
        ),
        policy("vault-pass", vec![mine], SecretDelivery::File, ""),
        policy("other", vec![theirs], SecretDelivery::Broker, ""),
        policy("linear.token", vec![], SecretDelivery::Broker, ""),
        policy("db", vec![], SecretDelivery::Broker, ""),
    ];
    let got = listing(policies, rows, &caller(Some(mine)));
    let names: Vec<&str> = got.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["db", "deploy", "vault-pass"], "{got:?}");
    let deploy = &got[1];
    assert_eq!(
        (
            deploy.delivery,
            deploy.env_var.as_deref(),
            deploy.note.as_str()
        ),
        ("env", Some("DEPLOY_TOKEN"), "acme deploy token")
    );
    assert!(
        deploy
            .how
            .starts_with("$DEPLOY_TOKEN is in the session's environment")
    );
    assert!(deploy.how.contains("only on"), "{}", deploy.how);
    let file = &got[2];
    assert_eq!((file.delivery, file.approval), ("file", Some("run_only")));
    assert!(file.how.contains("as_file=true"), "{}", file.how);
    assert_eq!(got[0].delivery, "broker");
    assert!(!got[0].how.contains("as_file"));
    let json = serde_json::to_value(&got[0]).unwrap();
    assert!(json.get("note").is_none() && json.get("env_var").is_none());
    assert!(json["use"].as_str().unwrap().starts_with("secret_run("));
}

#[test]
fn the_listing_hides_env_and_broker_secrets_of_another_profile() {
    let mut work = policy("work", vec![], SecretDelivery::Broker, "");
    work.profile = Some("/dev/work".into());
    let mut home_env = policy("home-env", vec![], SecretDelivery::Broker, "");
    home_env.profile = Some("/dev/home".into());
    let rows = vec![env_row("HOME_TOKEN", Some("home-env"))];
    let policies = vec![
        work,
        home_env,
        policy("shared", vec![], SecretDelivery::Broker, ""),
    ];
    let who = Caller {
        profile: Some("/dev/work".into()),
        ..caller(None)
    };
    let got = listing(policies, rows, &who);
    let names: Vec<&str> = got.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["shared", "work"], "{got:?}");
}

#[test]
fn every_approval_has_its_listing_word() {
    let words: Vec<&str> = [
        SecretApproval::Allow,
        SecretApproval::RunOnly,
        SecretApproval::AlwaysAsk,
    ]
    .into_iter()
    .map(approval_word)
    .collect();
    assert_eq!(words, ["allow", "run_only", "always_ask"]);
}

#[test]
fn a_listing_without_a_vault_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let broker = Broker::new(
        Arc::new(OnceLock::new()),
        Arc::new(DenySink),
        config(dir.path()),
    );
    assert!(matches!(
        broker.list(&caller(None)).unwrap_err(),
        Error::NoVault
    ));
}

#[test]
fn a_closed_card_and_an_ended_run_are_denied_by_name_not_by_the_engineer() {
    let cases = [
        (
            Decision::Closed,
            Denial::Closed,
            "approval card closed unanswered",
        ),
        (
            Decision::RunEnded,
            Denial::RunEnded,
            "the asking run ended before an answer",
        ),
        (Decision::Refused, Denial::Refused, "approval refused"),
    ];
    for (decision, denial, reason) in cases {
        let mut r = rig(decision);
        let archive =
            Arc::new(crate::audit::AuditStore::open(&r.dir.path().join("a.db"), None).unwrap());
        let cfg = config(r.dir.path());
        let slot: VaultSlot = Arc::new(OnceLock::new());
        slot.set(r.vault.clone()).unwrap();
        r.broker = Broker::new(slot, r.sink.clone(), cfg).with_audit(archive.clone());
        r.set("acme", VALUE, vec![], SecretApproval::AlwaysAsk);
        let got = r.broker.reveal("acme", &caller(None));
        assert!(
            matches!(got, Err(Error::Denied(d)) if d == denial),
            "{reason}"
        );
        assert_eq!(denial.reason(), reason);
        archive.flush().unwrap();
        let hits = archive
            .search("acme", &crate::audit::Filters::default())
            .unwrap();
        let [hit] = hits.as_slice() else {
            panic!("one row: {hits:?}");
        };
        let rule = format!("denied: reveal: {reason}");
        assert_eq!(hit.policy_rule.as_deref(), Some(rule.as_str()));
        let actor = if decision == Decision::Refused {
            "engineer"
        } else {
            "agent"
        };
        assert_eq!(hit.actor, actor, "{reason}");
    }
}

fn archived(decision: Decision) -> (Rig, Arc<crate::audit::AuditStore>) {
    let mut r = rig(decision);
    let archive =
        Arc::new(crate::audit::AuditStore::open(&r.dir.path().join("a.db"), None).unwrap());
    let slot: VaultSlot = Arc::new(OnceLock::new());
    slot.set(r.vault.clone()).unwrap();
    let cfg = config(r.dir.path());
    r.broker = Broker::new(slot, r.sink.clone(), cfg).with_audit(archive.clone());
    (r, archive)
}

fn rules(archive: &crate::audit::AuditStore) -> Vec<Option<String>> {
    archive.flush().unwrap();
    let hits = archive
        .search("acme", &crate::audit::Filters::default())
        .unwrap();
    hits.into_iter().rev().map(|h| h.policy_rule).collect()
}

#[test]
fn a_shell_in_argv_is_refused_by_default_named_and_audited() {
    let (r, archive) = archived(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let err = r
        .run(&["/usr/bin/env", "-i", "bash", "-c", "true"], &caller(None))
        .unwrap_err();
    assert!(matches!(&err, Error::Shell(w) if w == "bash"), "{err:?}");
    let said = err.to_string();
    let want = "denied: shell in argv (bash): allow shells on this secret in Secrets";
    assert_eq!(said, want, "the agent sees the word and the flag");
    assert_eq!(r.asked(), 0, "no card for a refused shell");
    let rows = r.rows("acme");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, SecretAction::Denied);
    let reason = "run: shell in argv (bash): allow shells on this secret in Secrets";
    assert_eq!(rows[0].reason.as_deref(), Some(reason));
    let rule = format!("denied: {reason}; shell=refused:bash");
    assert_eq!(rules(&archive), [Some(rule)]);
    assert_eq!(Denial::Shell.reason(), SHELL_RULE);
    assert_eq!(Denial::Refused.naming("sh"), "approval refused");
}

#[test]
fn an_allowed_shell_runs_and_the_card_and_archive_carry_the_word() {
    let (r, archive) = archived(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    r.vault
        .change_policy("acme", |s| s.allow_shell = true)
        .unwrap();
    let out = r.run(&["sh", "-c", "exit 3"], &caller(None)).unwrap();
    assert_eq!(out.exit_code, Some(3));
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.shell.as_deref(), Some("sh"));
    assert_eq!(
        rules(&archive),
        [
            Some("approved: run; shell=allowed:sh".to_owned()),
            Some("shell=allowed:sh".to_owned())
        ]
    );
    assert_eq!(r.rows("acme")[0].reason, None);
}

#[test]
fn a_refused_shell_card_never_records_the_shell_as_allowed() {
    for (decision, denial, field) in [
        (
            Decision::Refused,
            Denial::Refused,
            "; shell=refused-by-engineer:sh",
        ),
        (Decision::TimedOut, Denial::TimedOut, ""),
    ] {
        let (r, archive) = archived(decision);
        r.set("acme", VALUE, vec![], SecretApproval::Allow);
        r.vault
            .change_policy("acme", |s| s.allow_shell = true)
            .unwrap();
        let err = r.run(&["sh", "-c", "true"], &caller(None)).unwrap_err();
        assert!(matches!(err, Error::Denied(d) if d == denial), "{err:?}");
        let rule = format!("denied: run: {}{field}", denial.reason());
        assert_eq!(rules(&archive), [Some(rule)]);
        assert_eq!(r.rows("acme")[0].action, SecretAction::Denied);
    }
}

#[test]
fn a_command_without_a_shell_is_unaffected_by_the_rule() {
    let (r, archive) = archived(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::AlwaysAsk);
    let out = r.run(&["true", "-c", "x"], &caller(None)).unwrap();
    assert_eq!(out.exit_code, Some(0));
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.shell, None);
    assert_eq!(
        rules(&archive),
        [Some("approved: run".to_owned()), None],
        "no shell field"
    );
}

#[test]
fn a_secret_use_row_written_before_the_shell_field_still_reads() {
    let (_r, archive) = archived(Decision::Approved);
    let old = sources::secret_use(SecretUse {
        session: Some("s-1"),
        repo: None,
        cwd: None,
        secret: "acme",
        action: "denied",
        exit_code: None,
        reason: Some("run: out of scope"),
        engineer: false,
        shell: None,
    });
    archive.append(old).unwrap();
    assert_eq!(
        rules(&archive),
        [Some("denied: run: out of scope".to_owned())]
    );
}

#[test]
fn an_allowed_shell_behind_a_plain_wrapper_still_shows_a_card() {
    let (r, archive) = archived(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    r.vault
        .change_policy("acme", |s| s.allow_shell = true)
        .unwrap();
    let out = r.run(&["/usr/bin/time", "sh", "-c", "true"], &caller(None));
    assert_eq!(out.unwrap().exit_code, Some(0));
    assert_eq!(r.asked(), 1, "a cardless wrapper does not hide the shell");
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.shell.as_deref(), Some("sh"));
    assert_eq!(
        rules(&archive)[0].as_deref(),
        Some("approved: run; shell=allowed:sh")
    );
}

#[test]
fn an_agent_chosen_interpreter_name_never_reaches_the_audit_row() {
    let (r, archive) = archived(Decision::Approved);
    r.set("acme", VALUE, vec![], SecretApproval::Allow);
    let word = "python_token=hunter2-fake-2026";
    let err = r.run(&[word, "-c", "x"], &caller(None)).unwrap_err();
    assert!(matches!(&err, Error::Shell(w) if w == "python"), "{err:?}");
    assert!(!err.to_string().contains("hunter2"), "{err}");
    let rows = r.rows("acme");
    let reason = rows[0].reason.as_deref().unwrap();
    assert!(reason.contains("(python)"), "{reason}");
    assert!(!format!("{rows:?}").contains("hunter2"), "{rows:?}");
    let rules = rules(&archive);
    assert!(!format!("{rules:?}").contains("hunter2"), "{rules:?}");
}

#[test]
fn twins_are_listed_by_their_own_name_in_the_project_and_global_with_a_prefix() {
    let (mine, theirs) = (RepoId::new(), RepoId::new());
    let policies = vec![
        policy("GITLAB_TOKEN", vec![], SecretDelivery::Broker, ""),
        policy(
            "GITLAB_TOKEN~1a2b3c4d",
            vec![mine],
            SecretDelivery::Broker,
            "",
        ),
        policy(
            "GITLAB_TOKEN~5e6f7a8b",
            vec![theirs],
            SecretDelivery::Broker,
            "",
        ),
        policy("CONSUL~9c0d1e2f", vec![mine], SecretDelivery::Broker, ""),
    ];
    let here = caller(Some(mine));
    let got = listing(policies.clone(), Vec::new(), &here);
    let names: Vec<&str> = got.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["CONSUL", "GITLAB_TOKEN", "global:GITLAB_TOKEN"]);
    assert!(
        got[1].how.contains("name=\"GITLAB_TOKEN\""),
        "{}",
        got[1].how
    );
    assert_eq!(
        stored_name(&policies, &here, "GITLAB_TOKEN"),
        "GITLAB_TOKEN~1a2b3c4d"
    );
    assert_eq!(
        stored_name(&policies, &here, "global:GITLAB_TOKEN"),
        "GITLAB_TOKEN"
    );
    assert_eq!(stored_name(&policies, &here, "CONSUL"), "CONSUL~9c0d1e2f");
    let nowhere = caller(None);
    let alone: Vec<String> = listing(policies.clone(), Vec::new(), &nowhere)
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert_eq!(alone, ["GITLAB_TOKEN"], "only the global one, unprefixed");
    assert_eq!(
        stored_name(&policies, &nowhere, "GITLAB_TOKEN"),
        "GITLAB_TOKEN"
    );
}

#[test]
fn a_twin_given_as_a_session_variable_is_listed_by_its_own_name() {
    let mine = RepoId::new();
    let rows = vec![env_row("GITLAB_TOKEN", Some("GITLAB_TOKEN~1a2b3c4d"))];
    let policies = vec![
        policy("GITLAB_TOKEN", vec![], SecretDelivery::Broker, ""),
        policy(
            "GITLAB_TOKEN~1a2b3c4d",
            vec![mine],
            SecretDelivery::Broker,
            "",
        ),
    ];
    let got = listing(policies, rows, &caller(Some(mine)));
    let named: Vec<(&str, &str)> = got.iter().map(|l| (l.name.as_str(), l.delivery)).collect();
    assert_eq!(
        named,
        [("GITLAB_TOKEN", "env"), ("global:GITLAB_TOKEN", "broker")]
    );
}

#[test]
fn a_leading_tilde_in_an_argument_becomes_home_as_a_shell_would() {
    let home = Some(std::path::Path::new("/home/acme"));
    assert_eq!(tilde("~/dev/vault.yml", home), "/home/acme/dev/vault.yml");
    assert_eq!(tilde("~", home), "/home/acme");
    assert_eq!(
        tilde("--vault-id=~/dev/id", home),
        "--vault-id=/home/acme/dev/id"
    );
    assert_eq!(tilde("a~/b", home), "a~/b");
    assert_eq!(tilde("~other/x", home), "~other/x");
    assert_eq!(tilde("KEY=~/x", home), "KEY=~/x", "only an option's value");
    assert_eq!(tilde("~/x", None), "~/x", "no home: left as is");
}
