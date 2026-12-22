use std::sync::Arc;

use crate::icons::ui::Ui;
use crate::testing::{ph, simulator};
use mono_core::domain::TaskId;
use mono_core::events::{Bus, Event};
use mono_git::state::HeadState;

use super::super::model::fixtures::{at, linear, on_feature, open_mr, remote, stash_doc};
use super::*;
use crate::pool::Pool;
use model::RowAct;

const L: Look = Look::DEFAULT;
const AT: Point = Point::new(150.0, 34.0);

fn view_with(model: model::RepoModel) -> (RepoView, tokio::runtime::Runtime) {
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

fn pop(m: &mut model::RepoModel, msg: PopMsg) {
    m.update(model::Msg::Pop(msg));
}

fn open() -> model::RepoModel {
    let mut m = on_feature(linear(Some(open_mr())));
    pop(&mut m, PopMsg::Toggle);
    pop(&mut m, PopMsg::Stashes(1, Ok(stash_doc())));
    m
}

fn raw(el: Element<'_, Msg>, label: &str) -> Vec<Msg> {
    let mut ui = simulator(el);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages().collect()
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<PopMsg> {
    raw(el, label)
        .into_iter()
        .filter_map(|m| match m {
            Msg::Model(model::Msg::Pop(p)) => Some(p),
            _ => None,
        })
        .collect()
}

fn layer(v: &RepoView) -> Element<'_, Msg> {
    v.branch_view(L, AT).unwrap()
}

fn has(el: Element<'_, Msg>, label: &str) -> bool {
    simulator(el).find(label).is_ok()
}

#[test]
fn nothing_is_drawn_until_the_popover_opens() {
    let (v, _rt) = view_with(on_feature(linear(None)));
    assert!(v.branch_view(L, AT).is_none() && v.branch_menu_view(L).is_none());
    let (v, _rt) = view_with(open());
    assert!(v.branch_view(L, AT).is_some());
    assert!(v.branch_menu_view(L).is_none(), "no row menu yet");
}

#[test]
fn the_branches_tab_lists_local_then_remote_rows_with_their_tags() {
    let (v, _rt) = view_with(open());
    let check = ph(Ui::Check);
    for label in [
        "Branches",
        "Stashes (2)",
        "Local branches",
        "Remote branches",
        "feat/x",
        check.as_str(),
        "ENG-1",
        "MR !12 open",
        "old",
        "orphan",
        "origin/feature/login",
        "origin/old",
        "on feat/x",
    ] {
        assert!(has(layer(&v), label), "{label}");
    }
    assert!(
        !has(layer(&v), "panel"),
        "on a branch there is no panel link"
    );
    let mut ui = simulator(layer(&v));
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
}

#[test]
fn the_default_branch_is_tagged_default_not_orphan() {
    let mut m = open();
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    let mut main = doc.cards[0].clone();
    main.name = "main".into();
    main.default = true;
    doc.cards.push(main);
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "default"));
    assert!(has(layer(&v), "main"));
}

#[test]
fn a_branch_a_session_holds_is_tagged_session_not_orphan() {
    let mut m = open();
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    for c in &mut doc.cards {
        c.binding = model::Binding::Session;
        c.name = format!("mc/{}", c.name.replace('/', "-"));
    }
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "mc/old"));
    assert!(has(layer(&v), SESSION_TAG));
    assert!(!has(layer(&v), "orphan"));
}

#[test]
fn a_press_sends_the_row_with_the_frame_generation() {
    let (v, _rt) = view_with(open());
    let sent = click(layer(&v), "old");
    let [
        PopMsg::Pick {
            generation,
            pick,
            at,
        },
    ] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(
        (*generation, pick, *at),
        (1, &Pick::Local("old".into()), None)
    );
    let sent = click(layer(&v), "origin/feature/login");
    let [
        PopMsg::Pick {
            generation: 1,
            pick,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(pick, &Pick::Remote("origin/feature/login".into()));
}

#[test]
fn rows_of_an_older_snapshot_pick_by_name_but_create_rows_are_dead() {
    let mut m = open();
    m.update(model::Msg::Changed(at(2)));
    let (v, _rt) = view_with(m);
    for (label, want) in [
        ("old", Pick::Local("old".into())),
        ("origin/old", Pick::Remote("origin/old".into())),
    ] {
        let sent = click(layer(&v), label);
        let [
            PopMsg::Pick {
                generation, pick, ..
            },
        ] = sent.as_slice()
        else {
            panic!("{label}: {sent:?}");
        };
        assert_eq!(
            (*generation, pick),
            (1, &want),
            "the drawn list's generation"
        );
    }
    let mut m = open();
    m.update(model::Msg::Changed(at(2)));
    pop(&mut m, PopMsg::Query("fresh".into()));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "Create orphan branch “fresh”"));
    assert!(click(layer(&v), "Create orphan branch “fresh”").is_empty());
}

