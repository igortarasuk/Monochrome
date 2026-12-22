#![allow(clippy::float_cmp, reason = "the widths compared are exact")]

use std::sync::Arc;

use crate::testing::{ph, simulator};
use mono_core::domain::RepoId;
use mono_core::events::Bus;

use super::super::log::{Chip, ChipKind};
use super::super::model::fixtures::{detail_as, linear, loaded, log_doc, on_feature, open_mr};
use super::super::model::{ErrorCard, HistoryAct, RepoModel};
use super::*;
use crate::pool::Pool;
use crate::tabs::Tab;

const L: Look = Look::DEFAULT;

fn view_with(model: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        RepoId::new(),
        "acme".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = model;
    (v, rt)
}

fn shown(row: usize) -> RepoModel {
    let mut m = loaded();
    let id = log_doc().commits[row].id.clone();
    m.update(model::Msg::History(HistoryMsg::Open { head: false }));
    m.update(model::Msg::History(HistoryMsg::Select(id.clone())));
    let read = HistoryMsg::Detail(id.clone(), Ok(detail_as(&id)));
    m.update(model::Msg::History(read));
    m
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<HistoryMsg> {
    let mut ui = simulator(el);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages()
        .filter_map(|m| match m {
            Msg::Model(model::Msg::History(h)) => Some(h),
            _ => None,
        })
        .collect()
}

fn chip(text: &str, kind: ChipKind) -> Chip {
    Chip {
        text: text.into(),
        kind,
        default: false,
    }
}

#[test]
fn columns_take_their_base_widths_and_give_way_in_order() {
    let wide = columns(L, 1200.0, 4);
    assert_eq!(
        wide.graph,
        (4.0 * LANE_W + 2.0 * CELL_PAD).max(graph_floor(L)),
        "the lanes' need, the head whole"
    );
    assert_eq!(
        (wide.date, wide.author, wide.commit),
        (Some(DATE_W), Some(AUTHOR_W), COMMIT_W)
    );
    let sum = wide.graph + wide.desc + DATE_W + AUTHOR_W + COMMIT_W;
    assert!((sum - 1200.0).abs() < 0.01, "the row fills the table");
    assert_eq!(columns(L, 2000.0, 40).graph, GRAPH_W, "the base caps it");
    let mid = columns(L, 560.0, 4);
    assert_eq!(
        (mid.author, mid.date.is_some()),
        (None, true),
        "Author goes first"
    );
    let narrow = columns(L, 330.0, 4);
    assert_eq!((narrow.author, narrow.date), (None, None));
    assert!(narrow.desc >= DESC_MIN);
    let tiny = columns(L, 200.0, 20);
    assert!(
        (tiny.graph - graph_floor(L)).abs() < 0.01,
        "the graph keeps its floor"
    );
    for l in [L, Look { ui: 16.0, ..L }] {
        let floor = graph_floor(l);
        assert!(floor >= 3.0 * LANE_W, "three lanes");
        assert!(
            floor >= kit::section::label_width(l, "Graph") + 2.0 * CELL_PAD,
            "its head is never cut: {floor}"
        );
    }
    assert!(tiny.desc >= 0.0);
    let big = Look { ui: 16.0, ..L };
    assert!(
        columns(big, 1200.0, 4).commit > COMMIT_W,
        "widths follow the font"
    );
    assert_eq!(scaled(big, 13.0), 16.0);
    assert!(detail_width(big) > detail_width(L));
}

#[test]
fn chips_say_head_remote_tag_and_branch_in_their_tokens() {
    let rows = [
        (
            chip("main", ChipKind::Branch { head: true }),
            "HEAD → main",
            theme::COMMIT,
        ),
        (chip("HEAD", ChipKind::Head), "HEAD", theme::COMMIT),
        (
            chip("origin/main", ChipKind::Remote),
            "☁ origin/main",
            theme::TEXT_MUTED,
        ),
        (chip("v1.0", ChipKind::Tag), "v1.0", theme::TAG),
        (
            chip("feat/x", ChipKind::Branch { head: false }),
            "feat/x",
            theme::LANES[2],
        ),
    ];
    for (c, label, tone) in rows {
        assert_eq!(chip_label(&c), label);
        assert_eq!(
            chip_tone(Look::DEFAULT, &c, theme::LANES[2]),
            tone,
            "{label}"
        );
    }
}

#[test]
fn the_first_chip_is_cut_to_its_room_and_the_rest_counted() {
    let eight = |s: &str| f32::from(u16::try_from(s.chars().count()).unwrap()) * 8.0;
    let labels = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(fit_chips(&[], 100.0, &eight), (None, None));
    let one = labels(&["HEAD → main"]);
    assert_eq!(
        fit_chips(&one, 200.0, &eight),
        (Some("HEAD → main".into()), None)
    );
    assert_eq!(fit_chips(&one, 48.0, &eight), (Some("HEAD …".into()), None));
    let three = labels(&["HEAD → main", "origin/main", "v1"]);
    let (first, more) = fit_chips(&three, 200.0, &eight);
    assert_eq!(
        (first.as_deref(), more.as_deref()),
        (Some("HEAD → main"), Some("+2"))
    );
    let (first, _) = fit_chips(&three, 60.0, &eight);
    assert_eq!(first.as_deref(), Some("HEAD…"), "the count keeps its room");
}

#[test]
fn the_page_draws_the_header_rows_and_the_detail_of_the_selection() {
    let (v, _rt) = view_with(shown(2));
    let mut ui = simulator(v.history_tab(L));
    for t in [
        "Graph",
        "Description",
        "Commit",
        "6430e07",
        "main tip",
        "Alice Example",
        "Message",
        "3 Changed Files",
        "+4",
        "−2",
        "docs",
        "guide.md",
        "notes.txt",
    ] {
        assert!(ui.find(t).is_ok(), "{t}");
    }
    assert!(
        ui.find("- main prints it now").is_err(),
        "the body is one text"
    );
    for icon in [
        Ui::ArrowSquareOut,
        Ui::Copy,
        Ui::CaretRight,
        Ui::X,
        Ui::TextAa,
    ] {
        assert!(ui.find(ph(icon).as_str()).is_ok(), "{icon:?}");
    }
    for word in ["Open diff", "Copy", "Aa", "×", "›", "‹"] {
        assert!(ui.find(word).is_err(), "{word} is a glyph now");
    }
}

#[test]
fn the_header_labels_sit_over_their_columns_and_the_rows_are_list_rows() {
    let (v, _rt) = view_with(shown(2));
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1400.0, 600.0),
        v.history_tab(L),
    );
    let at = |ui: &mut iced_test::Simulator<'_, Msg>, t: &str| ui.find(t).unwrap().bounds();
    let field = at(&mut ui, "Search commits…");
    let head = at(&mut ui, "Commit");
    assert!(field.y + field.height <= head.y, "the toolbar is on top");
    let id = at(&mut ui, "6430e07");
    assert!(
        (head.x - id.x).abs() < 0.5,
        "Commit over the ids: {head:?} {id:?}"
    );
    let desc = at(&mut ui, "Description");
    let subject = at(&mut ui, "main tip");
    assert!(desc.x <= subject.x + 0.5, "{desc:?} {subject:?}");
    let ids: Vec<_> = ["6430e07", "0b881d7", "027cf72"]
        .iter()
        .map(|t| at(&mut ui, t))
        .collect();
    for w in ids.windows(2) {
        assert!(
            (w[1].y - w[0].y - L.row_h()).abs() < 0.5,
            "a list row's pitch"
        );
    }
    assert!(
        id.x >= BAR + BAR_PAD + CELL_PAD - 0.5,
        "inside the row's padding"
    );
    let message = at(&mut ui, "Message");
    let pane_x = 1400.0 - detail_width(L);
    assert!(
        (message.x - pane_x - kit::section::PAD).abs() < 0.5,
        "{message:?}"
    );
    let x = at(&mut ui, ph(Ui::X).as_str());
    assert!(x.x + x.width <= 1400.0 - HEAD_PAD, "{x:?}");
}

