use super::super::Msg;
use super::super::fixtures::{at, kinds, land, loaded};
use super::*;
use mono_core::editor::document::Motion;

fn model_of(rel: &str, text: &str) -> Arc<EditorModel> {
    Arc::new(crate::testing::editor_model(rel, text))
}

fn input(input: Input) -> EditorInput {
    EditorInput {
        input,
        rows: 10,
        cols: 40,
    }
}

fn edit(m: &mut RepoModel, rel: &str, i: Input) -> Vec<Effect> {
    m.update(Msg::Edit {
        group: 0,
        rel: rel.into(),
        input: input(i),
    })
}

fn edit_in(m: &mut RepoModel, group: u32, rel: &str, i: Input) -> Vec<Effect> {
    m.update(Msg::Edit {
        group,
        rel: rel.into(),
        input: input(i),
    })
}

fn typed(m: &mut RepoModel, rel: &str, s: &str) -> Vec<Effect> {
    edit(m, rel, Input::Command(Command::Type(s.into())))
}

fn settle(m: &mut RepoModel, fx: Vec<Effect>) {
    let mut queue = fx;
    while let Some(e) = queue.pop() {
        if let Effect::Parse(rel, job) = e {
            queue.extend(m.update(Msg::Parsed(rel, Arc::new(job.run()))));
        }
    }
}

fn text(m: &RepoModel, rel: &str) -> String {
    m.editors.model(rel).unwrap().doc().text().to_string()
}

fn opened(rel: &str, body: &str) -> RepoModel {
    let mut m = loaded();
    m.update(Msg::OpenAt(rel.into(), 1));
    m.update(Msg::DocLoaded(rel.into(), Ok(model_of(rel, body))));
    m
}

#[test]
fn opening_a_file_reads_it_and_its_head_side_once() {
    let mut m = loaded();
    let fx = m.update(Msg::OpenAt("src/a.rs".into(), 1));
    assert_eq!(kinds(&fx), ["load-doc", "read-base"]);
    assert!(matches!(
        m.editors.docs.get("src/a.rs"),
        Some(Doc::Loading { .. })
    ));
    assert!(m.update(Msg::OpenAt("src/a.rs".into(), 1)).is_empty());
    assert!(
        m.update(Msg::OpenAt("../x".into(), 1)).is_empty(),
        "outside"
    );
    let fx = m.update(Msg::DocLoaded(
        "src/a.rs".into(),
        Ok(model_of("src/a.rs", "fn a() {}\n")),
    ));
    assert_eq!(
        kinds(&fx),
        ["minimap", "blame"],
        "highlighted when read; bars; blamed"
    );
    assert!(m.editors.model("src/a.rs").is_some());
    assert!(
        m.update(Msg::DocLoaded(
            "other.rs".into(),
            Ok(model_of("other.rs", "x"))
        ))
        .is_empty()
    );
    assert!(m.editors.model("other.rs").is_none());
}

#[test]
fn a_file_opened_at_a_line_lands_there_in_view() {
    let body = (0..200)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut m = loaded();
    m.update(Msg::OpenAt("a.txt".into(), 120));
    m.update(Msg::DocLoaded("a.txt".into(), Ok(model_of("a.txt", &body))));
    let doc = m.editors.model("a.txt").unwrap().doc();
    assert_eq!(doc.line_col(doc.selection().head), (119, 0));
    let view = m.editors.view(0, "a.txt");
    assert!(view.lines().contains(&119), "{view:?}");
    m.update(Msg::OpenAt("a.txt".into(), 5));
    let doc = m.editors.model("a.txt").unwrap().doc();
    assert_eq!(doc.line_col(doc.selection().head), (4, 0));
    assert!(m.editors.view(0, "a.txt").lines().contains(&4));
    m.editors.views.clear();
    m.update(Msg::OpenAt("a.txt".into(), 7));
    assert!(m.editors.view(0, "a.txt").lines().contains(&6));
}

#[test]
fn a_failed_read_is_the_tabs_card() {
    let mut m = loaded();
    m.update(Msg::OpenAt("big.bin".into(), 1));
    assert!(m.file_error().is_none(), "still reading");
    let card = ErrorCard::plain("Cannot open the file", "big.bin: binary file: not shown");
    m.update(Msg::DocLoaded("big.bin".into(), Err(card.clone())));
    assert_eq!(m.file_error(), Some(&card));
    m.update(Msg::FocusTab(Tab::Diff(
        super::super::fixtures::unstaged_key(),
    )));
    assert!(m.file_error().is_none(), "another tab is shown");
}

#[test]
fn typing_edits_the_rope_keeps_the_cursor_in_view_and_asks_for_jobs() {
    let mut m = opened("a.rs", "fn a() {}\n");
    for e in m.update(Msg::Base(1, "a.rs".into(), Some("fn a() {}\n".into()))) {
        if let Effect::Hunks(rel, job) = e {
            m.update(Msg::HunksDone(rel, Arc::new(job.run())));
        }
    }
    let moved = edit(
        &mut m,
        "a.rs",
        Input::Command(Command::Move(Motion::DocEnd, false)),
    );
    assert_eq!(kinds(&moved), ["parse"], "the symbol path at the cursor");
    settle(&mut m, moved);
    let fx = typed(&mut m, "a.rs", "x");
    assert_eq!(text(&m, "a.rs"), "fn a() {}\nx");
    assert!(kinds(&fx).contains(&"parse"), "{:?}", kinds(&fx));
    assert!(kinds(&fx).contains(&"hunks"));
    assert!(typed(&mut m, "a.rs", "y").is_empty());
    let view = m.editors.view(0, "a.rs");
    assert_eq!(
        (view.rows, view.cols),
        (10, 40),
        "the widget's size is kept"
    );
    typed(&mut m, "a.rs", &"z".repeat(60));
    assert!(m.editors.view(0, "a.rs").left > 0);
}

#[test]
fn a_late_parse_does_not_touch_the_undo_history() {
    let mut m = opened("a.rs", "fn a() {}\n");
    let moved = edit(
        &mut m,
        "a.rs",
        Input::Command(Command::Move(Motion::DocEnd, false)),
    );
    settle(&mut m, moved);
    let fx = typed(&mut m, "a.rs", "l");
    let Some(Effect::Parse(_, job)) = fx.into_iter().find(|e| matches!(e, Effect::Parse(..)))
    else {
        panic!("a parse job");
    };
    typed(&mut m, "a.rs", "et");
    let late = job.run();
    let fx = m.update(Msg::Parsed("a.rs".into(), Arc::new(late)));
    assert_eq!(kinds(&fx), ["parse"], "the newer version is parsed next");
    edit(&mut m, "a.rs", Input::Command(Command::Undo));
    assert_eq!(text(&m, "a.rs"), "fn a() {}\n", "one typing step undone");
    edit(&mut m, "a.rs", Input::Command(Command::Redo));
    assert_eq!(text(&m, "a.rs"), "fn a() {}\nlet");
}

#[test]
fn hunks_follow_the_head_side_of_each_generation() {
    let mut m = opened("a.txt", "a\nb\n");
    let fx = m.update(Msg::Base(1, "a.txt".into(), Some("a\n".into())));
    let Some(Effect::Hunks(_, job)) = fx.into_iter().next() else {
        panic!("a hunk job");
    };
    let fx = m.update(Msg::HunksDone("a.txt".into(), Arc::new(job.run())));
    assert!(fx.is_empty());
    assert_eq!(m.editors.model("a.txt").unwrap().hunks().len(), 1);
    assert!(
        m.update(Msg::Base(2, "gone.txt".into(), Some(String::new())))
            .is_empty()
    );
}

