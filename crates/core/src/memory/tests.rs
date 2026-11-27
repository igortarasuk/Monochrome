use super::*;

#[test]
fn a_record_id_reads_back_from_its_text_and_nothing_else() {
    let id = RecordId {
        actor: "0a1b".into(),
        clock: 42,
    };
    assert_eq!(id.to_string(), "0a1b:42");
    assert_eq!(RecordId::parse("0a1b:42"), Some(id));
    for bad in ["", ":1", "0a1b", "0a1b:", "0a1b:x", "a b:1", "a:-1"] {
        assert_eq!(RecordId::parse(bad), None, "{bad}");
    }
}

#[test]
fn a_seeded_clock_counts_up_from_its_seed() {
    let mut c = Clock::seeded("ac", 7);
    assert_eq!(c.peek(), 7);
    assert_eq!(c.tick().clock, 7);
    let b = c.tick();
    assert_eq!((b.actor.as_str(), b.clock), ("ac", 8));
    assert_eq!(c.peek(), 9);
    assert_eq!(c.actor(), "ac");
    let mut top = Clock::seeded("ac", u64::MAX);
    assert_eq!(top.tick().clock, u64::MAX);
    assert_eq!(top.tick().clock, u64::MAX, "it saturates, never wraps");
}

#[test]
fn a_kind_names_itself_and_parses_back() {
    for k in Kind::ALL {
        assert_eq!(Kind::parse(k.as_str()), Some(k));
        let text = serde_json::to_string(&k).unwrap();
        assert_eq!(text, format!("\"{}\"", k.as_str()), "store and tools agree");
    }
    assert_eq!(Kind::parse("idea"), None);
}

#[test]
fn a_co_change_orders_its_paths_and_refuses_one_path() {
    let p = CoChange::of("src/b.rs", "src/a.rs").unwrap();
    assert_eq!((p.a.as_str(), p.b.as_str()), ("src/a.rs", "src/b.rs"));
    assert_eq!(CoChange::of("src/a.rs", "src/b.rs"), Some(p));
    assert_eq!(CoChange::of("x", "x"), None);
}

#[test]
fn fusion_ranks_a_key_found_by_more_signals_first() {
    let s = Signals {
        fts: vec![1, 2],
        paths: vec![2],
        ..Signals::default()
    };
    assert_eq!(fuse(&s, 10), vec![2, 1]);
    assert_eq!(fuse(&s, 1), vec![2], "the cap holds");
}

#[test]
fn recency_and_uses_reorder_but_never_add() {
    let s = Signals {
        fts: vec![1, 2],
        recency: vec![9, 2, 1],
        uses: vec![9, 2],
        ..Signals::default()
    };
    assert_eq!(fuse(&s, 10), vec![2, 1], "9 matched nothing");
    assert!(fuse(&Signals::default(), 10).is_empty());
}

#[test]
fn fusion_breaks_ties_to_the_newer_key_and_counts_a_repeat_once() {
    let s = Signals {
        fts: vec![3],
        pinned: vec![5, 5],
        ..Signals::default()
    };
    assert_eq!(fuse(&s, 10), vec![5, 3]);
    assert_eq!(fuse(&s, 10), fuse(&s.clone(), 10), "same input, same order");
}

#[test]
fn the_rrf_share_falls_with_rank() {
    assert!((reciprocal(0) - 1.0 / 61.0).abs() < 1e-12);
    assert!(reciprocal(1) < reciprocal(0));
    assert!(reciprocal(usize::MAX) > 0.0);
}

#[test]
fn an_fts_query_quotes_long_words_once_and_skips_short_ones() {
    assert_eq!(
        fts_query("Fix the flaky-test in db, db, DB"),
        Some("\"fix\" OR \"the\" OR \"flaky-test\"".into())
    );
    assert_eq!(fts_query("a b \" ) ("), None);
    assert_eq!(
        fts_query("tests running ťéšťíŵ"),
        Some("\"test\" OR \"runn\" OR \"ťéšť\"".into()),
        "inflected words search by their stem, so trigram substrings match"
    );
    assert_eq!(fts_query(""), None);
    let many = (0..40)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let q = fts_query(&many).unwrap();
    assert_eq!(q.matches(" OR ").count(), 31, "at most 32 words");
}
