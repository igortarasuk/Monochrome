use time::macros::datetime;

use super::*;
use crate::domain::{Repo, RepoMeta};
use crate::embed::{Embedder as _, Fake, Role};
use crate::memory::{Draft, Kind as RecordKind, Source};
use crate::redact::Redacted;
use crate::store::{Store, memory, notes, repos};

const T0: OffsetDateTime = datetime!(2026-11-15 10:00 UTC);

fn repo(s: &Store, path: &str) -> RepoId {
    let r = Repo {
        id: RepoId::new(),
        path: path.into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    r.id
}

fn record(s: &Store, repo: RepoId, text: &str) -> i64 {
    let draft = Draft {
        id: memory::clock(s.conn()).unwrap().tick(),
        parent: None,
        session: None,
        kind: RecordKind::Convention,
        source: Source::Agent,
        text: text.into(),
        links: vec![],
        evidence: vec![],
    };
    let id = memory::insert(s.conn(), repo, T0, &[draft]).unwrap()[0].clone();
    s.conn()
        .query_row(
            "SELECT seq FROM memory WHERE actor = ?1 AND clock = ?2",
            params![id.actor, i64::try_from(id.clock).unwrap()],
            |r| r.get(0),
        )
        .unwrap()
}

fn note(s: &Store, repo: RepoId, body: &str) -> i64 {
    notes::insert(
        s.conn(),
        repo,
        T0,
        &notes::NewNote {
            title: Redacted::archive("t"),
            body: Redacted::archive(body),
            kind: Redacted::archive("note"),
            source: notes::Source::Engineer,
            session: None,
            event: None,
        },
    )
    .unwrap()
}

fn vectors(s: &Store) -> i64 {
    s.conn()
        .query_row("SELECT count(*) FROM vector", [], |r| r.get(0))
        .unwrap()
}

fn embed(f: &Fake, role: Role, text: &str) -> Vec<f32> {
    f.embed(role, &[text]).unwrap().remove(0)
}

#[test]
fn the_nearest_records_of_one_project_and_one_model_come_first() {
    let s = Store::open_in_memory().unwrap();
    let (a, b) = (repo(&s, "/src/a"), repo(&s, "/src/b"));
    let f = Fake::new("fake:words@1", 64);
    let ix = Sqlite(s.conn());
    let m = ix.model(f.tag(), 64, T0).unwrap();
    assert_eq!(ix.model(f.tag(), 64, T0).unwrap(), m, "registered once");
    let texts = [
        "retry the push with exponential backoff",
        "the theme uses two palettes",
        "push retries wait with backoff",
    ];
    let ids: Vec<i64> = texts.iter().map(|t| record(&s, a, t)).collect();
    let elsewhere = record(&s, b, "retry the push with exponential backoff");
    let items: Vec<(i64, Vec<f32>)> = ids
        .iter()
        .zip(texts)
        .map(|(id, t)| (*id, embed(&f, Role::Document, t)))
        .chain([(elsewhere, embed(&f, Role::Document, texts[0]))])
        .collect();
    assert_eq!(ix.put(&m, Kind::Record, &items).unwrap(), 4);
    let q = embed(&f, Role::Query, "how do we retry a push with backoff");
    let got = ix.nearest(f.tag(), (Kind::Record, a), &q, 2).unwrap();
    let order: Vec<i64> = got.iter().map(|(id, _)| *id).collect();
    assert_eq!(order.len(), 2);
    assert!(
        order.contains(&ids[0]) && order.contains(&ids[2]),
        "{got:?}"
    );
    assert!(!order.contains(&elsewhere), "another project");
    assert!(got[0].1 >= got[1].1);
    assert!(
        ix.nearest(f.tag(), (Kind::Note, a), &q, 5)
            .unwrap()
            .is_empty(),
        "notes are their own kind"
    );
    assert!(
        ix.nearest("fake:other@2", (Kind::Record, a), &q, 5)
            .unwrap()
            .is_empty(),
        "an unknown model has no vectors"
    );
}

#[test]
fn two_models_never_mix_and_a_wrong_length_is_refused() {
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/a");
    let ix = Sqlite(s.conn());
    let (small, big) = (Fake::new("fake:small@1", 8), Fake::new("fake:big@1", 32));
    let ms = ix.model(small.tag(), 8, T0).unwrap();
    let mb = ix.model(big.tag(), 32, T0).unwrap();
    assert!(ix.model(small.tag(), 9, T0).is_err(), "one tag, one length");
    let id = record(&s, a, "release with a signed tag");
    ix.put(
        &ms,
        Kind::Record,
        &[(id, embed(&small, Role::Document, "release"))],
    )
    .unwrap();
    ix.put(
        &mb,
        Kind::Record,
        &[(id, embed(&big, Role::Document, "release"))],
    )
    .unwrap();
    let bad = ix.put(&ms, Kind::Record, &[(id, vec![0.0; 32])]);
    assert!(bad.is_err());
    let q = embed(&big, Role::Query, "release");
    assert!(ix.nearest(small.tag(), (Kind::Record, a), &q, 3).is_err());
    let got = ix.nearest(big.tag(), (Kind::Record, a), &q, 3).unwrap();
    assert_eq!(got.len(), 1);
    assert!((got[0].1 - 1.0).abs() < 1e-5);
    assert_eq!(vectors(&s), 2);
    assert_eq!(ix.keep_only(big.tag()).unwrap(), 1, "the small model goes");
    assert_eq!(vectors(&s), 1);
    assert!(
        ix.nearest(small.tag(), (Kind::Record, a), &q, 3)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_deleted_or_edited_item_loses_its_vector() {
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/a");
    let f = Fake::new("fake:words@1", 16);
    let ix = Sqlite(s.conn());
    let m = ix.model(f.tag(), 16, T0).unwrap();
    let r = record(&s, a, "use ripgrep");
    let n = note(&s, a, "a note about the release");
    let kept = note(&s, a, "another note");
    ix.put(
        &m,
        Kind::Record,
        &[(r, embed(&f, Role::Document, "use ripgrep"))],
    )
    .unwrap();
    let docs = [
        (n, embed(&f, Role::Document, "a note")),
        (kept, embed(&f, Role::Document, "another")),
    ];
    ix.put(&m, Kind::Note, &docs).unwrap();
    assert_eq!(vectors(&s), 3);
    s.conn()
        .execute(
            "UPDATE memory SET text = 'use rg' WHERE seq = ?1",
            params![r],
        )
        .unwrap();
    assert_eq!(vectors(&s), 2, "edited record text");
    notes::edit(
        s.conn(),
        n,
        &Redacted::archive("t"),
        &Redacted::archive("changed"),
        &Redacted::archive("note"),
        T0,
    )
    .unwrap();
    assert_eq!(vectors(&s), 1, "edited note");
    notes::delete(s.conn(), kept).unwrap();
    assert_eq!(vectors(&s), 0, "deleted note");
    ix.put(
        &m,
        Kind::Record,
        &[(r, embed(&f, Role::Document, "use rg"))],
    )
    .unwrap();
    ix.put(
        &m,
        Kind::Record,
        &[(r, embed(&f, Role::Document, "use rg"))],
    )
    .unwrap();
    assert_eq!(vectors(&s), 1, "a repeated put replaces");
    s.conn()
        .execute("DELETE FROM memory WHERE seq = ?1", params![r])
        .unwrap();
    assert_eq!(vectors(&s), 0, "deleted record");
}

#[test]
fn missing_lists_records_then_notes_without_a_vector_of_this_model() {
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/a");
    let f = Fake::new("fake:words@1", 16);
    let ix = Sqlite(s.conn());
    let r1 = record(&s, a, "use ripgrep");
    let r2 = record(&s, a, "tag releases");
    let n = note(&s, a, "the body");
    let all = missing(s.conn(), f.tag(), 10).unwrap();
    assert_eq!(
        all.iter().map(|p| (p.kind, p.id)).collect::<Vec<_>>(),
        [(Kind::Record, r1), (Kind::Record, r2), (Kind::Note, n)]
    );
    assert_eq!(all[2].text, "t\nthe body");
    assert_eq!(missing(s.conn(), f.tag(), 1).unwrap().len(), 1);
    let m = ix.model(f.tag(), 16, T0).unwrap();
    ix.put(&m, Kind::Record, &[(r1, embed(&f, Role::Document, "x"))])
        .unwrap();
    let left = missing(s.conn(), f.tag(), 10).unwrap();
    assert_eq!(left.iter().map(|p| p.id).collect::<Vec<_>>(), [r2, n]);
    assert_eq!(missing(s.conn(), "fake:other@1", 10).unwrap().len(), 3);
    assert_eq!(others(s.conn(), f.tag()).unwrap(), 0);
    ix.model("fake:other@1", 4, T0).unwrap();
    assert_eq!(others(s.conn(), f.tag()).unwrap(), 1);
}

#[test]
fn the_embedding_settings_are_off_until_a_model_is_set_and_blank_clears_them() {
    let s = Store::open_in_memory().unwrap();
    let c = s.conn();
    assert_eq!(
        embedding(c).unwrap(),
        Embedding::default(),
        "off by default"
    );
    let on = Embedding {
        host: Some(" http://127.0.0.1:11434 ".into()),
        model: Some("bge-m3".into()),
    };
    set_embedding(c, &on).unwrap();
    assert_eq!(
        embedding(c).unwrap(),
        Embedding {
            host: Some("http://127.0.0.1:11434".into()),
            model: Some("bge-m3".into()),
        }
    );
    set_embedding(
        c,
        &Embedding {
            host: None,
            model: Some("  ".into()),
        },
    )
    .unwrap();
    assert_eq!(embedding(c).unwrap(), Embedding::default());
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM setting WHERE key LIKE 'memory.embed%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_vector_from_elsewhere_is_taken_only_for_a_model_this_device_has() {
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/a");
    let c = s.conn();
    let ix = Sqlite(c);
    let r = record(&s, a, "use ripgrep");
    let v = vec![0.6f32, 0.8];
    assert!(
        !take(c, Kind::Record, r, ("fake:a@1", &v)).unwrap(),
        "unknown model"
    );
    let old = ix.model("fake:a@1", 2, T0).unwrap();
    assert!(
        !take(c, Kind::Record, r, ("fake:a@1", &[1.0])).unwrap(),
        "wrong length"
    );
    assert!(take(c, Kind::Record, r, ("fake:a@1", &v)).unwrap());
    assert_eq!(
        latest_of(c, Kind::Record, r).unwrap(),
        Some((old, v.clone()))
    );
    let new = ix.model("fake:b@1", 3, T0).unwrap();
    ix.put(&new, Kind::Record, &[(r, vec![0.0, 0.0, 1.0])])
        .unwrap();
    assert_eq!(
        latest_of(c, Kind::Record, r).unwrap().unwrap().0,
        new,
        "the newest model"
    );
    assert_eq!(from_bytes(&to_bytes(&v)), Some(v));
    assert_eq!(from_bytes(&[1, 2, 3]), None);
    assert_eq!(from_bytes(&[]), None);
    let id: (String, i64) = c
        .query_row(
            "SELECT actor, clock FROM memory WHERE seq = ?1",
            params![r],
            |x| Ok((x.get(0)?, x.get(1)?)),
        )
        .unwrap();
    let clock = u64::try_from(id.1).unwrap();
    assert_eq!(record_item(c, &id.0, clock).unwrap(), Some(r));
    assert_eq!(note_item(c, "share:nobody").unwrap(), None);
}

#[test]
fn the_counts_agree_with_what_is_missing() {
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/a");
    let c = s.conn();
    let f = Fake::new("fake:words@1", 8);
    assert_eq!(counts(c, f.tag()).unwrap(), (0, 0));
    let r1 = record(&s, a, "use ripgrep");
    record(&s, a, "tag releases");
    note(&s, a, "a note");
    let (done, total) = counts(c, f.tag()).unwrap();
    assert_eq!((done, total), (0, 3));
    let m = Sqlite(c).model(f.tag(), 8, T0).unwrap();
    Sqlite(c)
        .put(&m, Kind::Record, &[(r1, embed(&f, Role::Document, "x"))])
        .unwrap();
    let (done, total) = counts(c, f.tag()).unwrap();
    assert_eq!((done, total), (1, 3));
    assert_eq!(total - done, missing(c, f.tag(), usize::MAX).unwrap().len());
    assert_eq!(counts(c, "fake:other@1").unwrap(), (0, 3));
}
