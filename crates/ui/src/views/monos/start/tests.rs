use super::*;
use mono_agents::harness::Profile;
use mono_core::domain::{MonoId, Repo, RepoMeta, Session};
use mono_core::store::{repos, sessions};
use time::macros::datetime;

fn mono() -> Mono {
    Mono {
        id: MonoId::new(),
        name: "Laya".into(),
        soul: "Checks twice.".into(),
        profile: Some("work".into()),
        model: Some("model-m".into()),
        effort: None,
        projects: Vec::new(),
        memory_dir: Some("/home/acme/laya".into()),
        created_at: datetime!(2026-11-01 09:00:00 UTC),
        archived: false,
    }
}

fn work() -> Profile {
    Profile {
        name: "work".into(),
        config_dir: "/home/acme/.claude-work".into(),
        git: None,
    }
}

fn start(repo: RepoId) -> MonoStart {
    MonoStart {
        mono: mono(),
        repo,
        files: vec!["notes.md".into()],
        parent: None,
        run: None,
    }
}

fn seeded() -> (Store, RepoId, SessionId) {
    let store = Store::open_in_memory().unwrap();
    let r = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &r).unwrap();
    let row = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "h".into(),
        model: "model-m".into(),
        started_at: datetime!(2026-11-01 10:00:00 UTC),
        ended_at: None,
        transcript_path: "/data/t.jsonl".into(),
    };
    sessions::insert(store.conn(), &row).unwrap();
    (store, r.id, row.id)
}

#[test]
fn only_the_monos_start_takes_its_knobs() {
    let s = start(RepoId::new());
    let (mut model, mut effort) = (Some("model-p".into()), Some("low".into()));
    adopt(None, &mut model, &mut effort);
    assert_eq!(model.as_deref(), Some("model-p"));
    adopt(Some(&s), &mut model, &mut effort);
    assert_eq!(model.as_deref(), Some("model-m"));
    assert_eq!(effort.as_deref(), Some("low"), "not set: the project's");
}

#[test]
fn an_engineer_start_after_a_mono_start_runs_unbound_under_its_own_profile() {
    let (store, _, row) = seeded();
    let refused: Option<&MonoStart> = None;
    let (mut model, mut effort) = (None, None);
    adopt(refused, &mut model, &mut effort);
    let text = bind(&store, None, refused, Some(row), Some("base".into()));
    assert_eq!(text.as_deref(), Some("base"), "no soul");
    assert_eq!(
        monos::lineage(store.conn(), row).unwrap(),
        Some((None, None))
    );
}

#[test]
fn of_two_close_starts_only_the_monos_is_bound_audited_and_led_by_its_soul() {
    let dir = tempfile::tempdir().unwrap();
    let audit = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let (store, repo, plain) = seeded();
    let mut s = start(repo);
    monos::insert(store.conn(), &s.mono).unwrap();
    let other = SessionId::new();
    let mut row = mono_core::store::sessions::get(store.conn(), plain)
        .unwrap()
        .unwrap();
    row.id = other;
    sessions::insert(store.conn(), &row).unwrap();
    s.parent = Some(plain);
    let base = Some("base".into());
    let led = bind(&store, Some(&audit), Some(&s), Some(other), base.clone()).unwrap();
    let unled = bind(&store, Some(&audit), None, Some(plain), base);
    assert!(led.starts_with("## Mono: Laya\nChecks twice."), "{led}");
    assert!(led.contains("- notes.md") && led.ends_with("\n\nbase"));
    assert_eq!(unled.as_deref(), Some("base"));
    let lineage = |id| monos::lineage(store.conn(), id).unwrap();
    assert_eq!(lineage(other), Some((Some(s.mono.id), Some(plain))));
    assert_eq!(lineage(plain), Some((None, None)));
    audit.flush().unwrap();
    let hits = audit
        .search("", &mono_agents::audit::Filters::default())
        .unwrap();
    let mine: Vec<_> = hits.iter().filter(|h| h.actor == "mono:Laya").collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].subject, "session start");
    assert_eq!(mine[0].session, other.0.to_string());
    let alone = bind(&store, None, Some(&s), None, None).unwrap();
    assert!(
        alone.starts_with("## Mono: Laya"),
        "no row: the block alone"
    );
    assert_eq!(bind(&store, None, None, None, None), None);
}

#[test]
fn a_monos_launch_keeps_the_window_profile() {
    let mut s = start(RepoId::new());
    s.mono.profile = Some("personal".into());
    let window = Launch {
        profile: Some(work()),
        ..Launch::default()
    };
    let got = launch(&window, Some(&s));
    assert_eq!(got.profile, Some(work()), "the window profile wins");
}

#[test]
fn a_monos_launch_takes_its_knobs_and_keeps_the_rest() {
    let l = Launch {
        model: Some("model-p".into()),
        mode: Some("auto".into()),
        effort: Some("low".into()),
        profile: None,
        ..Launch::default()
    };
    assert_eq!(launch(&l, None), l);
    let got = launch(&l, Some(&start(RepoId::new())));
    assert_eq!(got.model.as_deref(), Some("model-m"));
    assert_eq!(got.mode.as_deref(), Some("auto"), "mode is not a Mono knob");
    assert_eq!(got.effort.as_deref(), Some("low"));
    assert_eq!(got.profile, None, "a mono brings no profile");
}
