use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;

use mono_core::settings::{Setting, Settings};
use mono_core::store::secrets::VaultAudit;

use super::*;
use crate::vault::identity::mock;

const VALUE: &str = "tok-0123456789-value";

struct Dir {
    _tmp: tempfile::TempDir,
    db: PathBuf,
}

fn dir() -> Dir {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    Dir { _tmp: tmp, db }
}

fn audit(v: &Vault) -> Vec<VaultAudit> {
    secrets::vault_audit_list(v.lock_store().conn()).unwrap()
}

fn row(a: &VaultAudit) -> (Option<&str>, VaultActor, VaultAction, VaultOutcome) {
    (a.name.as_deref(), a.actor, a.action, a.outcome)
}

#[test]
fn a_vault_is_created_then_reopened_with_its_values() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    assert!(v.names().unwrap().is_empty());
    v.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    drop(v);
    let v = Vault::open(&d.db, &k).unwrap();
    assert_eq!(v.names().unwrap(), vec!["a"]);
    let got = v.get("a", VaultActor::Broker).unwrap().unwrap();
    assert_eq!(got.as_str(), VALUE);
    let file = d.db.with_file_name("secrets.vault");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn set_get_remove_and_names_each_write_one_audit_row() {
    use {VaultAction as A, VaultActor as W, VaultOutcome as O};
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("b", "2", vec![], SecretApproval::RunOnly).unwrap();
    v.set("a", "1", vec![], SecretApproval::RunOnly).unwrap();
    assert_eq!(v.names().unwrap(), vec!["a", "b"]);
    assert!(v.get("zz", VaultActor::Broker).unwrap().is_none());
    assert!(v.remove("a").unwrap());
    assert!(!v.remove("a").unwrap());
    assert!(v.get("a", VaultActor::Broker).unwrap().is_none());
    let rows = audit(&v);
    let rows: Vec<_> = rows.iter().map(row).collect();
    assert_eq!(
        rows,
        vec![
            (Some("b"), W::Engineer, A::Set, O::Ok),
            (Some("a"), W::Engineer, A::Set, O::Ok),
            (None, W::Engineer, A::Names, O::Ok),
            (Some("zz"), W::Broker, A::Get, O::Absent),
            (Some("a"), W::Engineer, A::Remove, O::Ok),
            (Some("a"), W::Engineer, A::Remove, O::Absent),
            (Some("a"), W::Broker, A::Get, O::Absent),
        ]
    );
}

#[test]
fn policy_lives_in_the_store_and_a_reset_replaces_it() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    let repo = RepoId::new();
    v.set("a", "1", vec![repo], SecretApproval::RunOnly)
        .unwrap();
    v.set("a", "2", vec![], SecretApproval::Allow).unwrap();
    let s = secrets::get_by_name(v.lock_store().conn(), "a")
        .unwrap()
        .unwrap();
    assert_eq!(s.scope, Vec::<RepoId>::new());
    assert_eq!(s.approval, SecretApproval::Allow);
    assert!(v.remove("a").unwrap());
    let kept = secrets::get_by_name(v.lock_store().conn(), "a").unwrap();
    assert!(kept.is_some(), "policy survives a removed value");
}

#[test]
fn nothing_in_the_database_holds_a_value() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    v.get("a", VaultActor::Broker).unwrap();
    drop(v);
    for name in ["m.db", "m.db-wal", "secrets.vault"] {
        let bytes = std::fs::read(d.db.with_file_name(name)).unwrap_or_default();
        let found = bytes.windows(VALUE.len()).any(|w| w == VALUE.as_bytes());
        assert!(!found, "{name} holds the value");
    }
}

#[test]
fn a_failed_write_is_audited_as_failed() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    let parent = d.db.parent().unwrap();
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o500)).unwrap();
    let err = v.set("a", VALUE, vec![], SecretApproval::Allow);
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let err = err.unwrap_err();
    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    assert!(!format!("{err} {err:?}").contains(VALUE));
    let last = audit(&v).pop().unwrap();
    assert_eq!(
        row(&last),
        (
            Some("a"),
            VaultActor::Engineer,
            VaultAction::Set,
            VaultOutcome::Failed
        )
    );
    assert!(v.names().unwrap().is_empty());
}

