use super::*;
use crate::transcript::fixture;
use serde_json::Value;

fn role(s: &str) -> Role {
    match s {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        "reasoning" => Role::Reasoning,
        "tool" => Role::Tool,
        "approval" => Role::Approval,
        "system" => Role::System,
        "tasks" => Role::Tasks,
        "plan" => Role::Plan,
        other => panic!("role {other}"),
    }
}

fn tool(t: &Value) -> Tool {
    let kind = match t["kind"].as_str().unwrap() {
        "shell" => ToolKind::Shell,
        "read" => ToolKind::Read,
        "edit" => ToolKind::Edit,
        "agent" => ToolKind::Agent,
        "tasks" => ToolKind::Tasks,
        _ => ToolKind::Other,
    };
    let status = match t["status"].as_str().unwrap() {
        "pending" => ToolStatus::Pending,
        "in_progress" => ToolStatus::InProgress,
        "failed" => ToolStatus::Failed,
        _ => ToolStatus::Completed,
    };
    let mut out = Tool::new(kind, t["title"].as_str().unwrap_or(""), status);
    out.has_preview = !t["preview"].is_null();
    out.background = t["background"].as_bool().unwrap_or(false);
    out
}

fn item(b: &Value) -> Item {
    let mut it = Item::new(
        b["id"].as_str().unwrap(),
        role(b["role"].as_str().unwrap()),
        b["text"].as_str().unwrap_or(""),
    );
    it.streaming = b["streaming"].as_bool().unwrap_or(false);
    it.tool = b.get("tool").map(tool);
    it.awaiting_approval = b
        .get("approval")
        .is_some_and(|a| a.get("decided").is_none());
    it.notice = match b["notice"].as_str() {
        Some("error") => Some(Notice::Error),
        Some("interrupt") => Some(Notice::Interrupt),
        _ => None,
    };
    it.interjection = b.get("interjection").is_some();
    it.remote_control = b["remoteControl"].as_bool().unwrap_or(false);
    it
}

