use super::*;
use crate::store::{Store, repos};

fn seeded() -> (Store, RepoId) {
    let s = Store::open_in_memory().unwrap();
    let r = repos::tests::sample("/src/acme");
    repos::insert(s.conn(), &r).unwrap();
    (s, r.id)
}

fn skill(repo: RepoId, name: &str) -> Skill {
    Skill {
        id: SkillId::new(),
        repo: Some(repo),
        name: name.into(),
        body: "old".into(),
        sources: vec![source("a.rs", "aaa")],
        stale: true,
    }
}

fn source(path: &str, blob: &str) -> SkillSource {
    SkillSource {
        repo: RepoId::new(),
        path: path.into(),
        blob: blob.into(),
    }
}

fn proposal() -> Proposal {
    Proposal {
        body: "new".into(),
        sources: vec![source("b.rs", "bbb")],
    }
}

#[test]
fn a_skill_without_a_row_reads_as_empty_and_not_proposed() {
    let (s, r) = seeded();
    let k = skill(r, "x");
    skills::insert(s.conn(), &k).unwrap();
    assert_eq!(get(s.conn(), k.id).unwrap(), Review::empty(k.id));
    assert!(for_repo(s.conn(), r).unwrap().is_empty());
    assert!(proposed(s.conn()).unwrap().is_empty());
}

#[test]
fn a_draft_is_proposed_links_its_workstream_and_is_listed() {
    let (s, r) = seeded();
    let k = skill(r, "x");
    let ws = WorkstreamId::new();
    insert_draft(s.conn(), &k, Some(ws)).unwrap();
    assert_eq!(skills::get(s.conn(), k.id).unwrap(), Some(k.clone()));
    let got = get(s.conn(), k.id).unwrap();
    assert_eq!(got.workstreams, vec![ws]);
    assert!(got.proposed && got.regenerated_at.is_some());
    assert_eq!(got.reviewed_at, None);
    assert_eq!(for_repo(s.conn(), r).unwrap(), vec![got]);
    assert_eq!(proposed(s.conn()).unwrap(), HashSet::from([k.id]));
    let agent = skill(r, "y");
    insert_draft(s.conn(), &agent, None).unwrap();
    assert!(get(s.conn(), agent.id).unwrap().workstreams.is_empty());
    assert_eq!(proposed(s.conn()).unwrap().len(), 2);
}

#[test]
fn a_draft_with_a_taken_name_writes_neither_row() {
    let (s, r) = seeded();
    insert_draft(s.conn(), &skill(r, "x"), None).unwrap();
    let twin = skill(r, "x");
    let err = insert_draft(s.conn(), &twin, None).unwrap_err();
    assert!(err.is_unique_violation());
    assert_eq!(get(s.conn(), twin.id).unwrap(), Review::empty(twin.id));
}

#[test]
fn accept_writes_the_seen_proposal_and_clears_proposed() {
    let (s, r) = seeded();
    let k = skill(r, "x");
    insert_draft(s.conn(), &k, None).unwrap();
    assert_eq!(accept(s.conn(), k.id, "new").unwrap(), Answer::Changed);
    let p = proposal();
    assert!(propose(s.conn(), k.id, &p).unwrap());
    assert_eq!(get(s.conn(), k.id).unwrap().proposal, Some(p.clone()));
    assert_eq!(accept(s.conn(), k.id, "other").unwrap(), Answer::Changed);
    assert_eq!(accept(s.conn(), k.id, "new").unwrap(), Answer::Done);
    let now = skills::get(s.conn(), k.id).unwrap().unwrap();
    assert_eq!((now.body.as_str(), now.stale), ("new", false));
    assert_eq!(now.sources, p.sources);
    let review = get(s.conn(), k.id).unwrap();
    assert_eq!(review.proposal, None);
    assert!(!review.proposed && review.reviewed_at.is_some());
}

#[test]
fn reject_drops_only_the_seen_proposal() {
    let (s, r) = seeded();
    let k = skill(r, "x");
    skills::insert(s.conn(), &k).unwrap();
    assert_eq!(reject(s.conn(), k.id, "new").unwrap(), Answer::Changed);
    propose(s.conn(), k.id, &proposal()).unwrap();
    assert_eq!(reject(s.conn(), k.id, "seen").unwrap(), Answer::Changed);
    assert_eq!(reject(s.conn(), k.id, "new").unwrap(), Answer::Done);
    assert_eq!(get(s.conn(), k.id).unwrap().proposal, None);
    assert_eq!(skills::get(s.conn(), k.id).unwrap(), Some(k));
}

#[test]
fn a_gone_skill_takes_nothing() {
    let (s, r) = seeded();
    let k = skill(r, "x");
    assert!(!propose(s.conn(), k.id, &proposal()).unwrap());
    assert_eq!(mark_reviewed(s.conn(), &k, "old").unwrap(), Answer::Gone);
    assert_eq!(accept(s.conn(), k.id, "new").unwrap(), Answer::Gone);
    assert_eq!(reject(s.conn(), k.id, "new").unwrap(), Answer::Gone);
}

#[test]
fn mark_reviewed_pins_sources_accepts_and_checks_the_body() {
    let (s, r) = seeded();
    let k = skill(r, "x");
    insert_draft(s.conn(), &k, None).unwrap();
    let mut pinned = k.clone();
    pinned.sources = vec![source("a.rs", "ccc")];
    assert_eq!(
        mark_reviewed(s.conn(), &pinned, "edited").unwrap(),
        Answer::Changed
    );
    assert!(get(s.conn(), k.id).unwrap().proposed);
    assert_eq!(
        mark_reviewed(s.conn(), &pinned, "old").unwrap(),
        Answer::Done
    );
    let now = skills::get(s.conn(), k.id).unwrap().unwrap();
    assert!(!now.stale);
    assert_eq!(now.sources, pinned.sources);
    let review = get(s.conn(), k.id).unwrap();
    assert!(!review.proposed && review.reviewed_at.is_some());
}

#[test]
fn deleting_the_skill_drops_its_review() {
    let (s, r) = seeded();
    let k = skill(r, "x");
    insert_draft(s.conn(), &k, None).unwrap();
    skills::delete(s.conn(), k.id).unwrap();
    let n: i64 = s
        .conn()
        .query_row("SELECT count(*) FROM skill_review", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}