#[test]
fn a_plain_row_moves_into_the_vault_on_install() {
    let (d, k) = (dir(), mock());
    {
        let s = Store::open(&d.db).unwrap();
        secrets::set_value(s.conn(), "linear.token", VALUE).unwrap();
    }
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    assert_eq!(
        v.names().unwrap(),
        Vec::<String>::new(),
        "open alone moves nothing"
    );
    v.install(&d.db).unwrap();
    assert_eq!(v.names().unwrap(), vec!["linear.token"]);
    let got = v.get("linear.token", VaultActor::App).unwrap().unwrap();
    assert_eq!(got.as_str(), VALUE);
    let conn_rows = secrets::plain_names(v.lock_store().conn()).unwrap();
    assert!(conn_rows.is_empty());
    let policy = secrets::get_by_name(v.lock_store().conn(), "linear.token")
        .unwrap()
        .unwrap();
    assert_eq!(policy.approval, SecretApproval::AlwaysAsk);
    let first = audit(&v);
    assert_eq!(
        row(&first[1]),
        (
            Some("linear.token"),
            VaultActor::Migration,
            VaultAction::Migrate,
            VaultOutcome::Ok
        )
    );
    drop(v);
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.install(&d.db).unwrap();
    assert!(secrets::remove_source(&d.db));
    let migrations = audit(&v)
        .iter()
        .filter(|a| a.action == VaultAction::Migrate)
        .count();
    assert_eq!(migrations, 1, "a second install moves nothing");
}

#[test]
fn a_migration_that_cannot_write_keeps_the_row_and_audits_failure() {
    let (d, k) = (dir(), mock());
    {
        let s = Store::open(&d.db).unwrap();
        secrets::set_value(s.conn(), "linear.token", VALUE).unwrap();
    }
    let file = d.db.with_file_name("secrets.vault");
    std::fs::create_dir(file.with_file_name("secrets.vault.tmp")).unwrap();
    std::fs::write(file.with_file_name("secrets.vault.tmp/x"), b"x").unwrap();
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    let err = v.install(&d.db).unwrap_err();
    assert!(!secrets::remove_source(&d.db), "a failed move uninstalls");
    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    let s = Store::open(&d.db).unwrap();
    assert_eq!(
        secrets::plain_names(s.conn()).unwrap(),
        vec!["linear.token"]
    );
    let rows = secrets::vault_audit_list(s.conn()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, VaultOutcome::Failed);
}

#[test]
fn a_vault_file_without_its_keyring_entry_is_refused() {
    let (d, k) = (dir(), mock());
    Vault::open(&d.db, &k)
        .unwrap()
        .set("a", "1", vec![], SecretApproval::Allow)
        .unwrap();
    let err = Vault::open(&d.db, &mock()).unwrap_err();
    assert!(matches!(err, Error::MissingKey { .. }), "{err:?}");
    assert!(err.to_string().contains("secrets.vault"));
}

#[test]
fn two_data_dirs_have_two_keys_and_a_copied_file_is_foreign() {
    let (a, b, k) = (dir(), dir(), mock());
    let va = Vault::open(&a.db, &k).unwrap();
    va.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    let vb = Vault::open(&b.db, &k).unwrap();
    vb.set("b", "2", vec![], SecretApproval::Allow).unwrap();
    drop(vb);
    std::fs::copy(
        a.db.with_file_name("secrets.vault"),
        b.db.with_file_name("secrets.vault"),
    )
    .unwrap();
    let err = Vault::open(&b.db, &k).unwrap_err();
    assert!(matches!(err, Error::Foreign { .. }), "{err:?}");
    assert!(!format!("{err} {err:?}").contains(VALUE));
}

