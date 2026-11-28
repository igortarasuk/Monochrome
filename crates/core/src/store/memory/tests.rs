use std::collections::BTreeMap;

use time::macros::datetime;

use super::*;
use crate::domain::{Repo, RepoMeta, TaskId};
use crate::memory::{Kind, Source};
use crate::store::{Store, repos};

const BLOB_A: &str = "8ab686eafeb1f44702738c8b0f24f2567c36da6d";
const BLOB_B: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";

fn remask(conn: &Connection, rules: &crate::redact::Rules) -> usize {
    let done = crate::store::remask::all(conn, rules).unwrap();
    done.rows("memory") + done.rows("memory_evidence")
}

fn store() -> (Store, RepoId) {
    let s = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &repo).unwrap();
    (s, repo.id)
}

fn draft(c: &mut Clock, kind: Kind, text: &str, paths: &[&str]) -> Draft {
    Draft {
        id: c.tick(),
        parent: None,
        session: None,
        kind,
        source: Source::Agent,
        text: text.into(),
        links: paths
            .iter()
            .map(|p| Link {
                path: (*p).into(),
                blob: Some(BLOB_A.into()),
            })
            .collect(),
        evidence: Vec::new(),
    }
}

const AT: OffsetDateTime = datetime!(2026-11-01 10:00:00 UTC);

#[test]
fn a_record_reads_back_with_its_links_parent_and_evidence() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    assert_eq!(clock.actor().len(), 32, "a random 128-bit actor in hex");
    let first = draft(
        &mut clock,
        Kind::Gotcha,
        "run make gen first",
        &["b.rs", "a.rs"],
    );
    let mut second = draft(&mut clock, Kind::Decision, "keep one store", &[]);
    second.parent = Some(first.id.clone());
    second.session = Some(SessionId::new());
    second.source = Source::Reducer;
    second.evidence = vec![Evidence {
        event: "s#toolu_0001".into(),
        excerpt: "exit 2".into(),
    }];
    insert(c, repo, AT, &[first.clone(), second.clone()]).unwrap();
    let got = get(c, &second.id).unwrap().unwrap();
    assert_eq!(got.parent, Some(first.id.clone()));
    assert_eq!((got.kind, got.source), (Kind::Decision, Source::Reducer));
    assert_eq!(got.session, second.session);
    assert_eq!(got.created_at, AT);
    assert!(!got.pinned && !got.stale && got.uses == 0);
    assert_eq!(evidence(c, &second.id).unwrap(), second.evidence);
    let one = get(c, &first.id).unwrap().unwrap();
    let paths: Vec<&str> = one.links.iter().map(|l| l.path.as_str()).collect();
    assert_eq!(paths, ["a.rs", "b.rs"], "links read back sorted");
    assert_eq!(list(c, repo).unwrap().len(), 2);
    let missing = RecordId {
        actor: "ff".into(),
        clock: 1,
    };
    assert_eq!(get(c, &missing).unwrap(), None);
    assert!(evidence(c, &missing).unwrap().is_empty());
}

#[test]
fn ids_are_taken_inside_the_write_and_parents_follow_them() {
    let (s, repo) = store();
    let c = s.conn();
    let start = clock(c).unwrap().peek();
    let mut stale = Clock::seeded("ff", 7);
    let first = draft(&mut stale, Kind::Note, "one", &[]);
    let mut second = draft(&mut stale, Kind::Note, "two", &[]);
    second.parent = Some(first.id.clone());
    let ids = insert(c, repo, AT, &[first.clone(), second]).unwrap();
    assert_eq!(
        ids.iter().map(|i| i.clock).collect::<Vec<_>>(),
        [start, start + 1]
    );
    assert_ne!(ids[0].actor, "ff", "the store's own actor");
    assert_eq!(
        get(c, &ids[1]).unwrap().unwrap().parent,
        Some(ids[0].clone())
    );
    let again = insert(c, repo, AT, &[first]).unwrap();
    assert_eq!(again[0].clock, start + 2, "the same draft twice, two ids");
    assert_eq!(clock(c).unwrap().peek(), start + 3);
    let outside = RecordId {
        actor: "ee".into(),
        clock: 4,
    };
    let mut d = draft(&mut stale, Kind::Note, "x", &[]);
    d.parent = Some(outside.clone());
    let ids = insert(c, repo, AT, &[d]).unwrap();
    assert_eq!(get(c, &ids[0]).unwrap().unwrap().parent, Some(outside));
}

