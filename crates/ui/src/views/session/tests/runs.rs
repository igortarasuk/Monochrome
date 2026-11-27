use mono_agents::harness::{Task, TaskChange, TaskStatus};

use super::*;

const HEREDOC: &str = "python3 - <<'EOF'\nprint('acme')\nEOF";

fn task(id: &str, change: TaskChange) -> SessionEvent {
    SessionEvent::Task(Box::new(Task {
        tool_use_id: id.into(),
        change,
    }))
}

fn heredoc_events() -> Vec<SessionEvent> {
    vec![
        SessionEvent::ToolCall {
            id: "toolu_h".into(),
            name: "Bash".into(),
            input: serde_json::json!({"command": HEREDOC, "description": "Run a script"}),
        },
        task(
            "toolu_h",
            TaskChange::Started {
                description: HEREDOC.into(),
                subagent_type: String::new(),
                background: false,
            },
        ),
        SessionEvent::ToolResult {
            id: "toolu_h".into(),
            content: "acme".into(),
            is_error: false,
        },
        task("toolu_h", TaskChange::Status(TaskStatus::Completed)),
        SessionEvent::Text {
            text: "after the script".into(),
        },
    ]
}

#[test]
fn scene_a_heredoc_command_row_is_one_line_and_overlaps_nothing() {
    for (ui, w) in SCENES {
        let l = look(ui);
        let mut v = page(None);
        let id = v.seat_agent(Header::default(), None, heredoc_events());
        v.follow(l);
        relay(&mut v, id, l, w);
        let size = Size::new(w, 700.0);
        let seen = texts(v.view(l), size);
        let what = format!("heredoc {ui} {w}");
        sane(&seen, size, &what);
        let row = seen
            .iter()
            .find(|(t, _)| t.contains("python3 - <<'EOF'"))
            .unwrap_or_else(|| panic!("{what}: the command row"));
        assert!(!row.0.contains('\n'), "{what}: one line, got {:?}", row.0);
        assert!(
            row.1.height <= l.row_h() + 0.5,
            "{what}: one row tall, got {}",
            row.1.height
        );
        assert!(!row.0.contains("print"), "{what}: only the first line");
    }
}
