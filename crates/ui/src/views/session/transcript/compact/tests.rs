use mono_agents::harness::SessionEvent;
use mono_agents::transcript::{Role, ToolKind};

use super::super::{Laid, Row, Transcript, layout};
use super::*;

fn think(t: &str) -> SessionEvent {
    SessionEvent::Thinking { text: t.into() }
}

fn call(id: &str, name: &str, command: &str) -> SessionEvent {
    SessionEvent::ToolCall {
        id: id.into(),
        name: name.into(),
        input: serde_json::json!({ "command": command }),
    }
}

fn done(id: &str, failed: bool) -> SessionEvent {
    SessionEvent::ToolResult {
        id: id.into(),
        content: "out".into(),
        is_error: failed,
    }
}

fn text(t: &str) -> SessionEvent {
    SessionEvent::Text { text: t.into() }
}

fn fin() -> SessionEvent {
    SessionEvent::Done {
        success: true,
        text: String::new(),
    }
}

fn of(steps: Vec<Result<SessionEvent, &str>>) -> Transcript {
    let mut t = Transcript::default();
    for s in steps {
        match s {
            Ok(e) => t.push(e),
            Err(sent) => t.sent(sent.into()),
        }
    }
    t
}

fn folds(t: &Transcript) -> Vec<Fold> {
    let (entries, _) = t.input();
    let top: Vec<usize> = (0..entries.len()).collect();
    plan(&entries, &top)
}

fn laid(t: &Transcript) -> Laid {
    let (entries, open) = t.input();
    layout(&entries, &open, 100)
}

fn runs(l: &Laid) -> Vec<(usize, String, bool)> {
    l.rows
        .iter()
        .filter_map(|r| match r {
            Row::Run {
                first, label, open, ..
            } => Some((*first, label.clone(), *open)),
            _ => None,
        })
        .collect()
}

fn lines(l: &Laid) -> Vec<String> {
    (0..l.rows.len())
        .map(|ix| super::super::row_text(l, ix))
        .collect()
}

fn answered() -> Transcript {
    of(vec![
        Err("why does it fail?"),
        Ok(think("Run the test first.")),
        Ok(call("a", "Bash", "cargo test")),
        Ok(done("a", false)),
        Ok(call("b", "Bash", "cargo test limits")),
        Ok(done("b", true)),
        Ok(text("The field was renamed.")),
        Ok(fin()),
    ])
}

#[test]
fn tool_names_map_to_the_trails_kinds() {
    for (name, kind) in [
        ("Bash", ToolKind::Shell),
        ("BashOutput", ToolKind::Shell),
        ("Read", ToolKind::Read),
        ("Edit", ToolKind::Edit),
        ("Write", ToolKind::Edit),
        ("Agent", ToolKind::Agent),
        ("Task", ToolKind::Agent),
        ("TodoWrite", ToolKind::Tasks),
        ("Grep", ToolKind::Other),
        ("mcp__monochrome__note_write", ToolKind::Other),
    ] {
        assert_eq!(tool_kind(name), kind, "{name}");
    }
}

#[test]
fn entries_become_trail_items_and_silent_ones_none() {
    let t = of(vec![
        Err("hi"),
        Ok(think("hm")),
        Ok(call("a", "Bash", "ls")),
        Ok(SessionEvent::Cost { usd: 0.1 }),
        Ok(text("ok")),
        Ok(SessionEvent::Done {
            success: true,
            text: "ok".into(),
        }),
        Ok(SessionEvent::Error {
            message: "boom".into(),
        }),
    ]);
    let (entries, _) = t.input();
    let roles: Vec<Option<Role>> = (0..entries.len())
        .map(|ix| item(&entries, ix).map(|i| i.role))
        .collect();
    assert_eq!(
        roles,
        vec![
            Some(Role::User),
            Some(Role::Reasoning),
            Some(Role::Tool),
            None,
            Some(Role::Assistant),
            None,
            Some(Role::System),
        ]
    );
}

#[test]
fn answered_work_is_one_fold_of_its_work() {
    let f = folds(&answered());
    assert_eq!(f.len(), 1);
    let f = &f[0];
    assert_eq!(f.head, 1);
    assert_eq!(f.work, vec![1, 2, 3]);
}

