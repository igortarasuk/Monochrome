use std::sync::atomic::{AtomicUsize, Ordering};

use mono_core::domain::{Repo, RepoId, RepoMeta};
use mono_core::embed::Fake;
use mono_core::memory::{Draft, Kind as RecordKind, Source};
use mono_core::redact::Redacted;
use mono_core::store::{memory, notes, repos};
use time::macros::datetime;

use super::*;

const T0: OffsetDateTime = datetime!(2026-11-15 10:00 UTC);

fn store() -> (Store, RepoId) {
    let s = Store::open_in_memory().unwrap();
    let r = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    (s, r.id)
}

fn records(s: &Store, repo: RepoId, n: usize) {
    for i in 0..n {
        let d = Draft {
            id: memory::clock(s.conn()).unwrap().tick(),
            parent: None,
            session: None,
            kind: RecordKind::Convention,
            source: Source::Agent,
            text: format!("convention {i}: run the check script before a commit"),
            links: vec![],
            evidence: vec![],
        };
        memory::insert(s.conn(), repo, T0, &[d]).unwrap();
    }
}

fn note(s: &Store, repo: RepoId) {
    notes::insert(
        s.conn(),
        repo,
        T0,
        &notes::NewNote {
            title: Redacted::archive("release"),
            body: Redacted::archive("tag, then push the tag"),
            kind: Redacted::archive("note"),
            source: notes::Source::Engineer,
            session: None,
            event: None,
        },
    )
    .unwrap();
}

fn per_model(s: &Store) -> Vec<(String, i64)> {
    let mut stmt = s
        .conn()
        .prepare(
            "SELECT m.tag, count(v.item) FROM vec_model m LEFT JOIN vector v ON v.model = m.id \
             GROUP BY m.tag ORDER BY m.tag",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

struct Flaky {
    inner: Fake,
    calls: AtomicUsize,
    fail_at: usize,
}

impl Embedder for Flaky {
    fn tag(&self) -> &str {
        self.inner.tag()
    }

    fn embed(&self, role: Role, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) + 1 == self.fail_at {
            return Err(EmbedError::Unreachable("connection refused".into()));
        }
        self.inner.embed(role, texts)
    }
}

struct Short(Fake);

impl Embedder for Short {
    fn tag(&self) -> &str {
        self.0.tag()
    }

    fn embed(&self, role: Role, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut v = self.0.embed(role, texts)?;
        v.pop();
        Ok(v)
    }
}

#[test]
fn every_record_and_note_is_embedded_once_and_a_new_one_alone_later() {
    let (s, repo) = store();
    records(&s, repo, 3);
    note(&s, repo);
    let f = Fake::new("fake:a@1", 16);
    let first = all(&s, &f, T0).unwrap();
    assert_eq!((first.embedded, first.retired, first.done), (4, 0, true));
    assert_eq!(per_model(&s), [("fake:a@1".to_owned(), 4)]);
    assert_eq!(
        all(&s, &f, T0).unwrap().embedded,
        0,
        "a repeat changes nothing"
    );
    records(&s, repo, 1);
    assert_eq!(all(&s, &f, T0).unwrap().embedded, 1);
}

#[test]
fn a_new_model_re_embeds_everything_and_the_old_one_goes_only_at_the_end() {
    let (s, repo) = store();
    records(&s, repo, BATCH + 8);
    let (a, b) = (Fake::new("fake:a@1", 16), Fake::new("fake:b@1", 24));
    all(&s, &a, T0).unwrap();
    let one = pass(&s, &b, T0).unwrap();
    assert_eq!((one.embedded, one.done), (BATCH, false));
    let want = i64::try_from(BATCH + 8).unwrap();
    let batch = i64::try_from(BATCH).unwrap();
    assert_eq!(
        per_model(&s),
        [
            ("fake:a@1".to_owned(), want),
            ("fake:b@1".to_owned(), batch)
        ],
        "the old model serves until the new one is complete"
    );
    let rest = all(&s, &b, T0).unwrap();
    assert_eq!((rest.embedded, rest.retired), (8, 1));
    assert_eq!(per_model(&s), [("fake:b@1".to_owned(), want)]);
}

#[test]
fn a_pass_cut_off_keeps_what_was_stored_and_the_next_run_does_only_the_rest() {
    let (s, repo) = store();
    records(&s, repo, BATCH + 5);
    let flaky = Flaky {
        inner: Fake::new("fake:a@1", 16),
        calls: AtomicUsize::new(0),
        fail_at: 2,
    };
    let cut = all(&s, &flaky, T0);
    assert!(matches!(
        cut,
        Err(IndexError::Embed(EmbedError::Unreachable(_)))
    ));
    let batch = i64::try_from(BATCH).unwrap();
    assert_eq!(per_model(&s), [("fake:a@1".to_owned(), batch)]);
    let rest = all(&s, &Fake::new("fake:a@1", 16), T0).unwrap();
    assert_eq!(rest.embedded, 5);
    let short = all(&s, &Short(Fake::new("fake:c@1", 8)), T0);
    assert!(matches!(
        short,
        Err(IndexError::Embed(EmbedError::Malformed(_)))
    ));
    assert!(
        per_model(&s).iter().all(|(t, _)| t != "fake:c@1"),
        "nothing stored from a short answer"
    );
}

fn fake_connect(
    _host: Option<&str>,
    model: &str,
) -> Result<std::sync::Arc<dyn Embedder>, EmbedError> {
    if model == "fake" {
        Ok(std::sync::Arc::new(Fake::new("fake:words@1", 16)))
    } else {
        Err(EmbedError::NoModel {
            model: model.into(),
            why: "it is not installed in ollama".into(),
        })
    }
}

fn until(what: &str, ok: impl Fn() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("never: {what}");
}

fn set_model(s: &Store, model: Option<&str>) {
    vectors::set_embedding(
        s.conn(),
        &vectors::Embedding {
            host: None,
            model: model.map(str::to_owned),
        },
    )
    .unwrap();
}

#[test]
fn the_indexer_follows_the_model_setting_off_the_ui_and_stops_with_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("monochrome.db");
    let s = Store::open(&db).unwrap();
    let r = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    records(&s, r.id, BATCH + 3);
    note(&s, r.id);
    let shared = crate::embed::Shared::default();
    let quick = std::time::Duration::from_millis(50);
    let ix = Indexer::start_with(&db, shared.clone(), (quick, fake_connect)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(per_model(&s).is_empty(), "no model set, vectors off");
    assert!(shared.get().is_none());
    set_model(&s, Some("fake"));
    ix.wake();
    let want = i64::try_from(BATCH + 4).unwrap();
    until("everything embedded", || {
        per_model(&s) == [("fake:words@1".to_owned(), want)]
    });
    assert_eq!(shared.get().unwrap().tag(), "fake:words@1");
    set_model(&s, Some("missing"));
    ix.wake();
    until("vectors off for a missing model", || shared.get().is_none());
    assert_eq!(per_model(&s), [("fake:words@1".to_owned(), want)], "kept");
    set_model(&s, Some("fake"));
    records(&s, r.id, 1);
    ix.wake();
    until("the new record too", || {
        per_model(&s) == [("fake:words@1".to_owned(), want + 1)]
    });
    ix.stop();
    assert!(shared.get().is_none(), "stopped with the app");
}

fn sendable<T: Clone + Send + Sync + 'static>(_: &T) {}

#[test]
fn a_handle_wakes_the_indexer_at_once_and_its_progress_matches_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("monochrome.db");
    let s = Store::open(&db).unwrap();
    let r = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    records(&s, r.id, BATCH + 3);
    note(&s, r.id);
    let total = BATCH + 4;
    let hour = std::time::Duration::from_secs(3600);
    let ix =
        Indexer::start_with(&db, crate::embed::Shared::default(), (hour, fake_connect)).unwrap();
    let h = ix.handle();
    sendable(&h);
    until("the first look", || h.progress().total == total);
    let off = h.progress();
    assert_eq!(
        (off.model, off.tag, off.done, off.busy, off.error),
        (None, None, 0, false, None)
    );
    set_model(&s, Some("fake"));
    let from_ui = h.clone();
    std::thread::spawn(move || from_ui.wake()).join().unwrap();
    let started = std::time::Instant::now();
    until("indexed after a wake", || {
        let p = h.progress();
        p.done == total && !p.busy
    });
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "no wait for the period"
    );
    let p = h.progress();
    assert_eq!(p.model.as_deref(), Some("fake"));
    assert_eq!(p.tag.as_deref(), Some("fake:words@1"));
    assert_eq!(p.error, None);
    let left = vectors::missing(s.conn(), "fake:words@1", usize::MAX)
        .unwrap()
        .len();
    assert_eq!(p.total - p.done, left);
    set_model(&s, Some("missing"));
    h.wake();
    until("the error is shown", || h.progress().error.is_some());
    let p = h.progress();
    assert_eq!(p.model.as_deref(), Some("missing"));
    assert!(p.error.unwrap().contains("not installed"));
    ix.stop();
}

