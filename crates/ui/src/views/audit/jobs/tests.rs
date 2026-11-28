use mono_agents::audit::{AuditStore, Entry, Kind, Source};

use super::*;

const OUTPUT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/audit/post-hook-output.txt"
));

fn row(kind: Kind, source: Source, subject: &str, call: &str, parent: Option<i64>) -> Entry {
    let mut e = Entry::new(kind, "agent", subject, "allowed").with_source(source);
    e.session = Some("0192f0a0-0000-7000-8000-000000000000".into());
    e.tool_use_id = Some(call.to_owned());
    e.parent = parent;
    e
}

fn call(s: &AuditStore) -> [i64; 5] {
    let pre1 = s
        .append(row(
            Kind::Command,
            Source::PreHook,
            r#"["cargo","test"]"#,
            "toolu_1",
            None,
        ))
        .unwrap();
    let pre2 = s
        .append(row(
            Kind::Command,
            Source::PreHook,
            r#"["head"]"#,
            "toolu_1",
            None,
        ))
        .unwrap();
    let post1 = s
        .append(row(
            Kind::Command,
            Source::PostHook,
            r#"["cargo","test"]"#,
            "toolu_1",
            None,
        ))
        .unwrap();
    let post2 = s
        .append(row(
            Kind::Command,
            Source::PostHook,
            r#"["head"]"#,
            "toolu_1",
            None,
        ))
        .unwrap();
    let mut out = row(
        Kind::Output,
        Source::PostHook,
        r#"["cargo","test"]"#,
        "toolu_1",
        Some(pre1),
    );
    out.payload = Some(OUTPUT.to_owned());
    let out = s.append(out).unwrap();
    s.flush().unwrap();
    [pre1, pre2, post1, post2, out]
}

#[test]
fn every_command_of_a_call_shows_the_calls_console_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let ids = call(&s);
    for id in ids {
        let f = facts(Some(&s), id).unwrap();
        assert_eq!(f.answer.text.as_ref(), OUTPUT, "event {id}");
        assert!(!f.docs.0[3].rows.is_empty(), "event {id} draws its rows");
    }
}

#[test]
fn a_command_without_output_shows_none() {
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let id = s
        .append(row(
            Kind::Command,
            Source::PreHook,
            r#"["ls"]"#,
            "toolu_2",
            None,
        ))
        .unwrap();
    s.flush().unwrap();
    assert!(facts(Some(&s), id).unwrap().answer.text.is_empty());
}

#[test]
fn traffic_needs_the_archive_and_reads_a_session_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    assert_eq!(traffic(None, "s").unwrap_err(), NO_ARCHIVE);
    assert!(traffic(Some(&s), "0192f0a0-0000-7000-8000-000000000000").is_ok());
}

#[test]
fn a_settings_file_that_does_not_open_leaves_the_transcripts_alone() {
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let db = dir.path().join("settings.db");
    std::fs::create_dir(&db).unwrap();
    let err = remask_archive(Some(&s), Some(&db), None).unwrap_err();
    assert!(err.starts_with("Re-masked 0 of"), "{err}");
    assert!(err.contains("transcripts left alone: "), "{err}");
}

#[test]
fn a_crashed_session_is_remasked_once_the_startup_sweep_closes_it() {
    use mono_agents::harness::Recorder;
    use mono_core::store::{Store, sessions};
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let db = dir.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let t0 = time::macros::datetime!(2026-01-02 03:04:05 UTC);
    let crashed = Recorder::begin(&store, dir.path(), None, "h", "m", t0).unwrap();
    let leaked = "{\"type\":\"raw\",\"text\":\"- `TOKEN=qmzr&*Kxtwplo4ve;u31%*`\"}\n";
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(crashed.path())
        .unwrap();
    f.write_all(leaked.as_bytes()).unwrap();
    let path = crashed.path().to_owned();
    drop(crashed);
    let said = remask_archive(Some(&s), Some(&db), None).unwrap();
    assert!(
        said.ends_with("0 of 0 transcripts (1 running left alone)"),
        "{said}"
    );
    let now = time::macros::datetime!(2026-01-03 00:00:00 UTC);
    assert_eq!(sessions::close_orphans(store.conn(), now).unwrap(), 1);
    let said = remask_archive(Some(&s), Some(&db), None).unwrap();
    assert!(
        said.ends_with("1 of 1 transcripts (0 running left alone)"),
        "{said}"
    );
    let mut text = String::new();
    std::fs::File::open(&path)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert!(!text.contains("Kxtw"), "{text}");
}

