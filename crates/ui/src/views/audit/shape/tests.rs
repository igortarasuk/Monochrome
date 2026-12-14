use mono_agents::audit::Hit;
use mono_core::redact::{Match, Rule, check_one};
use serde_json::json;

use super::*;

fn fixture() -> String {
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/proxy/messages-tools.json"
    ))
    .to_owned()
}

fn hit(kind: &str, subject: &str, outcome: &str, source: &str) -> Hit {
    Hit {
        id: 1,
        at: "2026-10-23T06:07:08.000Z".into(),
        session: "s-1".into(),
        repo: None,
        kind: kind.into(),
        actor: "agent".into(),
        subject: subject.into(),
        cwd: None,
        outcome: outcome.into(),
        policy_rule: None,
        parent: None,
        source: source.into(),
        excerpt: None,
        truncated: false,
        tool_use_id: None,
        tool: None,
        wire_bytes: None,
        hits: None,
    }
}

fn rule_hit(rule: &str, action: &str, start: usize, len: usize) -> RuleHit {
    RuleHit {
        rule: rule.into(),
        action: action.into(),
        start,
        len,
        class: len,
        part: "text".into(),
        tool_use_id: None,
        excerpt: String::new(),
    }
}

#[test]
fn json_lines_cover_the_captured_body_byte_for_byte_and_break_on_escapes() {
    let body = fixture();
    let lines = json_lines(&body);
    assert!(lines.len() > 100, "{} lines", lines.len());
    let mut at = 0;
    for &(a, b) in &lines {
        assert_eq!(a, at, "lines are contiguous");
        assert!(b - a <= LINE_MAX);
        at = b;
    }
    assert_eq!(at, body.len());
    let first = &body[lines[0].0..lines[0].1];
    assert_eq!(first, "{");
    assert!(
        lines.iter().any(|&(a, b)| body[a..b].ends_with("\\n")),
        "a string's newline escape ends a line"
    );
    assert_eq!(json_lines(""), [(0, 0)]);
    assert_eq!(
        json_lines(r#""a\"b""#),
        [(0, 6)],
        "an escaped quote stays quoted"
    );
}

#[test]
fn place_splits_a_hit_across_lines_and_skips_what_does_not_fit() {
    let text = "ab\ncdé\nfg";
    let lines = line_ranges(text);
    let hits = [
        rule_hit("one", "mask", 1, 4),
        rule_hit("off", "mask", 8, 9),
        rule_hit("mid", "mask", 6, 1),
        rule_hit("ok", "allow", 9, 1),
    ];
    let marks = place(text, &lines, &hits);
    assert_eq!(marks[0][0].range, 1..2);
    assert_eq!(marks[1][0].range, 0..2);
    assert_eq!(marks[0][0].tone, theme::MODIFIED);
    assert_eq!(marks[1].len(), 1, "a hit inside é is skipped");
    assert!(marks[2][0].kept && marks[2][0].tone == theme::ADDED);
    assert_eq!(marks[2].len(), 1, "a hit off the text is skipped");
}

#[test]
fn changed_rows_name_the_rule_where_the_secret_was_and_show_hunks_only() {
    let text = "a=********\nplain\nplain\nkey: ****";
    let hits = [
        rule_hit("assign", "mask", 2, 8),
        rule_hit("netrc", "deny", 28, 4),
    ];
    let b = Block::plain(text, &hits);
    let rows = b.changed();
    let Change::Line {
        kind, text, tints, ..
    } = &rows[0]
    else {
        panic!("{rows:?}")
    };
    assert_eq!(*kind, LineKind::Removed);
    assert_eq!(text, "a=‹assign›");
    assert_eq!(&text[tints[0].0.clone()], "‹assign›");
    assert!(
        matches!(&rows[1], Change::Line { kind: LineKind::Added, text, .. } if text == "a=********")
    );
    assert_eq!(rows[2], Change::Gap, "a gap before the next hunk");
    assert!(matches!(&rows[3], Change::Line { number: 4, .. }));
    assert_eq!(rows.len(), 5);
    let allowed = Block::plain("kept", &[rule_hit("me", "allow", 0, 4)]);
    assert!(allowed.changed().is_empty(), "an allow changes nothing");
}

#[test]
fn an_answer_joins_its_blocks_and_moves_each_hit_into_its_block() {
    let payload = json!({
        "blocks": [
            {"kind": "thinking", "text": "think ****"},
            {"kind": "text", "text": "say ********"},
            {"kind": "tool_use", "text": "{\"command\":\"****\"}", "id": "toolu_1", "name": "Bash"},
        ],
        "hits": [
            {"rule": "a", "action": "mask", "start": 4, "len": 8, "class": 8, "part": "text"},
            {"rule": "b", "action": "mask", "start": 12, "len": 4, "class": 4, "part": "text", "tool_use_id": "toolu_1"},
            {"rule": "c", "action": "mask", "start": 6, "len": 4, "class": 4, "part": "text"},
            {"rule": "gone", "action": "mask", "start": 0, "len": 3, "class": 8, "part": "text"},
        ],
    });
    let a = answer(&payload);
    assert_eq!(a.thinking, "think ****");
    assert_eq!(a.text, "say ********\n\nBash {\"command\":\"****\"}");
    let spans: Vec<&str> = a
        .hits
        .iter()
        .map(|h| &a.text[h.start..h.start + h.len])
        .collect();
    assert_eq!(spans, ["********", "****"]);
    assert_eq!(a.thinking_hits[0].start, 6);
    assert_eq!(
        a.hits.len() + a.thinking_hits.len(),
        3,
        "an unplaced hit is left out"
    );
}

#[test]
fn a_row_summary_and_chips_say_what_happened_and_who_decided() {
    let mut req = hit("request", "POST /v1/messages", "allowed", "proxy");
    req.wire_bytes = Some(12 * 1024);
    req.hits = Some(3);
    assert_eq!(summary(&req), "/v1/messages · 12 KB · 3 hits");
    let chips = row_chips(Look::DEFAULT, &req, Some("acme"), Some("api.example.com"));
    let labels: Vec<&str> = chips.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, ["api.example.com", "acme", "Mask", "POST"]);
    assert_eq!(chips[2].tone, theme::MODIFIED);
    assert!(chips[2].keep && chips[3].keep && !chips[0].keep);
    let mut resp = hit("response", "200 msg_1", "status:200", "proxy");
    resp.wire_bytes = Some(300);
    assert_eq!(summary(&resp), "status 200 · 300 B");
    assert_eq!(decision(Look::DEFAULT, &resp).0, "200");
    let shim = hit(
        "command",
        r#"["/usr/bin/ssh","deploy@db.example.com","echo hi"]"#,
        "denied",
        "shim",
    );
    assert_eq!(
        summary(&shim),
        "/usr/bin/ssh deploy@db.example.com 'echo hi'"
    );
    let labels: Vec<String> = row_chips(Look::DEFAULT, &shim, None, Some("api.example.com"))
        .into_iter()
        .map(|c| c.label)
        .collect();
    assert_eq!(
        labels,
        ["command console", "Deny", "ssh"],
        "no domain on a command"
    );
    let hooked = hit("command", r#"["ls"]"#, "allowed", "pre_hook");
    assert_eq!(method(&hooked).as_deref(), Some("Bash"));
    assert_eq!(
        decision(Look::DEFAULT, &hooked),
        ("Allow".into(), theme::ADDED)
    );
    let mut red = hit("redaction", "a=****", "masked", "proxy");
    red.policy_rule = Some("assign".into());
    assert_eq!(method(&red).as_deref(), Some("assign"));
    let ran = hit("command", r#"["git"]"#, "exit:1", "gate");
    assert_eq!(decision(Look::DEFAULT, &ran).0, "exit 1");
    let multi = hit("text", "two\nlines  here", "allowed", "transcript");
    assert_eq!(summary(&multi), "two lines here");
}

#[test]
fn chips_leave_from_the_left_and_the_kept_ones_always_stay() {
    let w = [(50.0, false), (40.0, false), (30.0, true), (20.0, true)];
    assert_eq!(fit_chips(&w, 300.0, 50.0, 0.0), [true, true, true, true]);
    assert_eq!(fit_chips(&w, 170.0, 50.0, 0.0), [false, true, true, true]);
    assert_eq!(fit_chips(&w, 60.0, 50.0, 0.0), [false, false, true, true]);
}

#[test]
fn sizes_hosts_patterns_and_ids() {
    assert_eq!(size_text(512), "512 B");
    assert_eq!(size_text(2048), "2 KB");
    assert_eq!(size_text(3 * 1024 * 1024 + 400 * 1024), "3.3 MB");
    assert_eq!(
        host_of("https://api.example.com/v1").as_deref(),
        Some("api.example.com")
    );
    assert_eq!(
        host_of("http://127.0.0.1:8080").as_deref(),
        Some("127.0.0.1:8080")
    );
    assert_eq!(host_of("nope"), None);
    assert_eq!(pattern_of("token=ab12cd34"), "token=[A-Za-z0-9]{8}");
    assert_eq!(pattern_of("pin 0042."), "pin \\d{4}\\.");
    let p = pattern_of("x.y(1)*[a]{b}");
    let rule = Rule::new("t", Match::Pattern(p.clone()));
    assert!(check_one(&rule).is_ok(), "{p} compiles");
    assert_eq!(free_id(&["mask-1", "mask-2"], "mask"), "mask-3");
    assert_eq!(Section::of("redaction"), Section::Gateway);
    assert_eq!(Section::of("output"), Section::Command);
    assert!(!Section::Gateway.every().contains(&Kind::Redaction));
}

#[test]
fn the_rules_section_offers_no_kind_chips_and_reads_no_kind() {
    assert!(Section::Rules.kinds().is_empty());
    assert!(Section::Rules.every().is_empty());
}

#[test]
fn a_refused_status_is_red_and_a_success_status_is_muted() {
    let refused = hit("response", "404 msg_1", "status:404", "proxy");
    assert_eq!(
        decision(Look::DEFAULT, &refused),
        ("404".into(), theme::REMOVED)
    );
    let fine = hit("response", "204 msg_1", "status:204", "proxy");
    assert_eq!(
        decision(Look::DEFAULT, &fine),
        ("204".into(), theme::TEXT_MUTED)
    );
}

#[test]
fn a_file_event_is_tagged_read_or_write_and_a_note_has_no_method() {
    let read = hit("file_read", "src/a.rs", "allowed", "pre_hook");
    assert_eq!(method(&read).as_deref(), Some("Read"));
    let write = hit("file_write", "src/a.rs", "allowed", "pre_hook");
    assert_eq!(method(&write).as_deref(), Some("Write"));
    let note = hit("text", "hello", "allowed", "transcript");
    assert_eq!(method(&note), None);
}

#[test]
fn a_line_over_the_limit_is_cut_on_a_character_boundary() {
    let text = format!("a{}", "é".repeat(LINE_MAX));
    let mut out = Vec::new();
    push_line(&text, 0, text.len(), &mut out);
    assert!(out.len() > 2, "{out:?}");
    let mut at = 0;
    for &(a, b) in &out {
        assert_eq!(a, at, "pieces are contiguous");
        assert!(b - a <= LINE_MAX);
        assert!(text.is_char_boundary(b), "cut inside a character at {b}");
        at = b;
    }
    assert_eq!(at, text.len());
}

#[test]
fn a_hit_inside_another_on_one_line_is_named_once_in_the_changed_view() {
    let text = "abcdef";
    let hits = [
        rule_hit("outer", "mask", 0, 6),
        rule_hit("inner", "mask", 2, 2),
    ];
    let rows = Block::plain(text, &hits).changed();
    let Change::Line { text, .. } = &rows[0] else {
        panic!("{rows:?}")
    };
    assert_eq!(text, "‹outer›", "the inner hit adds no second name");
}
