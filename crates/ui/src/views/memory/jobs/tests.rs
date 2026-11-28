use mono_core::domain::{RepoMeta, SessionId};
use mono_core::memory::{Draft, Kind, Link, Source};

use super::*;

struct Fx {
    dir: tempfile::TempDir,
    db: std::path::PathBuf,
    repo: Repo,
}

fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("acme");
    std::fs::create_dir_all(work.join("src")).unwrap();
    crate::testing::put(work.join("src/gen.rs"), "x\n");
    let db = dir.path().join("mono.db");
    let repo = Repo {
        id: RepoId::new(),
        path: work,
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    let store = Store::open(&db).unwrap();
    repos::insert(store.conn(), &repo).unwrap();
    Fx { dir, db, repo }
}

fn add(f: &Fx, kind: Kind, text: &str) -> RecordId {
    let store = Store::open(&f.db).unwrap();
    let mut clock = memory::clock(store.conn()).unwrap();
    let d = Draft {
        id: clock.tick(),
        parent: None,
        session: Some(SessionId::new()),
        kind,
        source: Source::Agent,
        text: text.into(),
        links: vec![Link {
            path: "src/gen.rs".into(),
            blob: None,
        }],
        evidence: vec![],
    };
    let at = time::macros::datetime!(2026-11-01 10:00:00 UTC);
    memory::insert(store.conn(), f.repo.id, at, std::slice::from_ref(&d)).unwrap();
    d.id
}

#[test]
fn load_reads_every_record_or_the_ones_a_query_recalls() {
    let f = fx();
    add(&f, Kind::Gotcha, "regenerate bindings first");
    add(&f, Kind::Note, "plain words");
    let db = Some(f.db.as_path());
    let all = load(
        db,
        (f.repo.id, &mono_core::store::profiles::Profiled::Any),
        "",
        &LocalZone::utc(),
    )
    .unwrap();
    assert_eq!(all.rows.len(), 2);
    assert_eq!(all.rows[0].text, "plain words", "newest first");
    assert_eq!(all.rows[1].created, "11-01 10:00");
    assert_eq!(all.rows[1].paths, ["src/gen.rs"]);
    let hits = load(
        db,
        (f.repo.id, &mono_core::store::profiles::Profiled::Any),
        "binding",
        &LocalZone::utc(),
    )
    .unwrap();
    assert_eq!(hits.rows.len(), 1);
    assert_eq!(hits.query, "binding");
    let gone = load(
        db,
        (RepoId::new(), &mono_core::store::profiles::Profiled::Any),
        "",
        &LocalZone::utc(),
    )
    .unwrap_err();
    assert_eq!(gone, "the project is gone");
}

#[test]
fn pin_unpin_and_delete_change_the_record() {
    let f = fx();
    let id = add(&f, Kind::Decision, "one store");
    let db = Some(f.db.as_path());
    assert_eq!(
        run(
            db,
            (f.repo.id, &mono_core::store::profiles::Profiled::Any),
            &id,
            Op::Pin,
            &crate::testing::trust()
        )
        .unwrap(),
        "pinned"
    );
    assert!(
        load(
            db,
            (f.repo.id, &mono_core::store::profiles::Profiled::Any),
            "",
            &LocalZone::utc()
        )
        .unwrap()
        .rows[0]
            .pinned
    );
    assert_eq!(
        run(
            db,
            (f.repo.id, &mono_core::store::profiles::Profiled::Any),
            &id,
            Op::Unpin,
            &crate::testing::trust()
        )
        .unwrap(),
        "unpinned"
    );
    assert_eq!(
        run(
            db,
            (f.repo.id, &mono_core::store::profiles::Profiled::Any),
            &id,
            Op::Delete,
            &crate::testing::trust()
        )
        .unwrap(),
        "deleted"
    );
    assert_eq!(
        run(
            db,
            (f.repo.id, &mono_core::store::profiles::Profiled::Any),
            &id,
            Op::Pin,
            &crate::testing::trust()
        )
        .unwrap_err(),
        "the record is gone"
    );
    let other = add(&f, Kind::Note, "never shared");
    assert_eq!(
        run(
            db,
            (f.repo.id, &mono_core::store::profiles::Profiled::Any),
            &other,
            Op::Delete,
            &crate::testing::trust()
        )
        .unwrap(),
        "deleted"
    );
    assert!(
        run(
            db,
            (f.repo.id, &mono_core::store::profiles::Profiled::Any),
            &other,
            Op::ShareTo,
            &crate::testing::trust()
        )
        .is_err()
    );
}