#[test]
fn scrolling_moves_the_view_and_is_clamped() {
    let mut m = opened("a.txt", "a\nb\nc\n");
    edit(&mut m, "a.txt", Input::Scroll { top: 2, left: 3 });
    let v = m.editors.view(0, "a.txt");
    assert_eq!((v.top, v.left), (2, 3));
    edit(&mut m, "a.txt", Input::Scroll { top: 99, left: 0 });
    assert_eq!(m.editors.view(0, "a.txt").top, 3, "the last line at most");
    assert!(
        m.update(Msg::Edit {
            group: 0,
            rel: "nope".into(),
            input: input(Input::Save),
        })
        .is_empty()
    );
}

#[test]
fn saving_runs_in_the_pool_and_marks_the_file_clean() {
    let mut m = opened("a.txt", "a\n");
    assert!(!m.editors.any_dirty());
    typed(&mut m, "a.txt", "x");
    assert!(m.editors.model("a.txt").unwrap().is_dirty());
    assert!(m.editors.any_dirty(), "a start must not merge now");
    let fx = edit(&mut m, "a.txt", Input::Save);
    let [Effect::Save(rel, job)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    assert_eq!(rel, "a.txt");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    crate::testing::put(&path, "a\n");
    let step = job.clone().run(&path);
    m.update(Msg::Saved("a.txt".into(), step));
    assert!(!m.editors.model("a.txt").unwrap().is_dirty());
    assert_eq!(crate::testing::read(&path).as_deref(), Some("xa\n"));
    typed(&mut m, "a.txt", "y");
    let fx = edit(&mut m, "a.txt", Input::Save);
    let [Effect::Save(_, job)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    m.update(Msg::Saved("a.txt".into(), job.lost()));
    assert_eq!(
        m.errors.last().map(|e| e.detail.as_str()),
        Some("the save stopped")
    );
    crate::testing::put(&path, "an agent's\n");
    let fx = edit(&mut m, "a.txt", Input::Save);
    let [Effect::Save(_, job)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    let fx = m.update(Msg::Saved("a.txt".into(), job.clone().run(&path)));
    let [Effect::Check(rel, check)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    m.update(Msg::Checked(
        rel.clone(),
        Arc::new(check.clone().run(&path)),
    ));
    assert_eq!(
        m.editors.model("a.txt").unwrap().external(),
        mono_core::editor::External::Changed
    );
    assert_eq!(crate::testing::read(&path).as_deref(), Some("an agent's\n"));
}

#[test]
fn a_read_only_file_refuses_to_save_with_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.txt");
    crate::testing::put(&path, b"\xEF\xBB\xBFa\xFF");
    let lossy = EditorModel::load(&path, "x.txt").unwrap();
    let mut m = loaded();
    m.update(Msg::OpenAt("x.txt".into(), 1));
    m.update(Msg::DocLoaded("x.txt".into(), Ok(Arc::new(lossy))));
    assert!(edit(&mut m, "x.txt", Input::Save).is_empty());
    assert_eq!(
        m.errors.last().map(|e| e.title.as_str()),
        Some("Cannot save the file")
    );
}

#[test]
fn a_snapshot_rereads_the_head_side_of_named_files_or_all_when_head_moved() {
    let mut m = opened("src/a.rs", "x\n");
    m.update(Msg::OpenAt("quiet.txt".into(), 1));
    m.update(Msg::DocLoaded(
        "quiet.txt".into(),
        Ok(model_of("quiet.txt", "q\n")),
    ));
    let fx = m.update(Msg::Changed(at(2)));
    let bases: Vec<&String> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::ReadBase(2, rel) => Some(rel),
            _ => None,
        })
        .collect();
    assert_eq!(bases, [&"src/a.rs".to_owned()], "only the changed file");
    let mut moved = (*at(3)).clone();
    moved.ahead += 1;
    let fx = m.update(Msg::Changed(Arc::new(moved)));
    let n = fx
        .iter()
        .filter(|e| matches!(e, Effect::ReadBase(3, _)))
        .count();
    assert_eq!(n, 2, "a commit moved HEAD: every open file");
    let blamed = fx.iter().filter(|e| matches!(e, Effect::Blame(_))).count();
    assert_eq!(blamed, 2, "and is blamed again");
}

#[test]
fn closing_the_last_tab_of_a_clean_file_forgets_it_but_keeps_unsaved_edits() {
    let mut m = opened("a.txt", "a\n");
    m.update(Msg::CloseTab(Tab::File("a.txt".into())));
    assert!(!m.editors.docs.contains_key("a.txt"));
    let mut m = opened("b.txt", "b\n");
    typed(&mut m, "b.txt", "x");
    m.update(Msg::CloseTab(Tab::File("b.txt".into())));
    assert!(m.editors.model("b.txt").is_some(), "unsaved edits stay");
    m.update(Msg::OpenAt("b.txt".into(), 1));
    assert_eq!(text(&m, "b.txt"), "xb\n");
}

#[test]
fn open_here_opens_the_file_of_the_diff_row_at_the_top() {
    let mut m = loaded();
    assert!(m.available(super::super::RepoAction::OpenHere, 0));
    let fx = m.update(Msg::Action {
        action: super::super::RepoAction::OpenHere,
        top: 0,
    });
    assert_eq!(kinds(&fx), ["load-doc", "read-base"]);
    assert!(matches!(m.tabs.active(), Some(Tab::File(_))));
    assert!(
        !m.available(super::super::RepoAction::OpenHere, 0),
        "a file tab"
    );
}

#[test]
fn views_default_then_follow_the_widget() {
    let mut v = EditorView::default();
    assert_eq!(v.lines(), 0..40, "a guess before the first report");
    v.rows = 5;
    v.cols = 10;
    v.top = 3;
    assert_eq!(v.lines(), 3..8);
    let thirty = crate::testing::editor_model("a.txt", &"x\n".repeat(30));
    v.center(&thirty, 20);
    assert_eq!((v.top, v.left), (19, 0));
    let model = crate::testing::editor_model("a.txt", "0\n1\n2\n");
    let mut far = EditorView {
        top: 50,
        left: 9,
        rows: 2,
        cols: 3,
        ..EditorView::default()
    };
    far.reveal(&model);
    assert_eq!((far.top, far.left), (0, 0));
}

#[test]
fn two_groups_of_one_file_share_its_document() {
    use crate::tabs::SplitAct;
    use mono_core::layout::splits::Axis;
    let mut m = opened("a.txt", "one\n");
    let left = m.tabs.focus_group();
    let fx = m.update(Msg::Split(SplitAct::Split(Axis::Row)));
    assert!(
        fx.iter().any(|e| matches!(e, Effect::SaveLayout(_))),
        "the groups are stored"
    );
    let right = m.tabs.focus_group();
    assert_ne!(left, right);
    m.update(Msg::Edit {
        group: right,
        rel: "a.txt".into(),
        input: input(Input::Command(Command::Type("x".into()))),
    });
    assert_eq!(text(&m, "a.txt"), "xone\n");
    assert_eq!(m.editors.docs.len(), 1);
    m.update(Msg::Edit {
        group: left,
        rel: "a.txt".into(),
        input: input(Input::Scroll { top: 1, left: 0 }),
    });
    assert_eq!(
        m.tabs.focus_group(),
        right,
        "a scroll does not focus its group"
    );
    assert_eq!(
        (
            m.editors.view(left, "a.txt").top,
            m.editors.view(right, "a.txt").top
        ),
        (1, 0)
    );
    m.update(Msg::Edit {
        group: left,
        rel: "a.txt".into(),
        input: input(Input::Command(Command::Click(0, false))),
    });
    assert_eq!(m.tabs.focus_group(), left, "a press does");
}

#[test]
fn closing_a_group_forgets_clean_files_and_drops_the_selection_it_held() {
    use crate::tabs::SplitAct;
    use mono_core::layout::splits::Axis;
    let mut m = opened("a.txt", "a\n");
    m.update(Msg::Split(SplitAct::Split(Axis::Row)));
    let right = m.tabs.focus_group();
    edit_in(&mut m, right, "a.txt", Input::Scroll { top: 0, left: 1 });
    assert!(m.editors.views.contains_key(&(right, "a.txt".into())));
    m.update(Msg::Split(SplitAct::CloseGroup));
    assert!(
        !m.editors.views.contains_key(&(right, "a.txt".into())),
        "its view went with it"
    );
    assert!(
        m.editors.model("a.txt").is_some(),
        "still shown on the left"
    );
    m.update(Msg::Split(SplitAct::CloseGroup));
    assert!(m.editors.docs.is_empty(), "no tab shows it");
    assert_eq!(
        m.diff_state.selection, None,
        "its diff tab went with the group"
    );
    assert!(m.diff_state.diff.get().is_none());
}

#[test]
fn a_stored_layout_reopens_its_files_and_drops_changes_that_are_gone() {
    use crate::tabs::SplitAct;
    use mono_core::layout::splits::Axis;
    let mut stored = crate::tabs::Tabs::default();
    stored.open(Tab::File("a.txt".into()));
    stored.act(SplitAct::Split(Axis::Column));
    stored.open(Tab::Diff(super::super::DiffKey::Path {
        section: super::super::Section::Unstaged,
        path: "gone.txt".into(),
    }));
    stored.open(Tab::File("b.txt".into()));
    let layout = Box::new(stored.layout().clone());
    let mut m = loaded();
    m.tabs = crate::tabs::Tabs::default();
    let fx = m.update(Msg::LayoutLoaded(Some(layout.clone())));
    let loads: Vec<&String> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::LoadDoc(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(
        loads,
        ["b.txt", "a.txt"],
        "the focused group's first, then each group's"
    );
    let tabs: Vec<Vec<Tab>> = m
        .tabs
        .layout()
        .groups()
        .iter()
        .map(|g| g.tabs.clone())
        .collect();
    assert_eq!(
        tabs,
        [
            vec![Tab::File("a.txt".into())],
            vec![Tab::File("a.txt".into()), Tab::File("b.txt".into())]
        ]
    );
    assert!(m.update(Msg::LayoutLoaded(Some(layout))).is_empty());
    assert!(m.update(Msg::LayoutLoaded(None)).is_empty());
}

#[test]
fn a_head_side_read_before_the_file_is_kept_for_it() {
    let mut m = loaded();
    m.update(Msg::OpenAt("a.txt".into(), 1));
    m.update(Msg::Base(1, "a.txt".into(), Some("a\n".into())));
    m.update(Msg::Base(0, "a.txt".into(), Some("old\n".into())));
    let fx = m.update(Msg::DocLoaded(
        "a.txt".into(),
        Ok(model_of("a.txt", "a\nb\n")),
    ));
    let Some(Effect::Hunks(rel, job)) = fx.into_iter().find(|e| matches!(e, Effect::Hunks(..)))
    else {
        panic!("no hunk job: the base was dropped");
    };
    m.update(Msg::HunksDone(rel, Arc::new(job.run())));
    assert!(!m.editors.model("a.txt").unwrap().hunks().is_empty());
}

#[test]
fn a_second_save_waits_for_the_first() {
    let mut m = opened("a.txt", "a\n");
    typed(&mut m, "a.txt", "x");
    let first = edit(&mut m, "a.txt", Input::Save);
    typed(&mut m, "a.txt", "y");
    let second = edit(&mut m, "a.txt", Input::Save);
    assert_eq!(kinds(&first), ["save"]);
    assert!(kinds(&second).is_empty(), "one save in flight per file");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    crate::testing::put(&path, "a\n");
    let Some(Effect::Save(_, job)) = first.into_iter().next() else {
        unreachable!()
    };
    let fx = m.update(Msg::Saved("a.txt".into(), job.run(&path)));
    let [Effect::Save(_, next)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    let fx = m.update(Msg::Saved("a.txt".into(), next.clone().run(&path)));
    assert_eq!(kinds(&fx), ["blame", "lint"], "written: blamed, linted");
    assert_eq!(crate::testing::read(&path).as_deref(), Some("xya\n"));
    assert!(!m.editors.model("a.txt").unwrap().is_dirty());
    assert!(m.update(Msg::Saved("zz".into(), next.lost())).is_empty());
}

#[test]
fn a_parse_that_never_came_back_does_not_stop_the_next_one() {
    let mut m = opened("a.rs", "fn a() {}\n");
    let fx = typed(&mut m, "a.rs", "x");
    assert!(kinds(&fx).contains(&"parse"));
    m.update(Msg::JobLost("a.rs".into()));
    let fx = typed(&mut m, "a.rs", "y");
    assert!(kinds(&fx).contains(&"parse"), "{:?}", kinds(&fx));
}

#[test]
fn opening_from_a_diff_drawn_for_an_older_snapshot_is_refused() {
    let mut m = loaded();
    let fresh = Msg::OpenFromDiff {
        generation: 1,
        rel: "letters.txt".into(),
        line: 3,
    };
    assert_eq!(kinds(&m.update(fresh.clone())), ["load-doc", "read-base"]);
    let mut m = loaded();
    m.update(Msg::Changed(at(2)));
    assert!(kinds(&m.update(fresh)).is_empty());
    assert_eq!(m.notice(), Some("the diff changed underneath: look again"));
    assert!(!matches!(m.tabs.active(), Some(Tab::File(_))));
    let fx = m.update(Msg::Action {
        action: super::super::RepoAction::OpenHere,
        top: 0,
    });
    assert!(kinds(&fx).is_empty(), "the palette's open is refused too");
}

fn opened_on_disk(dir: &std::path::Path, rel: &str, body: &str) -> RepoModel {
    let path = dir.join(rel);
    crate::testing::put(&path, body);
    let mut m = loaded();
    m.update(Msg::OpenAt(rel.into(), 1));
    m.update(Msg::DocLoaded(
        rel.into(),
        Ok(Arc::new(EditorModel::load(&path, rel).unwrap())),
    ));
    m
}

fn run_checks(m: &mut RepoModel, fx: &[Effect], dir: &std::path::Path) -> Vec<Effect> {
    let mut out = Vec::new();
    for e in fx {
        if let Effect::Check(rel, job) = e {
            let c = job.clone().run(&dir.join(rel));
            out.extend(m.update(Msg::Checked(rel.clone(), Arc::new(c))));
        }
    }
    out
}

#[test]
fn a_snapshot_naming_an_open_file_looks_at_it_and_reloads_it_when_clean() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "letters.txt", "a\nb\n");
    let fx = m.update(Msg::Changed(at(2)));
    assert!(kinds(&fx).contains(&"check"));
    crate::testing::put(dir.path().join("letters.txt"), "a\nB\n");
    run_checks(&mut m, &fx, dir.path());
    assert_eq!(text(&m, "letters.txt"), "a\nB\n", "reloaded silently");
    assert!(!m.editors.model("letters.txt").unwrap().is_dirty());
}

#[test]
fn a_snapshot_checks_every_clean_open_file_but_reads_the_base_of_named_ones_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut q = opened_on_disk(dir.path(), "quiet.txt", "q\n");
    let fx = q.update(Msg::Changed(at(2)));
    assert!(
        kinds(&fx).contains(&"check"),
        "an ignored file is looked at"
    );
    assert!(!fx.iter().any(|e| matches!(e, Effect::ReadBase(..))));
    assert!(!fx.iter().any(|e| matches!(e, Effect::Blame(_))));
    assert!(
        run_checks(&mut q, &fx, dir.path()).is_empty(),
        "an unchanged stamp ends the check"
    );
    assert_eq!(text(&q, "quiet.txt"), "q\n");
}