#[test]
fn the_press_on_the_chip_opens_the_merge_request_not_the_branch() {
    let (v, _rt) = view_with(open());
    let sent = raw(layer(&v), "MR !12 open");
    let text = format!("{sent:?}");
    assert!(text.contains("OpenMr") && !text.contains("Pick"), "{text}");
}

#[test]
fn a_typed_new_name_offers_two_rows_that_carry_the_pointer() {
    let mut m = open();
    pop(&mut m, PopMsg::Query("fresh".into()));
    let (v, _rt) = view_with(m);
    let task = "Create branch “fresh” for a task…";
    let orphan = "Create orphan branch “fresh”";
    assert!(has(layer(&v), task) && has(layer(&v), orphan));
    assert!(!has(layer(&v), "feat/x"), "nothing else matches");
    let sent = click(layer(&v), task);
    let [
        PopMsg::Pick {
            generation: 1,
            pick,
            at,
        },
    ] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(pick, &Pick::CreateTask("fresh".into()));
    assert!(at.is_some(), "the task menu opens where it was pressed");
    let sent = click(layer(&v), orphan);
    let [PopMsg::Pick { pick, .. }] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(pick, &Pick::CreateOrphan("fresh".into()));
}

#[test]
fn a_query_with_no_branch_and_no_name_says_so() {
    let mut m = open();
    pop(&mut m, PopMsg::Query("a b".into()));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "no branches"));
    let mut m = open();
    m.branch_state.branches = model::Gen::default();
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "reading branches…"));
}

#[test]
fn the_tabs_switch() {
    let (v, _rt) = view_with(open());
    let sent = click(layer(&v), "Stashes (2)");
    assert!(
        matches!(sent.as_slice(), [PopMsg::Tab(PopTab::Stashes)]),
        "{sent:?}"
    );
    let sent = click(layer(&v), "Branches");
    assert!(
        matches!(sent.as_slice(), [PopMsg::Tab(PopTab::Branches)]),
        "{sent:?}"
    );
}

#[test]
fn off_a_branch_the_head_words_come_with_a_panel_link() {
    let mut m = open();
    let mut s = (*at(2)).clone();
    s.head = HeadState::Merging {
        into: "main".into(),
    };
    m.update(model::Msg::Changed(Arc::new(s)));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "merging into main"));
    let sent = raw(layer(&v), "panel");
    assert!(matches!(sent.as_slice(), [Msg::ShowPanel]), "{sent:?}");
}

fn on_stashes() -> model::RepoModel {
    let mut m = open();
    pop(&mut m, PopMsg::Tab(PopTab::Stashes));
    m
}

#[test]
fn the_stashes_tab_lists_rows_and_acts_with_oid_and_index() {
    let (v, _rt) = view_with(on_stashes());
    for label in [
        "On main: second",
        "On main: first",
        "3 h ago",
        "Apply",
        "Pop",
        "Drop",
    ] {
        assert!(has(layer(&v), label), "{label}");
    }
    let sent = click(layer(&v), "Apply");
    let [
        PopMsg::StashAct {
            generation: 1,
            index,
            oid,
            verb,
        },
    ] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(
        (*index, oid.as_str(), *verb),
        (0, "e".repeat(40).as_str(), StashVerb::Apply)
    );
    let sent = click(layer(&v), "On main: first");
    assert!(sent.is_empty(), "the message is not a button");
    let mut ui = simulator(layer(&v));
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
}

#[test]
fn drop_asks_for_a_second_press_in_the_row_itself() {
    let mut m = on_stashes();
    let oid = stash_doc().rows[0].oid.clone();
    let first = PopMsg::StashAct {
        generation: 1,
        index: 0,
        oid,
        verb: StashVerb::Drop,
    };
    pop(&mut m, first);
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "Confirm drop"));
    let sent = click(layer(&v), "Confirm drop");
    assert!(matches!(
        sent.as_slice(),
        [PopMsg::StashAct {
            verb: StashVerb::Drop,
            ..
        }]
    ));
}

