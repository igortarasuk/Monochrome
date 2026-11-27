use super::*;
use repo_model::{EditorInput, Input};
use std::fmt::Write as _;

fn edit(rel: &str, input: Input) -> repo_model::Msg {
    repo_model::Msg::Edit {
        group: 0,
        rel: rel.into(),
        input: EditorInput {
            input,
            rows: 40,
            cols: 120,
        },
    }
}

fn typed(text: &str) -> Input {
    Input::Command(mono_core::editor::Command::Type(text.into()))
}

#[test]
fn flow_a_large_file_loads_in_steps_shows_progress_and_is_editable_after() {
    let mut body = String::new();
    for n in 0..180_000 {
        let _ = writeln!(body, "line {n:06} acme");
    }
    let len = body.len();
    let mut f = Flow::start(|fx| fx.write("big.txt", &body));
    f.send(Message::Project(
        f.id,
        repo_model::Msg::OpenFile("big.txt".into()).into(),
    ));
    f.step_until("the first chunk is shown", |f| {
        f.model()
            .editors
            .model("big.txt")
            .is_some_and(|m| m.loading().is_some())
    });
    let m = f.model().editors.model("big.txt").unwrap();
    let progress = m.loading().unwrap();
    assert!(m.read_only(), "read-only until the last piece");
    assert!(progress.fraction() < 1.0);
    assert!(
        f.sees(repo_model::loading_text(progress).as_str()),
        "the status bar shows the share read"
    );
    f.send(Message::Project(f.id, edit("big.txt", typed("X")).into()));
    f.settle();
    let m = f.model().editors.model("big.txt").unwrap();
    assert!(m.loading().is_none(), "every piece arrived");
    assert!(!m.read_only() && !m.is_dirty(), "the early key was refused");
    assert!(!f.sees(repo_model::loading_text(progress).as_str()));
    f.act(edit("big.txt", typed("Z")));
    assert!(f.model().editors.model("big.txt").unwrap().is_dirty());
    f.act(edit("big.txt", Input::Save));
    let saved = f.fx.read("big.txt").unwrap();
    assert_eq!(saved.len(), len + 1, "the whole file, one char longer");
    assert!(saved.starts_with("Zline 000000 acme\n"));
    assert!(saved.ends_with("line 179999 acme\n"));
    assert!(!f.model().editors.model("big.txt").unwrap().is_dirty());
}
