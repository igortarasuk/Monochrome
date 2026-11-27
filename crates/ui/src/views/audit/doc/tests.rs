use std::collections::BTreeSet;

use super::*;

fn body() -> String {
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/proxy/messages-tools.json"
    ))
    .to_owned()
}

fn masked() -> (String, Mark) {
    let b = body().replacen(
        "3c4f0b1e9a7d2c5b8e6f4a3d2c1b0a9f8e7d6c5b4a39281706f5e4d3c2b1a090",
        "****************",
        1,
    );
    let at = b.find("****************").unwrap();
    let m = Mark {
        range: at..at + 16,
        tone: theme::MODIFIED,
        rule: "assign".into(),
        kept: false,
    };
    (b, m)
}

fn hit(rule: &str, start: usize, len: usize) -> RuleHit {
    RuleHit {
        rule: rule.into(),
        action: "mask".into(),
        start,
        len,
        class: len,
        part: "text".into(),
        tool_use_id: None,
        excerpt: String::new(),
    }
}

fn texts(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn the_captured_body_is_one_row_per_key_with_escapes_undone() {
    let b = body();
    let rows = json_rows(&b, &[], 0).expect("the captured body is JSON");
    assert_eq!(rows[0].text, "model: claude-fable-5-1");
    assert_eq!(rows[0].depth, 0, "the top object draws no row");
    assert_eq!(rows[0].picked(), "claude-fable-5-1");
    let messages = rows
        .iter()
        .position(|r| r.text.starts_with("messages: ["))
        .unwrap();
    let end = rows[messages].end.expect("an array folds");
    assert!(end > messages + 1);
    assert!(
        rows[messages + 1].text.starts_with("0: {"),
        "{:?}",
        rows[messages + 1].text
    );
    assert!(rows[messages + 1..end].iter().all(|r| r.depth >= 1));
    let open = rows
        .iter()
        .position(|r| r.text == "text: <system-reminder>")
        .expect("the first text's first line");
    assert!(
        rows[open + 1]
            .text
            .starts_with("Codebase and user instructions")
    );
    assert_eq!(rows[open + 1].depth, rows[open].depth + 1);
    assert!(
        rows.iter()
            .all(|r| !r.text.contains("\\n") && !r.text.contains("\\\"")),
        "no escape is left in a row"
    );
    for r in &rows {
        let mut at = 0;
        for (run, _) in &r.runs {
            assert_eq!(run.start, at, "{:?}", r.text);
            at = run.end;
        }
        assert_eq!(at, r.text.len(), "{:?}", r.text);
        assert_eq!(r.chars, r.text.chars().count());
    }
}

#[test]
fn a_string_holding_json_is_opened_and_its_mask_stays_on_the_value() {
    let (b, m) = masked();
    let rows = json_rows(&b, &[m], 0).unwrap();
    let user = rows
        .iter()
        .position(|r| r.text.starts_with("user_id: {3 keys}"))
        .expect("the user id string is opened");
    assert!(rows[user].text.ends_with(EMBEDDED), "{:?}", rows[user].text);
    let device = &rows[user + 1];
    assert_eq!(device.text, "device_id: ****************");
    assert_eq!(device.depth, rows[user].depth + 1);
    assert_eq!(device.marks.len(), 1);
    assert_eq!(
        &device.text[device.marks[0].range.clone()],
        "****************"
    );
    assert_eq!(device.path.as_deref(), Some("metadata.user_id.device_id"));
    assert!(rows[user].end.unwrap() >= user + 4, "three keys under it");
}

#[test]
fn escapes_map_hit_offsets_onto_the_unescaped_text() {
    let text = r#"{"k":"a\nb\"é😀XY"}"#;
    let at = text.find("XY").unwrap();
    let m = Mark {
        range: at..at + 2,
        tone: theme::MODIFIED,
        rule: "r".into(),
        kept: false,
    };
    let rows = json_rows(text, &[m], 0).unwrap();
    assert_eq!(texts(&rows), ["k: a", "b\"é😀XY"]);
    assert_eq!(&rows[1].text[rows[1].marks[0].range.clone()], "XY");
    let (out, from) = unescape(r"a\tb", 10);
    assert_eq!(out, "a\tb");
    assert_eq!(from, [10, 11, 13]);
}

#[test]
fn scalars_arrays_and_empty_strings_keep_their_tones_and_indices() {
    let rows = json_rows(r#"{"n":1.5,"t":true,"z":null,"e":"","a":[7,"x"]}"#, &[], 0).unwrap();
    assert_eq!(
        texts(&rows),
        [
            "n: 1.5",
            "t: true",
            "z: null",
            "e: \"\"",
            "a: [2 items]",
            "0: 7",
            "1: x"
        ]
    );
    let tone = |ix: usize| rows[ix].runs.last().unwrap().1;
    assert_eq!(tone(0), theme::SYN_NUMBER);
    assert_eq!(tone(1), theme::SYN_KEYWORD);
    assert_eq!(tone(6), theme::SYN_STRING);
    assert_eq!(rows[4].end, Some(7));
    assert_eq!(json_rows("[1]", &[], 0).map(|r| r.len()), Some(1));
    assert_eq!(texts(&json_rows("\"s\"", &[], 0).unwrap()), ["s"]);
}

#[test]
fn a_body_that_is_not_json_falls_back_to_lines_and_says_so() {
    let b = Block::plain("{\"model\": cut here\nsecond", &[]);
    let d = body_doc(&b);
    assert_eq!(d.note, Some(NOT_JSON));
    assert_eq!(texts(&d.rows), ["{\"model\": cut here", "second"]);
    assert!(!d.folds);
    assert_eq!(body_doc(&Block::default()), Doc::default());
    let ok = body_doc(&Block::json("{\"a\":1}", &[]));
    assert_eq!(ok.note, None);
    assert_eq!(texts(&ok.rows), ["a: 1"]);
}

#[test]
fn a_long_value_is_cut_into_rows_a_level_under_its_key() {
    let long = "w".repeat(2500);
    let rows = json_rows(&format!("{{\"k\":\"{long}\"}}"), &[], 0).unwrap();
    assert_eq!(rows.len(), 3, "cut at the line maximum");
    assert_eq!(rows[1].depth, 1);
    let total: usize = rows.iter().map(|r| r.picked().len()).sum();
    assert_eq!(total, 2500);
}

#[test]
fn changes_by_key_path_name_the_rule_on_the_old_side() {
    let (b, m) = masked();
    let block = Block::json(&b, &[hit("assign", m.range.start, 16)]);
    let sent = body_doc(&block);
    let d = changed_doc(&sent, true, &[]);
    assert_eq!(
        texts(&d.rows),
        ["metadata.user_id.device_id", "‹assign›", "****************"]
    );
    let device = sent
        .rows
        .iter()
        .position(|r| r.text.starts_with("device_id"))
        .unwrap();
    assert_eq!(
        d.rows[1].gutter,
        Gutter::Line {
            kind: LineKind::Removed,
            number: device + 1
        }
    );
    assert_eq!(d.rows[1].tints, [(0.."‹assign›".len(), theme::REMOVED)]);
    assert_eq!(d.rows[2].tints, [(0..16, theme::ADDED)]);
    let lines = vec![
        Change::Gap,
        Change::Line {
            kind: LineKind::Added,
            number: 3,
            text: "k=****".into(),
            tints: vec![(2..6, theme::ADDED)],
        },
    ];
    let d = changed_doc(&Doc::default(), false, &lines);
    assert_eq!(d.rows[0].gutter, Gutter::Gap);
    assert_eq!(d.rows[1].text, "k=****");
    assert_eq!(d.rows[1].tints, [(2..6, theme::ADDED)]);
}

#[test]
fn a_mask_over_a_key_keeps_the_whole_row_on_both_sides() {
    let text = r#"{"secret-****":"v"}"#;
    let at = text.find("****").unwrap();
    let block = Block::json(text, &[hit("assign", at, 4)]);
    let d = changed_doc(&body_doc(&block), true, &[]);
    assert_eq!(
        texts(&d.rows),
        ["secret-****", "secret-‹assign›: v", "secret-****: v"]
    );
}

#[test]
fn a_tool_call_input_is_key_rows_under_the_prose() {
    let hook: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/hooks/post_bash.json"
    )))
    .unwrap();
    let input = hook["tool_input"].to_string();
    let text = format!("Checking.\n\nBash {input}\n\nDone.");
    let at = text.find(&input).unwrap();
    let d = answer_doc(
        &Block::plain(&text, &[]),
        std::slice::from_ref(&(at..at + input.len())),
    );
    assert_eq!(
        texts(&d.rows),
        [
            "Checking.",
            "",
            "Bash",
            "command: echo hello",
            "description: Print hello",
            "Done."
        ]
    );
    assert_eq!(d.rows[3].depth, 1);
    let d = answer_doc(
        &Block::plain("Bash {cut", &[]),
        std::slice::from_ref(&(5..9)),
    );
    assert_eq!(texts(&d.rows), ["Bash {cut"]);
}