#[test]
fn the_chevron_expands_a_row_and_shows_its_diffstat() {
    let (v, _rt) = view_with(on_stashes());
    let sent = click(layer(&v), &ph(Ui::CaretRight));
    assert!(matches!(sent.as_slice(), [PopMsg::StashOpen(o)] if *o == stash_doc().rows[0].oid));
    let oid = stash_doc().rows[1].oid.clone();
    let mut m = on_stashes();
    pop(&mut m, PopMsg::StashOpen(oid.clone()));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "reading…") && has(layer(&v), &ph(Ui::CaretDown)));
    let mut m = on_stashes();
    pop(&mut m, PopMsg::StashOpen(oid.clone()));
    pop(&mut m, PopMsg::Stat(oid, Ok(" a.txt | 2 +-".into())));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), " a.txt | 2 +-"));
}

#[test]
fn apply_is_dead_with_its_reason_off_a_branch_but_drop_stays() {
    let mut m = on_stashes();
    let mut s = (*at(2)).clone();
    s.head = HeadState::Detached {
        commit: "c0ffee1".into(),
    };
    m.update(model::Msg::Changed(Arc::new(s)));
    pop(&mut m, PopMsg::Stashes(2, Ok(stash_doc())));
    let (v, _rt) = view_with(m);
    assert!(click(layer(&v), "Apply").is_empty());
    assert!(click(layer(&v), "Pop").is_empty());
    assert!(!click(layer(&v), "Drop").is_empty());
}

#[test]
fn the_stash_header_pushes_only_when_it_may() {
    let (v, _rt) = view_with(on_stashes());
    assert!(has(layer(&v), "include untracked"));
    let sent = click(layer(&v), "Stash changes…");
    assert!(
        matches!(sent.as_slice(), [PopMsg::StashPush { generation: 1 }]),
        "{sent:?}"
    );
    let sent = click(layer(&v), "include untracked");
    assert!(
        matches!(sent.as_slice(), [PopMsg::StashUntracked(true)]),
        "{sent:?}"
    );
    let mut m = on_stashes();
    let mut s = (*at(2)).clone();
    s.unstaged.clear();
    s.staged.clear();
    s.untracked.clear();
    m.update(model::Msg::Changed(Arc::new(s)));
    let (v, _rt) = view_with(m);
    assert!(click(layer(&v), "Stash changes…").is_empty());
    assert!(has(layer(&v), "Stash: no changes to stash"));
}

#[test]
fn an_empty_or_unread_stash_list_says_so() {
    let mut m = on_stashes();
    pop(
        &mut m,
        PopMsg::Stashes(1, Ok(Arc::new(model::StashDoc::default()))),
    );
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "no stashes") && has(layer(&v), "Stashes (0)"));
    let mut m = on_feature(linear(None));
    pop(&mut m, PopMsg::Toggle);
    pop(&mut m, PopMsg::Tab(PopTab::Stashes));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "reading stashes…"));
}

#[test]
fn a_line_in_the_card_shows_the_refusal() {
    let mut m = open();
    m.update(model::Msg::Pop(PopMsg::Pick {
        generation: 0,
        pick: Pick::Local("gone".into()),
        at: None,
    }));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "state changed, refreshed"));
}

#[test]
fn the_branch_menu_draws_over_the_window_and_sends_its_act() {
    let mut m = open();
    pop(
        &mut m,
        PopMsg::RowMenu {
            generation: 1,
            name: "old".into(),
            remote: false,
            at: (60.0, 90.0),
        },
    );
    let (v, _rt) = view_with(m);
    for label in ["Attach to task…", "Delete", "Copy name"] {
        assert!(has(v.branch_menu_view(L).unwrap(), label), "{label}");
    }
    let sent = raw(v.branch_menu_view(L).unwrap(), "Copy name");
    assert!(
        matches!(
            sent.as_slice(),
            [Msg::Model(model::Msg::Pop(PopMsg::RowAct(RowAct::Copy)))]
        ),
        "{sent:?}"
    );
    let sent = raw(v.branch_menu_view(L).unwrap(), "Delete");
    assert!(matches!(
        sent.as_slice(),
        [Msg::Model(model::Msg::Pop(PopMsg::RowAct(RowAct::Delete)))]
    ));
}