#[test]
fn a_failed_batch_leaves_nothing_and_takes_no_id() {
    let (s, repo) = store();
    let c = s.conn();
    let start = clock(c).unwrap().peek();
    let mut k = clock(c).unwrap();
    let ok = draft(&mut k, Kind::Note, "fine", &[]);
    let gone = RepoId::new();
    assert!(
        insert(c, gone, AT, &[ok])
            .unwrap_err()
            .is_foreign_key_violation()
    );
    assert!(list(c, repo).unwrap().is_empty());
    assert_eq!(clock(c).unwrap().peek(), start, "the savepoint rolled back");
}

#[test]
fn a_record_links_to_a_task_and_reads_back_by_it() {
    let (s, repo) = store();
    let c = s.conn();
    let task = crate::domain::Task {
        id: TaskId::new(),
        parent: None,
        source: crate::domain::TaskSource::Local,
        title: "t".into(),
        purpose: "p".into(),
        stage: crate::domain::Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    crate::store::tasks::insert(c, &task).unwrap();
    let mut k = clock(c).unwrap();
    let ids = insert(
        c,
        repo,
        AT,
        &[draft(&mut k, Kind::Note, "about the task", &[])],
    )
    .unwrap();
    assert!(for_task(c, task.id).unwrap().is_empty());
    assert!(link_task(c, &ids[0], task.id).unwrap());
    assert_eq!(for_task(c, task.id).unwrap()[0].text, "about the task");
    let missing = RecordId {
        actor: "ff".into(),
        clock: 1,
    };
    assert!(!link_task(c, &missing, task.id).unwrap());
    let one = insert_for_task(
        c,
        repo,
        task.id,
        AT,
        &draft(&mut k, Kind::Note, "in one go", &[]),
    )
    .unwrap();
    assert_eq!(for_task(c, task.id).unwrap().last().unwrap().id, one);
    let gone = RepoId::new();
    let d = draft(&mut k, Kind::Note, "no repo", &[]);
    assert!(insert_for_task(c, gone, task.id, AT, &d).is_err());
    assert_eq!(
        for_task(c, task.id).unwrap().len(),
        2,
        "nothing half-stored"
    );
}

#[test]
fn pin_delete_and_uses_change_one_record() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    let a = draft(&mut clock, Kind::Note, "older", &["a.rs"]);
    let b = draft(&mut clock, Kind::Note, "newer", &[]);
    insert(c, repo, AT, &[a.clone(), b]).unwrap();
    let order = |c| -> Vec<String> { list(c, repo).unwrap().into_iter().map(|r| r.text).collect() };
    assert_eq!(order(c), ["newer", "older"]);
    assert!(set_pinned(c, &a.id, true).unwrap());
    assert_eq!(order(c), ["older", "newer"], "pinned first");
    bump_uses(c, &[a.id.clone(), a.id.clone()]).unwrap();
    assert_eq!(get(c, &a.id).unwrap().unwrap().uses, 2);
    assert!(delete(c, &a.id).unwrap());
    assert!(!delete(c, &a.id).unwrap());
    assert!(!set_pinned(c, &a.id, false).unwrap());
    let links: i64 = c
        .query_row("SELECT count(*) FROM memory_link", [], |r| r.get(0))
        .unwrap();
    assert_eq!(links, 0, "links go with the record");
    assert_eq!(order(c), ["newer"]);
}

#[test]
fn a_changed_blob_marks_the_record_stale_and_the_old_blob_clears_it() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    let a = draft(&mut clock, Kind::Gotcha, "a", &["a.rs", "b.rs"]);
    let b = draft(&mut clock, Kind::Gotcha, "b", &["c.rs"]);
    let free = draft(&mut clock, Kind::Note, "no paths", &[]);
    insert(c, repo, AT, &[a.clone(), b.clone(), free.clone()]).unwrap();
    assert_eq!(linked_paths(c, repo).unwrap(), ["a.rs", "b.rs", "c.rs"]);
    let now = |pairs: &[(&str, Option<&str>)]| -> BTreeMap<String, Option<String>> {
        pairs
            .iter()
            .map(|(p, b)| ((*p).to_owned(), b.map(str::to_owned)))
            .collect()
    };
    let same = now(&[("a.rs", Some(BLOB_A)), ("b.rs", Some(BLOB_A))]);
    assert_eq!(mark_stale(c, repo, &same).unwrap(), 0);
    let edited = now(&[("a.rs", Some(BLOB_A)), ("b.rs", Some(BLOB_B))]);
    assert_eq!(mark_stale(c, repo, &edited).unwrap(), 1);
    assert!(get(c, &a.id).unwrap().unwrap().stale);
    assert!(
        !get(c, &b.id).unwrap().unwrap().stale,
        "c.rs was not checked"
    );
    assert_eq!(
        mark_stale(c, repo, &now(&[])).unwrap(),
        0,
        "unknown keeps it"
    );
    assert!(get(c, &a.id).unwrap().unwrap().stale);
    let gone = now(&[("c.rs", None)]);
    assert_eq!(mark_stale(c, repo, &gone).unwrap(), 1, "a deleted file");
    assert_eq!(mark_stale(c, repo, &same).unwrap(), 1, "back to the blob");
    assert!(!get(c, &a.id).unwrap().unwrap().stale);
    assert!(!get(c, &free.id).unwrap().unwrap().stale);
}

