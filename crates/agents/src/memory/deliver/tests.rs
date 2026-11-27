use std::collections::BTreeMap;

use mono_core::domain::{Repo, RepoMeta};
use mono_core::memory::{Clock, Draft, Kind, Link, Source};
use mono_core::store::repos;
use time::macros::datetime;

use super::*;

const AT: time::OffsetDateTime = datetime!(2026-11-01 10:00:00 UTC);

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

fn add(s: &Store, repo: RepoId, kind: Kind, text: &str, paths: &[&str]) -> RecordId {
    let mut clock: Clock = memory::clock(s.conn()).unwrap();
    let d = Draft {
        id: clock.tick(),
        parent: None,
        session: None,
        kind,
        source: Source::Agent,
        text: text.into(),
        links: paths
            .iter()
            .map(|p| Link {
                path: (*p).into(),
                blob: Some("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".into()),
            })
            .collect(),
        evidence: Vec::new(),
    };
    memory::insert(s.conn(), repo, AT, std::slice::from_ref(&d)).unwrap();
    d.id
}

#[test]
fn the_opening_block_holds_matching_fresh_records_and_counts_their_use() {
    let (s, repo) = store();
    let hit = add(
        &s,
        repo,
        Kind::Gotcha,
        "billing tests need the fake clock",
        &["bill.rs"],
    );
    let stale = add(
        &s,
        repo,
        Kind::Note,
        "billing used to be monthly",
        &["old.rs"],
    );
    add(&s, repo, Kind::Note, "unrelated", &[]);
    let mut changed = BTreeMap::new();
    changed.insert("old.rs".to_owned(), None);
    memory::mark_stale(s.conn(), repo, &changed).unwrap();
    let block = opening(&s, repo, "Add billing: ship the thing").unwrap();
    assert_eq!(
        block,
        "## Project memory (recalled)\n\
         - gotcha: billing tests need the fake clock (files: bill.rs)"
    );
    assert_eq!(memory::get(s.conn(), &hit).unwrap().unwrap().uses, 1);
    assert_eq!(memory::get(s.conn(), &stale).unwrap().unwrap().uses, 0);
    assert_eq!(
        opening(&s, repo, "Add billing: ship the thing").unwrap(),
        block
    );
}

#[test]
fn without_query_words_only_pinned_records_open_the_session() {
    let (s, repo) = store();
    assert_eq!(opening(&s, repo, "a b").unwrap(), "", "nothing at all");
    add(&s, repo, Kind::Note, "plain", &[]);
    let pin = add(&s, repo, Kind::Convention, "subjects stay short", &[]);
    memory::set_pinned(s.conn(), &pin, true).unwrap();
    assert_eq!(
        opening(&s, repo, "").unwrap(),
        "## Project memory (recalled)\n- convention: subjects stay short"
    );
}

#[test]
fn at_most_three_records_open_a_session() {
    let (s, repo) = store();
    for i in 0..5 {
        add(&s, repo, Kind::Note, &format!("deploy step {i}"), &[]);
    }
    let block = opening(&s, repo, "deploy").unwrap();
    assert_eq!(block.lines().count(), 1 + OPENING_MAX);
}

fn record(text: &str, paths: &[&str]) -> Record {
    Record {
        id: RecordId {
            actor: "ac".into(),
            clock: 1,
        },
        parent: None,
        repo: RepoId::new(),
        session: None,
        kind: Kind::Decision,
        source: Source::Engineer,
        text: text.into(),
        created_at: AT,
        pinned: false,
        uses: 0,
        stale: false,
        links: paths
            .iter()
            .map(|p| Link {
                path: (*p).into(),
                blob: None,
            })
            .collect(),
    }
}

#[test]
fn render_masks_clips_and_stops_at_the_cap() {
    let secret = record("key  AKIAABCDEFGHIJKLMNOP\nhere", &["a.rs", "b.rs"]);
    let (text, ids) = render("H", &[secret], 200);
    assert_eq!(
        text,
        format!(
            "H\n- decision: key {} here (files: a.rs, b.rs)",
            "*".repeat(32)
        )
    );
    assert_eq!(ids.len(), 1);
    let long = record(&"w".repeat(400), &[]);
    let (text, _) = render("H", std::slice::from_ref(&long), 2_000);
    assert!(text.ends_with('…'), "{text}");
    assert_eq!(
        text.chars().count(),
        "H\n- decision: ".chars().count() + TEXT_MAX
    );
    let (none, ids) = render("H", &[long], 20);
    assert!(none.is_empty() && ids.is_empty(), "nothing fits: no block");
}

const _: () = assert!(!TOOL_CHANNEL_ON, "off until captured");

#[test]
fn the_tool_block_is_off_until_its_shape_is_captured() {
    let (s, repo) = store();
    add(&s, repo, Kind::Gotcha, "regenerate first", &["gen.rs"]);
    let mut seen = BTreeSet::new();
    let paths = ["gen.rs".to_owned()];
    let off = after_tool(&s, repo, &paths, &mut seen, TOOL_CHANNEL_ON).unwrap();
    assert_eq!(off, None);
    assert!(seen.is_empty());
}

#[test]
fn the_tool_block_shows_a_records_of_the_path_once_per_session() {
    let (s, repo) = store();
    add(&s, repo, Kind::Gotcha, "regenerate first", &["gen.rs"]);
    add(&s, repo, Kind::Note, "elsewhere", &["other.rs"]);
    let mut seen = BTreeSet::new();
    let paths = ["gen.rs".to_owned()];
    let first = after_tool(&s, repo, &paths, &mut seen, true).unwrap();
    assert_eq!(
        first.as_deref(),
        Some("Project memory about this file:\n- gotcha: regenerate first (files: gen.rs)")
    );
    assert_eq!(seen.len(), 1);
    assert_eq!(after_tool(&s, repo, &paths, &mut seen, true).unwrap(), None);
    assert_eq!(after_tool(&s, repo, &[], &mut seen, true).unwrap(), None);
}