#[test]
fn narration_between_steps_stays_out_of_the_work() {
    let t = of(vec![
        Err("go"),
        Ok(call("a", "Read", "x")),
        Ok(done("a", false)),
        Ok(text("Now the edit.")),
        Ok(call("b", "Edit", "y")),
        Ok(done("b", false)),
        Ok(text("Done.")),
        Ok(fin()),
    ]);
    let f = &folds(&t)[0];
    assert_eq!((f.head, f.work.clone()), (1, vec![1, 3]));
    let all = lines(&laid(&t));
    assert!(all.iter().any(|s| s == "Now the edit."), "prose stays");
    assert!(all.iter().any(|s| s == "▸ Read a file · Edited a file"));
    assert!(!all.iter().any(|s| s.contains("Read  x")));
}

#[test]
fn a_live_turn_shows_its_latest_thinking_and_running_call_under_one_counter() {
    let t = of(vec![
        Err("go"),
        Ok(think("first")),
        Ok(call("a", "Bash", "cargo test")),
        Ok(done("a", false)),
        Ok(call("c", "Bash", "cargo check")),
        Ok(done("c", false)),
        Ok(think("second")),
        Ok(call("b", "Bash", "cargo build")),
    ]);
    let f = &folds(&t)[0];
    assert_eq!((f.head, f.keep.clone()), (1, vec![5, 4]));
    let l = laid(&t);
    let all = lines(&l);
    assert!(
        all.contains(&"▸ Thought · Ran 3 commands".to_owned()),
        "{all:?}"
    );
    for s in ["▾ second", "▸ Bash  cargo build  …"] {
        assert!(all.contains(&s.to_owned()), "{s}: {all:?}");
    }
    for s in ["▾ first", "▸ Bash  cargo test  ✓", "▸ Bash  cargo check  ✓"] {
        assert!(!all.contains(&s.to_owned()), "{s}: {all:?}");
    }
    assert_eq!(runs(&l).len(), 1);
}

#[test]
fn the_counter_opens_the_turn_in_full_and_closes_it_again() {
    let mut t = answered();
    assert!(t.toggle_run(1));
    let l = laid(&t);
    assert!(runs(&l)[0].2);
    let all = lines(&l);
    for s in [
        "▾ Run the test first.",
        "▸ Bash  cargo test  ✓",
        "▸ Bash  cargo test limits  ✗",
    ] {
        assert!(all.contains(&s.to_owned()), "{s}: {all:?}");
    }
    assert!(t.toggle_run(1));
    assert!(!runs(&laid(&t))[0].2);
}

#[test]
fn the_counter_adds_the_time_the_engine_gave_the_calls() {
    let mut t = answered();
    for (id, at, result) in [
        ("a", 1_000, false),
        ("a", 2_000, true),
        ("b", 2_100, false),
        ("b", 4_400, true),
    ] {
        t.push(SessionEvent::At {
            id: id.into(),
            at,
            result,
        });
    }
    let r = runs(&laid(&t));
    assert_eq!(r[0].1, "Thought · Ran 2 commands · 3.4 s");
}

#[test]
fn narration_mid_turn_is_no_end_of_the_turn() {
    let mut steps = vec![
        Err("go"),
        Ok(think("first")),
        Ok(call("a", "Bash", "ls")),
        Ok(done("a", false)),
        Ok(text("Now the build.")),
        Ok(think("second")),
    ];
    let live = folds(&of(steps.clone()));
    assert_eq!(live[0].keep, vec![4], "the turn goes on: the latest stays");
    let all = lines(&laid(&of(steps.clone())));
    assert!(all.contains(&"▾ second".to_owned()), "{all:?}");
    assert!(!all.contains(&"▾ first".to_owned()), "{all:?}");
    steps.push(Ok(fin()));
    let closed = folds(&of(steps.clone()));
    assert_eq!(
        closed[0].work,
        vec![1, 2],
        "its end folds the answered part"
    );
    let all = lines(&laid(&of(steps)));
    assert!(
        all.contains(&"▸ Thought · Ran a command".to_owned()),
        "{all:?}"
    );
    assert!(all.contains(&"▾ second".to_owned()), "{all:?}");
}

#[test]
fn a_live_turn_with_nothing_to_hide_has_no_fold() {
    let t = of(vec![
        Err("go"),
        Ok(think("only")),
        Ok(call("a", "Bash", "ls")),
    ]);
    assert!(folds(&t).is_empty());
}

#[test]
fn each_turn_folds_on_its_own() {
    let mut steps = Vec::new();
    for n in ["a", "b"] {
        steps.push(Err("go"));
        steps.push(Ok(call(n, "Bash", "ls")));
        steps.push(Ok(done(n, false)));
        steps.push(Ok(text("ok")));
    }
    steps.push(Ok(fin()));
    let heads: Vec<usize> = folds(&of(steps)).iter().map(|f| f.head).collect();
    assert_eq!(heads, vec![1, 4]);
}