#[test]
fn presses_in_the_pane_open_the_commit_a_file_copy_fold_and_close() {
    let (v, _rt) = view_with(shown(2));
    let id = log_doc().commits[2].id.clone();
    let open = click(v.history_tab(L), &ph(Ui::ArrowSquareOut));
    assert!(matches!(open.as_slice(), [HistoryMsg::OpenDiff { generation: 1, id: x }] if *x == id));
    let file = click(v.history_tab(L), "guide.md");
    assert!(matches!(
        file.as_slice(),
        [HistoryMsg::OpenFile { generation: 1, path, .. }] if path == "docs/guide.md"
    ));
    let copy = click(v.history_tab(L), &ph(Ui::Copy));
    assert!(matches!(copy.as_slice(), [HistoryMsg::Copy(x)] if *x == id));
    assert!(matches!(
        click(v.history_tab(L), &ph(Ui::X)).as_slice(),
        [HistoryMsg::Close]
    ));
    assert!(matches!(
        click(v.history_tab(L), &ph(Ui::CaretRight)).as_slice(),
        [HistoryMsg::Fold]
    ));
    let mut m = shown(2);
    m.update(model::Msg::History(HistoryMsg::Fold));
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.history_tab(L));
    assert!(
        ui.find(ph(Ui::CaretLeft).as_str()).is_ok() && ui.find("Message").is_err(),
        "folded"
    );
    assert!(matches!(
        click(v.history_tab(L), &ph(Ui::CaretLeft)).as_slice(),
        [HistoryMsg::Fold]
    ));
}