#[test]
fn rows_carry_a_right_press_and_a_dots_cell_for_the_menu() {
    let (v, _rt) = view_with(open());
    let sent = click(layer(&v), &ph(Ui::DotsThree));
    let [
        PopMsg::RowMenu {
            generation: 1,
            name,
            remote: false,
            at: spot,
        },
    ] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(name, "feat/x");
    assert!(spot.0 >= 0.0 && spot.1 >= 0.0);
    let mut stale = open();
    stale.update(model::Msg::Changed(at(2)));
    let (v, _rt) = view_with(stale);
    assert!(
        !has(layer(&v), &ph(Ui::DotsThree)),
        "dead rows have no menu"
    );
}

#[test]
fn a_remote_row_menu_is_asked_for_a_remote() {
    let mut m = open();
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    doc.cards.clear();
    doc.remotes = vec![remote("origin/topic")];
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    let sent = click(layer(&v), &ph(Ui::DotsThree));
    assert!(
        matches!(sent.as_slice(), [PopMsg::RowMenu { remote: true, name, .. }] if name == "origin/topic"),
        "{sent:?}"
    );
}

#[test]
fn long_lists_scroll_and_report_which_list() {
    let mut m = open();
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    let card = doc.cards[0].clone();
    doc.cards = (0..60)
        .map(|i| model::Card {
            name: format!("b{i}"),
            ..card.clone()
        })
        .collect();
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    let seen = crate::testing::scroll(
        layer(&v),
        iced::Size::new(800.0, 600.0),
        iced::Point::new(300.0, 300.0),
    );
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Scrolled(List::Branches, _))),
        "{seen:?}"
    );
    let rows: Vec<model::StashRow> = (0..40)
        .map(|i| model::StashRow {
            index: i,
            oid: format!("{i:0>40}"),
            message: format!("On main: s{i}"),
            age: "1 h ago".into(),
        })
        .collect();
    let mut m = open();
    pop(
        &mut m,
        PopMsg::Stashes(1, Ok(Arc::new(model::StashDoc { rows }))),
    );
    pop(&mut m, PopMsg::Tab(PopTab::Stashes));
    let (v, _rt) = view_with(m);
    let seen = crate::testing::scroll(
        layer(&v),
        iced::Size::new(800.0, 600.0),
        iced::Point::new(300.0, 300.0),
    );
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Scrolled(List::Stashes, _))),
        "{seen:?}"
    );
}

#[test]
fn a_list_takes_its_rows_up_to_what_the_card_has_room_for() {
    let row = L.row2();
    assert!(
        (list_px(row, 2, 600.0, 100.0) - 2.0 * row).abs() < 0.5,
        "few rows: all"
    );
    let tall = list_px(row, 500, 600.0, 100.0);
    assert!((500.0 - row..=500.0).contains(&tall), "{tall}");
    assert!(
        (list_px(row, 500, 50.0, 100.0) - 3.0 * row).abs() < 0.5,
        "never under three"
    );
    assert!(list_px(row, 0, 600.0, 100.0).abs() < f32::EPSILON);
    let lines = [L.row2(), L.row_h(), L.row2()];
    let all: f32 = lines.iter().sum();
    assert!((sized_px(&lines, 600.0, 100.0, 30.0) - all).abs() < 0.5);
    assert!((sized_px(&lines, 150.0, 100.0, 30.0) - 50.0).abs() < 0.5);
    assert!((sized_px(&lines, 50.0, 100.0, 30.0) - 30.0).abs() < 0.5);
}

#[test]
fn a_stash_is_a_two_line_row_and_its_diffstat_list_rows() {
    let row = model::StashLine::Row(0);
    let note = model::StashLine::Note {
        text: "a.txt | 2".into(),
        error: false,
    };
    assert!((stash_height(L, &row) - L.row2()).abs() < f32::EPSILON);
    assert!((stash_height(L, &note) - L.row_h()).abs() < f32::EPSILON);
}

