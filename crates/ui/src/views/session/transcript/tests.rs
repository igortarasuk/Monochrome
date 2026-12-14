use mono_agents::harness::claude::parse_line;

use super::layout::{call_head, capped, head_line, outcome, wrap};
use super::*;
use crate::icons::ui::Ui;
use crate::views::repo::diff;
use mono_git::parse::diff::LineKind;

fn call(id: &str, name: &str, input: &str) -> SessionEvent {
    let line = format!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{input}}}]}}}}"#
    );
    parse_line(&line).expect("a tool call")
}

fn summary_of(input: &str) -> String {
    summary(&serde_json::from_str(input).unwrap())
}

fn result(id: &str, content: &str, is_error: bool) -> SessionEvent {
    SessionEvent::ToolResult {
        id: id.into(),
        content: content.into(),
        is_error,
    }
}

fn laid(t: &Transcript, cols: usize) -> Laid {
    let (entries, open) = t.input();
    layout(&entries, &open, cols)
}

fn texts(l: &Laid) -> Vec<String> {
    l.rows
        .iter()
        .filter_map(|r| match r {
            Row::Line { text, .. } => Some(text.clone()),
            Row::Md { segs, .. } => Some(segs.iter().map(|s| s.text.as_str()).collect()),
            Row::Fold { label, .. } => Some(format!("[{label}]")),
            Row::Tool {
                name,
                summary,
                mark,
                ..
            } if summary.is_empty() => Some(format!("[{name}  {mark}]")),
            Row::Tool {
                name,
                summary,
                mark,
                ..
            } => Some(format!("[{name}  {summary}  {mark}]")),
            Row::Card(c) => Some(format!("{{{}}}", c.parts().join(" "))),
            _ => None,
        })
        .collect()
}

fn wrapped(text: &str, cols: usize) -> Vec<String> {
    wrap(text, cols).into_iter().map(|(t, _)| t).collect()
}

#[test]
fn wrap_cuts_at_spaces_and_keeps_empty_lines() {
    assert_eq!(wrapped("one two three", 8), ["one two ", "three"]);
    assert_eq!(wrapped("a\n\nb", 10), ["a", "", "b"]);
    assert_eq!(wrapped("", 10), [""]);
    assert_eq!(wrapped("abcdefghijkl", 8), ["abcdefgh", "ijkl"]);
    assert_eq!(wrapped("x\ty\r", 2), ["x    y"]);
    let marks: Vec<bool> = wrap("one two three\nx", 8)
        .into_iter()
        .map(|(_, c)| c)
        .collect();
    assert_eq!(marks, [false, true, false]);
}

#[test]
fn capped_keeps_the_head_and_counts_the_rest() {
    let lines: Vec<(String, bool)> = (0..BODY_LINES + 5)
        .map(|i| (i.to_string(), false))
        .collect();
    let kept = capped(lines);
    assert_eq!(kept.len(), BODY_LINES + 1);
    assert_eq!(kept.last().unwrap().0, "… 5 more lines");
    assert_eq!(capped(vec![("a".into(), false)]), [("a".into(), false)]);
}

