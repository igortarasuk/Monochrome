use std::sync::Arc;

use iced::widget::Row;
use mono_core::events::Bus;
use mono_git::state::{HeadState, Snapshot};

use super::*;
use crate::pool::Pool;
use crate::testing::{ph, simulator};
use crate::views::repo::model::fixtures::{at, loaded};
use crate::views::repo::model::{self, RepoModel};

const L: Look = Look::DEFAULT;

fn view_with(m: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::wiring::AgentWiring::default(),
    );
    v.model = m;
    (v, rt)
}

fn at_head(head: HeadState) -> RepoModel {
    let mut m = RepoModel::default();
    m.update(model::Msg::Opened {
        snapshot: Arc::new(Snapshot {
            head,
            ..(*at(1)).clone()
        }),
        policy: None,
        watch_error: None,
    });
    m
}

#[test]
fn the_left_group_is_branch_then_sync_and_no_ci_without_a_pipeline() {
    let (v, _rt) = view_with(loaded());
    let mut ui = simulator(Row::with_children(v.status_left(L)));
    let order = [
        ph(Ui::GitBranch),
        "feat/x".to_owned(),
        ph(Ui::ArrowsClockwise),
        "↑2 ↓1".to_owned(),
    ];
    let xs: Vec<f32> = order
        .iter()
        .map(|t| ui.find(t.as_str()).unwrap().bounds().x)
        .collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "{order:?}: {xs:?}");
    assert!(ui.find(ph(Ui::Clock).as_str()).is_err(), "no CI item");
    assert!(ui.click("feat/x").is_ok());
    assert_eq!(ui.into_messages().count(), 0, "the branch is plain text");
}

#[test]
fn in_step_the_sync_item_is_left_out() {
    let (v, _rt) = view_with(at_head(HeadState::OnBranch {
        name: "feat/x".into(),
    }));
    let mut m = (*at(1)).clone();
    m.ahead = 0;
    m.behind = 0;
    let mut v = v;
    v.model.update(model::Msg::Changed(Arc::new(Snapshot {
        generation: 2,
        ..m
    })));
    let mut ui = simulator(Row::with_children(v.status_left(L)));
    assert!(ui.find(ph(Ui::ArrowsClockwise).as_str()).is_err());
    assert!(ui.find("feat/x").is_ok());
}

#[test]
fn a_merge_into_the_default_branch_shows_a_notice_in_the_error_token() {
    let (v, _rt) = view_with(loaded());
    assert!(v.status_notice(L).is_none(), "on a feature branch");
    let (v, _rt) = view_with(at_head(HeadState::Merging {
        into: "main".into(),
    }));
    let want = "merging into main: continuing lands on the default branch main";
    let mut ui = simulator(v.status_notice(L).unwrap());
    let glyph = ui.find(ph(Ui::Warning).as_str()).unwrap().bounds();
    let text = ui.find(want).unwrap().bounds();
    assert!(glyph.x + glyph.width <= text.x);
    assert!(text.height < 20.0, "one 12 px line: {text:?}");
}

#[test]
fn the_right_group_leaves_out_zero_counts_then_shows_the_editors_segments() {
    let (mut v, _rt) = view_with(loaded());
    {
        let mut ui = simulator(Row::with_children(v.status_right(L)));
        assert!(ui.find(ph(Ui::XCircle).as_str()).is_err(), "no findings");
        assert!(ui.find(ph(Ui::Warning).as_str()).is_err(), "no findings");
        assert!(ui.find("Ln 1, Col 1").is_err(), "no editor, no segments");
    }
    v.model.tabs.open(model::Tab::File("a.txt".into()));
    v.model.editors.docs.insert(
        "a.txt".into(),
        model::Doc::Open(Box::new(crate::testing::editor_model("a.txt", "a\n"))),
    );
    let mut ui = simulator(Row::with_children(v.status_right(L)));
    let order = [
        "Plain Text".to_owned(),
        "LF".to_owned(),
        "UTF-8".to_owned(),
        "Spaces: 4".to_owned(),
        "Ln 1, Col 1".to_owned(),
    ];
    let xs: Vec<f32> = order
        .iter()
        .map(|t| ui.find(t.as_str()).unwrap().bounds().x)
        .collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "{order:?}: {xs:?}");
}

#[test]
fn the_cursor_lines_lint_message_fills_the_notice_with_its_severity_glyph() {
    use mono_core::diagnostics::{Diagnostic, Severity, Tool};
    let (mut v, _rt) = view_with(loaded());
    v.model.tabs.open(model::Tab::File("a.txt".into()));
    v.model.editors.docs.insert(
        "a.txt".into(),
        model::Doc::Open(Box::new(crate::testing::editor_model("a.txt", "a\nb\n"))),
    );
    let finding = |line| Diagnostic {
        path: "a.txt".into(),
        line,
        col: None,
        severity: Severity::Info,
        tool: Tool::AnsibleLint,
        code: "complexity[tasks]".into(),
        message: "File contains 140 tasks".into(),
        url: None,
    };
    let found = Arc::new(vec![finding(1)]);
    v.model
        .update(model::Msg::Diagnostics(Some(Box::new((3, found)))));
    let want = "ansible-lint complexity[tasks]: File contains 140 tasks";
    {
        let mut ui = simulator(v.status_notice(L).expect("the cursor is on line 1"));
        let glyph = ui.find(ph(Ui::Info).as_str()).unwrap().bounds();
        let text = ui.find(want).unwrap().bounds();
        assert!(glyph.x + glyph.width <= text.x);
    }
    let found = Arc::new(vec![finding(2)]);
    v.model
        .update(model::Msg::Diagnostics(Some(Box::new((4, found)))));
    assert!(v.status_notice(L).is_none(), "nothing on the cursor's line");
}
