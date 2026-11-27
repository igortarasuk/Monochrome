use mono_agents::harness::claude::Turns;
use mono_agents::harness::{Task, TaskChange, TaskStatus};

use super::*;

const HEREDOC: &str = "python3 - <<'EOF'\nprint('acme')\nEOF";

fn bash(id: &str, command: &str) -> SessionEvent {
    SessionEvent::ToolCall {
        id: id.into(),
        name: "Bash".into(),
        input: serde_json::json!({ "command": command }),
    }
}

fn text(t: &str) -> SessionEvent {
    SessionEvent::Text { text: t.into() }
}

fn task(id: &str, change: TaskChange) -> SessionEvent {
    SessionEvent::Task(Box::new(Task {
        tool_use_id: id.into(),
        change,
    }))
}

fn two_calls() -> Transcript {
    let mut t = Transcript::default();
    t.push(text("look"));
    t.push(bash("a", "ls"));
    t.push(result("a", "x", false));
    t.push(bash("b", "cat y"));
    t.push(result("b", "no y", true));
    t.push(text("seen"));
    t
}

#[test]
fn two_calls_of_one_step_are_rows_of_their_own() {
    let t = two_calls();
    let l = laid(&t, 60);
    let shown: Vec<String> = (0..l.rows.len()).map(|r| row_text(&l, r)).collect();
    assert_eq!(
        shown,
        ["look", "", "▸ Bash  ls  ✓", "▸ Bash  cat y  ✗", "", "seen"],
        "no header over the calls and no gap between them"
    );
    assert_eq!(l.depth, [0, 0, 0, 0, 0, 0]);
    assert_eq!((l.starts[1], l.starts[2]), (2, 3));
}

#[test]
fn the_answer_and_a_lone_call_head_no_run() {
    let mut t = two_calls();
    assert!(!t.toggle_run(3), "the answer heads nothing");
    assert!(!t.toggle_run(99));
    assert!(t.toggle(2), "a call opens on its own");
    let l = laid(&t, 60);
    assert!(
        l.rows
            .iter()
            .any(|r| matches!(r, Row::Line { text, .. } if text == "no y"))
    );
}

#[test]
fn a_call_in_a_folded_run_keeps_its_own_fold() {
    let mut t = two_calls();
    assert!(t.toggle(2));
    assert!(t.toggle_run(1));
    assert!(t.toggle_run(1));
    assert!(t.toggle_run(1));
    let l = laid(&t, 60);
    assert!(
        l.rows
            .iter()
            .any(|r| matches!(r, Row::Line { text, .. } if text == "no y"))
    );
}

#[test]
fn pending_calls_are_rows_with_a_pending_mark() {
    let mut t = Transcript::default();
    t.push(bash("a", "ls"));
    let l = laid(&t, 60);
    assert_eq!(l.rows.len(), 1);
    assert!(matches!(l.rows[0], Row::Tool { mark: "…", .. }));
    t.push(bash("b", "pwd"));
    let l = laid(&t, 60);
    assert_eq!(row_text(&l, 0), "▸ Bash  ls  …");
    assert_eq!(row_text(&l, 1), "▸ Bash  pwd  …");
}

#[test]
fn a_multi_line_command_shows_its_first_line_cut_to_fit() {
    let mut t = Transcript::default();
    t.push(bash("h", HEREDOC));
    let l = laid(&t, 80);
    assert_eq!(row_text(&l, 0), "▸ Bash  python3 - <<'EOF' …  …");
    for cols in [12, 20, 30] {
        let r = row_text(&laid(&t, cols), 0);
        assert!(r.chars().count() <= cols, "{cols}: {r}");
        assert!(r.ends_with("  …"), "{cols}: the outcome stays: {r}");
    }
    assert!(t.toggle(0));
    let open: Vec<String> = texts(&laid(&t, 80));
    assert!(open.iter().any(|r| r.contains("print('acme')")), "{open:?}");
}

#[test]
fn a_shell_call_named_by_task_lines_is_a_one_line_card() {
    let mut t = Transcript::default();
    t.push(bash("h", HEREDOC));
    let started = TaskChange::Started {
        description: HEREDOC.into(),
        subagent_type: String::new(),
        background: true,
    };
    t.push(task("h", started));
    t.push(task("h", TaskChange::Status(TaskStatus::Completed)));
    let l = laid(&t, 80);
    let Row::Card(c) = &l.rows[0] else {
        panic!("a card")
    };
    assert_eq!(c.title, "python3 - <<'EOF' …");
    assert_eq!(c.state, CardState::Done);
}