#[test]
fn summary_picks_the_telling_field() {
    assert_eq!(summary_of(r#"{"command": "ls  -la\n"}"#), "ls -la");
    assert_eq!(
        summary_of(r#"{"file_path": "src/a.rs", "x": 1}"#),
        "src/a.rs"
    );
    assert_eq!(summary_of(r#"{"n": 1}"#), r#"{"n":1}"#);
    assert_eq!(summary_of("null"), "");
    assert_eq!(one_line(" a \t b "), "a b");
}

#[test]
fn a_call_row_marks_the_outcome() {
    assert_eq!(outcome(None), "…");
    assert_eq!(outcome(Some(&("x".into(), false))), "✓");
    assert_eq!(outcome(Some(&("x".into(), true))), "✗");
    assert_eq!(call_head("ls\nmore", "Bash", 80), "ls …");
    assert_eq!(call_head("", "Bash", 80), "");
}

#[test]
fn thinking_is_open_until_toggled() {
    let mut t = Transcript::default();
    t.push(SessionEvent::Started {
        model: "m".into(),
        mode: String::new(),
        session: "s".into(),
        commands: Vec::new(),
    });
    t.push(SessionEvent::Thinking {
        text: "plan\nmore".into(),
    });
    assert_eq!(t.len(), 1, "Started is not an entry");
    let open = ["[plan]", "more"];
    assert_eq!(texts(&laid(&t, 40)), open);
    assert!(t.toggle(0));
    assert_eq!(texts(&laid(&t, 40)), ["[plan more]"]);
    assert!(t.toggle(0));
    assert_eq!(texts(&laid(&t, 40)), open);
    assert!(!t.toggle(9));
}

#[test]
fn a_result_joins_its_call_and_shows_when_expanded() {
    let mut t = Transcript::default();
    t.push(call("t1", "Bash", r#"{"command": "ls"}"#));
    t.push(SessionEvent::Text {
        text: "meanwhile".into(),
    });
    t.push(result("t1", "a.txt\nb.txt", false));
    assert_eq!(t.len(), 2);
    let l = laid(&t, 40);
    assert_eq!(texts(&l), ["[Bash  ls  ✓]", "meanwhile"], "oldest first");
    assert!(matches!(l.rows[1], Row::Gap));
    t.toggle(0);
    let l = laid(&t, 40);
    let shown = texts(&l);
    assert_eq!(shown[0], "[Bash  ls  ✓]");
    assert!(shown.contains(&"a.txt".to_owned()) && shown.contains(&"b.txt".to_owned()));
    assert!(shown.iter().any(|s| s.contains("\"command\": \"ls\"")));
    assert!(
        l.rows
            .iter()
            .any(|r| matches!(r, Row::Line { indent: true, .. }))
    );
}

#[test]
fn a_failed_call_and_an_orphan_result_are_errors() {
    let mut t = Transcript::default();
    t.push(call("t1", "Read", r"{}"));
    t.push(result("t1", "boom", true));
    t.push(result("zz", "lost", true));
    assert!(!t.toggle_run(0), "unanswered work has no turn header");
    t.toggle(0);
    let l = laid(&t, 40);
    assert!(matches!(&l.rows[l.starts[0]], Row::Tool { mark: "✗", .. }));
    let errors: Vec<&str> = l
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Line {
                text,
                tone: Tone::Error,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(errors, ["boom", "lost"], "the orphan came last");
}

#[test]
fn the_call_without_its_result_is_what_runs() {
    let mut t = Transcript::default();
    assert_eq!(t.running(), None);
    t.push(call("a", "Bash", r#"{"command":"cargo test"}"#));
    assert_eq!(t.running(), Some(("Bash", "cargo test")));
    t.push(result("a", "ok", false));
    assert_eq!(t.running(), None, "its result ends it");
}

#[test]
fn a_pending_call_is_muted() {
    let mut t = Transcript::default();
    t.push(call("t1", "Grep", r#"{"pattern": "x"}"#));
    let l = laid(&t, 40);
    assert!(matches!(
        &l.rows[0],
        Row::Tool {
            mark: "…",
            open: false,
            ..
        }
    ));
}

#[test]
fn a_diff_uses_the_repo_row_model_with_numbers() {
    let mut t = Transcript::default();
    t.push(SessionEvent::Diff {
        path: "src/a.rs".into(),
        hunks: vec![
            Hunk {
                old_start: 3,
                old_lines: 2,
                new_start: 3,
                new_lines: 2,
                lines: vec![" keep".into(), "-old".into(), "+new".into()],
            },
            Hunk {
                old_start: 9,
                old_lines: 0,
                new_start: 9,
                new_lines: 1,
                lines: vec!["+\tadd".into(), "odd".into()],
            },
        ],
    });
    let l = laid(&t, 40);
    assert_eq!(l.diff_paths, ["src/a.rs"]);
    assert_eq!(
        l.rows[0],
        Row::Diff(diff::Row::FileHeader {
            file: 0,
            added: 2,
            removed: 1
        })
    );
    assert_eq!(
        l.rows[1],
        Row::Diff(diff::Row::Line {
            kind: LineKind::Context,
            old: Some(3),
            new: Some(3),
            line: 0
        })
    );
    assert_eq!(
        l.rows[2],
        Row::Diff(diff::Row::Line {
            kind: LineKind::Removed,
            old: Some(4),
            new: None,
            line: 1
        })
    );
    assert_eq!(
        l.rows[3],
        Row::Diff(diff::Row::Line {
            kind: LineKind::Added,
            old: None,
            new: Some(4),
            line: 2
        })
    );
    assert_eq!(l.rows[4], Row::Diff(diff::Row::Rule));
    assert_eq!(l.diff_lines[0], "keep");
    assert!(l.diff_lines[3].ends_with("add"));
    assert_eq!(l.diff_lines[4], "odd");
}

#[test]
fn cost_and_done_add_no_rows_and_unsaid_final_text_shows() {
    let mut t = Transcript::default();
    t.sent("fix it".into());
    t.push(SessionEvent::Text {
        text: "fixed".into(),
    });
    t.push(SessionEvent::Cost { usd: 0.0123 });
    t.push(SessionEvent::Done {
        success: true,
        text: "fixed".into(),
    });
    t.push(SessionEvent::Done {
        success: false,
        text: "gave up".into(),
    });
    t.push(SessionEvent::Error {
        message: "broke".into(),
    });
    let l = laid(&t, 40);
    let tones: Vec<(String, Tone)> = l
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Line { text, tone, .. } => Some((text.clone(), *tone)),
            Row::Md { segs, tone, .. } => {
                Some((segs.iter().map(|s| s.text.as_str()).collect(), *tone))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        tones,
        [
            ("fix it".into(), Tone::User),
            ("fixed".into(), Tone::Plain),
            ("gave up".into(), Tone::Plain),
            ("broke".into(), Tone::Error),
        ]
    );
    let gaps = l.rows.iter().filter(|r| matches!(r, Row::Gap)).count();
    assert_eq!(gaps, 3, "one gap between shown entries, none for silent");
    assert_eq!(l.starts.len(), 6, "every entry keeps a start");
}

#[test]
fn a_long_result_is_capped_when_expanded() {
    let mut t = Transcript::default();
    t.push(call("t", "Read", r"{}"));
    let long: Vec<String> = (0..BODY_LINES * 2).map(|i| format!("l{i}")).collect();
    t.push(result("t", &long.join("\n"), false));
    assert!(!t.toggle_run(0), "nothing is folded away");
    t.toggle(0);
    let l = laid(&t, 40);
    assert!(texts(&l).contains(&format!("… {BODY_LINES} more lines")));
}

#[test]
fn dollars_have_four_places() {
    assert_eq!(dollars(1.5), "$1.5000");
}

#[test]
fn a_selection_joins_wrapped_rows_back_into_their_line() {
    let mut t = Transcript::default();
    t.push(SessionEvent::Text {
        text: "- one two three four\n- five\n\nsee https://example.com/a/very/long/path".into(),
    });
    let l = laid(&t, 12);
    let last = l.rows.len() - 1;
    let end = row_text(&l, last).chars().count();
    assert_eq!(
        selected_text(&l, (0, 0), (last, end)),
        "• one two three four\n• five\n\nsee https://example.com/a/very/long/path"
    );
    assert_eq!(selected_text(&l, (1, 4), (0, 2)), "one two th");
}

#[test]
fn a_selection_takes_diff_rows_whole_and_folds_with_their_mark() {
    let mut t = Transcript::default();
    t.push(call("t", "Bash", r#"{"command": "ls"}"#));
    t.push(SessionEvent::Diff {
        path: "a.rs".into(),
        hunks: vec![Hunk {
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            lines: vec!["-old".into(), "+new".into()],
        }],
    });
    let l = laid(&t, 40);
    let last = l.rows.len() - 1;
    assert_eq!(row_text(&l, 0), "▸ Bash  ls  …");
    assert_eq!(row_text(&l, last), "new");
    assert_eq!(
        selected_text(&l, (0, 2), (last, 3)),
        "Bash  ls  …\na.rs\nold\nnew"
    );
    assert_eq!(row_text(&l, 99), "");
}

#[test]
fn an_empty_thinking_block_says_the_engine_hid_it_and_does_not_fold() {
    let mut t = Transcript::default();
    t.push(SessionEvent::Thinking { text: " \n".into() });
    t.push(SessionEvent::Thinking { text: "one".into() });
    assert!(!t.toggle(0));
    assert_eq!(texts(&laid(&t, 60)), [HIDDEN_THINKING, "[one]"]);
    assert!(matches!(
        laid(&t, 60).rows[0],
        Row::Line {
            tone: Tone::Thinking,
            ..
        }
    ));
}

#[test]
fn an_anchor_finds_the_same_place_after_newer_entries_come_in() {
    let mut t = Transcript::default();
    t.push(SessionEvent::Text {
        text: "one\ntwo\nthree".into(),
    });
    t.push(SessionEvent::Text { text: "b".into() });
    let old = laid(&t, 40);
    assert_eq!(texts(&old), ["one", "two", "three", "b"]);
    let at = old.anchor(2).unwrap();
    assert_eq!(at, (0, 2), "the third row of the first entry");
    assert_eq!(row_text(&old, 2), "three");
    t.push(SessionEvent::Text {
        text: "c\nd".into(),
    });
    let new = laid(&t, 40);
    let row = new.row_of(at).unwrap();
    assert_eq!(row_text(&new, row), "three");
    assert_eq!(row, 2, "newer entries came in below");
    assert_eq!(old.anchor(3), Some((0, 3)));
    assert_eq!(new.row_of((0, 9)), Some(new.starts[1] - 1));
    assert_eq!(new.row_of((9, 0)), None);
    assert_eq!(Laid::default().anchor(0), None);
}

#[test]
fn a_warning_is_a_yellow_line_with_its_mark_not_an_error() {
    let mut t = Transcript::default();
    t.push(SessionEvent::Warning {
        message: "fetch of origin/main failed: reset; branched from local main".into(),
    });
    let l = laid(&t, 200);
    let lines: Vec<(&str, Tone)> = l
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Line { text, tone, .. } => Some((text.as_str(), *tone)),
            _ => None,
        })
        .collect();
    assert_eq!(
        lines,
        [(
            "⚠ fetch of origin/main failed: reset; branched from local main",
            Tone::Warn
        )]
    );
    assert_eq!(
        super::super::view::tone(crate::theme::Look::DEFAULT, Tone::Warn),
        crate::theme::WAITING
    );
}

mod bubbles;
mod requests;
mod runs;
mod subagents;

fn learned() -> crate::views::memory::model::PassRow {
    use mono_core::memory::Kind;
    crate::views::memory::model::PassRow {
        share: Vec::new(),
        id: 4,
        when: String::new(),
        added: vec![],
        replaced: vec![(Kind::Decision, "takes resetsAt".into(), "takes both".into())],
        removed: vec![(Kind::Gotcha, "gone".into())],
    }
}

#[test]
fn a_memory_pass_is_one_row_at_the_end_that_opens_to_a_word_diff() {
    let mut t = Transcript::default();
    t.sent("go".into());
    t.push(SessionEvent::Text { text: "ok".into() });
    t.pass(learned());
    let l = laid(&t, 60);
    let last = l.rows.len() - 1;
    assert_eq!(row_text(&l, last), "▸ ◇ memory pass · +0 ~1 −1");
    assert!(matches!(
        l.rows[last],
        Row::Pass {
            undone: false,
            entry: 2,
            ..
        }
    ));
    assert!(t.toggle(2));
    let l = laid(&t, 60);
    let tail: Vec<String> = (l.starts[2]..l.rows.len())
        .map(|r| row_text(&l, r))
        .collect();
    assert_eq!(tail[1], "  ~ decision takes resetsAt both ");
    assert_eq!(tail[2], "  − gotcha gone ");
    let Row::Md { segs, .. } = &l.rows[l.starts[2] + 1] else {
        panic!("a diff row")
    };
    let struck: Vec<&str> = segs
        .iter()
        .filter(|s| s.strike)
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(struck, ["resetsAt "], "the old word is struck out");
    assert!(t.pass_undone(2));
    let l = laid(&t, 60);
    assert!(row_text(&l, l.starts[2]).ends_with(crate::views::memory::pass::UNDONE));
    assert!(matches!(
        l.rows[l.starts[2]],
        Row::Pass { undone: true, .. }
    ));
    assert!(!t.pass_undone(0), "not a pass");
}

#[test]
fn with_a_fit_my_message_and_the_answer_are_prose_and_code_stays_mono() {
    let mut t = Transcript::default();
    t.sent("why does it fail".into());
    t.push(SessionEvent::Text {
        text: "Because.\n\n```\nfn main() {}\n```".into(),
    });
    let (entries, open) = t.input();
    let fit = prose::Fit::of(crate::theme::Look::DEFAULT);
    let l = layout_fit(&entries, &open, 60, Some(fit));
    let mine = l.starts[0];
    assert!(prose::prose(&l.rows[mine]), "{:?}", l.rows[mine]);
    let code = (0..l.rows.len())
        .find(|r| row_text(&l, *r).contains("fn main"))
        .unwrap();
    assert!(!prose::prose(&l.rows[code]));
    let answer = (0..l.rows.len())
        .find(|r| row_text(&l, *r) == "Because.")
        .unwrap();
    assert!(prose::prose(&l.rows[answer]));
    let b = l.bubbles[0];
    let px = prose::x_of(
        &fit,
        match &l.rows[mine] {
            Row::Md { segs, .. } => segs,
            _ => unreachable!(),
        },
        usize::MAX,
    );
    assert_eq!(
        b.width,
        fit.cols(px) + 2 * BUBBLE_PAD,
        "the bubble fits the measured text"
    );
}

#[test]
fn deltas_grow_one_entry_and_the_whole_block_closes_it_without_a_copy() {
    let mut t = Transcript::default();
    let delta = |thinking, text: &str| SessionEvent::Delta {
        thinking,
        text: text.into(),
    };
    t.push(delta(true, "I'll use"));
    t.push(delta(true, " the tool"));
    assert_eq!(t.input().0.len(), 1);
    t.push(SessionEvent::Thinking {
        text: "I'll use the tool".into(),
    });
    t.push(delta(false, "Done"));
    t.push(SessionEvent::Text {
        text: "Done.".into(),
    });
    t.push(SessionEvent::Text {
        text: "A block that was never streamed".into(),
    });
    let (entries, _) = t.input();
    let shown: Vec<&Entry> = entries.iter().map(|e| &**e).collect();
    assert_eq!(
        shown,
        [
            &Entry::Thinking("I'll use the tool".into()),
            &Entry::Text("Done.".into()),
            &Entry::Text("A block that was never streamed".into()),
        ]
    );
}

#[test]
fn a_queued_message_says_so_until_the_harness_reads_it() {
    let queued = |t: &Transcript| {
        let (entries, open) = t.input();
        layout(&entries, &open, 80)
            .rows
            .iter()
            .filter(|r| matches!(r, Row::Line { text, .. } if text == QUEUED_LINE))
            .count()
    };
    let mut t = Transcript::default();
    t.sent_queued("first".into());
    t.sent_queued("second".into());
    assert_eq!(queued(&t), 2);
    t.push(SessionEvent::Read);
    assert_eq!(queued(&t), 1, "the oldest is read first");
    assert!(t.unqueue());
    assert_eq!(queued(&t), 0);
}

#[test]
fn a_bash_call_that_becomes_a_task_keeps_its_command_and_buttons_only_in_the_foreground() {
    let started = |id: &str, background: bool| {
        let line = format!(
            r#"{{"type":"system","subtype":"task_started","task_id":"bys839oih","run_id":"0mwxq9pte-ca30d461","tool_use_id":"{id}","description":"Sleep for 30 seconds via python3","is_backgrounded":{background},"task_type":"local_bash"}}"#
        );
        parse_line(&line).expect("a task start")
    };
    let mut t = Transcript::default();
    let input = r#"{"command":"python3 -c \"import time; time.sleep(30)\"","description":"Sleep for 30 seconds via python3"}"#;
    t.push(call("toolu_01P4", "Bash", input));
    let entry = t.len() - 1;
    t.push(started("toolu_01P4", false));
    assert_eq!(
        t.command_at(entry).as_deref(),
        Some(r#"python3 -c "import time; time.sleep(30)""#)
    );
    let Entry::Child(c) = &*t.entries[entry] else {
        panic!("the call became a task card");
    };
    let row = card_row(entry, c, false, 120);
    assert!(row.acts, "a running foreground command has Check and Stop");
    assert_eq!(
        row.icon,
        Ui::Terminal,
        "a command is not drawn as a subagent"
    );
    let bg = r#"{"command":"sleep 180","description":"Wait","run_in_background":true}"#;
    t.push(call("toolu_02", "Bash", bg));
    let behind = t.len() - 1;
    t.push(started("toolu_02", true));
    assert_eq!(
        t.command_at(behind),
        None,
        "a background task has no buttons"
    );
}
