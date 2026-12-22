use iced::Rectangle;

use super::super::model::RepoModel;
use super::super::model::fixtures::loaded;
use super::*;
use crate::pool::Pool;
use crate::testing::{ph, settings};
use mono_core::events::Bus;

const L: Look = Look::DEFAULT;

fn view_with(model: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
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
        crate::testing::wiring(),
    );
    v.model = model;
    (v, rt)
}

fn sized(ui: f32) -> Look {
    Look {
        ui,
        mono: ui + 1.0,
        ..Look::DEFAULT
    }
}

fn tab(v: &RepoView, size: iced::Size) -> iced_test::Simulator<'_, Msg> {
    iced_test::Simulator::with_size(settings(), size, v.changes(L))
}

fn press(v: &RepoView, label: &str) -> Vec<Msg> {
    let mut sim = tab(v, iced::Size::new(300.0, 700.0));
    sim.click(label).unwrap_or_else(|e| panic!("{label}: {e}"));
    sim.into_messages().collect()
}

fn narrowest() -> f32 {
    crate::layout::WORKSPACE_MIN - 2.0 * super::super::BODY_PAD
}

#[test]
fn the_header_has_the_title_the_branch_chip_and_more_at_the_right() {
    let (v, _rt) = view_with(loaded());
    let room = narrowest();
    for ui in [13.0, 16.0] {
        let l = sized(ui);
        let head = container(v.changes_header(l).unwrap()).id("head");
        let mut sim = iced_test::Simulator::with_size(
            settings(),
            iced::Size::new(room, 200.0),
            Element::from(head),
        );
        let title = sim.find(TITLE).unwrap().bounds();
        let branch = sim.find(ph(Ui::GitBranch).as_str()).unwrap().bounds();
        let name = sim.find("feat/x").unwrap().bounds();
        let more = sim.find(more_button_id()).unwrap().bounds();
        let mid = |r: Rectangle| r.y + r.height / 2.0;
        assert!(
            title.x < branch.x && branch.x < name.x && name.x < more.x,
            "{ui}"
        );
        assert!((mid(title) - mid(name)).abs() < 1.5, "{ui}: one line");
        assert!(
            (more.x + more.width - room).abs() < 0.5,
            "{ui}: `…` at the right"
        );
        assert!(name.x + name.width <= more.x, "{ui}: the chip ends first");
        for word in ["Fetch", "Pull", "Create MR", "History"] {
            assert!(sim.find(word).is_err(), "{ui}: {word} is in the menu");
        }
    }
    let (empty, _rt) = view_with(RepoModel::default());
    assert!(empty.changes_header(L).is_none(), "none before a snapshot");
}

#[test]
fn a_long_branch_name_is_cut_with_a_mark_and_the_chip_opens_the_popover() {
    let mut m = loaded();
    let mut s = (*model::fixtures::at(2)).clone();
    s.head = mono_git::state::HeadState::OnBranch {
        name: "feature/a-very-long-branch-name-for-the-header".into(),
    };
    m.update(model::Msg::Changed(std::sync::Arc::new(s)));
    let (v, _rt) = view_with(m);
    let head = container(v.changes_header(L).unwrap());
    let mut sim = iced_test::Simulator::with_size(
        settings(),
        iced::Size::new(narrowest(), 200.0),
        Element::from(head),
    );
    let mut cut = None;
    let _ = sim.find(|c: iced_test::selector::Candidate<'_>| {
        if let iced_test::selector::Candidate::Text { content, .. } = c
            && content.starts_with("feature/")
        {
            cut = Some(content.to_owned());
        }
        None::<iced_test::selector::Target>
    });
    let cut = cut.expect("the branch is drawn");
    assert!(cut.ends_with('…'), "{cut}");
    sim.click(cut.as_str()).unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        matches!(
            sent.as_slice(),
            [Msg::Model(model::Msg::Pop(model::PopMsg::Toggle))]
        ),
        "{sent:?}"
    );
    let sent = press(&v, &ph(Ui::DotsThree));
    assert!(
        matches!(
            sent.as_slice(),
            [Msg::Model(model::Msg::ChangesMenu {
                target: ChangesTarget::More,
                ..
            })]
        ),
        "{sent:?}"
    );
}