#[test]
fn a_corrupt_file_is_an_error_naming_the_file_only() {
    let (d, k) = (dir(), mock());
    Vault::open(&d.db, &k)
        .unwrap()
        .set("a", "1", vec![], SecretApproval::Allow)
        .unwrap();
    std::fs::write(d.db.with_file_name("secrets.vault"), VALUE).unwrap();
    let err = Vault::open(&d.db, &k).unwrap_err();
    assert!(matches!(err, Error::Corrupt { .. }), "{err:?}");
    let shown = format!("{err} {err:?}");
    assert!(
        shown.contains("secrets.vault") && !shown.contains(VALUE),
        "{shown}"
    );
}

#[test]
fn an_unusable_directory_or_store_is_an_error() {
    let k = mock();
    let gone = dir();
    let missing = gone.db.with_file_name("missing").join("m.db");
    let err = Vault::open(&missing, &k).unwrap_err();
    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    let d = dir();
    std::fs::create_dir(&d.db).unwrap();
    let err = Vault::open(&d.db, &k).unwrap_err();
    assert!(matches!(err, Error::Store(_)), "{err:?}");
}

#[test]
fn a_failing_keyring_fails_the_open() {
    struct Locked;
    impl Keyring for Locked {
        fn read(&self, _: &str) -> Result<Option<Zeroizing<String>>, KeyringError> {
            Ok(None)
        }
        fn write(&self, _: &str, _: &str) -> Result<(), KeyringError> {
            Err(KeyringError("locked or unavailable".into()))
        }
    }
    let d = dir();
    let err = Vault::open(&d.db, &Locked).unwrap_err();
    assert!(matches!(err, Error::Keyring(_)), "{err:?}");
}

#[test]
fn debug_output_of_the_vault_and_its_errors_holds_no_value() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    let shown = format!("{v:?}");
    assert!(
        shown.contains("entries: 1") && !shown.contains(VALUE),
        "{shown}"
    );
    let e = Error::from(mono_core::store::Error::Cycle);
    assert!(e.to_string().starts_with("vault store:"));
}

#[test]
fn outcome_of_maps_presence() {
    assert_eq!(outcome_of(true), VaultOutcome::Ok);
    assert_eq!(outcome_of(false), VaultOutcome::Absent);
    let s = new_secret("n", vec![], SecretApproval::RunOnly);
    assert_eq!(
        (s.name.as_str(), s.approval),
        ("n", SecretApproval::RunOnly)
    );
}

#[test]
fn installed_vault_serves_store_values_as_the_app() {
    let (d, k) = (dir(), mock());
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.install(&d.db).unwrap();
    let s = Store::open(&d.db).unwrap();
    let c = s.conn();
    assert!(!secrets::has_value(c, "linear.token").unwrap());
    secrets::set_value(c, "linear.token", VALUE).unwrap();
    assert!(secrets::has_value(c, "linear.token").unwrap());
    assert_eq!(
        secrets::value(c, "linear.token").unwrap().as_deref(),
        Some(VALUE)
    );
    assert!(secrets::plain_names(c).unwrap().is_empty());
    assert!(secrets::clear_value(c, "linear.token").unwrap());
    assert!(!secrets::clear_value(c, "linear.token").unwrap());
    let policy = secrets::get_by_name(c, "linear.token").unwrap().unwrap();
    assert_eq!(policy.approval, SecretApproval::AlwaysAsk);
    assert!(audit(&v).iter().all(|a| a.actor == VaultActor::App));
    assert_eq!(audit(&v).len(), 6);
    assert!(secrets::remove_source(&d.db));
}

#[test]
fn source_errors_reach_the_store_as_text_without_the_value() {
    let (d, k) = (dir(), mock());
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    let src = Source(v);
    let parent = d.db.parent().unwrap();
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o500)).unwrap();
    let put = src.put("linear.token", VALUE);
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let err = put.unwrap_err();
    assert!(
        err.contains("secrets.vault") && !err.contains(VALUE),
        "{err}"
    );
}