#[test]
fn an_edits_diff_follows_its_call() {
    let mut t = Transcript::default();
    t.push(text("look"));
    t.push(call("e", "Edit", r#"{"file_path":"src/a.rs"}"#));
    t.push(result("e", "ok", false));
    t.push(SessionEvent::Diff {
        path: "src/a.rs".into(),
        hunks: vec![Hunk {
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            lines: vec!["-a".into(), "+b".into()],
        }],
    });
    t.push(bash("b", "ls"));
    t.push(text("done"));
    let l = laid(&t, 60);
    let diff = l
        .rows
        .iter()
        .position(|r| matches!(r, Row::Diff(_)))
        .unwrap();
    assert_eq!(l.depth_of(diff), 0, "no run to sit in");
    assert_eq!(l.starts[2], diff);
    assert_eq!(diff, l.starts[1] + 1, "the diff follows its edit");
    assert!(l.starts[3] > diff, "the next call comes after the diff");
}

#[test]
fn a_lone_call_and_a_mid_run_call_head_no_run() {
    let mut t = Transcript::default();
    t.push(bash("a", "ls"));
    assert!(!t.toggle_run(0), "a lone call");
    t.push(bash("b", "pwd"));
    t.push(bash("c", "id"));
    assert!(!t.toggle_run(1), "inside the run");
    assert!(!t.toggle_run(2), "the run's last call");
    assert!(t.toggle_run(0));
}

#[test]
fn a_run_inside_a_card_is_headed_by_its_first_call_there() {
    let mut t = Transcript::default();
    t.push(call("s", "Agent", r#"{"description":"look"}"#));
    t.push(SessionEvent::under(Some("s"), bash("a", "ls")));
    t.push(bash("m", "date"));
    t.push(SessionEvent::under(Some("s"), bash("b", "pwd")));
    assert!(t.toggle_run(1), "the card's run, past a main call");
    assert!(!t.toggle_run(2), "a lone main-list call");
    assert!(!t.toggle_run(3));
}

#[test]
fn a_card_title_is_its_descriptions_first_line() {
    let mut t = Transcript::default();
    t.push(call(
        "s",
        "Agent",
        r#"{"description":"scan\nthe acme tree"}"#,
    ));
    let l = laid(&t, 80);
    let Row::Card(c) = &l.rows[0] else {
        panic!("a card")
    };
    assert_eq!(c.title, "scan …");
}

#[test]
fn head_line_keeps_the_first_text_line() {
    assert_eq!(head_line(""), "");
    assert_eq!(head_line("\n  a  b \n"), "a b");
    assert_eq!(head_line("a\n\nb"), "a …");
}

const SESSIONS: [&str; 24] = [
    include_str!("../../../../../../../tests/fixtures/claude/ask-user-question-answered.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/ask-user-question.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/control-requests.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/control.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/image-message.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/init-commands.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/memory-fix.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-ask-deny-stdin.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-ask-deny.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-ask-stdin.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-ask.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-auto-launch.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-bypass-launch-stdin.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-bypass-launch.jsonl"),
    include_str!(
        "../../../../../../../tests/fixtures/claude/permission-bypass-refused-stdin.jsonl"
    ),
    include_str!("../../../../../../../tests/fixtures/claude/permission-bypass-refused.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-denied-stdin.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/permission-denied.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/session.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/subagents-background-stdin.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/subagents-background.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/subagents-stdin.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/subagents.jsonl"),
    include_str!("../../../../../../../tests/fixtures/claude/two-turns.jsonl"),
];

#[test]
fn no_row_of_a_captured_session_holds_a_line_break() {
    for (n, text) in SESSIONS.iter().enumerate() {
        let mut turns = Turns::default();
        let mut t = Transcript::default();
        for e in text.lines().filter_map(|l| turns.events(l)).flatten() {
            t.push(e);
        }
        for ix in 0..t.len() {
            let thinking = matches!(&*t.entries[ix], Entry::Thinking(_));
            if !thinking && !t.input().1.entries.contains(&ix) {
                t.toggle(ix);
            }
        }
        for cols in [24, 100] {
            let l = laid(&t, cols);
            for r in 0..l.rows.len() {
                let s = row_text(&l, r);
                assert!(!s.contains('\n'), "session {n} row {r}: {s:?}");
            }
        }
    }
}