#[test]
fn the_commit_card_is_the_box_with_sparkle_and_commit_with_its_caret() {
    let (v, _rt) = view_with(loaded());
    let mut sim = tab(&v, iced::Size::new(300.0, 700.0));
    let id = iced::widget::Id::new(commit_panel::MESSAGE_ID);
    let placeholder = sim.find(id).unwrap().bounds();
    let sparkle = sim.find(ph(Ui::Sparkle).as_str()).unwrap().bounds();
    let commit = sim.find("Commit").unwrap().bounds();
    let label = sim.find("CHANGES").unwrap().bounds();
    let more = sim.find(more_button_id()).unwrap().bounds();
    assert!(more.y < placeholder.y, "under the header");
    assert!(
        placeholder.x + placeholder.width <= sparkle.x,
        "Sparkle at the box's right"
    );
    assert!(
        placeholder.y < commit.y && commit.y < label.y,
        "box, Commit, then the list"
    );
    assert!(
        press(&v, "Commit").is_empty(),
        "Commit is off without a message"
    );
    let sent = press(&v, &ph(Ui::Sparkle));
    assert!(
        matches!(
            sent.as_slice(),
            [Msg::Model(model::Msg::Generate(model::Generate::Commit))]
        ),
        "Sparkle writes the message from what is staged: {sent:?}"
    );
    let sent = press(&v, &ph(Ui::CaretDown));
    assert!(
        sent.iter().any(|m| matches!(
            m,
            Msg::Model(model::Msg::ChangesMenu {
                target: ChangesTarget::Commit,
                ..
            })
        )),
        "{sent:?}"
    );
    let mut m = loaded();
    m.update(model::Msg::MessageEdited("Fix it".into()));
    let (v, _rt) = view_with(m);
    let sent = press(&v, "Commit");
    assert!(
        matches!(
            sent.as_slice(),
            [Msg::Model(model::Msg::Panel {
                generation: 1,
                act: model::PanelAct::Op(mono_git::state::Op::Commit)
            })]
        ),
        "{sent:?}"
    );
}

#[test]
fn the_changes_label_counts_its_files_and_its_tools_send_their_acts() {
    let (v, _rt) = view_with(loaded());
    let width = 300.0;
    let mut sim = tab(&v, iced::Size::new(width, 700.0));
    let label = sim.find("CHANGES").unwrap().bounds();
    let count = sim.find("4").unwrap().bounds();
    assert!(label.x + label.width < count.x, "the count after the label");
    let tools = [
        Ui::ListBullets,
        Ui::GitDiff,
        Ui::ArrowCounterClockwise,
        Ui::Plus,
    ];
    let at: Vec<Rectangle> = tools
        .iter()
        .map(|g| sim.find(ph(*g).as_str()).unwrap().bounds())
        .collect();
    for w in at.windows(2) {
        assert!(w[0].x + w[0].width <= w[1].x, "in order: {at:?}");
        assert!((w[0].y - w[1].y).abs() < 0.5);
    }
    let mid = |r: Rectangle| r.y + r.height / 2.0;
    assert!((mid(at[0]) - mid(label)).abs() < 1.5, "on the label's row");
    let last = at[3];
    assert!(last.x + last.width <= width && last.x + last.width > width - L.chip() - 8.0);
    let sent = |g: Ui| press(&v, &ph(g));
    assert!(matches!(
        sent(Ui::ListBullets).as_slice(),
        [Msg::Model(model::Msg::ChangesLayout)]
    ));
    assert!(matches!(
        sent(Ui::GitDiff).as_slice(),
        [Msg::Model(model::Msg::Select(DiffKey::Changes))]
    ));
    for (g, want) in [
        (Ui::ArrowCounterClockwise, AllAct::Discard),
        (Ui::Plus, AllAct::Stage),
    ] {
        let got = sent(g);
        assert!(
            matches!(
                got.as_slice(),
                [Msg::Model(model::Msg::AllAct { generation: 1, act })] if *act == want
            ),
            "{g:?}: {got:?}"
        );
    }
    let sent = press(&v, "CHANGES");
    assert!(matches!(
        sent.as_slice(),
        [Msg::Model(model::Msg::Toggle(TreeId::Section(
            Group::Changes
        )))]
    ));
}