#[test]
fn a_clean_open_file_outside_the_changes_reloads_when_its_stamp_changed() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "quiet.txt", "q\n");
    assert!(!super::super::in_changes(&at(2), "quiet.txt"));
    crate::testing::put(dir.path().join("quiet.txt"), "rewritten by a build\n");
    let fx = m.update(Msg::Changed(at(2)));
    run_checks(&mut m, &fx, dir.path());
    assert_eq!(text(&m, "quiet.txt"), "rewritten by a build\n");
    assert!(!m.editors.model("quiet.txt").unwrap().is_dirty());
}

#[test]
fn a_dirty_open_file_outside_the_changes_is_not_checked_by_a_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "quiet.txt", "q\n");
    typed(&mut m, "quiet.txt", "x");
    let fx = m.update(Msg::Changed(at(2)));
    assert!(!kinds(&fx).contains(&"check"));
}

#[test]
fn a_dirty_file_changed_on_disk_shows_the_bar_and_each_answer_works() {
    use mono_core::editor::External;
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "letters.txt", "a\n");
    typed(&mut m, "letters.txt", "x");
    crate::testing::put(dir.path().join("letters.txt"), "theirs\n");
    let fx = m.update(Msg::Changed(at(2)));
    run_checks(&mut m, &fx, dir.path());
    let state = |m: &RepoModel| m.editors.model("letters.txt").unwrap().external();
    assert_eq!(state(&m), External::Changed);
    assert_eq!(text(&m, "letters.txt"), "xa\n", "the edits are kept");
    m.update(Msg::External {
        rel: "letters.txt".into(),
        act: ExternalAct::Keep,
    });
    assert_eq!(state(&m), External::None);
    crate::testing::put(dir.path().join("letters.txt"), "newer\n");
    let fx = m.update(Msg::Changed(at(3)));
    run_checks(&mut m, &fx, dir.path());
    assert_eq!(state(&m), External::Changed);
    let fx = m.update(Msg::External {
        rel: "letters.txt".into(),
        act: ExternalAct::Reload,
    });
    run_checks(&mut m, &fx, dir.path());
    assert_eq!(text(&m, "letters.txt"), "newer\n");
    edit(&mut m, "letters.txt", Input::Command(Command::Undo));
    assert_eq!(text(&m, "letters.txt"), "xa\n");
    assert!(
        m.update(Msg::External {
            rel: "nope".into(),
            act: ExternalAct::Keep
        })
        .is_empty()
    );
}