fn one_reply(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/graphql", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut req = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = sock.read(&mut buf).unwrap();
            req.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&req).into_owned();
            if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                let len = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if rest.len() >= len || n == 0 {
                    break;
                }
            }
        }
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(reply.as_bytes()).unwrap();
        String::from_utf8_lossy(&req).into_owned()
    });
    (endpoint, handle)
}

#[test]
fn the_linear_token_goes_settings_to_vault_to_client_header() {
    use crate::linear::client::{Client, Secret as Key};
    const TOKEN: &str = "lin_api_vault_round_trip_0123";
    let (d, k) = (dir(), mock());
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.install(&d.db).unwrap();
    let settings = Settings::open_at(&d.db).unwrap();
    settings.set_secret(Setting::LinearToken, TOKEN).unwrap();
    assert_eq!(v.names().unwrap(), vec!["linear.token"]);
    let read = settings.secret(Setting::LinearToken).unwrap().unwrap();

    let (endpoint, server) = one_reply(r#"{"data":{"ok":true}}"#);
    let client = Client::new(endpoint, Key::new(read)).unwrap();
    let got: serde_json::Value = client.query("query { ok }", serde_json::json!({})).unwrap();
    assert_eq!(got["ok"], true);
    let request = server.join().unwrap().to_ascii_lowercase();
    assert!(
        request.contains(&format!("authorization: {TOKEN}")),
        "{request}"
    );
    assert!(secrets::remove_source(&d.db));
}

#[test]
fn install_on_plain_rows_moves_each_and_audits_each_move() {
    let (d, k) = (dir(), mock());
    {
        let s = Store::open(&d.db).unwrap();
        secrets::set_value(s.conn(), "a.token", "va-0123").unwrap();
        secrets::set_value(s.conn(), "linear.token", "vb-4567").unwrap();
    }
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.install(&d.db).unwrap();
    let s = Store::open(&d.db).unwrap();
    assert!(secrets::plain_names(s.conn()).unwrap().is_empty());
    let a = v.get("a.token", VaultActor::Broker).unwrap().unwrap();
    assert_eq!(a.as_str(), "va-0123");
    assert_eq!(
        secrets::value(s.conn(), "linear.token").unwrap().as_deref(),
        Some("vb-4567")
    );
    let moves: Vec<_> = audit(&v)
        .into_iter()
        .filter(|a| a.action == VaultAction::Migrate)
        .map(|a| (a.name.unwrap(), a.actor, a.outcome))
        .collect();
    assert_eq!(
        moves,
        vec![
            (
                "a.token".to_owned(),
                VaultActor::Migration,
                VaultOutcome::Ok
            ),
            (
                "linear.token".to_owned(),
                VaultActor::Migration,
                VaultOutcome::Ok
            ),
        ]
    );
    assert!(secrets::remove_source(&d.db));
}

#[test]
fn the_store_is_never_served_a_name_that_is_not_a_secret_setting() {
    let (d, k) = (dir(), mock());
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.set("deploy.token", VALUE, vec![], SecretApproval::Allow)
        .unwrap();
    v.install(&d.db).unwrap();
    let s = Store::open(&d.db).unwrap();
    let c = s.conn();
    for err in [
        secrets::value(c, "deploy.token").map(|_| ()).unwrap_err(),
        secrets::has_value(c, "deploy.token")
            .map(|_| ())
            .unwrap_err(),
        secrets::set_value(c, "deploy.token", "other").unwrap_err(),
        secrets::clear_value(c, "deploy.token")
            .map(|_| ())
            .unwrap_err(),
    ] {
        let text = err.to_string();
        assert!(text.contains("not a setting the vault serves"), "{text}");
        assert!(!text.contains(VALUE));
    }
    let kept = v.get("deploy.token", VaultActor::Broker).unwrap().unwrap();
    assert_eq!(kept.as_str(), VALUE);
    assert!(secrets::remove_source(&d.db));
}

#[test]
fn a_migrated_value_leaves_no_bytes_in_the_database_files() {
    let (d, k) = (dir(), mock());
    {
        let s = Store::open(&d.db).unwrap();
        secrets::set_value(s.conn(), "linear.token", VALUE).unwrap();
    }
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.install(&d.db).unwrap();
    assert!(secrets::remove_source(&d.db));
    assert_eq!(v.names().unwrap(), vec!["linear.token"]);
    for name in ["m.db", "m.db-wal", "secrets.vault"] {
        let bytes = std::fs::read(d.db.with_file_name(name)).unwrap_or_default();
        let found = bytes.windows(VALUE.len()).any(|w| w == VALUE.as_bytes());
        assert!(!found, "{name} still holds the migrated value");
    }
}

#[test]
fn a_symlinked_vault_is_refused_on_open_without_a_new_key() {
    let (d, k) = (dir(), mock());
    let target = d.db.with_file_name("elsewhere.age");
    std::os::unix::fs::symlink(&target, d.db.with_file_name("secrets.vault")).unwrap();
    let err = Vault::open(&d.db, &k).unwrap_err();
    assert!(matches!(err, Error::MissingKey { .. }), "{err:?}");
    assert!(!target.exists());
}

#[test]
fn a_plain_write_before_a_late_install_lands_once_and_the_newer_wins() {
    let (d, k) = (dir(), mock());
    {
        let v = Arc::new(Vault::open(&d.db, &k).unwrap());
        v.install(&d.db).unwrap();
        let s = Store::open(&d.db).unwrap();
        secrets::set_value(s.conn(), "linear.token", "lin-old").unwrap();
        assert!(secrets::remove_source(&d.db));
    }
    let s = Store::open(&d.db).unwrap();
    secrets::set_value(s.conn(), "linear.token", "lin-new").unwrap();
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.install(&d.db).unwrap();
    assert_eq!(v.names().unwrap(), vec!["linear.token"]);
    let got = secrets::value(s.conn(), "linear.token").unwrap();
    assert_eq!(got.as_deref(), Some("lin-new"));
    assert!(secrets::plain_names(s.conn()).unwrap().is_empty());
    assert!(secrets::remove_source(&d.db));
}

#[test]
fn a_vault_write_after_install_beats_an_older_plain_row() {
    let (d, k) = (dir(), mock());
    let s = Store::open(&d.db).unwrap();
    secrets::set_value(s.conn(), "linear.token", "lin-plain").unwrap();
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    secrets::install_source(&d.db, Arc::new(Source(v.clone())));
    secrets::set_value(s.conn(), "linear.token", "lin-vault").unwrap();
    v.migrate_plain().unwrap();
    let got = secrets::value(s.conn(), "linear.token").unwrap();
    assert_eq!(got.as_deref(), Some("lin-vault"));
    assert!(secrets::plain_names(s.conn()).unwrap().is_empty());
    let moves = audit(&v)
        .iter()
        .filter(|a| a.action == VaultAction::Migrate)
        .count();
    assert_eq!(moves, 1);
    assert!(secrets::remove_source(&d.db));
}

fn breaker(d: &Dir) -> rusqlite::Connection {
    rusqlite::Connection::open(&d.db).unwrap()
}

fn with_plain_row() -> (Dir, Arc<Vault>) {
    let (d, k) = (dir(), mock());
    {
        let s = Store::open(&d.db).unwrap();
        secrets::set_value(s.conn(), "linear.token", VALUE).unwrap();
    }
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    (d, v)
}

#[test]
fn a_migration_without_its_table_fails_with_no_audit_row() {
    let (d, v) = with_plain_row();
    breaker(&d)
        .execute_batch("DROP TABLE secret_value")
        .unwrap();
    let err = v.install(&d.db).unwrap_err();
    assert!(matches!(err, Error::Store(_)), "{err:?}");
    assert!(audit(&v).is_empty());
}

#[test]
fn a_migration_inside_a_transaction_cannot_begin() {
    let (d, v) = with_plain_row();
    v.lock_store().conn().execute_batch("BEGIN").unwrap();
    let err = v.install(&d.db).unwrap_err();
    assert!(
        matches!(&err, Error::Store(m) if !m.contains(VALUE)),
        "{err:?}"
    );
}

#[test]
fn a_migration_whose_row_cannot_be_read_keeps_it_and_audits_failure() {
    let (d, v) = with_plain_row();
    breaker(&d)
        .execute_batch("UPDATE secret_value SET value = X'00ff'")
        .unwrap();
    let err = v.install(&d.db).unwrap_err();
    assert!(matches!(err, Error::Store(_)), "{err:?}");
    let rows = audit(&v);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, VaultOutcome::Failed);
}