fn all_of(sim: &mut iced_test::Simulator<'_, Msg>, content: &str) -> Vec<Rectangle> {
    use iced_test::selector::{Candidate, Target};
    let mut out = Vec::new();
    let _ = sim.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content: t, bounds, ..
        } = c
            && t == content
        {
            out.push(bounds);
        }
        None::<Target>
    });
    out
}

fn press_at(v: &RepoView, p: iced::Point) -> Vec<Msg> {
    let mut sim = tab(v, iced::Size::new(300.0, 700.0));
    sim.point_at(p);
    sim.simulate(iced_test::simulator::click());
    sim.into_messages().collect()
}

fn centre(r: Rectangle) -> iced::Point {
    iced::Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn mid(r: Rectangle) -> f32 {
    r.y + r.height / 2.0
}

#[test]
fn rows_are_one_tree_with_folders_letters_and_checks_at_the_right() {
    let (v, _rt) = view_with(loaded());
    let width = 300.0;
    let mut sim = tab(&v, iced::Size::new(width, 700.0));
    let dir = sim.find("src").unwrap().bounds();
    let staged = sim.find("a.rs").unwrap().bounds();
    assert!(
        dir.y < staged.y && dir.x < staged.x,
        "a folder, then its files deeper"
    );
    assert!(sim.find("STAGED").is_err(), "one tree: no Staged label");
    let cell = width - crate::kit::row::PAD - MARK_GAP - L.meta() / 2.0;
    for (name, mark) in [
        ("letters.txt", "M".to_owned()),
        ("notes.txt", "U".to_owned()),
        ("a.rs", ph(Ui::Check)),
        ("new.rs", ph(Ui::Check)),
    ] {
        let row = sim.find(name).unwrap().bounds();
        let m = all_of(&mut sim, &mark)
            .into_iter()
            .find(|b| (mid(*b) - mid(row)).abs() < 2.0)
            .unwrap_or_else(|| panic!("{name}: no {mark}"));
        assert!((centre(m).x - cell).abs() < 1.0, "{name}: {m:?} vs {cell}");
    }
}

#[test]
fn a_list_has_changes_then_staged_and_the_tool_turns_to_tree() {
    let mut m = loaded();
    let snap = m.snapshot.clone().unwrap();
    let doc = model::tree_doc(&snap, &m.changes.collapsed, Layout::List);
    m.changes.changes_layout = Layout::List;
    m.update(model::Msg::Tree(1, std::sync::Arc::new(doc)));
    let (v, _rt) = view_with(m);
    let mut sim = tab(&v, iced::Size::new(300.0, 700.0));
    let changes = sim.find("CHANGES").unwrap().bounds();
    let staged = sim.find("STAGED").unwrap().bounds();
    assert!(changes.y < staged.y);
    assert!(sim.find(ph(Ui::TreeStructure).as_str()).is_ok());
    assert!(sim.find(ph(Ui::ListBullets).as_str()).is_err());
    let a = sim.find("a.rs").unwrap().bounds();
    assert!(a.y > staged.y, "a.rs is staged");
    let src = all_of(&mut sim, "src");
    assert_eq!(src.len(), 1, "new.rs names its rename instead");
    assert!(
        src.iter()
            .any(|s| (mid(*s) - mid(a)).abs() < 2.0 && s.x > a.x)
    );
    let letters = sim.find("letters.txt").unwrap().bounds();
    assert!(changes.y < letters.y && letters.y < staged.y);
}

#[test]
fn a_hovered_file_row_shows_discard_and_stage_before_its_letter() {
    let (mut v, _rt) = view_with(loaded());
    let size = iced::Size::new(300.0, 700.0);
    let back = ph(Ui::ArrowCounterClockwise);
    let mut sim = tab(&v, size);
    assert_eq!(all_of(&mut sim, &back).len(), 1, "only the label's at rest");
    drop(sim);
    v.pointer.changes_hover = Some((Section::Unstaged, "letters.txt".into()));
    let mut sim = tab(&v, size);
    let row = sim.find("letters.txt").unwrap().bounds();
    let on_row = |b: &Rectangle| (mid(*b) - mid(row)).abs() < 2.0;
    let discard = all_of(&mut sim, &back).into_iter().find(on_row).unwrap();
    let stage = all_of(&mut sim, &ph(Ui::Plus))
        .into_iter()
        .find(on_row)
        .unwrap();
    let letter = all_of(&mut sim, "M").into_iter().find(on_row).unwrap();
    assert!(row.x + row.width <= discard.x, "after the name");
    assert!(discard.x + discard.width <= stage.x, "Discard, then Stage");
    assert!(stage.x + stage.width <= letter.x, "both before the letter");
    let is = |msgs: &[Msg], want: FileAct| {
        msgs.iter().any(|m| {
            matches!(
                m,
                Msg::Model(model::Msg::FileAct { generation: 1, act, path, .. })
                    if *act == want && path == "letters.txt"
            )
        })
    };
    assert!(is(&press_at(&v, centre(discard)), FileAct::Discard));
    assert!(is(&press_at(&v, centre(stage)), FileAct::Stage));
    drop(sim);
    v.pointer.changes_hover = Some((Section::Staged, "src/a.rs".into()));
    let mut sim = tab(&v, size);
    let row = all_of(&mut sim, "a.rs")[0];
    let on_row = |b: &Rectangle| (mid(*b) - mid(row)).abs() < 2.0;
    let minus = all_of(&mut sim, &ph(Ui::Minus))
        .into_iter()
        .find(on_row)
        .unwrap();
    let discard = all_of(&mut sim, &back).into_iter().find(on_row).unwrap();
    let sent = press_at(&v, centre(minus));
    assert!(
        sent.iter().any(|m| matches!(
            m,
            Msg::Model(model::Msg::FileAct {
                act: FileAct::Unstage,
                ..
            })
        )),
        "{sent:?}"
    );
    let sent = press_at(&v, centre(discard));
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::FileAct { .. }))),
        "{sent:?}"
    );
}