fn items_of(input: &Value) -> Vec<Item> {
    input["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(item)
        .collect()
}

fn ids(items: &[Item], idx: &[usize]) -> Vec<String> {
    idx.iter().map(|&i| items[i].id.clone()).collect()
}

fn shape(items: &[Item], blocks: &[Block]) -> Vec<(&'static str, Vec<String>)> {
    blocks
        .iter()
        .map(|b| match b {
            Block::Single(i) => ("block", ids(items, &[*i])),
            Block::Activity(v) => ("activity", ids(items, v)),
            Block::Subagents(v) => ("subagents", ids(items, v)),
        })
        .collect()
}

fn check_items(items: &[Item], blocks: &[Block], want: &Value, name: &str) {
    let got = shape(items, blocks);
    let want = want.as_array().unwrap();
    assert_eq!(got.len(), want.len(), "{name}: {got:?}");
    for ((kind, got_ids), w) in got.iter().zip(want) {
        assert_eq!(*kind, w["type"].as_str().unwrap(), "{name}");
        if let Some(ids) = w.get("ids") {
            let ids: Vec<&str> = ids
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert_eq!(*got_ids, ids, "{name}");
        }
    }
}

fn check_chain(items: &[Item], blocks: &[Block], want: &Value, name: &str) {
    if let Some(w) = want.get("items") {
        check_items(items, blocks, w, name);
    }
    let fold = foldable_work(items, blocks);
    if let Some(w) = want.get("fold") {
        let got = fold.map(|f| (f.start, f.end));
        let want = (!w.is_null()).then(|| {
            (
                usize::try_from(w["start"].as_u64().unwrap()).unwrap(),
                usize::try_from(w["end"].as_u64().unwrap()).unwrap(),
            )
        });
        assert_eq!(got, want, "{name}");
    }
    if let Some(w) = want.get("folded") {
        let got = fold
            .map(|f| ids(items, &folded_items(items, blocks, f)))
            .unwrap_or_default();
        let want: Vec<&str> = w
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn fixture_cases() {
    let cases = fixture::cases("trail");
    for case in &cases {
        let input = &case["input"];
        let want = &case["expected"];
        let name = case["name"].as_str().unwrap();
        let opts = Options {
            settled: input["options"]["settled"].as_bool().unwrap_or(false),
        };
        match input["fn"].as_str().unwrap() {
            "groupTurnItems" => {
                let items = items_of(input);
                check_items(&items, &group(&items, opts), want, name);
            }
            "groupTurnItems>foldableWork>foldedBlocks" => {
                let items = items_of(input);
                check_chain(&items, &group(&items, opts), want, name);
            }
            "groupTurnItems>firstFoldableIndex" => {
                let items = items_of(input);
                let got = first_foldable_index(&items, &group(&items, opts));
                let want = usize::try_from(want.as_i64().unwrap()).ok();
                assert_eq!(got, want, "{name}");
            }
            "workSummaryLine" | "activityPhaseTitle" => {
                let items = items_of(input);
                assert_eq!(work_summary(&items), want.as_str().unwrap(), "{name}");
            }
            "activityStillRunning" => {
                let items = items_of(input);
                assert_eq!(
                    activity_still_running(&items),
                    want.as_bool().unwrap(),
                    "{name}"
                );
            }
            "proseSummary" => {
                assert_eq!(
                    prose_summary(input["text"].as_str().unwrap()),
                    want.as_str().unwrap(),
                    "{name}"
                );
            }
            other => panic!("unknown fn {other}"),
        }
    }
    assert_eq!(cases.len(), 53);
}

fn shell(id: &str) -> Item {
    let mut it = Item::new(id, Role::Tool, "bash ls");
    it.tool = Some(Tool::new(ToolKind::Shell, "bash ls", ToolStatus::Completed));
    it
}

fn prose(id: &str) -> Item {
    Item::new(id, Role::Assistant, "Some prose.")
}

fn background(id: &str) -> Item {
    let mut it = shell(id);
    it.tool.as_mut().unwrap().background = true;
    it
}

#[test]
fn task_notification_interjections_are_dropped() {
    let mut note = Item::new("n", Role::System, "  <task-notification id=1>");
    note.interjection = true;
    let items = [shell("a"), note, shell("b")];
    assert_eq!(
        group(&items, Options::default()),
        [Block::Activity(vec![0, 2])]
    );
}

#[test]
fn weak_incomplete_tool_without_preview_is_hidden() {
    let mut weak = shell("w");
    weak.tool = Some(Tool::new(
        ToolKind::Other,
        "Tool Call",
        ToolStatus::InProgress,
    ));
    assert!(hidden_tool(&weak));
    weak.tool.as_mut().unwrap().has_preview = true;
    assert!(!hidden_tool(&weak));
    weak.tool.as_mut().unwrap().status = ToolStatus::Completed;
    weak.tool.as_mut().unwrap().has_preview = false;
    assert!(!hidden_tool(&weak));
    assert!(!hidden_tool(&prose("p")));
}

#[test]
fn dropped_covers_each_rule() {
    assert!(dropped(&Item::new("r", Role::Reasoning, " ")));
    assert!(dropped(&Item::new("a", Role::Assistant, "")));
    assert!(!dropped(&Item::new("u", Role::User, "")));
    assert!(!dropped(&prose("p")));
}

#[test]
fn notice_by_tag_or_literal_text() {
    let mut e = Item::new("e", Role::System, "boom");
    assert!(!is_notice(&e));
    e.notice = Some(Notice::Error);
    assert!(is_notice(&e));
    assert!(is_notice(&Item::new("i", Role::System, INTERRUPT_TEXT)));
}

#[test]
fn remote_control_rows_never_join_the_trail() {
    let mut rc = Item::new("rc", Role::System, "remote");
    rc.remote_control = true;
    let items = [shell("a"), rc, shell("b")];
    let got = group(&items, Options { settled: true });
    assert_eq!(got.len(), 3);
}

#[test]
fn agent_waiting_for_approval_stays_in_the_stack() {
    let mut ag = shell("ag");
    ag.tool = Some(Tool::new(ToolKind::Agent, "Review", ToolStatus::Pending));
    ag.awaiting_approval = true;
    let items = [shell("a"), ag];
    assert_eq!(
        group(&items, Options::default()),
        [Block::Activity(vec![0, 1])]
    );
}

#[test]
fn classify_names_each_class() {
    assert!(matches!(classify(&prose("p"), false), Class::Standalone));
    assert!(matches!(classify(&shell("s"), false), Class::Work));
    let mut ag = shell("a");
    ag.tool = Some(Tool::new(ToolKind::Agent, "R", ToolStatus::Completed));
    assert!(matches!(classify(&ag, false), Class::Subagent));
    assert!(matches!(classify(&ag, true), Class::Work));
}

#[test]
fn background_call_after_prose_ends_the_scan() {
    let items = [
        shell("a"),
        prose("p1"),
        shell("b"),
        prose("p2"),
        background("bg"),
        prose("p3"),
    ];
    let blocks = group(&items, Options::default());
    let fold = foldable_work(&items, &blocks).unwrap();
    assert_eq!((fold.start, fold.end), (0, 2));
}

#[test]
fn background_call_before_any_prose_does_not_limit_the_scan() {
    let items = [background("bg"), prose("p"), shell("a"), prose("q")];
    let blocks = group(&items, Options::default());
    let fold = foldable_work(&items, &blocks).unwrap();
    assert_eq!(fold.end, 2);
}

#[test]
fn has_background_tool_reads_the_flag() {
    let items = [shell("a"), background("b")];
    assert!(!has_background_tool(&[0], &items));
    assert!(has_background_tool(&[0, 1], &items));
}

#[test]
fn foldable_blocks() {
    let mut pending = shell("p");
    pending.awaiting_approval = true;
    let items = [
        shell("a"),
        pending,
        prose("t"),
        Item::new("u", Role::User, "x"),
    ];
    assert!(is_foldable(&Block::Activity(vec![0]), &items));
    assert!(!is_foldable(&Block::Activity(vec![0, 1]), &items));
    assert!(is_foldable(&Block::Subagents(vec![0]), &items));
    assert!(is_foldable(&Block::Single(2), &items));
    assert!(!is_foldable(&Block::Single(3), &items));
    assert!(is_prose(&Block::Single(2), &items));
    assert!(!is_prose(&Block::Activity(vec![2]), &items));
    assert!(has_pending_approval(&[1], &items));
}

#[test]
fn first_foldable_index_skips_pending_activity() {
    let mut pending = shell("p");
    pending.awaiting_approval = true;
    let items = [pending, prose("t"), shell("a")];
    let blocks = group(&items, Options::default());
    assert_eq!(first_foldable_index(&items, &blocks), Some(2));
    assert_eq!(
        first_foldable_index(&items, &[Block::Subagents(vec![2])]),
        Some(0)
    );
}

#[test]
fn running_reasoning_counts_until_it_stops() {
    let mut r = Item::new("r", Role::Reasoning, "thinking");
    r.streaming = true;
    assert!(is_running(&r));
    assert!(activity_still_running([&r]));
    r.streaming = false;
    assert!(!is_running(&r));
    let mut run = shell("s");
    run.tool.as_mut().unwrap().status = ToolStatus::InProgress;
    assert!(is_running(&run));
}

#[test]
fn phrase_forms() {
    assert_eq!(phrase(0, "Ran", "command", "commands"), None);
    assert_eq!(
        phrase(1, "Ran", "command", "commands").unwrap(),
        "Ran a command"
    );
    assert_eq!(
        phrase(3, "Ran", "command", "commands").unwrap(),
        "Ran 3 commands"
    );
}

#[test]
fn summary_lists_each_kind_in_order() {
    let mut read = shell("r");
    read.tool = Some(Tool::new(ToolKind::Read, "Read a", ToolStatus::Completed));
    let mut edit = shell("e");
    edit.tool = Some(Tool::new(ToolKind::Edit, "Edit a", ToolStatus::Completed));
    let mut other = shell("o");
    other.tool = Some(Tool::new(ToolKind::Other, "Search", ToolStatus::Completed));
    let mut note = Item::new("n", Role::System, "hi");
    note.interjection = true;
    let thought = Item::new("t", Role::Reasoning, "hmm");
    let run = [thought, read.clone(), read, edit, shell("s"), other, note];
    assert_eq!(
        work_summary(&run),
        "Thought · Read 2 files · Edited a file · Ran a command · Used a tool · 1 note"
    );
    assert_eq!(work_summary(&[] as &[Item]), "Activity");
}

#[test]
fn list_marks_are_removed() {
    assert_eq!(strip_list_mark("  - a"), "a");
    assert_eq!(strip_list_mark("* a"), "a");
    assert_eq!(strip_list_mark("> a"), "a");
    assert_eq!(strip_list_mark("## Title"), "Title");
    assert_eq!(strip_list_mark("12. step"), "step");
    assert_eq!(strip_list_mark("3) step"), "step");
    assert_eq!(strip_list_mark("#tag"), "#tag");
    assert_eq!(strip_list_mark("1.5 ok"), "1.5 ok");
    assert_eq!(strip_list_mark("plain"), "plain");
}

#[test]
fn links_keep_their_label() {
    assert_eq!(strip_links("a [b](c) d [e](f)"), "a b d e");
    assert_eq!(strip_links("[x] and [y](z"), "[x] and [y](z");
    assert_eq!(strip_links("[[a]](b)"), "[a]");
    assert_eq!(strip_links("none"), "none");
}

#[test]
fn emphasis_marks_go_but_identifiers_stay() {
    assert_eq!(
        strip_emphasis("**bold** and *it* and _it_"),
        "bold and it and it"
    );
    assert_eq!(
        strip_emphasis("snake_case and 2 * 3 and a*b"),
        "snake_case and 2 * 3 and a*b"
    );
    assert_eq!(strip_emphasis("~~gone~~"), "gone");
    assert_eq!(strip_emphasis("~5 min and ~/x"), "~5 min and ~/x");
}

#[test]
fn summary_joins_the_lines_of_the_first_paragraph() {
    assert_eq!(prose_summary("\n\nOne\ntwo\n\nThree"), "One two");
    assert_eq!(prose_summary(""), "");
    assert_eq!(prose_summary("```\nx\n```"), "");
}

#[test]
fn item_constructors_start_empty() {
    let i = Item::new("x", Role::User, "t");
    assert!(i.tool.is_none() && !i.awaiting_approval && !i.interjection);
    assert_eq!(i.kind(), None);
    let t = Tool::new(ToolKind::Shell, "t", ToolStatus::Failed);
    assert!(!t.incomplete() && !t.background && !t.has_preview);
}
