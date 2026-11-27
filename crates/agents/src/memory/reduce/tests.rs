use super::*;
use crate::harness::claude::Turns;

const ROOT: &str = "/home/acme/project";

fn fixture(name: &str) -> Vec<SessionEvent> {
    let p = format!(
        "{}/../../tests/fixtures/claude/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(p).unwrap();
    let mut turns = Turns::default();
    text.lines()
        .flat_map(|l| turns.events(l).unwrap_or_default())
        .collect()
}

#[test]
fn files_edited_in_one_turn_are_one_co_change() {
    let got = pairs(ROOT, &fixture("memory-fix.jsonl"));
    let pair = CoChange::of("calc.py", "fmt.py").unwrap();
    assert_eq!(got, BTreeMap::from([(pair, 1)]));
}

#[test]
fn sessions_without_two_edits_in_a_turn_have_no_pairs() {
    for name in [
        "session.jsonl",
        "permission-denied.jsonl",
        "permission-ask-deny.jsonl",
        "permission-ask.jsonl",
        "subagents.jsonl",
        "subagents-background.jsonl",
        "two-turns.jsonl",
        "image-message.jsonl",
        "control.jsonl",
    ] {
        assert!(
            pairs("/home/alice/acme/repo", &fixture(name)).is_empty(),
            "{name}"
        );
    }
}

#[test]
fn edits_outside_the_root_are_left_out() {
    assert!(pairs("/srv/other", &fixture("memory-fix.jsonl")).is_empty());
}

#[test]
fn a_path_is_made_relative_to_the_root_or_refused() {
    let cases = [
        ("/home/acme/project/src/a.rs", Some("src/a.rs")),
        ("/home/acme/project//./b.rs", Some("b.rs")),
        ("src/c.rs", Some("src/c.rs")),
        ("/home/acme/projector/a.rs", None),
        ("/home/acme/project", None),
        ("/home/acme/project/../x", None),
        ("/etc/hosts", None),
    ];
    for (path, want) in cases {
        assert_eq!(
            relative("/home/acme/project/", path).as_deref(),
            want,
            "{path}"
        );
    }
}