#[test]
fn a_superseded_tree_is_drawn_and_acts_on_nothing() {
    let mut m = loaded();
    m.update(model::Msg::Changed(std::sync::Arc::new(
        (*model::fixtures::at(2)).clone(),
    )));
    let (mut old, _rt) = view_with(m);
    old.pointer.changes_hover = Some((Section::Unstaged, "letters.txt".into()));
    let mut sim = tab(&old, iced::Size::new(300.0, 700.0));
    sim.click("letters.txt").unwrap();
    sim.click("CHANGES").unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        !sent.iter().any(|m| matches!(m, Msg::Model(_))),
        "drawn, never acted on: {sent:?}"
    );
    let mut sim = tab(&old, iced::Size::new(300.0, 700.0));
    for b in all_of(&mut sim, &ph(Ui::Plus)) {
        let sent = press_at(&old, centre(b));
        assert!(!sent.iter().any(|m| matches!(m, Msg::Model(_))), "{sent:?}");
    }
}

#[test]
fn the_discard_question_answers_with_its_generation() {
    let mut m = loaded();
    m.update(model::Msg::FileAct {
        generation: 1,
        section: Section::Unstaged,
        path: "letters.txt".into(),
        act: FileAct::Discard,
    });
    let (v, _rt) = view_with(m);
    let mut sim = tab(&v, iced::Size::new(300.0, 700.0));
    let q = sim
        .find("Discard changes to letters.txt? This cannot be undone")
        .unwrap()
        .bounds();
    let label = sim.find("CHANGES").unwrap().bounds();
    assert!(q.y < label.y, "above the list");
    for (word, yes) in [("Discard", true), ("Cancel", false)] {
        let sent = press(&v, word);
        assert!(
            matches!(
                sent.as_slice(),
                [Msg::Model(model::Msg::ConfirmDiscard { generation: 1, yes: y })] if *y == yes
            ),
            "{word}: {sent:?}"
        );
    }
}