#[test]
fn keep_personal_and_publish_to_team_flip_what_the_agent_chose() {
    let f = fx();
    let id = add(&f, Kind::Convention, "tag releases from main");
    let store = Store::open(&f.db).unwrap();
    memory::set_audience(store.conn(), &id, Audience::Team).unwrap();
    let db = Some(f.db.as_path());
    let who = mono_core::store::profiles::Profiled::Any;
    let shown = |f: &Fx| {
        let r = load(db, (f.repo.id, &who), "", &LocalZone::utc())
            .unwrap()
            .rows[0]
            .clone();
        (r.audience, r.ops()[0])
    };
    assert_eq!(shown(&f), (Some(Audience::Team), Op::KeepPersonal));
    assert_eq!(
        run(
            db,
            (f.repo.id, &who),
            &id,
            Op::KeepPersonal,
            &crate::testing::trust()
        )
        .unwrap(),
        "kept personal"
    );
    assert_eq!(shown(&f), (Some(Audience::Personal), Op::PublishTeam));
    run(
        db,
        (f.repo.id, &who),
        &id,
        Op::PublishTeam,
        &crate::testing::trust(),
    )
    .unwrap();
    assert_eq!(shown(&f), (Some(Audience::Team), Op::KeepPersonal));
}

#[test]
fn a_preview_masks_what_the_rules_mask() {
    let f = fx();
    let rules = share_rules(Some(f.db.as_path()), f.repo.id, None).unwrap();
    let p = rules.apply(
        "key AKIAABCDEFGHIJKLMNOP",
        &mono_core::redact::Ctx::default(),
    );
    assert!(!p.text.contains("AKIA"));
    assert_eq!(p.hits.len(), 1);
}

#[test]
fn restructure_reads_the_projects_sessions() {
    let f = fx();
    let git = crate::testing::isolated_git(f.dir.path());
    git.raw(
        &f.repo.path,
        &["init", "-q"],
        std::time::Duration::from_secs(20),
    )
    .unwrap();
    let said = restructure(
        Some(f.db.as_path()),
        &crate::testing::git_search(),
        f.repo.id,
    )
    .unwrap();
    assert_eq!(
        said,
        "restructured: 0 sessions, 0 file pairs, 0 stale changed"
    );
    assert!(restructure(None, &crate::testing::git_search(), f.repo.id).is_err());
}

fn store_rules(f: &Fx, rules: &[mono_core::redact::Rule]) {
    let text = serde_json::to_string(&serde_json::to_string(rules).unwrap()).unwrap();
    let store = Store::open(&f.db).unwrap();
    mono_core::settings::Setting::AuditRules
        .plant(store.conn(), &text)
        .unwrap();
}

#[test]
fn a_share_masks_with_the_projects_own_rules() {
    use mono_core::redact::{Match, Rule, builtin_rules};
    let f = fx();
    let mut own = Rule::new("acme-codename", Match::Pattern("zephyr-[0-9]+".into()));
    mono_core::settings::pin_to_project(&mut own, f.repo.id);
    let mut all = builtin_rules();
    all.insert(0, own);
    store_rules(&f, &all);
    let rules = share_rules(Some(f.db.as_path()), f.repo.id, None).unwrap();
    let p = rules.apply("ship zephyr-42 first", &mono_core::redact::Ctx::default());
    assert!(!p.text.contains("zephyr-42"), "{}", p.text);
    assert_eq!(p.hits[0].rule, "acme-codename");
}

