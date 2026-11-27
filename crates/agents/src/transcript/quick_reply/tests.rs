use super::*;
use crate::transcript::fixture;
use serde_json::Value;

fn turn(blocks: &[Value]) -> Vec<Item> {
    blocks
        .iter()
        .map(|b| {
            let role = match b["role"].as_str().unwrap() {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => Role::Tool,
            };
            Item::new(b["id"].as_str().unwrap(), role, b["text"].as_str().unwrap())
        })
        .collect()
}

#[test]
fn fixture_cases() {
    let cases = fixture::cases("quick_reply");
    let mut run = 0;
    for case in &cases {
        let input = &case["input"];
        let want = case["expected"].as_bool().unwrap();
        let got = match input["fn"].as_str().unwrap() {
            "endsWithQuestion" => offers_yes_no(input["text"].as_str().unwrap()),
            "turnAsksQuestion" => turn_offers_yes_no(&turn(input["turn"].as_array().unwrap())),
            other => panic!("unknown fn {other}"),
        };
        assert_eq!(got, want, "{}", case["name"]);
        run += 1;
    }
    assert_eq!(run, cases.len());
}

#[test]
fn full_width_question_mark_counts() {
    assert!(offers_yes_no("Continue？"));
}

#[test]
fn unterminated_fence_hides_a_trailing_question() {
    assert!(!offers_yes_no("Run:\n\n```sh\necho why?\n"));
}

#[test]
fn confirm_needs_a_later_whether() {
    assert!(offers_yes_no("Confirm, please, whether to run it."));
    assert!(offers_yes_no("Decide, when you can, whether to ship."));
    assert!(!offers_yes_no("Confirm the launch."));
}

#[test]
fn whether_after_a_full_stop_does_not_count() {
    assert!(!offers_yes_no("Confirm. Whether or not, I do not know."));
}

#[test]
fn decide_phrases_are_case_insensitive_whole_words() {
    assert!(offers_yes_no("LET ME KNOW IF that works."));
    assert!(!offers_yes_no("Gossip if you must."));
    assert!(!offers_yes_no("Let me know soon."));
}

#[test]
fn visible_drops_code_and_marks_a_break() {
    assert_eq!(visible("a `x?` b"), "a  b");
    assert_eq!(visible("a\n```\nx\n```\nb"), "a\n\n\nb");
}

#[test]
fn closing_paragraph_is_the_last_non_empty_one() {
    assert_eq!(closing_paragraph("one\n\ntwo\nthree\n\n\n"), "two\nthree\n");
    assert_eq!(closing_paragraph("only"), "only\n");
    assert_eq!(closing_paragraph(""), "");
}

#[test]
fn words_split_sentences_and_lowercase() {
    let w = words("Hello, World! Ok. It's");
    let got: Vec<(&str, usize)> = w.iter().map(|(s, n)| (s.as_str(), *n)).collect();
    assert_eq!(got, [("hello", 0), ("world", 0), ("ok", 1), ("it's", 2)]);
}

#[test]
fn asks_to_decide_and_rule_matches_at() {
    assert!(asks_to_decide("tell me whether to go"));
    assert!(!asks_to_decide(""));
    let w = words("say if");
    assert!(rule_matches_at(&DECIDE_RULES[0], &["say"], &w, 0));
    assert!(!rule_matches_at(&DECIDE_RULES[0], &["say"], &w, 1));
    assert!(!rule_matches_at(&DECIDE_RULES[0], &["tell", "me"], &w, 0));
}

#[test]
fn turn_scans_from_the_end_for_text() {
    let items = vec![
        Item::new("a", Role::Assistant, "Ship it?"),
        Item::new("b", Role::Assistant, "   "),
        Item::new("c", Role::Tool, "ls"),
    ];
    assert!(turn_offers_yes_no(&items));
    assert!(!turn_offers_yes_no(&[]));
}