#[test]
fn a_migration_that_cannot_clear_or_audit_a_row_is_rolled_back() {
    for (trigger, name) in [
        (
            "CREATE TRIGGER stop BEFORE DELETE ON secret_value \
             BEGIN SELECT RAISE(ABORT, 'no'); END",
            "clear",
        ),
        (
            "CREATE TRIGGER stop BEFORE INSERT ON vault_audit WHEN NEW.outcome = 'ok' \
             BEGIN SELECT RAISE(ABORT, 'no'); END",
            "audit",
        ),
    ] {
        let (d, v) = with_plain_row();
        breaker(&d).execute_batch(trigger).unwrap();
        let err = v.install(&d.db).unwrap_err();
        assert!(matches!(err, Error::Store(_)), "{name}: {err:?}");
        let s = Store::open(&d.db).unwrap();
        assert_eq!(
            secrets::plain_names(s.conn()).unwrap(),
            vec!["linear.token"],
            "{name}"
        );
    }
}

#[test]
fn source_calls_that_cannot_be_audited_are_text_errors_without_the_value() {
    let (d, k) = (dir(), mock());
    let v = Arc::new(Vault::open(&d.db, &k).unwrap());
    v.install(&d.db).unwrap();
    let src = Source(v);
    src.put("linear.token", VALUE).unwrap();
    breaker(&d)
        .execute_batch(
            "CREATE TRIGGER stop BEFORE INSERT ON vault_audit \
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();
    let errors = [
        src.get("linear.token").unwrap_err(),
        src.remove("linear.token").unwrap_err(),
        src.contains("linear.token").unwrap_err(),
    ];
    for e in errors {
        assert!(!e.contains(VALUE), "{e}");
    }
    assert!(secrets::remove_source(&d.db));
}

#[test]
fn every_value_is_read_for_redaction_with_one_broker_get_each() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    v.set("b", "second-value-1", vec![], SecretApproval::Allow)
        .unwrap();
    let before = audit(&v).len();
    let mut got: Vec<String> = v
        .values()
        .unwrap()
        .iter()
        .map(|(_, z)| z.to_string())
        .collect();
    got.sort();
    assert_eq!(got, ["second-value-1", VALUE]);
    let rows = audit(&v);
    let new: Vec<_> = rows[before..].iter().map(row).collect();
    assert_eq!(new.len(), 2);
    assert!(
        new.iter()
            .all(|r| r.1 == VaultActor::Broker && r.2 == VaultAction::Get)
    );
    let slot = crate::broker::VaultSlot::default();
    let _ = slot.set(Arc::new(v));
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let resolve: Arc<crate::proxy::Resolve> = Arc::new(|_: &Path| Err("unused".into()));
    let hub = crate::proxy::Hub::new(rt.handle().clone(), None, resolve).with_vault(slot);
    assert_eq!(hub.values().0.len(), 2);
}

