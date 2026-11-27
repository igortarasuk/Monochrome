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
fn long_titles_are_cut_on_a_word_boundary_within_the_limit() {
    let title = "implement the distributed rate limiter for the public api gateway now";
    let name = for_task(&local(title));
    assert_eq!(
        name,
        "local/implement-the-distributed-rate-limiter-for-the-public"
    );
    assert!(name.len() <= MAX_LEN);
    let name = for_task(&linear("ENG-1234", title));
    assert!(name.len() <= MAX_LEN, "{name}");
    assert!(name.starts_with("eng-1234-implement-the"), "{name}");
    assert!(!name.ends_with('-'));
}

#[test]
fn a_single_huge_word_is_cut_hard() {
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
    assert!(name.chars().all(|c| c == 'a'));
}

#[test]
fn a_name_that_ends_exactly_on_the_limit_is_kept_whole() {
    let slug = "a".repeat(MAX_LEN - "local/".len());
    assert_eq!(for_task(&local(&slug)), format!("local/{slug}"));
    let cut = "a".repeat(MAX_LEN - "local/".len() - 1);
    let name = for_task(&local(&format!("{cut} b")));
    assert_eq!(
        name,
        format!("local/{cut}"),
        "one char short: the word b is dropped"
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