#[test]
fn a_subagent_card_in_answered_work_is_no_work() {
    let t = of(vec![
        Err("go"),
        Ok(call("a", "Bash", "ls")),
        Ok(done("a", false)),
        Ok(SessionEvent::ToolCall {
            id: "s".into(),
            name: "Agent".into(),
            input: serde_json::json!({ "description": "look" }),
        }),
        Ok(done("s", false)),
        Ok(call("b", "Bash", "ls")),
        Ok(done("b", false)),
        Ok(text("ok")),
        Ok(fin()),
    ]);
    let f = &folds(&t)[0];
    assert!(!f.work.contains(&2), "the card is not folded: {:?}", f.work);
    assert!(f.work.contains(&1) && f.work.contains(&4));
}

#[test]
fn after_the_end_the_work_is_one_counter_row_above_the_answer() {
    let l = laid(&answered());
    assert_eq!(
        runs(&l),
        vec![(1, "Thought · Ran 2 commands".to_owned(), false)]
    );
    let all = lines(&l);
    assert_eq!(
        &all[all.len() - 3..],
        ["▸ Thought · Ran 2 commands", "", "The field was renamed."],
        "no chips under the answer"
    );
    assert!(all.iter().all(|s| !s.contains("Bash")));
    assert_eq!(
        l.starts[1], l.starts[2],
        "hidden work anchors on the counter"
    );
}

#[test]
fn in_full_the_thinking_opens_alone() {
    let mut t = answered();
    assert!(t.toggle_run(1));
    assert!(t.toggle(1));
    let all = lines(&laid(&t));
    assert!(all.contains(&"▸ Run the test first.".to_owned()), "{all:?}");
    assert!(t.toggle(1));
    let all = lines(&laid(&t));
    assert!(all.contains(&"▾ Run the test first.".to_owned()), "{all:?}");
}

fn note(id: &str, kind: &str, text: &str) -> SessionEvent {
    SessionEvent::ToolCall {
        id: id.into(),
        name: NOTE_TOOL.into(),
        input: serde_json::json!({ "kind": kind, "text": text, "paths": ["src/a.rs"] }),
    }
}

#[test]
fn a_note_written_is_a_card_with_its_kind_text_and_files() {
    let t = of(vec![
        Ok(note("n", "decision", "Limits read both names.")),
        Ok(done("n", false)),
        Ok(note("m", "gotcha", "lost")),
        Ok(done("m", true)),
        Ok(note("w", "note", "still")),
    ]);
    let l = laid(&t);
    let all = lines(&l);
    assert_eq!(
        all[..3],
        [
            format!("decision  {}", super::super::note::SOURCE),
            "Limits read both names.".to_owned(),
            "a.rs".to_owned(),
        ]
    );
    let Row::Md { segs, .. } = &l.rows[0] else {
        panic!("a head row")
    };
    assert_eq!(
        segs[0].pill,
        Some(super::super::Pill::Kind(crate::theme::ADDED)),
        "the kind as a pill"
    );
    let sides: Vec<_> = l.bubbles.iter().map(|b| b.side).collect();
    assert_eq!(
        sides,
        [
            super::super::Side::Note(crate::theme::ADDED),
            super::super::Side::Note(crate::theme::MODIFIED),
            super::super::Side::Note(crate::theme::TEXT_MUTED),
        ]
    );
    assert!(
        all.iter()
            .any(|s| s.starts_with("gotcha") && s.contains("✗ out"))
    );
    let writing = format!(
        "note  {}  {}",
        super::super::note::SOURCE,
        super::super::note::WRITING
    );
    assert!(all.contains(&writing), "{all:?}");
}

#[test]
fn a_note_in_answered_work_stays_a_card() {
    let t = of(vec![
        Err("fix it"),
        Ok(call("a", "Bash", "cargo test")),
        Ok(done("a", false)),
        Ok(note("n", "decision", "Limits read both names.")),
        Ok(done("n", false)),
        Ok(text("Fixed.")),
    ]);
    let all = lines(&laid(&t));
    let card = all
        .iter()
        .position(|s| s == "Limits read both names.")
        .unwrap();
    let answer = all.iter().position(|s| s == "Fixed.").unwrap();
    assert!(card < answer, "in place, before the answer");
}