#[test]
fn a_deleted_file_offers_close_which_asks_when_dirty() {
    use mono_core::editor::External;
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "letters.txt", "a\n");
    std::fs::remove_file(dir.path().join("letters.txt")).unwrap();
    let fx = m.update(Msg::Changed(at(2)));
    run_checks(&mut m, &fx, dir.path());
    assert_eq!(
        m.editors.model("letters.txt").unwrap().external(),
        External::Deleted
    );
    m.update(Msg::External {
        rel: "letters.txt".into(),
        act: ExternalAct::Close,
    });
    assert!(!m.tabs.shows(&Tab::File("letters.txt".into())));
    assert!(
        m.update(Msg::External {
            rel: "letters.txt".into(),
            act: ExternalAct::Close
        })
        .is_empty()
    );
    let mut m = opened_on_disk(dir.path(), "letters.txt", "a\n");
    typed(&mut m, "letters.txt", "x");
    m.update(Msg::External {
        rel: "letters.txt".into(),
        act: ExternalAct::Close,
    });
    assert!(m.ask.is_some());
    assert!(m.tabs.shows(&Tab::File("letters.txt".into())));
}

#[test]
fn the_trailing_newline_setting_reaches_the_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "a.txt", "x");
    m.update(Msg::Trailing(TrailingNewline::Ensure));
    let fx = edit(&mut m, "a.txt", Input::Save);
    let Some(Effect::Save(rel, job)) = fx.first() else {
        panic!("{:?}", kinds(&fx));
    };
    assert_eq!(text(&m, "a.txt"), "x\n", "the buffer shows what is written");
    m.update(Msg::Saved(
        rel.clone(),
        job.clone().run(&dir.path().join(rel)),
    ));
    assert_eq!(
        crate::testing::read(dir.path().join("a.txt")).as_deref(),
        Some("x\n")
    );
}

#[test]
fn ctrl_f_from_the_editor_opens_the_bar_of_its_group() {
    let mut m = opened("a.txt", "a\n");
    let fx = edit(&mut m, "a.txt", Input::Bar(BarKind::Find));
    assert_eq!(kinds(&fx), ["focus"]);
    assert!(m.editors.bars.contains_key(&0));
    assert!(edit(&mut m, "a.txt", Input::Command(Command::SelectAll)).is_empty());
    assert!(
        edit(
            &mut m,
            "a.txt",
            Input::Command(Command::Move(Motion::Right, false))
        )
        .is_empty()
    );
}

#[test]
fn a_refused_save_over_a_file_no_longer_regular_shows_the_bar_and_reload_says_why() {
    use mono_core::editor::External;
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "letters.txt", "a\n");
    typed(&mut m, "letters.txt", "x");
    let path = dir.path().join("letters.txt");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let fx = edit(&mut m, "letters.txt", Input::Save);
    let [Effect::Save(rel, job)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    let fx = m.update(Msg::Saved(rel.clone(), job.clone().run(&path)));
    run_checks(&mut m, &fx, dir.path());
    assert_eq!(
        m.editors.model("letters.txt").unwrap().external(),
        External::Changed,
        "something is on screen"
    );
    let fx = m.update(Msg::External {
        rel: "letters.txt".into(),
        act: ExternalAct::Reload,
    });
    run_checks(&mut m, &fx, dir.path());
    assert_eq!(
        m.errors.last().map(|e| e.title.as_str()),
        Some("Cannot reload the file")
    );
    let why = m
        .errors
        .last()
        .map(|e| format!("{e:?}"))
        .unwrap_or_default();
    assert!(why.contains("not a regular file"), "{why}");
    assert_eq!(text(&m, "letters.txt"), "xa\n");
}

#[test]
fn a_reload_overtaken_by_typing_looks_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = opened_on_disk(dir.path(), "letters.txt", "a\n");
    typed(&mut m, "letters.txt", "x");
    crate::testing::put(dir.path().join("letters.txt"), "theirs\n");
    let fx = m.update(Msg::External {
        rel: "letters.txt".into(),
        act: ExternalAct::Reload,
    });
    typed(&mut m, "letters.txt", "y");
    let again = run_checks(&mut m, &fx, dir.path());
    assert_eq!(kinds(&again), ["check"]);
    run_checks(&mut m, &again, dir.path());
    assert_eq!(text(&m, "letters.txt"), "theirs\n");
}

const FOLDS: &str = "fn a() {\n    x;\n    y;\n}\nfn b() {\n    z;\n}\n";

#[test]
fn fold_input_folds_and_unfolds_and_keeps_the_cursor_in_view() {
    let mut m = opened("a.rs", FOLDS);
    edit(&mut m, "a.rs", Input::Command(Command::Click(13, false)));
    edit(&mut m, "a.rs", Input::Fold(FoldAct::Fold));
    let doc = m.editors.model("a.rs").unwrap();
    assert!(doc.folded_at(0).is_some(), "the range holding the cursor");
    assert_eq!(doc.doc().line_col(doc.doc().selection().head).0, 0);
    edit(&mut m, "a.rs", Input::Fold(FoldAct::Unfold));
    assert!(m.editors.model("a.rs").unwrap().folded_at(0).is_none());
    edit(&mut m, "a.rs", Input::Fold(FoldAct::FoldAll));
    let doc = m.editors.model("a.rs").unwrap();
    assert_eq!(doc.visible_rows(0, 10), vec![0, 4, 7]);
    edit(&mut m, "a.rs", Input::Fold(FoldAct::UnfoldAll));
    edit(&mut m, "a.rs", Input::Fold(FoldAct::Toggle(4)));
    let doc = m.editors.model("a.rs").unwrap();
    assert!(doc.folded_at(4).is_some() && doc.folded_at(0).is_none());
}