fn gate_with(
    rt: &tokio::runtime::Runtime,
    dir: &Path,
    values: Option<&[(&str, &str)]>,
) -> Gatekeeper {
    use mono_agents::broker::VaultSlot;
    use mono_agents::proxy::{Hub, Resolve};
    use mono_agents::vault::{Vault, mock};
    let gate = Gatekeeper::new(None);
    let Some(values) = values else {
        return gate;
    };
    let vault = Arc::new(Vault::open(&dir.join("vault.db"), &mock()).unwrap());
    for (name, value) in values {
        vault
            .set(
                name,
                value,
                vec![],
                mono_core::domain::SecretApproval::Allow,
            )
            .unwrap();
    }
    let slot = VaultSlot::default();
    slot.set(vault).unwrap();
    let resolve: Arc<Resolve> = Arc::new(|_| Err("no settings".into()));
    let hub = Hub::new(rt.handle().clone(), None, resolve).with_vault(slot);
    gate.with_proxy(Arc::new(hub))
}

#[test]
fn remask_masks_a_reversed_vault_value_in_an_ended_transcript() {
    use mono_agents::harness::Recorder;
    use mono_core::store::{Store, sessions};
    use std::io::Write;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let db = dir.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let t0 = time::macros::datetime!(2026-01-02 03:04:05 UTC);
    let rec = Recorder::begin(&store, dir.path(), None, "h", "m", t0).unwrap();
    let leaked = "{\"type\":\"raw\",\"text\":\"6202-ekaf-2retnuh\"}\n";
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(rec.path())
        .unwrap();
    f.write_all(leaked.as_bytes()).unwrap();
    let path = rec.path().to_owned();
    drop(rec);
    let now = time::macros::datetime!(2026-01-03 00:00:00 UTC);
    assert_eq!(sessions::close_orphans(store.conn(), now).unwrap(), 1);
    let gate = gate_with(&rt, dir.path(), Some(&[("acme", "hunter2-fake-2026")]));
    let said = remask_archive(Some(&s), Some(&db), Some(&gate)).unwrap();
    assert!(
        said.ends_with("1 of 1 transcripts (0 running left alone)"),
        "{said}"
    );
    let text = crate::testing::read(&path).unwrap();
    assert!(!text.contains("2retnuh"), "{text}");
}

#[test]
fn remask_with_the_vault_locked_says_values_were_not_remasked() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let locked = gate_with(&rt, dir.path(), None);
    let said = remask_archive(Some(&s), None, Some(&locked)).unwrap();
    assert!(said.ends_with(VAULT_LOCKED), "{said}");
    let open = gate_with(&rt, dir.path(), Some(&[("acme", "hunter2-fake-2026")]));
    let said = remask_archive(Some(&s), None, Some(&open)).unwrap();
    assert!(!said.contains(VAULT_LOCKED), "{said}");
}

#[test]
fn remask_also_rewrites_notes_inbox_and_memory_with_vault_values() {
    use mono_core::store::{Store, notes, repos};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let db = dir.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let repo = mono_core::domain::Repo {
        id: mono_core::domain::RepoId::new(),
        path: dir.path().join("acme"),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let at = time::macros::datetime!(2026-01-02 03:04:05 UTC);
    let id = notes::append(
        store.conn(),
        repo.id,
        None,
        "data",
        &mono_core::redact::Redacted::archive("pass hunter2-fake-2026"),
        at,
    )
    .unwrap();
    let gate = gate_with(&rt, dir.path(), Some(&[("acme", "hunter2-fake-2026")]));
    let said = remask_archive(Some(&s), Some(&db), Some(&gate)).unwrap();
    assert!(said.contains("; 1 notes, 0 memory records;"), "{said}");
    let body = notes::get(store.conn(), id).unwrap().unwrap().body;
    assert!(!body.contains("hunter2"), "{body}");
}
