use super::*;
use crate::domain::{Stage, TaskId};

fn local(title: &str) -> Task {
    task(title, TaskSource::Local)
}

fn linear(id: &str, title: &str) -> Task {
    task(
        title,
        TaskSource::Linear {
            identifier: id.into(),
            url: "https://example.com/ENG-1".into(),
        },
    )
}

fn task(title: &str, source: TaskSource) -> Task {
    Task {
        id: TaskId::new(),
        parent: None,
        source,
        title: title.into(),
        purpose: String::new(),
        stage: Stage::Todo,
        tags: vec![],
        blocked_by: vec![],
    }
}

#[test]
fn english_titles_become_lower_case_dashed_words() {
    let cases = [
        ("Fix the login bug", "local/fix-the-login-bug"),
        ("  Add   OAuth2 support!! ", "local/add-oauth2-support"),
        (
            "v1.2: rename API/handlers",
            "local/v1-2-rename-api-handlers",
        ),
        ("don't panic", "local/dont-panic"),
        ("---", "local/task"),
    ];
    for (title, want) in cases {
        assert_eq!(for_task(&local(title)), want, "{title:?}");
    }
}

#[test]
fn linear_tasks_lead_with_the_lower_cased_identifier() {
    assert_eq!(
        for_task(&linear("ENG-123", "Add retry to sync")),
        "eng-123-add-retry-to-sync"
    );
    assert_eq!(for_task(&linear("ENG-7", "")), "eng-7-task");
    assert_eq!(for_task(&linear("", "Hello")), "local/hello");
    assert_eq!(for_task(&linear("!!", "Hello")), "local/hello");
    assert_eq!(for_task(&linear("ENG 1/x", "A")), "eng-1-x-a");
}

#[test]
fn emoji_and_unknown_letters_are_separators_and_may_leave_nothing() {
    assert_eq!(for_task(&local("🚀 ship it 🚀")), "local/ship-it");
    assert_eq!(for_task(&local("🚀🔥")), "local/task");
    assert_eq!(for_task(&local("naïve café")), "local/na-ve-caf");
    assert_eq!(for_task(&local("日本語")), "local/task");
    assert_eq!(for_task(&local("Ünïcode RETRY")), "local/n-code-retry");
    assert_eq!(for_task(&local("")), "local/task");
}

#[test]
fn titles_that_fit_keep_the_names_they_always_had() {
    let cases = [
        ("Fix the login bug", "local/fix-the-login-bug"),
        (
            "Revert 3f2a9c1e8b7d6a5f4e3d2c1b0a9f8e7d6c5b4a39",
            "local/revert-3f2a9c1e8b7d6a5f4e3d2c1b0a9f8e7d6c5b4a39",
        ),
        (
            "Bump tokio to 1.44.2 (security)",
            "local/bump-tokio-to-1-44-2-security",
        ),
        ("Épée: add retry", "local/p-e-add-retry"),
        (
            "Rate-limit /v2/orders per API key",
            "local/rate-limit-v2-orders-per-api-key",
        ),
        ("Q3 2026 planning", "local/q3-2026-planning"),
        ("a", "local/a"),
        (&"b".repeat(54), &format!("local/{}", "b".repeat(54))),
    ];
    for (title, want) in cases {
        assert_eq!(for_task(&local(title)), want, "{title:?}");
    }
    assert_eq!(
        for_task(&linear("ENG-4021", "Handle empty diff in review panel")),
        "eng-4021-handle-empty-diff-in-review-panel"
    );
}

#[test]
fn long_titles_are_cut_on_a_word_boundary_with_a_digest() {
    let title = "implement the distributed rate limiter for the public api gateway now";
    let name = for_task(&local(title));
    assert!(name.starts_with("local/implement-the-distributed-rate-limiter-for-the-"));
    assert!(name.len() <= MAX_LEN, "{name}");
    assert!(!name.contains("public"), "{name}");
    let name = for_task(&linear("ENG-1234", title));
    assert!(name.len() <= MAX_LEN, "{name}");
    assert!(name.starts_with("eng-1234-implement-the"), "{name}");
    assert!(!name.ends_with('-'));
    assert_eq!(name, for_task(&linear("ENG-1234", title)), "stable");
}

#[test]
fn titles_that_differ_only_after_the_cut_get_different_names() {
    let head = "implement the distributed rate limiter for the public";
    let one = for_task(&local(&format!("{head} gateway")));
    let two = for_task(&local(&format!("{head} registry")));
    assert_ne!(one, two);
}

fn distinct(titles: &[String]) {
    let names: Vec<_> = titles.iter().map(|t| for_task(&local(t))).collect();
    for n in &names {
        assert!(n.len() <= MAX_LEN, "{n}");
        assert!(!n.ends_with('-') && !n.contains("--"), "{n}");
    }
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "{names:?}");
}