#[test]
fn a_scroll_into_a_fold_shows_its_header_and_highlights_cover_the_rows() {
    let body: String = std::iter::once("fn a() {\n".to_owned())
        .chain((0..30).map(|i| format!("    x{i};\n")))
        .chain(["}\n".to_owned()])
        .chain((0..30).map(|i| format!("// {i}\n")))
        .collect();
    let mut m = opened("a.rs", &body);
    edit(&mut m, "a.rs", Input::Fold(FoldAct::Toggle(0)));
    edit(&mut m, "a.rs", Input::Scroll { top: 5, left: 0 });
    let view = m.editors.view(0, "a.rs");
    assert_eq!(view.top, 0, "line 5 is hidden: its header");
    let model = m.editors.model("a.rs").unwrap();
    assert_eq!(view.shown(model), 0..41, "ten rows reach line 40");
    assert_eq!(view.lines(), 0..10);
    let at = model.doc().text().line_to_char(40);
    edit(&mut m, "a.rs", Input::Command(Command::Click(at, false)));
    assert_eq!(m.editors.view(0, "a.rs").top, 0, "40 is row 9: in view");
    let end = m.editors.model("a.rs").unwrap().doc().text().len_chars();
    edit(&mut m, "a.rs", Input::Command(Command::Click(end, false)));
    let view = m.editors.view(0, "a.rs");
    let model = m.editors.model("a.rs").unwrap();
    assert_eq!(model.rows_between(view.top, 62), 9, "the last row");
}

#[test]
fn a_snapshot_naming_an_open_file_blames_it_again() {
    let mut m = opened("src/a.rs", "x\n");
    let fx = m.update(Msg::Changed(at(2)));
    let blamed: Vec<&str> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::Blame(job) => Some(job.rel.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(blamed, ["src/a.rs"], "an agent may have rewritten it");
}

#[test]
fn the_palette_fold_actions_act_on_the_focused_file() {
    use super::super::RepoAction;
    let mut m = opened("a.rs", FOLDS);
    for a in [
        RepoAction::FoldAll,
        RepoAction::UnfoldAll,
        RepoAction::FoldAtCursor,
    ] {
        assert!(m.available(a, 0), "{a:?}");
    }
    m.update(Msg::Action {
        action: RepoAction::FoldAll,
        top: 0,
    });
    assert!(m.editors.model("a.rs").unwrap().folded_at(4).is_some());
    m.update(Msg::Action {
        action: RepoAction::UnfoldAll,
        top: 0,
    });
    assert!(m.editors.model("a.rs").unwrap().folded_at(4).is_none());
    m.update(Msg::Action {
        action: RepoAction::FoldAtCursor,
        top: 0,
    });
    assert!(m.editors.model("a.rs").unwrap().folded_at(0).is_some());
    m.update(Msg::Action {
        action: RepoAction::UnfoldAtCursor,
        top: 0,
    });
    assert!(m.editors.model("a.rs").unwrap().folded_at(0).is_none());
    assert_eq!(RepoAction::Stage.fold_act(), None);
    let none = super::super::fixtures::loaded();
    assert!(!none.available(RepoAction::FoldAll, 0), "no file focused");
}

fn paragraphs() -> String {
    let line = "word ".repeat(20);
    format!("{}\n", line.trim_end()).repeat(30)
}

#[test]
fn a_new_tab_takes_the_soft_wrap_setting_and_alt_z_flips_only_it() {
    let mut m = loaded();
    m.editors.soft_wrap = true;
    m.update(Msg::OpenAt("a.txt".into(), 1));
    m.update(Msg::DocLoaded("a.txt".into(), Ok(model_of("a.txt", "a\n"))));
    assert!(m.editors.view(0, "a.txt").wrap, "the setting's value");
    assert!(m.editors.view(7, "a.txt").wrap, "an unseen group's too");
    edit(&mut m, "a.txt", Input::Scroll { top: 0, left: 5 });
    edit(&mut m, "a.txt", Input::ToggleWrap);
    let v = m.editors.view(0, "a.txt");
    assert!(!v.wrap && v.left == 0, "off, nothing scrolled sideways");
    assert!(m.editors.soft_wrap, "the setting stays");
    edit_in(&mut m, 1, "a.txt", Input::Scroll { top: 0, left: 0 });
    assert!(
        m.editors.view(1, "a.txt").wrap,
        "another group keeps its own"
    );
    edit(&mut m, "a.txt", Input::ToggleWrap);
    assert!(m.editors.view(0, "a.txt").wrap, "and back on");
    assert_eq!(m.editors.view(0, "a.txt").wrapping(), Wrap::Cols(40));
}

#[test]
fn wrapped_views_scroll_and_reveal_by_rows() {
    let mut m = loaded();
    m.editors.soft_wrap = true;
    m.update(Msg::OpenAt("a.txt".into(), 1));
    let body = paragraphs();
    m.update(Msg::DocLoaded("a.txt".into(), Ok(model_of("a.txt", &body))));
    edit(&mut m, "a.txt", Input::ScrollRows { top: 1, sub: 2 });
    let v = m.editors.view(0, "a.txt");
    assert_eq!((v.top, v.sub, v.left), (1, 2, 0));
    assert_eq!(v.shown(m.editors.model("a.txt").unwrap()), 1..11);
    let end = Command::Move(Motion::DocEnd, false);
    edit(&mut m, "a.txt", Input::Command(end));
    let v = m.editors.view(0, "a.txt");
    assert_eq!((v.top, v.sub), (27, 0), "three rows a line, then the last");
    edit(
        &mut m,
        "a.txt",
        Input::Command(Command::Move(Motion::DocStart, false)),
    );
    edit(
        &mut m,
        "a.txt",
        Input::Command(Command::Move(Motion::Down, false)),
    );
    let doc = m.editors.model("a.txt").unwrap();
    assert_eq!(doc.doc().line_col(doc.doc().selection().head), (0, 40));
    assert_eq!(m.editors.view(0, "a.txt").top, 0);
    edit(&mut m, "a.txt", Input::Scroll { top: 2, left: 0 });
    assert_eq!(m.editors.view(0, "a.txt").sub, 0);
}

#[test]
fn a_wrapped_view_centres_by_rows() {
    let doc = crate::testing::editor_model("a.txt", &paragraphs());
    let mut v = EditorView {
        rows: 10,
        cols: 40,
        ..EditorView::new(true)
    };
    v.center(&doc, 10);
    assert_eq!((v.top, v.sub), (9, 0), "three rows above line 10");
    v.wrap = false;
    v.center(&doc, 10);
    assert_eq!((v.top, v.sub), (7, 0), "three lines without wrap");
}

#[test]
fn the_palette_soft_wrap_action_flips_the_focused_tab() {
    use super::super::RepoAction;
    let mut m = opened("a.txt", "a\n");
    let a = RepoAction::ToggleSoftWrap;
    assert!(m.available(a, 0));
    assert_eq!((a.title(), a.fold_act()), ("Toggle soft wrap", None));
    m.update(Msg::Action { action: a, top: 0 });
    assert!(m.editors.view(0, "a.txt").wrap, "the setting was none");
    m.update(Msg::Action { action: a, top: 0 });
    assert!(!m.editors.view(0, "a.txt").wrap);
    let none = super::super::fixtures::loaded();
    assert!(!none.available(a, 0), "no file focused");
}

#[test]
fn a_tab_keeps_the_wrap_it_opened_with_when_the_setting_changes() {
    let mut m = loaded();
    m.editors.soft_wrap = true;
    m.update(Msg::OpenAt("a.txt".into(), 1));
    m.update(Msg::SoftWrap(false));
    assert!(m.editors.view(0, "a.txt").wrap, "made when the tab opened");
    m.update(Msg::OpenAt("b.txt".into(), 1));
    assert!(
        !m.editors.view(0, "b.txt").wrap,
        "a new tab takes the new value"
    );
}

#[test]
fn alt_z_forgets_the_column_vertical_moves_aim_at() {
    let mut m = opened("a.txt", "abcdef\nab\nabcdef\n");
    edit(
        &mut m,
        "a.txt",
        Input::Command(Command::Move(Motion::End, false)),
    );
    edit(
        &mut m,
        "a.txt",
        Input::Command(Command::Move(Motion::Down, false)),
    );
    edit(&mut m, "a.txt", Input::ToggleWrap);
    edit(
        &mut m,
        "a.txt",
        Input::Command(Command::Move(Motion::Down, false)),
    );
    let doc = m.editors.model("a.txt").unwrap();
    assert_eq!(doc.doc().line_col(doc.doc().selection().head), (2, 2));
}

use mono_core::editor::Opened;
use mono_core::editor::load::{Binary, Progress};
use mono_core::editor::text::BinaryKind;

fn big_text() -> String {
    use std::fmt::Write;
    (0..160_000).fold(String::new(), |mut s, i| {
        let _ = writeln!(s, "line {i:06} ......");
        s
    })
}

fn open_file(body: &[u8]) -> (tempfile::TempDir, Opened) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    crate::testing::put(&path, body);
    let r = EditorModel::open(&path, "a.txt").unwrap();
    (dir, r)
}