#[test]
fn a_share_is_refused_while_the_stored_rules_are_refused() {
    use mono_core::redact::{Action, Match, Rule, builtin_rules};
    let f = fx();
    let mut bad = Rule::new("db-allow", Match::Secret("ACME_DB".into()));
    bad.action = Action::Allow;
    let mut all = builtin_rules();
    all.insert(0, bad);
    store_rules(&f, &all);
    let err = share_rules(Some(f.db.as_path()), f.repo.id, None).unwrap_err();
    assert!(
        err.starts_with("share refused: the redaction rules are refused"),
        "{err}"
    );
    assert!(
        share_rules(None, f.repo.id, None)
            .unwrap_err()
            .contains("settings are not open")
    );
}

#[test]
fn a_share_masks_vault_values_and_a_locked_vault_refuses_named_ones() {
    use mono_core::redact::{Match, Rule, builtin_rules};
    let value = "qmzr7Kxtwplo4veu31acme";
    let named: Vec<Named> = vec![("ACME_DB".to_owned(), value.to_owned().into())];
    let mut rules = builtin_rules();
    let open = compile_share(&rules, Some(&named)).unwrap();
    let text = format!("db pass {value}");
    let shown = open.apply(&text, &mono_core::redact::Ctx::default());
    assert!(!shown.text.contains(value), "{}", shown.text);
    assert!(
        compile_share(&rules, None).is_ok(),
        "no named rule: no values to need"
    );
    rules.insert(0, Rule::new("acme-db", Match::Secret("ACME_DB".into())));
    let err = compile_share(&rules, None).err().unwrap();
    assert!(err.contains("vault is locked"), "{err}");
    rules[0].enabled = false;
    assert!(
        compile_share(&rules, None).is_ok(),
        "a disabled rule needs nothing"
    );
}

#[test]
fn a_pass_reads_as_its_diff_and_undo_restores_the_memory() {
    use mono_agents::memory::gc::{Answer, Lesson, apply, known};
    use mono_core::store::sessions;
    let f = fx();
    let old = add(&f, Kind::Decision, "ship on fridays");
    let store = Store::open(&f.db).unwrap();
    let row = mono_core::domain::Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: time::macros::datetime!(2026-11-05 09:00:00 UTC),
        ended_at: None,
        transcript_path: std::path::PathBuf::new(),
    };
    sessions::insert(store.conn(), &row).unwrap();
    let origin = sessions::Origin {
        repo: f.repo.id,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), row.id, &origin).unwrap();
    let k = known(&store, row.id).unwrap();
    let answer = Answer {
        learned: vec![Lesson {
            kind: "decision".into(),
            text: "ship on mondays".into(),
            files: vec![],
            replaces: Some(1),
            audience: None,
        }],
        drop: vec![],
    };
    let git = crate::testing::isolated_git(f.dir.path());
    let now = time::macros::datetime!(2026-11-05 10:00:00 UTC);
    apply(&git, &store, row.id, Rules::builtin(), (&k, &answer), now).unwrap();
    drop(store);
    let db = Some(f.db.as_path());
    let doc = load(
        db,
        (f.repo.id, &mono_core::store::profiles::Profiled::Any),
        "",
        &LocalZone::utc(),
    )
    .unwrap();
    let p = &doc.passes[0];
    assert_eq!(p.when, "11-05 10:00");
    assert_eq!(
        p.replaced,
        [(
            Kind::Decision,
            "ship on fridays".to_owned(),
            "ship on mondays".to_owned()
        )]
    );
    assert!(p.added.is_empty() && p.removed.is_empty());
    assert_eq!(
        undo(db, f.repo.id, p.id).unwrap(),
        "undone: 1 removed, 1 restored"
    );
    let doc = load(
        db,
        (f.repo.id, &mono_core::store::profiles::Profiled::Any),
        "",
        &LocalZone::utc(),
    )
    .unwrap();
    assert!(doc.passes.is_empty());
    let texts: Vec<&str> = doc.rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["ship on fridays"]);
    assert_ne!(doc.rows[0].id, old, "restored as a new record");
    assert!(undo(db, f.repo.id, p.id).is_err());
}
