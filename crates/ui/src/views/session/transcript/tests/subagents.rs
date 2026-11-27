use mono_agents::harness::claude::Turns;

use super::*;

const FOREGROUND: &str = include_str!("../../../../../../../tests/fixtures/claude/subagents.jsonl");
const BACKGROUND: &str =
    include_str!("../../../../../../../tests/fixtures/claude/subagents-background.jsonl");

fn events(text: &str) -> Vec<SessionEvent> {
    let mut turns = Turns::default();
    text.lines()
        .filter_map(|l| turns.events(l))
        .flatten()
        .collect()
}

fn of(events: Vec<SessionEvent>) -> Transcript {
    let mut t = Transcript::default();
    for e in events {
        t.push(e);
    }
    t
}

fn read(text: &str) -> Transcript {
    of(events(text))
}

fn read_until(text: &str, stop: &str) -> Transcript {
    let upto: Vec<&str> = text.lines().take_while(|l| !l.contains(stop)).collect();
    read(&upto.join("\n"))
}

fn cards(l: &Laid) -> Vec<(usize, usize, &CardRow)> {
    l.rows
        .iter()
        .enumerate()
        .filter_map(|(ix, r)| match r {
            Row::Card(c) => Some((ix, l.depth_of(ix), &**c)),
            _ => None,
        })
        .collect()
}

fn child_field(text: &str, field: &[&str]) -> String {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["type"] == "assistant" && v["parent_tool_use_id"].is_string())
        .find_map(|v| {
            let at = field.iter().fold(&v, |v, k| &v[*k]);
            at.as_str().map(str::to_owned)
        })
        .unwrap()
}

#[test]
fn child_steps_are_not_drawn_in_the_main_list() {
    let t = read(FOREGROUND);
    let rows = texts(&laid(&t, 100));
    assert!(
        !rows.iter().any(|r| r.starts_with("[Bash")),
        "a child's calls drawn flat: {rows:#?}"
    );
    assert!(!rows.iter().any(|r| r.contains("[Subagent hand-back]")));
}