fn partial(body: &[u8]) -> (tempfile::TempDir, RepoModel, Msg) {
    let (dir, r) = open_file(body);
    let mut m = loaded();
    m.update(Msg::OpenAt("a.txt".into(), 1));
    (dir, m, opened_msg("a.txt".into(), Some(Ok(r))))
}

fn run_steps(m: &mut RepoModel, fx: Vec<Effect>) -> (usize, Vec<Effect>) {
    let (mut steps, mut rest) = (0, Vec::new());
    let mut queue: Vec<Effect> = fx
        .into_iter()
        .filter(|e| matches!(e, Effect::LoadStep(..)))
        .collect();
    while let Some(e) = queue.pop() {
        match e {
            Effect::LoadStep(rel, h) => {
                steps += 1;
                let r = h.take().map(mono_core::editor::load::Loader::next);
                queue.extend(m.update(step_msg(rel, r)));
            }
            other => rest.push(other),
        }
    }
    (steps, rest)
}

#[test]
fn a_handoff_gives_its_value_to_the_first_taker_only() {
    let h = Handoff::new(7);
    let again = h.clone();
    assert_eq!(h.take(), Some(7));
    assert_eq!(again.take(), None);
    assert_eq!(format!("{h:?}"), "Handoff");
}

#[test]
fn sizes_progress_and_the_binary_notice_read_as_text() {
    assert_eq!(size_text(812), "812 B");
    assert_eq!(size_text(3 * 1024 + 410), "3.4 KiB");
    assert_eq!(size_text(120 << 20), "120.0 MiB");
    assert_eq!(size_text(5 << 40), "5.0 TiB");
    assert_eq!(size_text(u64::MAX), "16777216.0 TiB");
    let p = |read, size| Progress { read, size };
    assert_eq!(loading_text(p(0, 100)), "Loading 0%");
    assert_eq!(loading_text(p(425, 1000)), "Loading 42%");
    assert_eq!(loading_text(p(5, 0)), "Loading 100%");
    let b = Binary {
        size: 2048,
        kind: BinaryKind::Elf,
    };
    assert_eq!(
        binary_notice("bin/app", b),
        "bin/app: ELF executable, 2.0 KiB: not shown as text"
    );
}

#[test]
fn what_opening_gave_becomes_the_message_for_it() {
    let (_d, r) = open_file(b"small\n");
    assert!(matches!(
        opened_msg("a.txt".into(), Some(Ok(r))),
        Msg::DocLoaded(_, Ok(_))
    ));
    let (_d, r) = open_file(b"\x7fELF\0\0\0\0");
    assert!(matches!(
        opened_msg("a.txt".into(), Some(Ok(r))),
        Msg::DocBinary(_, b) if b.kind == BinaryKind::Elf
    ));
    let (_d, r) = open_file(big_text().as_bytes());
    assert!(matches!(
        opened_msg("a.txt".into(), Some(Ok(r))),
        Msg::DocPartial(..)
    ));
    let card = ErrorCard::plain("t", "d");
    assert!(matches!(
        opened_msg("a.txt".into(), Some(Err(card.clone()))),
        Msg::DocLoaded(_, Err(c)) if c == card
    ));
    assert!(matches!(
        opened_msg("a.txt".into(), None),
        Msg::DocLoaded(_, Err(c)) if c == ErrorCard::died()
    ));
}

#[test]
fn a_load_step_becomes_a_piece_message_or_a_lost_one() {
    let (_d, r) = open_file(big_text().as_bytes());
    let Opened::Text { rest, .. } = r else {
        panic!("text");
    };
    let step = rest.unwrap().next();
    assert!(matches!(
        step_msg("a.txt".into(), Some(step)),
        Msg::DocPiece(..)
    ));
    assert!(matches!(
        step_msg("a.txt".into(), None),
        Msg::DocStepLost(r) if r == "a.txt"
    ));
}

#[test]
fn the_first_chunk_shows_at_once_and_each_step_follows_the_last_to_the_whole_file() {
    let body = big_text();
    let (_d, mut m, msg) = partial(body.as_bytes());
    let fx = m.update(msg);
    let first = m.editors.model("a.txt").unwrap();
    assert!(first.loading().is_some(), "the rest is still to come");
    assert!(first.read_only());
    assert!(first.doc().text().len_bytes() < body.len());
    let steps = fx
        .iter()
        .filter(|e| matches!(e, Effect::LoadStep(..)))
        .count();
    assert_eq!(steps, 1, "one step at a time");
    let (n, rest) = run_steps(&mut m, fx);
    assert_eq!(n, 2, "two more chunks");
    let done = m.editors.model("a.txt").unwrap();
    assert!(done.loading().is_none());
    assert!(!done.read_only());
    assert_eq!(text(&m, "a.txt"), body);
    assert!(
        rest.iter().any(|e| matches!(e, Effect::Parse(..))),
        "the whole file is parsed once it is in: {rest:?}"
    );
}

#[test]
fn saving_while_the_file_loads_says_so() {
    let (_d, mut m, msg) = partial(big_text().as_bytes());
    m.update(msg);
    let fx = edit(&mut m, "a.txt", Input::Save);
    assert!(!fx.iter().any(|e| matches!(e, Effect::Save(..))));
    assert!(
        m.errors
            .iter()
            .any(|c| c.detail.contains("the file is still loading")),
        "{:?}",
        m.errors
    );
}

#[test]
fn a_binary_found_in_a_later_chunk_swaps_the_tab_to_the_notice() {
    let mut body = big_text().into_bytes();
    let at = body.len() - 100;
    body[at] = 0;
    let (_d, mut m, msg) = partial(&body);
    let fx = m.update(msg);
    assert!(m.editors.model("a.txt").is_some());
    run_steps(&mut m, fx);
    assert!(matches!(m.editors.docs.get("a.txt"), Some(Doc::Binary(_))));
    assert!(m.editors.model("a.txt").is_none());
}

#[test]
fn a_binary_first_chunk_is_the_notice_for_a_file_being_read_only() {
    let mut m = loaded();
    m.update(Msg::OpenAt("a.bin".into(), 1));
    let b = Binary {
        size: 9,
        kind: BinaryKind::Png,
    };
    assert!(m.update(Msg::DocBinary("a.bin".into(), b)).is_empty());
    assert!(matches!(m.editors.docs.get("a.bin"), Some(Doc::Binary(x)) if *x == b));
    m.update(Msg::DocBinary("other.bin".into(), b));
    assert!(!m.editors.docs.contains_key("other.bin"));
}

#[test]
fn a_closed_tab_leaves_no_ghost_write_and_no_next_step() {
    let (_d, mut m, msg) = partial(big_text().as_bytes());
    let fx = m.update(msg);
    m.tabs.close(&Tab::File("a.txt".into()));
    m.drop_unshown("a.txt");
    assert!(!m.editors.docs.contains_key("a.txt"));
    let (n, rest) = run_steps(&mut m, fx);
    assert_eq!(n, 1, "the step that was in flight ends the chain");
    assert!(rest.is_empty());
    assert!(!m.editors.docs.contains_key("a.txt"));
}