#[test]
fn rename_moves_value_and_policy_and_keeps_the_history() {
    use mono_core::domain::SecretAction;
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("old", VALUE, vec![], SecretApproval::RunOnly)
        .unwrap();
    v.set("taken", "x", vec![], SecretApproval::Allow).unwrap();
    let id = v.policy("old").unwrap().unwrap().id;
    v.record_given(&["old".into()], &uuid::Uuid::now_v7().to_string())
        .unwrap();
    assert!(v.rename("old", "taken").is_err(), "a taken name is refused");
    v.rename("old", "new").unwrap();
    assert_eq!(v.names().unwrap(), vec!["new", "taken"]);
    assert_eq!(
        v.get("new", VaultActor::Broker).unwrap().unwrap().as_str(),
        VALUE
    );
    let p = v.policy("new").unwrap().unwrap();
    assert_eq!((p.id, p.approval), (id, SecretApproval::RunOnly));
    assert!(v.policy("old").unwrap().is_none());
    let rows = secrets::audit_for(v.lock_store().conn(), id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, SecretAction::Env);
    assert!(rows[0].session.is_some());
    drop(v);
    let v = Vault::open(&d.db, &k).unwrap();
    assert_eq!(v.names().unwrap(), vec!["new", "taken"], "on disk");
}