#[test]
fn on_demand_the_indexer_connects_at_start_but_converts_only_when_woken() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("monochrome.db");
    let s = Store::open(&db).unwrap();
    let r = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    set_model(&s, Some("fake"));
    records(&s, r.id, 3);
    let shared = crate::embed::Shared::default();
    let ix = Indexer::start_on_demand(&db, shared.clone(), (fake_connect, none_installed)).unwrap();
    until("connected for query-time search", || shared.get().is_some());
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(per_model(&s).is_empty(), "nothing converted before a wake");
    ix.wake();
    until("converted after the session ended", || {
        per_model(&s) == [("fake:words@1".to_owned(), 3)]
    });
    records(&s, r.id, 2);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(
        per_model(&s),
        [("fake:words@1".to_owned(), 3)],
        "no polling"
    );
    ix.wake();
    until("the next batch", || {
        per_model(&s) == [("fake:words@1".to_owned(), 5)]
    });
    ix.stop();
}

#[test]
fn at_launch_the_indexer_converts_what_was_left_without_a_wake() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("monochrome.db");
    let s = Store::open(&db).unwrap();
    let r = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    set_model(&s, Some("fake"));
    records(&s, r.id, 3);
    note(&s, r.id);
    let shared = crate::embed::Shared::default();
    let ix = Indexer::at_launch(&db, shared, (fake_connect, none_installed)).unwrap();
    until("converted at launch", || {
        per_model(&s) == [("fake:words@1".to_owned(), 4)]
    });
    ix.stop();
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the fallible ollama model list"
)]
fn fake_installed(_: &str) -> Result<Vec<String>, mono_core::embed::EmbedError> {
    Ok(vec!["fake".to_owned()])
}

#[test]
fn with_no_model_chosen_an_installed_one_is_picked_and_saved() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("monochrome.db");
    let s = Store::open(&db).unwrap();
    let shared = crate::embed::Shared::default();
    let ix = Indexer::start_on_demand(&db, shared.clone(), (fake_connect, fake_installed)).unwrap();
    until("picked at start", || shared.get().is_some());
    let saved = vectors::embedding(s.conn()).unwrap();
    assert_eq!(saved.model.as_deref(), Some("fake"));
    ix.stop();
}