#[test]
fn a_piece_of_a_model_that_was_opened_again_is_dropped() {
    let (_d, mut m, msg) = partial(big_text().as_bytes());
    let fx = m.update(msg);
    m.tabs.close(&Tab::File("a.txt".into()));
    m.drop_unshown("a.txt");
    m.update(Msg::OpenAt("a.txt".into(), 1));
    let (n, rest) = run_steps(&mut m, fx.clone());
    assert_eq!((n, rest.len()), (1, 0), "nothing yet for the old chain");
    assert!(matches!(
        m.editors.docs.get("a.txt"),
        Some(Doc::Loading { .. })
    ));
    m.update(Msg::DocLoaded(
        "a.txt".into(),
        Ok(model_of("a.txt", "new\n")),
    ));
    let (n, rest) = run_steps(&mut m, fx);
    assert_eq!(
        (n, rest.len()),
        (1, 0),
        "its loader was already taken: lost, ignored"
    );
    assert_eq!(text(&m, "a.txt"), "new\n");
}

#[test]
fn a_piece_for_another_model_of_the_same_path_is_stale() {
    let (_d, mut m, msg) = partial(big_text().as_bytes());
    let fx = m.update(msg);
    m.editors.docs.insert(
        "a.txt".into(),
        Doc::Open(Box::new(take(model_of("a.txt", "new\n")))),
    );
    let (n, rest) = run_steps(&mut m, fx);
    assert_eq!(n, 1);
    assert!(rest.is_empty(), "no next step, no job");
    assert_eq!(text(&m, "a.txt"), "new\n");
}

#[test]
fn a_lost_load_step_ends_the_tab_in_a_card_only_while_loading() {
    let (_d, mut m, msg) = partial(big_text().as_bytes());
    m.update(msg);
    m.update(Msg::DocStepLost("a.txt".into()));
    assert!(matches!(m.editors.docs.get("a.txt"), Some(Doc::Failed(_))));
    let mut m = opened("b.txt", "b\n");
    m.update(Msg::DocStepLost("b.txt".into()));
    assert!(m.editors.model("b.txt").is_some(), "a whole file stays");
}

fn a4(n: usize) -> Vec<crate::pdf::Size> {
    vec![crate::pdf::Size { w: 595.0, h: 842.0 }; n]
}

fn page(w: u32, h: u32) -> std::sync::Arc<crate::pdf::Page> {
    std::sync::Arc::new(crate::pdf::Page {
        w,
        h,
        rgba: vec![0; (w * h * 4) as usize],
    })
}

fn pdf_model(n: usize) -> RepoModel {
    let mut m = loaded();
    m.update(Msg::OpenAt("doc.pdf".into(), 1));
    let b = Binary {
        size: 5961,
        kind: BinaryKind::Pdf,
    };
    let fx = m.update(Msg::DocBinary("doc.pdf".into(), b));
    assert!(
        matches!(&fx[..], [Effect::OpenPdf(rel)] if rel == "doc.pdf"),
        "{:?}",
        crate::views::repo::model::fixtures::kinds(&fx)
    );
    assert!(matches!(
        m.editors.pdfs.get("doc.pdf"),
        Some(PdfDoc::Opening)
    ));
    assert!(
        m.update(Msg::PdfOpened("doc.pdf".into(), Ok(a4(n))))
            .is_empty()
    );
    m
}

fn open_of<'a>(m: &'a RepoModel, rel: &str) -> &'a crate::views::repo::model::PdfOpen {
    match m.editors.pdfs.get(rel) {
        Some(PdfDoc::Open(o)) => o,
        other => panic!("not open: {other:?}"),
    }
}

fn look(m: &mut RepoModel, width: f32, offset: f32, height: f32) -> Vec<Effect> {
    m.update(Msg::PdfWanted {
        rel: "doc.pdf".into(),
        width,
        offset,
        height,
    })
}

fn asked(fx: &[Effect]) -> Vec<usize> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::DrawPdf { page, .. } => Some(*page),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pdf_tab_asks_only_for_the_pages_in_view_and_one_each_side() {
    let mut m = pdf_model(20);
    assert!(look(&mut m, 0.0, 0.0, 1000.0).is_empty());
    let fx = look(&mut m, 500.0, 0.0, 1000.0);
    assert_eq!(asked(&fx), [0, 1, 2]);
    let open = open_of(&m, "doc.pdf");
    assert!((open.scale(0) - 500.0 / 595.0).abs() < 1e-6);
    assert_eq!(open.heights().len(), 20);
    assert!((open.heights()[0] - (842.0 * open.scale(0) + PAGE_GAP)).abs() < 1e-3);
    assert!(look(&mut m, 500.0, 0.0, 1000.0).is_empty());
    let fx = look(&mut m, 500.0, 5000.0, 1000.0);
    assert_eq!(asked(&fx), [5, 6, 7, 8, 9]);
}

#[test]
fn a_drawn_page_is_kept_only_for_the_scale_it_was_asked_for() {
    let mut m = pdf_model(3);
    let fx = look(&mut m, 500.0, 0.0, 400.0);
    assert_eq!(asked(&fx), [0, 1]);
    let scale = open_of(&m, "doc.pdf").scale(0);
    land(
        &mut m,
        Msg::PdfDrawn("doc.pdf".into(), 0, scale, Ok(page(500, 708))),
    );
    assert_eq!(open_of(&m, "doc.pdf").drawn.len(), 1);
    land(
        &mut m,
        Msg::PdfDrawn("doc.pdf".into(), 1, scale * 2.0, Ok(page(999, 999))),
    );
    assert_eq!(open_of(&m, "doc.pdf").drawn.len(), 1);
    let fx = look(&mut m, 500.0, 1500.0, 400.0);
    assert_eq!(asked(&fx), [1, 2]);
    land(
        &mut m,
        Msg::PdfDrawn("doc.pdf".into(), 2, scale, Err("damaged".into())),
    );
    let open = open_of(&m, "doc.pdf");
    assert_eq!(open.error.as_deref(), Some("damaged"));
    assert!(!open.asked.contains(&2));
    land(
        &mut m,
        Msg::PdfDrawn("other.pdf".into(), 0, 1.0, Ok(page(2, 2))),
    );
    assert!(!m.editors.pdfs.contains_key("other.pdf"));
}

#[test]
fn a_new_width_keeps_the_pixels_and_a_wobble_of_one_pixel_changes_nothing() {
    let mut m = pdf_model(3);
    let fx = look(&mut m, 500.0, 0.0, 400.0);
    assert_eq!(asked(&fx), [0, 1]);
    let scale = open_of(&m, "doc.pdf").scale(0);
    for p in [0, 1] {
        land(
            &mut m,
            Msg::PdfDrawn("doc.pdf".into(), p, scale, Ok(page(2, 2))),
        );
    }
    assert!(look(&mut m, 501.0, 0.0, 400.0).is_empty());
    let open = open_of(&m, "doc.pdf");
    assert_eq!(open.drawn.len(), 2);
    assert!((open.width - 500.0).abs() < f32::EPSILON);
    let fx = look(&mut m, 700.0, 0.0, 400.0);
    assert_eq!(asked(&fx), [0, 1]);
    let open = open_of(&m, "doc.pdf");
    assert_eq!(open.drawn.len(), 2, "the old pixels are still shown");
    assert!((open.width - 700.0).abs() < f32::EPSILON);
    let fresh = open.scale(0);
    assert!((fresh - scale).abs() > f32::EPSILON);
    land(
        &mut m,
        Msg::PdfDrawn("doc.pdf".into(), 0, fresh, Ok(page(4, 4))),
    );
    let open = open_of(&m, "doc.pdf");
    assert_eq!(open.drawn[&0].w, 4, "the new page took its place");
    assert_eq!(open.drawn[&1].w, 2, "the other one waits its turn");
}