#[test]
fn rename_of_a_policy_without_a_value_renames_the_policy() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    assert!(v.remove("a").unwrap());
    v.rename("a", "b").unwrap();
    assert!(v.names().unwrap().is_empty());
    assert!(v.policy("b").unwrap().is_some());
}

#[test]
fn put_value_keeps_the_policy_and_delete_drops_both() {
    use mono_core::domain::SecretDelivery;
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    let repo = RepoId::new();
    v.set("a", "1", vec![repo], SecretApproval::Allow).unwrap();
    v.change_policy("a", |s| s.delivery = SecretDelivery::File)
        .unwrap();
    v.put_value("a", VALUE).unwrap();
    let p = v.policy("a").unwrap().unwrap();
    assert_eq!(
        (p.scope, p.approval, p.delivery),
        (vec![repo], SecretApproval::Allow, SecretDelivery::File)
    );
    v.put_value("fresh", VALUE).unwrap();
    let p = v.policy("fresh").unwrap().unwrap();
    assert_eq!((p.scope.len(), p.approval), (0, SecretApproval::AlwaysAsk));
    assert_eq!(v.ensure_policy("fresh").unwrap().id, p.id, "kept");
    assert!(v.delete("a").unwrap());
    assert!(v.policy("a").unwrap().is_none());
    assert!(v.get("a", VaultActor::Broker).unwrap().is_none());
    assert!(!v.delete("a").unwrap());
    v.change_policy("bare", |s| s.approval = SecretApproval::RunOnly)
        .unwrap();
    assert_eq!(
        v.policy("bare").unwrap().unwrap().approval,
        SecretApproval::RunOnly
    );
}

#[test]
fn record_given_skips_names_without_policy_and_bad_session_ids() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    v.record_given(&["a".into(), "none".into()], "not-a-uuid")
        .unwrap();
    let id = v.policy("a").unwrap().unwrap().id;
    let rows = secrets::audit_for(v.lock_store().conn(), id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].session, None);
}

fn legacy_fixture(name: &str) -> Vec<u8> {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/vault-age/"
    );
    std::fs::read(format!("{dir}{name}")).unwrap()
}

fn legacy_vault(d: &Dir, k: &dyn Keyring, name: &str) -> PathBuf {
    let dir = std::fs::canonicalize(d.db.parent().unwrap()).unwrap();
    let legacy = dir.join(file::LEGACY_NAME);
    std::fs::write(&legacy, legacy_fixture(name)).unwrap();
    let identity = String::from_utf8(legacy_fixture("identity.txt")).unwrap();
    k.write(&keyring_user(&legacy), &identity).unwrap();
    legacy
}

#[test]
fn a_vault_age_of_an_older_version_is_moved_in_once_and_kept_as_a_backup() {
    let (d, k) = (dir(), mock());
    let legacy = legacy_vault(&d, &k, "small.age");
    let v = Vault::open(&d.db, &k).unwrap();
    assert_eq!(v.names().unwrap(), vec!["acme-token", "deploy"]);
    let got = v.get("deploy", VaultActor::Broker).unwrap().unwrap();
    assert_eq!(got.as_str(), "päss \"q\" \\ end");
    drop(v);
    let new = legacy.with_file_name(file::FILE_NAME);
    let backup = legacy.with_file_name(file::LEGACY_BACKUP);
    assert!(!legacy.exists() && backup.exists() && new.exists());
    assert_eq!(std::fs::read(&backup).unwrap(), legacy_fixture("small.age"));
    let raw = std::fs::read(&new).unwrap();
    assert!(raw.starts_with(file::MAGIC));
    assert!(!raw.windows(6).any(|w| w == b"s3cr3t"));
    k.write(&keyring_user(&legacy), "gone").unwrap();
    let v = Vault::open(&d.db, &k).unwrap();
    let token = v.get("acme-token", VaultActor::Broker).unwrap().unwrap();
    assert_eq!(token.as_str(), "s3cr3t-value-ENG-1");
}