#[test]
fn a_row_press_selects_and_a_double_press_opens_its_diff() {
    let (v, _rt) = view_with(shown(2));
    let id = log_doc().commits[1].id.clone();
    let sent = click(v.history_tab(L), "main tip");
    assert!(matches!(sent.as_slice(), [HistoryMsg::Select(x)] if *x == id));
    let mut ui = simulator(v.history_tab(L));
    ui.click("main tip").unwrap();
    ui.click("main tip").unwrap();
    let opened = ui.into_messages().any(|m| {
        matches!(m, Msg::Model(model::Msg::History(HistoryMsg::OpenDiff { ref id, .. })) if *id == log_doc().commits[1].id)
    });
    assert!(opened, "a double press opens the diff");
}

#[test]
fn a_right_press_on_a_row_asks_for_its_menu_and_the_menu_picks() {
    let (mut v, _rt) = view_with(shown(2));
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1000.0, 600.0),
        v.history_tab(L),
    );
    let found = ui.find("main tip").unwrap();
    let at = iced_test::selector::Bounded::visible_bounds(&found)
        .unwrap()
        .center();
    ui.point_at(at);
    let right = iced::mouse::Event::ButtonPressed(iced::mouse::Button::Right);
    let _ = ui.simulate([iced::Event::Mouse(right)]);
    let asked: Vec<Msg> = ui.into_messages().collect();
    let menu = asked.iter().find_map(|m| match m {
        Msg::Model(model::Msg::History(HistoryMsg::Menu { generation, id, .. })) => {
            Some((*generation, id.clone()))
        }
        _ => None,
    });
    assert_eq!(
        menu,
        Some((1, log_doc().commits[1].id.clone())),
        "{asked:?}"
    );
    for m in asked {
        let _ = v.update(m);
    }
    let layer = v.history_menu_view(L).expect("the menu is open");
    let mut ui = simulator(layer);
    assert!(ui.find("Checkout").is_ok() && ui.find("Cherry-pick").is_ok());
    ui.click("Copy id").unwrap();
    let picked = ui.into_messages().any(|m| {
        matches!(
            m,
            Msg::Model(model::Msg::History(HistoryMsg::Pick(HistoryAct::CopyId)))
        )
    });
    assert!(picked);
    let (closed, _rt2) = view_with(loaded());
    assert!(closed.history_menu_view(L).is_none());
}

#[test]
fn the_search_bar_sends_the_query_the_case_and_the_steps() {
    let (v, _rt) = view_with(shown(2));
    let mut ui = simulator(v.history_tab(L));
    assert!(
        ui.find(ph(Ui::CaretUp).as_str()).is_err() && ui.find("0/").is_err(),
        "no count and no steps without a query"
    );
    ui.click("Search commits…").unwrap();
    ui.typewrite("work");
    let typed = ui
        .into_messages()
        .any(|m| matches!(m, Msg::Model(model::Msg::History(HistoryMsg::Query(_)))));
    assert!(typed);
    assert!(matches!(
        click(v.history_tab(L), &ph(Ui::TextAa)).as_slice(),
        [HistoryMsg::Case]
    ));
    let mut m = shown(2);
    m.update(model::Msg::History(HistoryMsg::Query("main work".into())));
    m.update(model::Msg::History(HistoryMsg::Case));
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.history_tab(L));
    assert!(ui.find("0/10").is_ok());
    assert!(ui.find("main tip").is_err(), "only matches are rows");
    assert!(ui.find("main work 10").is_ok());
    let back = click(v.history_tab(L), &ph(Ui::CaretUp));
    assert!(matches!(back.as_slice(), [HistoryMsg::Step { back: true }]));
    let on = click(v.history_tab(L), &ph(Ui::CaretDown));
    assert!(matches!(on.as_slice(), [HistoryMsg::Step { back: false }]));
    let mut m = shown(2);
    m.update(model::Msg::History(HistoryMsg::Query(
        "nothing like it".into(),
    )));
    let (v, _rt) = view_with(m);
    assert!(
        simulator(v.history_tab(L))
            .find("no commit matches")
            .is_ok()
    );
}