#[test]
fn titles_that_differ_by_a_transaction_hash_differ() {
    let a = "9f".repeat(32);
    let b = format!("{}{}", "9f".repeat(31), "a0");
    let titles = [
        format!("Investigate stuck transfer {a}"),
        format!("Investigate stuck transfer {b}"),
        format!("fix {a}"),
        format!("fix {b}"),
    ];
    distinct(&titles);
    let name = for_task(&local(&titles[0]));
    assert!(
        name.starts_with("local/investigate-stuck-transfer-9f9f"),
        "{name}"
    );
}

#[test]
fn titles_that_differ_by_a_uuid_differ() {
    let titles = [
        "Replay job 3f2a9c1e-8b7d-4a5f-9e3d-2c1b0a9f8e7d in the staging cluster".to_owned(),
        "Replay job 3f2a9c1e-8b7d-4a5f-9e3d-2c1b0a9f8e7e in the staging cluster".to_owned(),
        "Replay job 4f2a9c1e-8b7d-4a5f-9e3d-2c1b0a9f8e7d in the staging cluster".to_owned(),
    ];
    distinct(&titles);
}

#[test]
fn titles_that_differ_by_a_long_identifier_differ() {
    let titles = [
        "Rename validator_rewards_distribution_checkpoint_writer_v1 now".to_owned(),
        "Rename validator_rewards_distribution_checkpoint_writer_v2 now".to_owned(),
        "Rename validator_rewards_distribution_checkpoint_reader_v1 now".to_owned(),
    ];
    distinct(&titles);
}

#[test]
fn a_long_word_is_truncated_to_its_head_not_dropped() {
    let hash = "0123456789abcdef".repeat(4);
    let name = for_task(&local(&format!("fix {hash}")));
    assert!(
        name.starts_with("local/fix-0123456789abcdef0123456789abcdef"),
        "{name}"
    );
    assert_eq!(name.len(), MAX_LEN);
}

#[test]
fn a_title_that_is_one_long_token_is_cut_with_a_digest() {
    let one = for_task(&local(&"c".repeat(100)));
    let two = for_task(&local(&format!("{}d", "c".repeat(99))));
    assert_eq!(one.len(), MAX_LEN);
    assert_ne!(one, two);
    assert!(one.starts_with("local/ccc"));
}

#[test]
fn non_ascii_titles_stay_deterministic_and_clean() {
    assert_eq!(for_task(&local("日本語")), for_task(&local("ひらがな")));
    let long = format!("{} 日本語 {}", "naive".repeat(14), "é");
    let name = for_task(&local(&long));
    assert!(name.is_ascii() && name.len() <= MAX_LEN, "{name}");
    assert_eq!(name, for_task(&local(&long)));
}

#[test]
fn empty_and_blank_titles_fall_back_without_a_digest() {
    for title in ["", "   ", "\t\n", "!!!"] {
        assert_eq!(for_task(&local(title)), "local/task", "{title:?}");
        assert_eq!(for_task(&linear("ENG-2", title)), "eng-2-task", "{title:?}");
    }
}

#[test]
fn a_single_huge_word_is_cut_hard_to_the_limit() {
    let name = for_task(&local(&"x".repeat(200)));
    assert_eq!(name.len(), MAX_LEN);
    assert!(name.starts_with("local/xxx"));
    let name = for_task(&linear("ENG-1", &"z".repeat(100)));
    assert_eq!(name.len(), MAX_LEN);
    assert!(name.starts_with("eng-1-zzz"));
}

#[test]
fn an_oversized_identifier_still_yields_a_clean_name() {
    let name = for_task(&linear(&"A".repeat(80), "title"));
    assert_eq!(name.len(), MAX_LEN);
    assert!(name.starts_with(&"a".repeat(MAX_LEN - SUFFIX_LEN)));
    let other = for_task(&linear(&"A".repeat(80), "other"));
    assert_ne!(name, other);
}

#[test]
fn a_name_that_ends_exactly_on_the_limit_is_kept_whole() {
    let slug = "a".repeat(MAX_LEN - "local/".len());
    assert_eq!(for_task(&local(&slug)), format!("local/{slug}"));
    let cut = "a".repeat(MAX_LEN - "local/".len() - 1);
    let name = for_task(&local(&format!("{cut} b")));
    assert!(
        name.starts_with(&format!("local/{}", "a".repeat(40))) && name.len() <= MAX_LEN,
        "one char short: the word b is dropped and the cut is marked: {name}"
    );
}

#[test]
fn names_never_hold_double_or_edge_dashes() {
    for title in ["a -- b", "-a-", "a!!!b", "  ", "a\tb\nc"] {
        for t in [local(title), linear("ENG-1", title)] {
            let n = for_task(&t);
            assert!(!n.contains("--"), "{n}");
            assert!(!n.ends_with('-') && !n.starts_with('-'), "{n}");
            assert!(n.is_ascii() && n == n.to_lowercase(), "{n}");
        }
    }
}