fn bounds(el: Element<'_, Msg>, label: &str) -> (iced::Rectangle, iced::Rectangle) {
    let size = iced::Size::new(1280.0, 800.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    let card = ui.find(iced::widget::Id::new(CARD_ID)).unwrap().bounds();
    let at = ui.find(label).unwrap().bounds();
    (card, at)
}

#[test]
fn the_card_hangs_at_its_anchor_with_pills_a_box_a_section_and_two_line_rows() {
    let (v, _rt) = view_with(open());
    let (card, pill) = bounds(layer(&v), "Branches");
    assert!(
        (card.x - AT.x).abs() < 0.5 && (card.y - AT.y).abs() < 0.5,
        "at the anchor: {card:?}"
    );
    assert!((card.width - WIDTH).abs() < 0.5, "{card:?}");
    assert!(card.height <= 800.0 * popover::MAX_SHARE + 0.5, "{card:?}");
    let pad = popover::PAD + kit::tabs::PAD;
    assert!(
        (pill.x - card.x - pad).abs() < 0.5,
        "a pill 8 px in: {pill:?}"
    );
    let (_, input) = bounds(layer(&v), "Switch or type to create a branch…");
    let (_, label) = bounds(layer(&v), "Local branches");
    let (_, current) = bounds(layer(&v), "feat/x");
    let (_, check) = bounds(layer(&v), &ph(Ui::Check));
    let (_, other) = bounds(layer(&v), "old");
    let order = [pill, input, label, current, other];
    assert!(
        order.windows(2).all(|w| w[0].y < w[1].y),
        "tabs, box, section, rows top-down: {order:?}"
    );
    let pitch = other.y - current.y;
    assert!((pitch - L.row2()).abs() < 1.0, "two-line rows: {pitch}");
    assert!(
        (check.y + check.height / 2.0 - (current.y + current.height / 2.0)).abs() < 1.0,
        "the check is on line one of the current branch"
    );
    assert!(check.x < current.x, "the check leads");
    let doc = open().branch_state.branches.get().unwrap().clone();
    let feat = doc.cards.iter().find(|c| c.current).unwrap();
    let meta = meta_line(&[&feat.age, &feat.tracking, &feat.subject]);
    let (_, line_two) = bounds(layer(&v), &meta);
    assert!(
        line_two.y > current.y && line_two.y < other.y,
        "{line_two:?}"
    );
    assert!((line_two.x - current.x).abs() < 0.5, "under the name");
    assert!(meta.contains(" • "), "{meta}");
}

#[test]
fn the_cursor_row_is_the_focused_one_and_the_rest_are_at_rest() {
    assert_eq!(row_state(true), RowState::Focused);
    assert_eq!(row_state(false), RowState::Rest);
}

fn git(dir: &std::path::Path, argv: &[&str]) -> String {
    let g = crate::testing::isolated_git(&dir.join("home"));
    let out = g
        .raw(&dir.join("repo"), argv, std::time::Duration::from_secs(30))
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn pump(v: &mut RepoView, start: impl FnOnce(&mut RepoView) -> iced::Task<Msg>) -> Vec<Msg> {
    let mut queue: std::collections::VecDeque<Msg> = crate::testing::drain(start(v)).into();
    let mut seen = Vec::new();
    while let Some(m) = queue.pop_front() {
        seen.push(m.clone());
        assert!(seen.len() < 500, "no quiet point: {:?}", seen.last());
        queue.extend(crate::testing::drain(v.update(m)));
    }
    seen
}

fn real(dir: &std::path::Path) -> (RepoView, tokio::runtime::Runtime, TaskId) {
    use mono_core::domain::{Repo, RepoMeta, Stage, Task, TaskSource};
    use mono_core::store::{Store, repos, tasks};
    git(dir, &["config", "user.name", "Acme Dev"]);
    git(dir, &["config", "user.email", "dev@example.com"]);
    git(
        dir,
        &["remote", "add", "origin", "https://example.com/acme/x.git"],
    );
    git(dir, &["update-ref", "refs/remotes/origin/topic", "main"]);
    git(
        dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/topic",
        ],
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let db = dir.join("m.db");
    let store = Store::open(&db).unwrap();
    let repo = Repo {
        id: mono_core::domain::RepoId::new(),
        path: dir.join("repo").canonicalize().unwrap(),
        name: "repo".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let task = Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "Rename the flag".into(),
        purpose: String::new(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(store.conn(), &task).unwrap();
    let mut v = RepoView::new(
        repo.id,
        "repo".into(),
        dir.join("repo"),
        Some(db),
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    pump(&mut v, |v| v.boot());
    (v, rt, task.id)
}

fn pop_in(v: &mut RepoView, msg: PopMsg) {
    let mut rx = v.bus.subscribe();
    pump(v, |v| v.apply(model::Msg::Pop(msg)));
    let events: Vec<Event> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    for e in events {
        pump(v, |v| v.on_bus(&e));
    }
}

fn press(v: &RepoView, pick: Pick) -> PopMsg {
    PopMsg::Pick {
        generation: v.model.latest(),
        pick,
        at: None,
    }
}

#[test]
fn the_pool_reads_remote_branches_without_the_head_pointer() {
    let dir = crate::testing::temp_repo();
    let (v, _rt, _) = real(dir.path());
    let doc = v.model.branch_state.branches.get().unwrap().clone();
    let names: Vec<&str> = doc.remotes.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["origin/topic"]);
    assert_eq!(doc.remotes[0].local, "topic");
    assert_eq!(doc.remotes[0].subject, "base");
}

#[test]
fn switching_and_checking_out_a_remote_branch_run_for_real() {
    let dir = crate::testing::temp_repo();
    let work = dir.path();
    git(work, &["stash", "push", "-q", "--include-untracked"]);
    let (mut v, _rt, _) = real(work);
    pop_in(&mut v, PopMsg::Toggle);
    let before = v.model.latest();
    let msg = press(&v, Pick::Local("feat".into()));
    pop_in(&mut v, msg);
    assert_eq!(git(work, &["branch", "--show-current"]), "feat");
    assert!(
        v.model.branch_state.popover().is_none(),
        "a switch closes the card"
    );
    assert!(v.model.latest() > before, "the new snapshot arrived");
    pop_in(&mut v, PopMsg::Toggle);
    let msg = press(&v, Pick::Remote("origin/topic".into()));
    pop_in(&mut v, msg);
    assert_eq!(git(work, &["branch", "--show-current"]), "topic");
    assert_eq!(git(work, &["config", "branch.topic.remote"]), "origin");
    assert!(v.model.branch_state.popover().is_none());
}

#[test]
fn a_new_orphan_and_a_new_branch_for_a_task_run_for_real() {
    let dir = crate::testing::temp_repo();
    let work = dir.path();
    git(work, &["stash", "push", "-q", "--include-untracked"]);
    let (mut v, _rt, task) = real(work);
    pop_in(&mut v, PopMsg::Toggle);
    let msg = press(&v, Pick::CreateOrphan("loose".into()));
    pop_in(&mut v, msg);
    assert_eq!(git(work, &["branch", "--show-current"]), "loose");
    let doc = v.model.branch_state.branches.get().unwrap().clone();
    let card = doc.cards.iter().find(|c| c.name == "loose");
    assert!(
        card.is_some_and(|c| c.binding == model::Binding::Orphan),
        "{:?}",
        doc.cards
    );
    pop_in(&mut v, PopMsg::Toggle);
    let msg = press(&v, Pick::CreateTask("owned".into()));
    pop_in(&mut v, msg);
    assert!(v.model.branch_state.attach_menu().is_some());
    let pick = model::Msg::AttachPick(model::AttachChoice::Task(task));
    pump(&mut v, |v| v.apply(pick));
    assert_eq!(git(work, &["branch", "--show-current"]), "owned");
    assert!(v.model.branch_state.popover().is_none());
    let doc = v.model.branch_state.branches.get().unwrap().clone();
    let card = doc.cards.iter().find(|c| c.name == "owned").unwrap();
    assert!(
        matches!(&card.binding, model::Binding::Task { title, .. } if title == "Rename the flag"),
        "{:?}",
        card.binding
    );
}

#[test]
fn a_dirty_work_tree_that_blocks_a_switch_keeps_the_card_with_gits_words() {
    let dir = crate::testing::temp_repo();
    let work = dir.path();
    git(work, &["branch", "other"]);
    crate::testing::put(work.join("repo/a.txt"), "main\n");
    git(work, &["commit", "-q", "-am", "main side"]);
    git(work, &["switch", "-q", "other"]);
    crate::testing::put(work.join("repo/a.txt"), "other\n");
    git(work, &["commit", "-q", "-am", "other side"]);
    crate::testing::put(work.join("repo/a.txt"), "dirty\n");
    let (mut v, _rt, _) = real(work);
    pop_in(&mut v, PopMsg::Toggle);
    let msg = press(&v, Pick::Local("main".into()));
    pop_in(&mut v, msg);
    assert!(v.model.branch_state.popover().is_some(), "the card stays");
    let line = v
        .model
        .branch_state
        .popover()
        .unwrap()
        .notice
        .clone()
        .unwrap()
        .text;
    assert!(line.starts_with("SwitchBranch failed: exit "), "{line}");
    assert_eq!(v.model.errors.len(), 1);
    assert_eq!(git(work, &["branch", "--show-current"]), "other");
}

#[test]
fn a_merged_branch_is_deleted_from_its_menu() {
    let dir = crate::testing::temp_repo();
    let work = dir.path();
    let (mut v, _rt, _) = real(work);
    pop_in(&mut v, PopMsg::Toggle);
    let ask = PopMsg::RowMenu {
        generation: v.model.latest(),
        name: "feat".into(),
        remote: false,
        at: (1.0, 1.0),
    };
    pop_in(&mut v, ask);
    pop_in(&mut v, PopMsg::RowAct(RowAct::Delete));
    assert!(!git(work, &["branch", "--list"]).contains("feat"));
}

#[test]
fn stashing_through_the_card_runs_for_real_and_a_conflicting_pop_keeps_it_open() {
    let dir = crate::testing::temp_repo();
    let work = dir.path();
    let (mut v, _rt, _) = real(work);
    pop_in(&mut v, PopMsg::Toggle);
    pop_in(&mut v, PopMsg::Tab(PopTab::Stashes));
    pop_in(&mut v, PopMsg::StashMessage("wip: flag".into()));
    let generation = v.model.latest();
    pop_in(&mut v, PopMsg::StashPush { generation });
    assert!(git(work, &["stash", "list"]).contains("wip: flag"));
    assert_eq!(v.model.branch_state.stashes().unwrap().rows.len(), 1);
    assert!(v.model.branch_state.popover().unwrap().message.is_empty());
    let oid = v.model.branch_state.stashes().unwrap().rows[0].oid.clone();
    pop_in(&mut v, PopMsg::StashOpen(oid.clone()));
    let lines = v.model.branch_state.stash_lines();
    let stat = |l: &model::StashLine| matches!(l, model::StashLine::Note { text, .. } if text.contains("a.txt"));
    assert!(lines.iter().any(stat), "{lines:?}");
    crate::testing::put(work.join("repo/a.txt"), "main\n");
    git(work, &["commit", "-q", "-am", "main side"]);
    let act = PopMsg::StashAct {
        generation: v.model.latest(),
        index: 0,
        oid,
        verb: StashVerb::Pop,
    };
    pop_in(&mut v, act);
    let line = v
        .model
        .branch_state
        .popover()
        .unwrap()
        .notice
        .clone()
        .unwrap()
        .text;
    assert!(line.contains("conflict"), "{line}");
    assert_eq!(v.model.branch_state.stashes().unwrap().rows.len(), 1);
    assert!(v.model.branch_state.popover().is_some());
}

#[test]
fn rows_built_for_other_cards_draw_as_blank_lines_instead_of_failing() {
    let mut m = open();
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    doc.cards.truncate(1);
    doc.remotes.clear();
    m.branch_state.branches = model::Gen::default();
    m.branch_state.branches.offer(1, 1, Arc::new(doc));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "Local branches") && has(layer(&v), "Remote branches"));
    assert!(!has(layer(&v), "origin/old"));
    let mut ui = simulator(layer(&v));
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
}

#[test]
fn a_merged_branch_is_tagged_but_not_the_current_or_default_one() {
    let (v, _rt) = view_with(open());
    assert!(has(layer(&v), "merged"), "old is merged into main");
    let mut m = open();
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    for c in &mut doc.cards {
        c.merged = true;
        c.default = c.name == "old";
    }
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    assert!(
        !has(layer(&v), "merged"),
        "the current and the default are not"
    );
}

#[test]
fn an_unread_remote_list_is_a_line_while_the_local_rows_stay() {
    let mut m = open();
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    doc.remotes.clear();
    doc.remote_error = Some("remote branches not read: boom".into());
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    assert!(has(layer(&v), "remote branches not read: boom"));
    assert!(has(layer(&v), "old") && has(layer(&v), "feat/x"));
    assert!(!has(layer(&v), "Remote branches"));
}

fn typed(el: Element<'_, Msg>, hint: &str, text: &str) -> Vec<PopMsg> {
    let mut ui = simulator(el);
    ui.click(hint).unwrap();
    ui.typewrite(text);
    ui.into_messages()
        .filter_map(|m| match m {
            Msg::Model(model::Msg::Pop(p)) => Some(p),
            _ => None,
        })
        .collect()
}

#[test]
fn the_boxes_and_the_untracked_toggle_send_what_is_typed() {
    let (v, _rt) = view_with(open());
    let sent = typed(layer(&v), "Switch or type to create a branch…", "n");
    assert!(
        matches!(sent.as_slice(), [PopMsg::Query(q)] if q == "n"),
        "{sent:?}"
    );
    let (v, _rt) = view_with(on_stashes());
    let sent = typed(layer(&v), "Stash message (optional)", "m");
    assert!(
        matches!(sent.as_slice(), [PopMsg::StashMessage(t)] if t == "m"),
        "{sent:?}"
    );
    let sent = click(layer(&v), "include untracked");
    assert!(
        matches!(sent.as_slice(), [PopMsg::StashUntracked(_)]),
        "{sent:?}"
    );
}

#[test]
fn the_hover_card_shows_the_subject_over_the_facts_and_draws() {
    let l = Look::DEFAULT;
    let mut ui =
        crate::testing::simulator(detail(l, "Fix the login", "2 d ago · up to date".into()));
    assert!(ui.find("Fix the login").is_ok());
    assert!(ui.find("2 d ago · up to date").is_ok());
    assert!(ui.snapshot(&l.iced_theme()).is_ok());
}

#[test]
fn a_switch_moves_the_chip_the_log_and_the_explorer_with_it() {
    let dir = crate::testing::temp_repo();
    let work = dir.path();
    git(work, &["stash", "push", "-q", "--include-untracked"]);
    git(work, &["switch", "-q", "feat"]);
    crate::testing::put(work.join("repo/only-feat.txt"), "f\n");
    git(work, &["add", "-A"]);
    git(work, &["commit", "-q", "-m", "feat only"]);
    git(work, &["switch", "-q", "main"]);
    let (mut v, _rt, _) = real(work);
    let tip = |v: &RepoView| v.model.log.get().map(|l| l.commits[0].subject.clone());
    let shown = |v: &RepoView| {
        let doc = v.model.explorer.doc.get();
        doc.map(|d| d.row("only-feat.txt").is_some())
    };
    assert_eq!(v.model.branch_chip().as_deref(), Some("main"));
    assert_eq!(tip(&v).as_deref(), Some("base"));
    assert_eq!(shown(&v), Some(false));
    pop_in(&mut v, PopMsg::Toggle);
    let msg = press(&v, Pick::Local("feat".into()));
    pop_in(&mut v, msg);
    assert_eq!(git(work, &["branch", "--show-current"]), "feat");
    assert_eq!(v.model.branch_chip().as_deref(), Some("feat"));
    assert_eq!(tip(&v).as_deref(), Some("feat only"));
    assert_eq!(
        shown(&v),
        Some(true),
        "the Explorer lists the branch's files"
    );
}

#[test]
fn a_switch_keeps_editor_tabs_reloads_clean_ones_and_marks_dirty_ones() {
    let dir = crate::testing::temp_repo();
    let work = dir.path();
    git(work, &["stash", "push", "-q", "--include-untracked"]);
    git(work, &["switch", "-q", "feat"]);
    crate::testing::put(work.join("repo/a.txt"), "feat a\n");
    crate::testing::put(work.join("repo/README.md"), "# feat\n");
    git(work, &["commit", "-q", "-am", "feat edits"]);
    git(work, &["switch", "-q", "main"]);
    let (mut v, _rt, _) = real(work);
    for rel in ["a.txt", "README.md"] {
        pump(&mut v, |v| v.apply(model::Msg::OpenAt(rel.into(), 1)));
    }
    let text = |v: &RepoView, rel: &str| {
        let m = v.model.editors.model(rel);
        m.map(|m| m.doc().text().to_string())
    };
    assert_eq!(text(&v, "a.txt").as_deref(), Some("one\ntwo\nthree\n"));
    let typed = model::Msg::Edit {
        group: 0,
        rel: "README.md".into(),
        input: model::EditorInput {
            input: model::Input::Command(mono_core::editor::Command::Type("x".into())),
            rows: 10,
            cols: 40,
        },
    };
    pump(&mut v, |v| v.apply(typed));
    let dirty = |v: &RepoView| {
        v.model
            .editors
            .model("README.md")
            .map(mono_core::editor::EditorModel::is_dirty)
    };
    assert_eq!(dirty(&v), Some(true));
    pop_in(&mut v, PopMsg::Toggle);
    let msg = press(&v, Pick::Local("feat".into()));
    pop_in(&mut v, msg);
    assert_eq!(git(work, &["branch", "--show-current"]), "feat");
    for rel in ["a.txt", "README.md"] {
        let tab = crate::tabs::Tab::File(rel.into());
        assert!(v.model.tabs.shows(&tab), "{rel} stays open");
    }
    assert_eq!(text(&v, "a.txt").as_deref(), Some("feat a\n"), "reloaded");
    let readme = v.model.editors.model("README.md").unwrap();
    assert!(readme.is_dirty(), "the edit is kept");
    assert_eq!(readme.external(), mono_core::editor::External::Changed);
}