#[test]
fn empty_failed_and_reading_states_say_so() {
    let (v, _rt) = view_with(RepoModel::default());
    assert!(simulator(v.history_tab(L)).find("reading log…").is_ok());
    let mut failed = RepoModel::default();
    failed.update(model::Msg::OpenFailed(ErrorCard::plain("x", "y")));
    let (v, _rt) = view_with(failed);
    assert!(simulator(v.history_tab(L)).find("no repository").is_ok());
    let mut m = loaded();
    let id = log_doc().commits[3].id.clone();
    m.update(model::Msg::History(HistoryMsg::Select(id.clone())));
    let (v, _rt) = view_with(m);
    assert!(
        simulator(v.history_tab(L))
            .find("reading the commit…")
            .is_ok()
    );
    let mut m = loaded();
    m.update(model::Msg::History(HistoryMsg::Select(id.clone())));
    let card = ErrorCard::plain("Cannot read the commit", "bad object");
    m.update(model::Msg::History(HistoryMsg::Detail(id, Err(card))));
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.history_tab(L));
    assert!(ui.find("Cannot read the commit: bad object").is_ok());
}

#[test]
fn each_scope_chip_sends_its_scope() {
    let (v, _rt) = view_with(loaded());
    for (label, scope) in super::SCOPES {
        let mut ui = simulator(v.history_tab(L));
        ui.click(label).unwrap();
        let sent = ui.into_messages().any(
            |m| matches!(m, Msg::Model(model::Msg::History(HistoryMsg::Scope(s))) if s == scope),
        );
        assert!(sent, "{label}");
    }
}

#[test]
fn a_branch_with_a_merge_request_shows_its_chip_on_the_row() {
    let mut m = on_feature(linear(Some(open_mr())));
    let mut log = (*log_doc()).clone();
    log.refs[1].insert(0, chip("feat/x", ChipKind::Branch { head: false }));
    m.update(model::Msg::Log(1, Ok(Arc::new(log))));
    m.update(model::Msg::History(HistoryMsg::Open { head: false }));
    let (v, _rt) = view_with(m);
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1400.0, 600.0),
        v.history_tab(L),
    );
    assert!(ui.find("MR !12 open").is_ok());
    ui.click("MR !12 open").unwrap();
    let opened = ui
        .into_messages()
        .any(|m| matches!(m, Msg::Model(model::Msg::OpenMr { generation: 1, .. })));
    assert!(opened);
}

#[test]
fn the_file_tree_and_the_table_report_their_scroll_and_hover_is_kept() {
    let mut m = shown(2);
    let id = m.history.selected.clone().unwrap();
    let mut doc = (*detail_as(&id)).clone();
    let file = doc.detail.files[2].clone();
    for n in 0..80 {
        let mut f = file.clone();
        f.path = format!("src/f{n:02}.rs");
        doc.detail.files.push(f);
    }
    let doc = model::detail_doc(doc.detail);
    m.update(model::Msg::History(HistoryMsg::Detail(
        id,
        Ok(Arc::new(doc)),
    )));
    let (mut v, _rt) = view_with(m);
    let mut seen = Vec::new();
    for at in [
        iced::Point::new(150.0, 300.0),
        iced::Point::new(900.0, 560.0),
    ] {
        seen.extend(crate::testing::scroll(
            v.history_tab(L),
            iced::Size::new(1000.0, 600.0),
            at,
        ));
    }
    let lists: Vec<String> = seen
        .iter()
        .filter_map(|m| match m {
            Msg::Scrolled(l, _) => Some(format!("{l:?}")),
            _ => None,
        })
        .collect();
    assert!(lists.contains(&"History".to_owned()), "{lists:?}");
    assert!(lists.contains(&"HistoryFiles".to_owned()), "{lists:?}");
    let hovered = log_doc().commits[4].id.clone();
    let _ = v.update(Msg::HistoryHover(hovered.clone(), true));
    assert_eq!(v.pointer.history_hover.as_deref(), Some(hovered.as_str()));
    let mut ui = simulator(v.history_tab(L));
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    drop(ui);
    let other = log_doc().commits[3].id.clone();
    let _ = v.update(Msg::HistoryHover(other, false));
    assert_eq!(v.pointer.history_hover.as_deref(), Some(hovered.as_str()));
    let _ = v.update(Msg::HistoryHover(hovered, false));
    assert!(v.pointer.history_hover.is_none());
    assert_eq!(v.model.tabs.active(), Some(&Tab::History));
}