#[test]
fn a_crash_after_the_new_file_leaves_both_and_the_new_one_is_read() {
    let (d, k) = (dir(), mock());
    let legacy = legacy_vault(&d, &k, "small.age");
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("added", VALUE, vec![], SecretApproval::Allow)
        .unwrap();
    drop(v);
    std::fs::rename(legacy.with_file_name(file::LEGACY_BACKUP), &legacy).unwrap();
    let v = Vault::open(&d.db, &k).unwrap();
    assert_eq!(v.names().unwrap(), vec!["acme-token", "added", "deploy"]);
    assert!(legacy.exists(), "the old file is left alone");
}

#[test]
fn a_vault_age_without_its_identity_or_unreadable_is_refused_and_kept() {
    let (d, k) = (dir(), mock());
    let legacy = legacy_vault(&d, &k, "small.age");
    let err = Vault::open(&d.db, &mock()).unwrap_err();
    assert!(matches!(err, Error::MissingKey { .. }), "{err:?}");
    assert!(err.to_string().contains("vault.age"), "{err}");
    let new = legacy.with_file_name(file::FILE_NAME);
    assert!(!new.exists() && legacy.exists());
    let other = mock();
    let hrp = bech32::Hrp::parse("age-secret-key-").unwrap();
    let foreign = bech32::encode::<bech32::Bech32>(hrp, &[7u8; 32]).unwrap();
    other
        .write(&keyring_user(&legacy), &foreign.to_uppercase())
        .unwrap();
    let err = Vault::open(&d.db, &other).unwrap_err();
    assert!(matches!(err, Error::Foreign { .. }), "{err:?}");
    let bad = mock();
    bad.write(&keyring_user(&legacy), "nope").unwrap();
    let err = Vault::open(&d.db, &bad).unwrap_err();
    assert!(matches!(err, Error::Keyring(_)), "{err:?}");
    std::fs::write(&legacy, b"age-encryption.org/v1\nbroken").unwrap();
    let err = Vault::open(&d.db, &k).unwrap_err();
    assert!(matches!(err, Error::Corrupt { .. }), "{err:?}");
    assert!(!new.exists() && legacy.exists());
}

#[test]
fn a_vault_age_that_cannot_be_renamed_after_the_move_is_an_io_error() {
    let (d, k) = (dir(), mock());
    let legacy = legacy_vault(&d, &k, "empty.age");
    std::fs::create_dir(legacy.with_file_name(file::LEGACY_BACKUP)).unwrap();
    std::fs::write(legacy.with_file_name("vault.age.migrated/x"), b"x").unwrap();
    let err = Vault::open(&d.db, &k).unwrap_err();
    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    assert!(
        legacy.with_file_name(file::FILE_NAME).exists(),
        "written first"
    );
}

#[test]
fn values_for_remask_are_read_as_the_app_one_row_each() {
    let (d, k) = (dir(), mock());
    let v = Vault::open(&d.db, &k).unwrap();
    v.set("a", VALUE, vec![], SecretApproval::Allow).unwrap();
    let got = v.values_for_remask().unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].0.as_str(), got[0].1.as_str()), ("a", VALUE));
    let last = audit(&v).into_iter().last().unwrap();
    assert_eq!(
        row(&last),
        (
            Some("a"),
            VaultActor::App,
            VaultAction::Get,
            VaultOutcome::Ok
        )
    );
}