#[test]
fn hits_cut_at_a_line_end_are_one_mark_again() {
    let text = "{\"a\":\"xx****\",\n\"b\":1}";
    let at = text.find("****").unwrap();
    let block = Block::json(text, &[hit("assign", at, 4)]);
    assert_eq!(block_marks(&block).len(), 1);
    let d = text_doc(&Block::plain("one\nk=****", &[hit("assign", 6, 4)]));
    assert_eq!(texts(&d.rows), ["one", "k=****"]);
    assert_eq!(d.rows[1].marks[0].range, 2..6);
    assert_eq!(d.rows[1].all_tints(), [(2..6, theme::MODIFIED)]);
}

#[test]
fn the_log_draws_each_rule_in_its_action_tone() {
    let mut h = hit("deny-host", 3, 4);
    h.action = "deny".into();
    let d = log_doc(&[h]);
    assert_eq!(d.rows[0].text, "deny-host · deny · @3");
    assert_eq!(d.rows[0].runs[0], (0..9, theme::REMOVED));
}

#[test]
fn closed_objects_hide_their_rows() {
    let d = Doc::of(
        json_rows(r#"{"a":{"b":1,"c":{"d":2}},"e":3}"#, &[], 0).unwrap(),
        None,
    );
    assert_eq!(
        texts(&d.rows),
        ["a: {2 keys}", "b: 1", "c: {1 key}", "d: 2", "e: 3"]
    );
    assert!(d.folds);
    assert_eq!(d.shown(&BTreeSet::new()), [0, 1, 2, 3, 4]);
    assert_eq!(d.shown(&BTreeSet::from([2])), [0, 1, 2, 4]);
    assert_eq!(d.shown(&BTreeSet::from([0, 2])), [0, 4]);
}

#[test]
fn unicode_escapes_become_their_characters_and_bad_ones_the_replacement() {
    let (out, from) = unescape(r"é", 4);
    assert_eq!((out.as_str(), from), ("é", vec![4, 4]));
    assert_eq!(unescape(r"😀", 0).0, "😀");
    assert_eq!(unescape(r"\ud83dabcdefgh", 0).0, "\u{FFFD}abcdefgh");
    assert_eq!(unescape(r"\uzz", 0).0, "\u{FFFD}");
}