#[test]
fn a_panel_draws_its_first_step_forward_as_the_one_primary() {
    use mono_git::state::Op;
    let b = |op: Op| model::PanelButton {
        op,
        label: String::new(),
        blocked: None,
    };
    assert_eq!(
        panel::primary_of(&[b(Op::Checkout), b(Op::CreateBranchForTask)]),
        Some(0),
        "a detached HEAD offers two steps forward: one primary"
    );
    assert_eq!(
        panel::primary_of(&[b(Op::RebaseSkip), b(Op::RebaseContinue), b(Op::RebaseAbort)]),
        Some(1)
    );
    assert_eq!(panel::primary_of(&[b(Op::Commit)]), Some(0));
    assert_eq!(panel::primary_of(&[b(Op::MergeAbort)]), None);
    assert_eq!(panel::primary_of(&[]), None);
}

#[test]
fn an_unselected_conflicted_row_is_drawn_tinted() {
    let row = Row {
        id: TreeId::File {
            section: Section::Conflicted,
            path: "c.txt".into(),
            marker: "C",
            note: None,
        },
        label: "c.txt".into(),
        depth: 1,
        has_children: false,
        expanded: false,
    };
    let m = loaded();
    let doc = m.tree.get().unwrap().clone();
    let ctx = RowCtx {
        selected: false,
        live: true,
        hover: false,
        generation: 1,
        doc: &doc,
        m: &m,
    };
    let mut ui = crate::testing::simulator(tree_row(L, &row, ctx));
    assert!(ui.find("c.txt").is_ok());
    assert!(ui.snapshot(&L.iced_theme()).is_ok());
}

#[test]
fn a_refused_label_tool_takes_its_own_press_and_never_folds_the_list() {
    let (mut v, _rt) = view_with(loaded());
    let fx = v.model.update(model::Msg::AllAct {
        generation: 1,
        act: AllAct::Stage,
    });
    assert!(!fx.is_empty(), "the operation started");
    assert!(v.model.all_refusal(AllAct::Discard).is_some());
    let acts = |sent: Vec<Msg>| -> Vec<Msg> {
        sent.into_iter()
            .filter(|m| matches!(m, Msg::Model(_)))
            .collect()
    };
    for g in [Ui::ArrowCounterClockwise, Ui::Plus] {
        let got = acts(press(&v, &ph(g)));
        assert!(
            got.is_empty(),
            "{g:?}: a refused tool sends nothing, got {got:?}"
        );
    }
    let got = acts(press(&v, "CHANGES"));
    assert!(
        matches!(got.as_slice(), [Msg::Model(model::Msg::Toggle(_))]),
        "the label still folds: {got:?}"
    );
}

#[test]
fn a_refused_row_tool_takes_its_own_press_and_never_opens_the_row() {
    let (mut v, _rt) = view_with(loaded());
    let fx = v.model.update(model::Msg::AllAct {
        generation: 1,
        act: AllAct::Stage,
    });
    assert!(!fx.is_empty(), "the operation started");
    v.pointer.changes_hover = Some((Section::Unstaged, "letters.txt".into()));
    let size = iced::Size::new(300.0, 700.0);
    let mut sim = tab(&v, size);
    let row = sim.find("letters.txt").unwrap().bounds();
    let on_row = |b: &Rectangle| (mid(*b) - mid(row)).abs() < 2.0;
    let tools: Vec<Rectangle> = [Ui::ArrowCounterClockwise, Ui::Plus]
        .iter()
        .map(|g| all_of(&mut sim, &ph(*g)).into_iter().find(on_row).unwrap())
        .collect();
    drop(sim);
    let model_msgs = |sent: Vec<Msg>| -> Vec<Msg> {
        sent.into_iter()
            .filter(|m| matches!(m, Msg::Model(_)))
            .collect()
    };
    for t in tools {
        let got = model_msgs(press_at(&v, centre(t)));
        assert!(got.is_empty(), "a refused tool sends nothing, got {got:?}");
    }
    let got = model_msgs(press_at(&v, centre(row)));
    assert!(
        matches!(got.as_slice(), [Msg::Model(model::Msg::ChangesRow(_))]),
        "the name still opens the row: {got:?}"
    );
}