#[test]
fn a_long_book_keeps_only_the_pages_around_the_view() {
    let mut m = pdf_model(3219);
    let drew = |m: &mut RepoModel, offset: f32| {
        let fx = look(m, 500.0, offset, 800.0);
        let scale = open_of(m, "doc.pdf").scale(0);
        for p in asked(&fx) {
            land(m, Msg::PdfDrawn("doc.pdf".into(), p, scale, Ok(page(2, 2))));
        }
    };
    drew(&mut m, 0.0);
    drew(&mut m, 70_000.0);
    drew(&mut m, 140_000.0);
    let open = open_of(&m, "doc.pdf");
    assert!(open.drawn.len() <= 4, "held: {:?}", open.drawn.keys());
    let near = 140_000.0 / (842.0 * open.scale(0) + PAGE_GAP);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let near = near as usize;
    assert!(
        open.drawn.keys().all(|ix| ix.abs_diff(near) <= 2),
        "held {:?} around {near}",
        open.drawn.keys()
    );
}

#[test]
fn zoom_redraws_every_page_and_stops_at_its_bounds() {
    let mut m = pdf_model(3);
    let fx = look(&mut m, 500.0, 0.0, 400.0);
    let scale = open_of(&m, "doc.pdf").scale(0);
    for p in asked(&fx) {
        land(
            &mut m,
            Msg::PdfDrawn("doc.pdf".into(), p, scale, Ok(page(2, 2))),
        );
    }
    assert_eq!(open_of(&m, "doc.pdf").drawn.len(), 2);
    assert!(m.update(Msg::PdfZoom("doc.pdf".into(), 1)).is_empty());
    let open = open_of(&m, "doc.pdf");
    assert!((open.zoom - ZOOM_STEP).abs() < 1e-6);
    assert_eq!(open.drawn.len(), 2, "shown until the new pages arrive");
    assert!(!open.fresh(0), "and drawn again at the new scale");
    assert!((open.scale(0) - 500.0 * ZOOM_STEP / 595.0).abs() < 1e-6);
    let fx = look(&mut m, 500.0, 0.0, 400.0);
    assert_eq!(asked(&fx), [0, 1]);
    m.update(Msg::PdfZoom("doc.pdf".into(), 0));
    assert!((open_of(&m, "doc.pdf").zoom - 1.0).abs() < 1e-6);
    for _ in 0..20 {
        m.update(Msg::PdfZoom("doc.pdf".into(), 1));
    }
    assert!((open_of(&m, "doc.pdf").zoom - MAX_ZOOM).abs() < 1e-6);
    assert!(m.update(Msg::PdfZoom("doc.pdf".into(), 1)).is_empty());
    for _ in 0..40 {
        m.update(Msg::PdfZoom("doc.pdf".into(), -1));
    }
    assert!((open_of(&m, "doc.pdf").zoom - MIN_ZOOM).abs() < 1e-6);
    assert!(m.update(Msg::PdfZoom("other.pdf".into(), 1)).is_empty());
    assert!(
        m.update(Msg::PdfWanted {
            rel: "other.pdf".into(),
            width: 10.0,
            offset: 0.0,
            height: 10.0
        })
        .is_empty()
    );
}

#[test]
fn a_document_that_could_not_be_parsed_says_why() {
    let mut m = pdf_model(1);
    m.update(Msg::PdfOpened("doc.pdf".into(), Err("damaged PDF".into())));
    assert!(matches!(
        m.editors.pdfs.get("doc.pdf"),
        Some(PdfDoc::Failed(why)) if why == "damaged PDF"
    ));
    let mut m = pdf_model(1);
    m.update(Msg::PdfOpened("doc.pdf".into(), Ok(Vec::new())));
    assert!(matches!(
        m.editors.pdfs.get("doc.pdf"),
        Some(PdfDoc::Failed(why)) if why == "no pages"
    ));
    m.update(Msg::PdfOpened("other.pdf".into(), Ok(a4(1))));
    assert!(!m.editors.pdfs.contains_key("other.pdf"));
    assert_eq!(
        m.editors.pdf_paths(),
        ["doc.pdf".to_owned()].into_iter().collect()
    );
    let fx = m.update(Msg::CloseTab(crate::tabs::Tab::File("doc.pdf".into())));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::KeepPdfs(keep) if keep.is_empty())),
        "{:?}",
        crate::views::repo::model::fixtures::kinds(&fx)
    );
    assert!(m.editors.pdfs.is_empty());
}

#[test]
fn a_new_page_waits_for_the_gpu_while_the_old_one_stays_shown() {
    let mut m = pdf_model(3);
    let fx = look(&mut m, 500.0, 0.0, 400.0);
    let scale = open_of(&m, "doc.pdf").scale(0);
    for p in asked(&fx) {
        land(
            &mut m,
            Msg::PdfDrawn("doc.pdf".into(), p, scale, Ok(page(2, 2))),
        );
    }
    let shown = open_of(&m, "doc.pdf").drawn[&0].handle.id();
    m.update(Msg::PdfZoom("doc.pdf".into(), 1));
    assert_eq!(asked(&look(&mut m, 500.0, 0.0, 400.0)), [0, 1]);
    let fresh = open_of(&m, "doc.pdf").scale(0);
    let fx = m.update(Msg::PdfDrawn("doc.pdf".into(), 0, fresh, Ok(page(4, 4))));
    let Some(Effect::AllocPdf {
        handle, page: 0, ..
    }) = fx.first()
    else {
        panic!("the new page is put on the GPU first: {fx:?}");
    };
    let (id, open) = (handle.id(), open_of(&m, "doc.pdf"));
    assert_eq!(
        open.drawn[&0].handle.id(),
        shown,
        "the old page is shown meanwhile"
    );
    assert!(
        open.coming.contains_key(&0) && open.asked.contains(&0),
        "and not asked again"
    );
    assert!(look(&mut m, 500.0, 0.0, 400.0).is_empty());
    let other = open_of(&m, "doc.pdf").drawn[&1].handle.id();
    m.update(Msg::PdfAllocated(
        "doc.pdf".into(),
        0,
        other,
        Err("old".into()),
    ));
    assert_eq!(open_of(&m, "doc.pdf").drawn[&0].handle.id(), shown);
    m.update(Msg::PdfAllocated(
        "doc.pdf".into(),
        0,
        id,
        Err("no renderer".into()),
    ));
    let open = open_of(&m, "doc.pdf");
    assert_eq!((open.drawn[&0].handle.id(), open.drawn[&0].w), (id, 4));
    assert!(!open.coming.contains_key(&0) && !open.asked.contains(&0));
}

#[test]
fn a_page_on_its_way_for_an_old_scale_is_dropped_and_the_new_ask_kept() {
    let mut m = pdf_model(3);
    let fx = look(&mut m, 500.0, 0.0, 400.0);
    let scale = open_of(&m, "doc.pdf").scale(0);
    let fx = m.update(Msg::PdfDrawn(
        "doc.pdf".into(),
        asked(&fx)[0],
        scale,
        Ok(page(2, 2)),
    ));
    let Some(Effect::AllocPdf { handle, .. }) = fx.first() else {
        panic!("{fx:?}");
    };
    let id = handle.id();
    m.update(Msg::PdfZoom("doc.pdf".into(), 1));
    assert_eq!(asked(&look(&mut m, 500.0, 0.0, 400.0)), [0, 1]);
    m.update(Msg::PdfAllocated(
        "doc.pdf".into(),
        0,
        id,
        Err("late".into()),
    ));
    let open = open_of(&m, "doc.pdf");
    assert!(!open.drawn.contains_key(&0) && !open.coming.contains_key(&0));
    assert!(
        open.asked.contains(&0),
        "the new scale's page is still awaited"
    );
    let fresh = open.scale(1);
    m.update(Msg::PdfDrawn("doc.pdf".into(), 1, fresh, Ok(page(2, 2))));
    assert!(open_of(&m, "doc.pdf").coming.contains_key(&1));
    let _ = look(&mut m, 500.0, 5_000.0, 400.0);
    let open = open_of(&m, "doc.pdf");
    assert!(!open.coming.contains_key(&1) && !open.asked.contains(&1));
}