#[test]
fn the_bundled_sqlite_has_the_trigram_tokenizer() {
    let (s, _) = store();
    let sql: String = s
        .conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name = 'memory_fts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(sql.contains("trigram"), "{sql}");
}

fn texts(r: &[Record]) -> Vec<&str> {
    r.iter().map(|r| r.text.as_str()).collect()
}

fn query(text: &str, paths: &[&str]) -> Query {
    Query {
        text: text.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        limit: 10,
        fresh_only: false,
    }
}

#[test]
fn recall_finds_text_inside_words_and_follows_paths() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    let drafts = [
        draft(
            &mut clock,
            Kind::Gotcha,
            "regenerate bindings before tests",
            &["gen.rs"],
        ),
        draft(
            &mut clock,
            Kind::Decision,
            "the cache lives in sqlite",
            &["cache.rs"],
        ),
        draft(&mut clock, Kind::Note, "unrelated words", &["other.rs"]),
    ];
    insert(c, repo, AT, &drafts).unwrap();
    let hits = recall(c, repo, &query("binding", &[])).unwrap();
    assert_eq!(texts(&hits), ["regenerate bindings before tests"]);
    let hits = recall(c, repo, &query("", &["cache.rs"])).unwrap();
    assert_eq!(texts(&hits), ["the cache lives in sqlite"]);
    let both = recall(c, repo, &query("sqlite", &["gen.rs"])).unwrap();
    assert_eq!(both.len(), 2);
    let all = recall(c, repo, &query("  ", &[])).unwrap();
    assert_eq!(
        texts(&all)[0],
        "unrelated words",
        "browse lists newest first"
    );
    assert_eq!(all.len(), 3);
    assert!(recall(c, repo, &query("zzzz", &[])).unwrap().is_empty());
    let other = store().1;
    assert!(recall(c, other, &query("sqlite", &[])).unwrap().is_empty());
}

#[test]
fn recall_takes_co_change_partners_and_pinned_records() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    let partner = draft(
        &mut clock,
        Kind::Gotcha,
        "schema needs a migration",
        &["schema.sql"],
    );
    let pinned = draft(
        &mut clock,
        Kind::Convention,
        "commit subjects are short",
        &[],
    );
    let plain = draft(&mut clock, Kind::Note, "plain", &[]);
    insert(c, repo, AT, &[partner, pinned.clone(), plain]).unwrap();
    set_pinned(c, &pinned.id, true).unwrap();
    let mut pairs = BTreeMap::new();
    pairs.insert(CoChange::of("store.rs", "schema.sql").unwrap(), 3);
    pairs.insert(CoChange::of("store.rs", "lib.rs").unwrap(), 1);
    replace_cochange(c, repo, SessionId::new(), &pairs).unwrap();
    assert_eq!(
        cochanges(c, repo, "store.rs").unwrap(),
        [("schema.sql".to_owned(), 3), ("lib.rs".to_owned(), 1)]
    );
    let hits = recall(c, repo, &query("", &["store.rs"])).unwrap();
    assert_eq!(
        texts(&hits),
        ["commit subjects are short", "schema needs a migration"]
    );
}

#[test]
fn partners_stop_at_two_per_path_and_skip_the_asked_paths() {
    let (s, repo) = store();
    let c = s.conn();
    let mut pairs = BTreeMap::new();
    for (other, n) in [("b", 4), ("c", 3), ("d", 2), ("x", 1)] {
        pairs.insert(CoChange::of("a", other).unwrap(), n);
    }
    pairs.insert(CoChange::of("x", "y").unwrap(), 1);
    replace_cochange(c, repo, SessionId::new(), &pairs).unwrap();
    let rid = uuid_text(repo.0);
    assert_eq!(partners(c, &rid, &["a".into()]).unwrap(), ["b", "c"]);
    let two = partners(c, &rid, &["a".into(), "b".into()]).unwrap();
    assert_eq!(two, ["c", "d"], "b is asked, a is asked");
    let many: Vec<String> = ["a", "x", "y"].iter().map(|p| (*p).to_owned()).collect();
    assert_eq!(partners(c, &rid, &many).unwrap(), ["b", "c"]);
}

