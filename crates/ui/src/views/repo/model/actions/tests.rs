use super::super::fixtures::*;
use super::super::*;

fn act(m: &mut RepoModel, action: RepoAction) -> Vec<Effect> {
    m.update(Msg::Action { action, top: 0 })
}

#[test]
fn msg_action_stage_and_unstage_follow_the_section() {
    let mut m = loaded();
    match act(&mut m, RepoAction::Stage).as_slice() {
        [Effect::PanelOp(_, _, OpRequest::Stage { paths })] => {
            assert_eq!(paths, &["letters.txt"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(act(&mut m, RepoAction::Unstage).is_empty());
    m.pending = None;
    m.update(Msg::Select(staged_key()));
    match act(&mut m, RepoAction::Unstage).as_slice() {
        [Effect::PanelOp(_, _, OpRequest::Unstage { paths })] => {
            assert_eq!(paths, &["src/a.rs"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(act(&mut m, RepoAction::Stage).is_empty());
}

#[test]
fn msg_action_hunks() {
    let mut m = loaded();
    assert_eq!(m.hunk_label(), Some("Stage hunk"));
    assert_eq!(kinds(&act(&mut m, RepoAction::StageHunk)), ["hunk"]);
    assert!(act(&mut m, RepoAction::UnstageHunk).is_empty());
    m.update(Msg::Select(staged_key()));
    m.update(Msg::Diff(
        1,
        staged_key(),
        Ok(doc(staged_key(), CACHED, HunkOp::Unstage)),
    ));
    assert_eq!(m.hunk_label(), Some("Unstage hunk"));
    assert_eq!(kinds(&act(&mut m, RepoAction::UnstageHunk)), ["hunk"]);
    assert!(act(&mut m, RepoAction::StageHunk).is_empty());
}

#[test]
fn msg_action_copy_uses_the_top_row() {
    let mut m = loaded();
    match act(&mut m, RepoAction::CopyPath).as_slice() {
        [Effect::Copy(p)] => assert_eq!(p, "letters.txt"),
        other => panic!("{other:?}"),
    }
    let mut empty = RepoModel::default();
    assert!(act(&mut empty, RepoAction::CopyPath).is_empty());
}

#[test]
fn msg_action_toggles() {
    use super::super::super::diff::Mode;
    let mut m = loaded();
    assert_eq!(m.diff_state.mode(), Mode::Mirror, "mirror by default");
    assert_eq!(kinds(&act(&mut m, RepoAction::ToggleDiffMode)), ["scroll"]);
    assert_eq!(m.diff_state.mode(), Mode::Stacked);
    act(&mut m, RepoAction::ToggleDiffMode);
    assert_eq!(m.diff_state.mode(), Mode::Mirror);
    let mut empty = RepoModel::default();
    assert!(act(&mut empty, RepoAction::ToggleDiffMode).is_empty());
}

#[test]
fn every_action_has_a_distinct_title() {
    let titles: HashSet<&str> = RepoAction::ALL.iter().map(|a| a.title()).collect();
    assert_eq!(titles.len(), RepoAction::ALL.len());
}

#[test]
fn file_actions_need_the_selection_on_screen() {
    let mut m = loaded();
    assert!(m.available(RepoAction::Stage, 0));
    m.tabs.open(Tab::File("README.md".into()));
    for a in [
        RepoAction::Stage,
        RepoAction::StageHunk,
        RepoAction::ToggleDiffMode,
    ] {
        assert!(!m.available(a, 0), "{a:?}");
        assert!(
            m.update(Msg::Action { action: a, top: 0 }).is_empty(),
            "{a:?}"
        );
    }
    assert!(m.available(RepoAction::CopyPath, 4));
    let fx = m.update(Msg::Action {
        action: RepoAction::CopyPath,
        top: 0,
    });
    assert!(matches!(&fx[..], [Effect::Copy(p)] if p == "README.md"));
    assert!(m.update(Msg::Hunk(0, 0, 0)).is_empty());
    m.update(Msg::FocusTab(Tab::Diff(unstaged_key())));
    assert!(m.available(RepoAction::Stage, 0));
    m.update(Msg::CloseTab(Tab::Diff(unstaged_key())));
    assert_eq!(m.diff_state.selection, None);
    assert!(!m.available(RepoAction::Stage, 0));
}