#[test]
fn every_child_event_lands_inside_its_card() {
    let t = read(FOREGROUND);
    let (entries, _) = t.input();
    let inner: HashSet<usize> = entries
        .iter()
        .filter_map(|e| match &**e {
            Entry::Child(c) => Some(c.children.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    let bash: Vec<usize> = (0..entries.len())
        .filter(|ix| matches!(&*entries[*ix], Entry::Call { name, .. } if name == "Bash"))
        .collect();
    assert_eq!(bash.len(), 3);
    assert!(
        bash.iter().all(|ix| inner.contains(ix)),
        "no Bash call is flat"
    );
}

#[test]
fn two_finished_children_are_adjacent_folded_cards_one_row_each() {
    let t = read(FOREGROUND);
    let l = laid(&t, 100);
    let got = cards(&l);
    assert_eq!(got.len(), 2, "two parallel children");
    let model = child_field(FOREGROUND, &["message", "model"]);
    for (row, depth, c) in &got {
        assert_eq!(*depth, 0);
        assert_eq!(c.state, CardState::Done);
        assert!(!c.open, "a finished card is folded");
        assert_eq!(c.model.as_deref().map(str::trim), Some(model.as_str()));
        assert!(c.background.is_none() && c.failed.is_none());
        assert!(
            !matches!(l.rows.get(row + 1), Some(r) if l.depth_of(row + 1) > 0 && r != &Row::Gap),
            "folded: nothing under it"
        );
    }
    assert_eq!(got[0].2.title, "Run echo a1 and a2");
    assert_eq!(got[0].2.steps.as_deref(), Some("2 steps"));
    assert_eq!(got[1].2.title, "Run echo b1");
    assert_eq!(got[1].2.steps.as_deref(), Some("1 step"));
    assert_eq!(got[1].0, got[0].0 + 1, "adjacent: no row between them");
}

#[test]
fn an_unfolded_card_holds_its_steps_and_ends_with_the_report() {
    let mut t = read(FOREGROUND);
    let first = laid(&t, 100);
    let entry = cards(&first)[0].2.entry;
    assert!(t.toggle(entry));
    let l = laid(&t, 100);
    let (head, _, c) = cards(&l)[0];
    assert!(c.open);
    let inside: Vec<String> = (head + 1..l.rows.len())
        .take_while(|ix| l.depth_of(*ix) >= 1)
        .map(|ix| row_text(&l, ix))
        .collect();
    assert_eq!(
        inside,
        [
            "▾ 2 commands  ✓",
            "▸ Bash  echo a1  ✓",
            "▸ Bash  echo a2  ✓",
            "a1",
            "a2"
        ],
        "a run of steps, then the hand-back text last"
    );
    assert!(matches!(l.rows[head + inside.len() + 1], Row::Card(_)));
    for r in &texts(&l) {
        for frame in ["hand-back", "agentId", "tools-used-before-summary"] {
            assert!(!r.contains(frame), "the raw hand-back shows: {r}");
        }
    }
}

#[test]
fn running_children_are_open_and_say_their_current_step() {
    let t = read_until(FOREGROUND, "\"task_updated\"");
    let l = laid(&t, 100);
    let got = cards(&l);
    assert_eq!(got.len(), 2);
    for (row, _, c) in &got {
        assert_eq!(c.state, CardState::Running);
        assert!(c.open, "a running card is unfolded");
        let last = (row + 1..l.rows.len())
            .take_while(|ix| l.depth_of(*ix) == 1)
            .last()
            .map(|ix| row_text(&l, ix));
        assert_eq!(last.as_deref(), Some("Running Bash"));
    }
}

#[test]
fn a_failed_child_step_is_counted_and_red() {
    let mut evs = events(&{
        let upto: Vec<&str> = FOREGROUND
            .lines()
            .take_while(|l| !l.contains("\"task_updated\""))
            .collect();
        upto.join("\n")
    });
    for e in &mut evs {
        if let SessionEvent::Child { event, .. } = e
            && let SessionEvent::ToolResult { is_error, .. } = &mut **event
        {
            *is_error = true;
            break;
        }
    }
    let l = laid(&of(evs), 100);
    let failed: Vec<&str> = cards(&l)
        .iter()
        .filter_map(|c| c.2.failed.as_deref())
        .collect();
    assert_eq!(failed, ["1 failed"]);
    assert!(
        l.rows
            .iter()
            .any(|r| matches!(r, Row::Tool { mark: "✗", .. }))
    );
}

#[test]
fn background_children_carry_the_tag_and_their_own_report() {
    let mut t = read(BACKGROUND);
    let l = laid(&t, 100);
    let got = cards(&l);
    assert_eq!(got.len(), 2);
    let entries: Vec<usize> = got.iter().map(|c| c.2.entry).collect();
    for (_, _, c) in &got {
        assert_eq!(c.background.as_deref(), Some(" background "));
        assert_eq!(c.state, CardState::Done);
    }
    for e in entries {
        t.toggle(e);
    }
    let rows = texts(&laid(&t, 100));
    assert!(
        rows.iter().any(|r| r == "b1"),
        "the child's own text: {rows:#?}"
    );
    assert!(!rows.iter().any(|r| r.contains("Async agent launched")));
}

#[test]
fn a_card_folded_while_running_stays_folded_and_unfolds_on_a_press() {
    let mut t = read_until(FOREGROUND, "\"task_updated\"");
    let entry = cards(&laid(&t, 100))[0].2.entry;
    assert!(t.toggle(entry));
    assert!(!cards(&laid(&t, 100))[0].2.open);
    let rest: Vec<&str> = FOREGROUND
        .lines()
        .skip_while(|l| !l.contains("\"task_updated\""))
        .collect();
    let mut turns = Turns::default();
    for line in FOREGROUND
        .lines()
        .take_while(|l| !l.contains("\"task_updated\""))
    {
        turns.events(line);
    }
    for e in rest.iter().filter_map(|l| turns.events(l)).flatten() {
        t.push(e);
    }
    assert!(!cards(&laid(&t, 100))[0].2.open, "still folded once done");
    assert!(t.toggle(entry));
    assert!(cards(&laid(&t, 100))[0].2.open);
}

#[test]
fn an_anchor_inside_a_folded_card_stays_on_the_card() {
    let mut t = read(FOREGROUND);
    let entry = cards(&laid(&t, 100))[0].2.entry;
    t.toggle(entry);
    let open = laid(&t, 100);
    let head = cards(&open)[0].0;
    let at = open.anchor(head + 2).unwrap();
    t.toggle(entry);
    let folded = laid(&t, 100);
    assert_eq!(folded.row_of(at), Some(cards(&folded)[0].0));
}

#[test]
fn a_child_of_an_unseen_call_gets_a_card_not_a_flat_row() {
    let mut t = Transcript::default();
    t.push(SessionEvent::under(
        Some("toolu_x"),
        SessionEvent::Text { text: "hi".into() },
    ));
    let l = laid(&t, 60);
    let got = cards(&l);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].2.title, UNNAMED);
    let want = [
        format!("{{{UNNAMED} running}}"),
        "hi".into(),
        "Running".into(),
    ];
    assert_eq!(texts(&l), want, "no tool yet: just running");
    assert_eq!(l.depth, [0, 1, 1]);
}

#[test]
fn a_plain_call_named_by_a_task_line_becomes_a_card() {
    let mut t = Transcript::default();
    t.push(call(
        "toolu_y",
        "Delegate",
        r#"{"description":"Look around"}"#,
    ));
    t.push(SessionEvent::Task(Box::new(mono_agents::harness::Task {
        tool_use_id: "toolu_y".into(),
        change: TaskChange::Progress {
            steps: 3,
            last_tool: "Read".into(),
        },
    })));
    let l = laid(&t, 80);
    let c = cards(&l)[0].2;
    assert_eq!(c.title, "Look around");
    assert_eq!(c.steps.as_deref(), Some("3 steps"));
    assert_eq!(texts(&l)[1], "Running Read");
}

#[test]
fn a_grandchild_nests_two_levels_deep() {
    let mut t = Transcript::default();
    t.push(call("a", "Agent", r#"{"description":"outer"}"#));
    let inner = SessionEvent::under(Some("a"), call("b", "Agent", r#"{"description":"inner"}"#));
    t.push(inner);
    t.push(SessionEvent::under(
        Some("b"),
        call("c", "Bash", r#"{"command":"ls"}"#),
    ));
    let l = laid(&t, 80);
    let depths: Vec<usize> = cards(&l).iter().map(|c| c.1).collect();
    assert_eq!(depths, [0, 1]);
    let bash = texts(&l)
        .iter()
        .position(|r| r.starts_with("[Bash"))
        .unwrap();
    assert_eq!(l.depth_of(bash), 2);
}

#[test]
fn a_failed_foreground_hand_back_fails_the_card_and_shows_why() {
    let mut t = Transcript::default();
    t.push(call("a", "Agent", r#"{"description":"go"}"#));
    t.push(result("a", "the subagent crashed", true));
    let l = laid(&t, 80);
    assert_eq!(cards(&l)[0].2.state, CardState::Failed);
    let entry = cards(&l)[0].2.entry;
    t.toggle(entry);
    assert!(texts(&laid(&t, 80)).contains(&"the subagent crashed".to_owned()));
}

fn full_card(title: &str) -> Card {
    Card {
        description: title.into(),
        kind: "general-purpose".into(),
        model: Some("a-model-name".into()),
        steps: 12,
        calls: 0,
        failed: 2,
        state: CardState::Running,
        background: true,
        last_tool: None,
        children: Vec::new(),
        command: None,
    }
}

fn width(r: &CardRow) -> usize {
    let parts = r.parts();
    2 * SLOT_COLS + parts.iter().map(|p| p.chars().count()).sum::<usize>() + parts.len() + 3
}

#[test]
fn a_card_row_loses_background_model_then_steps_before_its_title() {
    let c = full_card("Explore the repository for the widget resolver");
    let wide = card_row(0, &c, true, 200);
    assert_eq!(wide.title, c.description);
    assert!(wide.background.is_some() && wide.model.is_some() && wide.steps.is_some());
    for cols in [100, 60, 40, 30] {
        let r = card_row(0, &c, true, cols);
        assert!(width(&r) <= cols, "{cols}: {} cols {r:?}", width(&r));
    }
    let tiny = card_row(0, &c, true, 4);
    let kept = ["…", "2 failed", "running"];
    assert_eq!(tiny.parts(), kept, "failures and state stay");
    let mid = card_row(0, &c, true, 50);
    assert!(mid.background.is_none() && mid.model.is_none());
    assert_eq!(mid.failed.as_deref(), Some("2 failed"));
    assert!(mid.title.ends_with('…'));
    assert!(mid.title.chars().count() >= 8);
}

#[test]
fn a_card_glyph_follows_its_kind() {
    assert_eq!(card_icon("Explore"), Ui::MagnifyingGlass);
    assert_eq!(card_icon("Plan"), Ui::TreeStructure);
    assert_eq!(card_icon("general-purpose"), Ui::Robot);
    assert_eq!(CardState::Failed.word(), "failed");
    assert_eq!(cut("abcdef", 4), "abc…");
    assert_eq!(cut("abc", 4), "abc");
}

#[test]
fn a_card_row_reads_as_its_parts_for_a_selection() {
    let mut t = Transcript::default();
    t.push(call("a", "Agent", r#"{"description":"go"}"#));
    let l = laid(&t, 80);
    assert_eq!(row_text(&l, 0), "go running");
}

#[test]
fn a_read_quoting_the_hand_back_frame_stays_a_plain_call() {
    let line = FOREGROUND
        .lines()
        .find(|l| l.contains("[Subagent hand-back]") && l.contains("\"tool_result\""))
        .unwrap();
    let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
    let at = &mut v["message"]["content"][0];
    at["tool_use_id"] = "toolu_read".into();
    let text = at["content"][0]["text"]
        .as_str()
        .unwrap()
        .replace("\n[Subagent", "\n602\t[Subagent");
    at["content"][0]["text"] = text.into();
    v["tool_use_result"] = serde_json::json!({"type": "text"});
    let mut t = Transcript::default();
    t.push(call("toolu_read", "Read", r#"{"file_path":"docs/05.md"}"#));
    let got = Turns::default().events(&v.to_string()).unwrap();
    assert!(
        got.iter().all(|e| !matches!(e, SessionEvent::Task(_))),
        "no task"
    );
    for e in got {
        t.push(e);
    }
    assert!(
        matches!(&*t.input().0[0], Entry::Call { name, result: Some(_), .. } if name == "Read"),
        "still the Read call, with its result"
    );
    assert!(cards(&laid(&t, 80)).is_empty());
    let mut forged = Transcript::default();
    forged.push(call("toolu_read", "Read", r#"{"file_path":"a"}"#));
    forged.push(SessionEvent::Task(Box::new(mono_agents::harness::Task {
        tool_use_id: "toolu_read".into(),
        change: TaskChange::Handback("x".into()),
    })));
    assert!(
        matches!(&*forged.input().0[0], Entry::Call { .. }),
        "a hand-back never makes a card"
    );
}

#[test]
fn an_anchor_on_a_folded_cards_header_is_the_card_itself() {
    let mut t = read(FOREGROUND);
    let l = laid(&t, 100);
    let (head, _, c) = cards(&l)[0];
    let entry = c.entry;
    assert_eq!(
        l.anchor(head),
        Some((entry, 0)),
        "the card, not a hidden child"
    );
    t.toggle(entry);
    let open = laid(&t, 100);
    assert_eq!(open.row_of((entry, 0)), Some(head));
    assert_eq!(open.row_of(l.anchor(head).unwrap()), Some(head));
}

#[test]
fn a_replay_missing_the_start_still_ends_the_card_by_its_notice() {
    let cut: Vec<&str> = FOREGROUND
        .lines()
        .filter(|l| !l.contains("\"task_started\""))
        .collect();
    let t = read(&cut.join("\n"));
    let l = laid(&t, 100);
    let got = cards(&l);
    assert_eq!(got.len(), 2);
    for (_, _, c) in got {
        assert_eq!(
            c.state,
            CardState::Done,
            "{}: ended by task_notification",
            c.title
        );
    }
}

#[test]
fn a_launch_result_marks_a_card_background_by_itself() {
    let line = BACKGROUND
        .lines()
        .find(|l| l.contains("\"async_launched\""))
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(line).unwrap();
    let id = v["message"]["content"][0]["tool_use_id"].as_str().unwrap();
    let mut t = Transcript::default();
    t.push(call(id, "Agent", r#"{"description":"go"}"#));
    for e in Turns::default().events(line).unwrap() {
        t.push(e);
    }
    let l = laid(&t, 100);
    let c = cards(&l)[0].2;
    assert_eq!(c.state, CardState::Running, "a launch is no end");
    assert!(c.background.is_some());
    assert!(!texts(&l).iter().any(|r| r.contains("Async agent launched")));
}

#[test]
fn a_subagent_runs_while_its_card_is_open_and_nothing_after_the_answer() {
    let t = read_until(FOREGROUND, "\"task_updated\"");
    let (kind, what) = t.running().expect("a subagent runs");
    assert!(!kind.is_empty() && !what.is_empty(), "{kind:?} {what:?}");
    assert_eq!(
        read(FOREGROUND).running(),
        None,
        "the final answer runs nothing"
    );
}