#[test]
fn delivery_leaves_stale_records_out_and_the_cap_holds() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    let old = draft(&mut clock, Kind::Gotcha, "flaky test one", &["t.rs"]);
    let new = draft(&mut clock, Kind::Gotcha, "flaky test two", &[]);
    insert(c, repo, AT, &[old, new]).unwrap();
    let mut now = BTreeMap::new();
    now.insert("t.rs".to_owned(), Some(BLOB_B.to_owned()));
    mark_stale(c, repo, &now).unwrap();
    let mut q = query("flaky", &[]);
    assert_eq!(recall(c, repo, &q).unwrap().len(), 2);
    q.fresh_only = true;
    assert_eq!(texts(&recall(c, repo, &q).unwrap()), ["flaky test two"]);
    q.fresh_only = false;
    q.limit = 1;
    assert_eq!(recall(c, repo, &q).unwrap().len(), 1);
}

#[test]
fn deleting_the_repo_deletes_its_memory() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    insert(c, repo, AT, &[draft(&mut clock, Kind::Note, "n", &["a"])]).unwrap();
    c.execute("DELETE FROM repo WHERE id = ?1", [uuid_text(repo.0)])
        .unwrap();
    let n: i64 = c
        .query_row("SELECT count(*) FROM memory", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn remask_rewrites_text_and_evidence_and_the_index_forgets() {
    let (s, repo) = store();
    let mut c = clock(s.conn()).unwrap();
    let mut d = draft(&mut c, Kind::Gotcha, "login with hunter2-acme first", &[]);
    d.evidence = vec![Evidence {
        event: "e1".into(),
        excerpt: "typed hunter2-acme".into(),
    }];
    let ids = insert(s.conn(), repo, AT, std::slice::from_ref(&d)).unwrap();
    let found = |text: &str| {
        let q = Query {
            text: text.into(),
            paths: Vec::new(),
            limit: 10,
            fresh_only: false,
        };
        recall(s.conn(), repo, &q).unwrap().len()
    };
    assert_eq!(found("hunter2"), 1);
    let rules = crate::store::notes::tests::rules_with("hunter2-acme");
    assert_eq!(remask(s.conn(), &rules), 2, "the record and its excerpt");
    assert_eq!(found("hunter2"), 0);
    let rec = get(s.conn(), &ids[0]).unwrap().unwrap();
    assert!(!rec.text.contains("hunter2"), "{}", rec.text);
    let ev = evidence(s.conn(), &ids[0]).unwrap();
    assert!(!ev[0].excerpt.contains("hunter2"), "{}", ev[0].excerpt);
    assert_eq!(remask(s.conn(), &rules), 0);
}

#[test]
fn an_evidence_only_remask_still_scrubs_the_wal_and_restores_secure_delete() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mono.db");
    let s = Store::open(&path).unwrap();
    let repo = RepoId::new();
    repos::insert(
        s.conn(),
        &Repo {
            id: repo,
            path: "/src/acme".into(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        },
    )
    .unwrap();
    let value = "hunter2-acme-fake";
    let mut c = clock(s.conn()).unwrap();
    let mut d = draft(&mut c, Kind::Gotcha, "log in first", &[]);
    d.evidence = vec![Evidence {
        event: "e1".into(),
        excerpt: format!("typed {value}"),
    }];
    insert(s.conn(), repo, AT, std::slice::from_ref(&d)).unwrap();
    let rules = crate::store::notes::tests::rules_with(value);
    let done = crate::store::remask::all(s.conn(), &rules).unwrap();
    assert_eq!(
        (
            done.rows("memory"),
            done.rows("memory_evidence"),
            done.total()
        ),
        (0, 1, 1)
    );
    let secure: bool = s
        .conn()
        .query_row("PRAGMA secure_delete", [], |r| r.get(0))
        .unwrap();
    assert!(!secure, "the connection's setting is put back");
    for file in [path, dir.path().join("mono.db-wal")] {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let found = bytes.windows(value.len()).any(|w| w == value.as_bytes());
        assert!(!found, "{} still holds the value", file.display());
    }
}

#[test]
fn rewriting_a_sessions_co_changes_leaves_every_record_alone() {
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    let one = SessionId::new();
    let mut learned = draft(&mut clock, Kind::Convention, "learned by the pass", &[]);
    learned.session = Some(one);
    learned.source = Source::Reducer;
    insert(c, repo, AT, &[learned]).unwrap();
    let mut pairs = BTreeMap::new();
    pairs.insert(CoChange::of("a.rs", "b.rs").unwrap(), 2);
    replace_cochange(c, repo, one, &pairs).unwrap();
    replace_cochange(c, repo, one, &BTreeMap::new()).unwrap();
    assert!(cochanges(c, repo, "a.rs").unwrap().is_empty());
    assert_eq!(texts(&list(c, repo).unwrap()), ["learned by the pass"]);
}

fn seq_of(c: &Connection, id: &RecordId) -> i64 {
    c.query_row(
        "SELECT seq FROM memory WHERE actor = ?1 AND clock = ?2",
        params![id.actor, i64::try_from(id.clock).unwrap()],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn a_near_vector_finds_what_the_words_miss_inside_one_profile_and_one_model() {
    use crate::store::profiles::Profiled;
    use crate::store::vectors::{Kind as VecKind, Sqlite, VectorIndex as _};
    let (s, repo) = store();
    let c = s.conn();
    let mut clock = clock(c).unwrap();
    let theme = draft(
        &mut clock,
        Kind::Decision,
        "the theme has two palettes",
        &[],
    );
    let rg = draft(&mut clock, Kind::Convention, "use ripgrep, never grep", &[]);
    let other = draft(
        &mut clock,
        Kind::Convention,
        "ripgrep for the home profile",
        &[],
    );
    insert(c, repo, AT, &[theme.clone(), rg.clone(), other.clone()]).unwrap();
    let (a, b, h) = (
        seq_of(c, &rg.id),
        seq_of(c, &theme.id),
        seq_of(c, &other.id),
    );
    c.execute(
        "UPDATE memory SET profile = CASE WHEN seq = ?1 THEN '/home/acme/.claude' \
         ELSE '/home/acme/.claude-work' END",
        params![h],
    )
    .unwrap();
    let ix = Sqlite(c);
    let m = ix.model("test:hand@1", 3, AT).unwrap();
    let items = [
        (a, vec![1.0, 0.0, 0.0]),
        (b, vec![0.0, 1.0, 0.0]),
        (h, vec![1.0, 0.0, 0.0]),
    ];
    ix.put(&m, VecKind::Record, &items).unwrap();
    let work = Profiled::Only(Some("/home/acme/.claude-work".into()));
    let q = query("a fast text search tool", &[]);
    assert!(
        recall_as(c, repo, &work, &q).unwrap().is_empty(),
        "no word matches"
    );
    let v = [0.9f32, 0.1, 0.0];
    let near = Near {
        tag: "test:hand@1",
        query: &v,
    };
    let got = recall_near(c, repo, (&work, &q), Some(near)).unwrap();
    assert_eq!(
        texts(&got),
        ["use ripgrep, never grep", "the theme has two palettes"],
        "nearest first; the home profile's record never shows"
    );
    let unknown = Near {
        tag: "test:other@1",
        query: &v,
    };
    assert!(
        recall_near(c, repo, (&work, &q), Some(unknown))
            .unwrap()
            .is_empty(),
        "another model's vectors are not used"
    );
    let both = query("palettes", &[]);
    let away = [0.0f32, 0.0, 1.0];
    let far = Near {
        tag: "test:hand@1",
        query: &away,
    };
    assert_eq!(
        texts(&recall_near(c, repo, (&work, &both), Some(far)).unwrap()),
        ["the theme has two palettes"],
        "an orthogonal vector adds nothing; the word still finds"
    );
}

#[test]
fn a_pass_reads_back_what_it_removed_and_a_damaged_list_reads_as_nothing() {
    let pass = |removed: &str| Pass {
        id: 1,
        session: None,
        at: datetime!(2026-01-01 00:00 UTC),
        added: Vec::new(),
        removed: removed.to_owned(),
    };
    let gone = pass(
        r#"[{"id":"a:1","kind":"decision","text":"ship on fridays","paths":["src/a.rs"],"stale":false,"pinned":true,"source":"agent"}]"#,
    )
    .gone();
    assert_eq!(
        gone,
        vec![Gone {
            id: "a:1".into(),
            kind: Kind::Decision,
            text: "ship on fridays".into(),
            paths: vec!["src/a.rs".into()],
            pinned: true,
            source: Source::Agent,
        }]
    );
    assert!(pass("").gone().is_empty());
    assert!(pass("not json").gone().is_empty());
}