#[test]
fn a_pending_pool_filter_says_filtering_and_the_popover_names_the_start() {
    let mut m = loaded();
    m.update(model::Msg::Changed(super::super::model::fixtures::at(2)));
    let long = super::super::model::fixtures::long_log(202);
    m.update(model::Msg::Log(2, Ok(long)));
    m.update(model::Msg::History(HistoryMsg::Open { head: false }));
    m.update(model::Msg::History(HistoryMsg::Query("work".into())));
    let (v, _rt) = view_with(m);
    assert!(simulator(v.history_tab(L)).find("filtering…").is_ok());
    let mut m = loaded();
    let id = log_doc().commits[4].id.clone();
    let menu = HistoryMsg::Menu {
        generation: 1,
        id,
        at: (0.0, 0.0),
    };
    m.update(model::Msg::History(menu));
    m.update(model::Msg::History(HistoryMsg::Pick(
        HistoryAct::CreateBranch,
    )));
    let (v, _rt) = view_with(m);
    let pop = v
        .branch_view(L, iced::Point::new(150.0, 34.0))
        .expect("the popover is open");
    assert!(simulator(pop).find("from a3a3ae3").is_ok());
}

#[test]
fn the_side_tone_and_the_meta_line_are_drawn() {
    let el: Element<'_, Msg> = side(L, meta(L, "a hint"), 200.0);
    let mut ui = simulator(el);
    let b = ui.find("a hint").unwrap().bounds();
    assert!(b.height < L.ui * 1.4, "meta size: {b:?}");
    assert!(ui.snapshot(&L.iced_theme()).is_ok());
}

#[test]
fn a_refresh_that_shifts_the_commits_drops_the_hover_and_one_that_does_not_keeps_it() {
    use super::super::log as lg;
    use super::super::model::Msg as M;
    let (mut v, _rt) = view_with(loaded());
    let log = log_doc();
    let hovered = log.commits[2].id.clone();
    let _ = v.update(Msg::HistoryHover(hovered.clone(), true));
    let _ = v.apply(M::Log(1, Ok(Arc::new((*log).clone()))));
    assert_eq!(v.pointer.history_hover.as_deref(), Some(hovered.as_str()));
    let rest = log.commits[1..].to_vec();
    let fewer = Arc::new(lg::build(rest, "main", &["origin".into()]));
    let _ = v.apply(M::Log(1, Ok(fewer)));
    assert_eq!(
        v.model.log.get().unwrap().commits.len(),
        log.commits.len() - 1
    );
    assert_eq!(
        v.pointer.history_hover, None,
        "the slot holds another commit"
    );
}

#[test]
fn a_fetched_only_row_is_muted_with_its_tag_and_a_local_row_is_not() {
    assert_eq!(subject_tone(Look::DEFAULT, false, true), theme::TEXT_MUTED);
    assert_eq!(subject_tone(Look::DEFAULT, false, false), theme::TEXT);
    assert_eq!(
        subject_tone(Look::DEFAULT, true, true),
        theme::TEXT_STRONG,
        "selection wins"
    );
    let mut m = shown(2);
    assert!(
        simulator(view_with(shown(2)).0.history_tab(L))
            .find("on origin")
            .is_err()
    );
    let mut doc = (*log_doc()).clone();
    let marked = std::iter::once(doc.commits[1].id.clone()).collect();
    doc.mark(Some("refs/remotes/origin/main"), &marked);
    m.update(model::Msg::Log(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.history_tab(L));
    assert!(ui.find("on origin").is_ok(), "the tag is drawn on the row");
}
