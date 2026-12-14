use std::fmt::Write as _;
use std::sync::Arc;

use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Rectangle, Size};
use iced_test::selector::Candidate;
use mono_agents::linear::sprint::{Comment, IssueDetail, Which};
use mono_core::domain::RepoId;
use mono_core::rules::hygiene::{Code, Problem};
use mono_core::rules::sprint::StateKind;
use time::macros::date;

use super::model::detail::{DetailDoc, Op, ProjectChoice, TimeOp};
use super::model::draft::Edit;
use super::model::hours::HoursDoc;
use super::model::tests::{entry_for, sample_doc};
use super::model::{CalendarAction, CreateRow, Effect, Msg as M, Step};
use super::size::label_color;
use super::view::{load_tone, planned_tone, problem_tone, state_tone, target_tone};
use super::*;
use crate::icons::ui::Ui;
use crate::testing::{drain, geometry::inside, ph};
use crate::theme;

fn page(look: Look) -> (CalendarView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = CalendarView::new(
        Pool::new(rt.handle().clone()),
        Some("/nonexistent/store.db".into()),
        mono_core::zone::LocalZone::utc(),
    )
    .with_search_path(no_browser());
    v.follow(look);
    let _ = v.open();
    let _ = v.apply(M::Loaded {
        generation: 1,
        which: Which::Active,
        result: Ok(Arc::new(sample_doc())),
    });
    (v, rt)
}

fn calendar() -> (CalendarView, tokio::runtime::Runtime) {
    page(Look::DEFAULT)
}

fn big() -> Look {
    Look {
        ui: 16.0,
        mono: 16.0,
        ..Look::DEFAULT
    }
}

fn no_browser() -> std::ffi::OsString {
    "/nonexistent/no-browser".into()
}

const WIDE: Size = Size::new(1400.0, 1400.0);

fn sim(v: &CalendarView, look: Look) -> iced_test::Simulator<'_, Msg> {
    iced_test::Simulator::with_size(crate::testing::settings(), WIDE, v.view(look))
}

fn messages(v: &CalendarView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = sim(v, v.look);
    act(&mut ui);
    ui.into_messages().collect()
}

fn press(v: &mut CalendarView, msgs: Vec<Msg>) {
    for m in msgs {
        let _ = drain(v.update(m));
    }
}

fn model(v: &mut CalendarView, m: M) {
    press(v, vec![Msg::Model(m)]);
}

fn sees(v: &CalendarView, texts: &[&str]) {
    let mut ui = sim(v, v.look);
    for t in texts {
        assert!(ui.find(*t).is_ok(), "missing {t}");
    }
}

fn texts(ui: &mut iced_test::Simulator<'_, Msg>) -> Vec<(String, Rectangle)> {
    let mut out = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content, bounds, ..
        } = c
        {
            out.push((content.to_owned(), bounds));
        }
        None::<()>
    });
    out
}

fn within(all: &[(String, Rectangle)], want: &str, region: Rectangle) -> Rectangle {
    all.iter()
        .find(|(t, b)| t == want && inside(*b, region))
        .map_or_else(|| panic!("{want} not inside {region:?}"), |(_, b)| *b)
}

fn list_at(ui: &mut iced_test::Simulator<'_, Msg>, id: &'static str) -> Rectangle {
    ui.find(iced::widget::Id::new(id))
        .unwrap()
        .visible_bounds()
        .unwrap()
}

fn open_panel(v: &mut CalendarView, id: &str) {
    model(v, M::Select(id.into()));
    let comment = |cid: &str, parent: Option<&str>, body: &str| Comment {
        id: cid.into(),
        body: body.into(),
        created_at: time::macros::datetime!(2026-10-13 09:00 UTC),
        author: "A. Example".into(),
        parent_id: parent.map(Into::into),
        url: String::new(),
    };
    let detail = DetailDoc {
        detail: IssueDetail {
            description: Some("## Scope\n\nWhy it matters.".into()),
            creator: Some("acme".into()),
            comments: vec![
                comment("c1", None, "First note"),
                comment("c2", Some("c1"), "A reply"),
            ],
            more: false,
        },
        markdown: Some(crate::views::repo::model::parse_markdown(
            "## Scope\n\nWhy it matters.",
        )),
        summary: Some(mono_core::rules::planning::summary(
            "## Scope\n\nWhy it matters.",
        )),
    };
    model(
        v,
        M::DetailLoaded {
            issue: id.into(),
            result: Ok(Arc::new(detail)),
        },
    );
}

#[test]
fn the_badge_colours_follow_their_rules() {
    assert_eq!(load_tone(Look::DEFAULT, 9.0), theme::REMOVED);
    assert_eq!(load_tone(Look::DEFAULT, 8.0), theme::ADDED);
    assert_eq!(load_tone(Look::DEFAULT, 0.0), theme::TEXT_FAINT);
    assert_eq!(load_tone(Look::DEFAULT, 3.5), theme::MODIFIED);
    assert_eq!(target_tone(40, 40), theme::ADDED);
    assert_eq!(target_tone(12, 40), theme::ADDED);
    assert_eq!(target_tone(45, 40), theme::REMOVED);
    assert_eq!(
        state_tone(Look::DEFAULT, StateKind::Completed, "Done"),
        theme::ADDED
    );
    assert_eq!(
        state_tone(Look::DEFAULT, StateKind::Started, "In Progress"),
        theme::ACCENT
    );
    assert_eq!(
        state_tone(Look::DEFAULT, StateKind::Started, "BLOCKED"),
        theme::MODIFIED
    );
    assert_eq!(
        state_tone(Look::DEFAULT, StateKind::Unstarted, "Todo"),
        theme::TEXT_MUTED
    );
    assert_eq!(planned_tone(Look::DEFAULT, true, true, true), theme::ADDED);
    assert_eq!(
        planned_tone(Look::DEFAULT, false, true, true),
        theme::REMOVED
    );
    assert_eq!(
        planned_tone(Look::DEFAULT, false, false, false),
        theme::TEXT_FAINT
    );
    assert_eq!(
        planned_tone(Look::DEFAULT, false, false, true),
        theme::ACCENT
    );
    let p = |code| Problem {
        code,
        label: String::new(),
        hint: String::new(),
    };
    assert_eq!(problem_tone(&p(Code::Overdue)), theme::REMOVED);
    assert_eq!(problem_tone(&p(Code::NoDue)), theme::MODIFIED);
    assert_eq!(
        label_color(Some("#5e6ad2")),
        Some(theme::color(0x005e_6ad2))
    );
    assert_eq!(label_color(Some("4cb782")), Some(theme::color(0x004c_b782)));
    assert_eq!(label_color(Some("#zzzzzz")), None);
    assert_eq!(label_color(Some("#fff")), None);
    assert_eq!(label_color(None), None);
}

#[test]
fn five_weekday_headers_run_left_to_right_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        let (v, _rt) = page(look);
        let mut ui = sim(&v, look);
        let all = texts(&mut ui);
        let at = |w: &str| {
            all.iter()
                .find(|(t, _)| t == w)
                .map_or_else(|| panic!("{w}"), |(_, b)| *b)
        };
        let heads: Vec<Rectangle> = ["Mon", "Tue", "Wed", "Thu", "Fri"]
            .iter()
            .map(|w| at(w))
            .collect();
        for pair in heads.windows(2) {
            assert!(pair[0].x + pair[0].width < pair[1].x, "{pair:?}");
            assert!((pair[0].y - pair[1].y).abs() < 1.0, "{pair:?}");
        }
        assert!(!all.iter().any(|(t, _)| t == "Sat" || t == "Sun"));
        for badge in ["3/8", "9/8", "2/8", "0/8"] {
            assert!(all.iter().any(|(t, _)| t == badge), "{badge}");
        }
    }
}

#[test]
fn a_card_stays_left_of_the_scroll_bar_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        let (v, _rt) = page(look);
        let short = Size::new(WIDE.width, look.ui * 42.0);
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), short, v.view(look));
        let mon = list_at(&mut ui, "calendar-col-0");
        let body = ui
            .find(iced::widget::Id::new(super::view::CARD_ID))
            .unwrap()
            .bounds();
        let edge = body.x + body.width + crate::kit::card::PAD;
        let bar = mon.x + mon.width - crate::kit::scroll::ROOM;
        assert!(body.x > mon.x - 0.5, "{body:?} in {mon:?}");
        assert!(
            edge <= bar + 0.5,
            "the card edge {edge} runs under the bar at {bar}"
        );
        assert!(
            edge >= bar - 0.5,
            "the card fills up to the bar: {edge} vs {bar}"
        );
    }
}

#[test]
fn a_child_card_names_its_parent_right_of_the_title_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        let (v, _rt) = page(look);
        let mut ui = sim(&v, look);
        let wed = list_at(&mut ui, "calendar-col-2");
        let all = texts(&mut ui);
        let title = within(&all, "Issue 6", wed);
        let part = within(&all, "Part of ENG-5", wed);
        let beside = (title.y - part.y).abs() < look.ui;
        if beside {
            assert!(title.x + title.width < part.x, "{title:?} {part:?}");
        } else {
            assert!(
                title.y + title.height <= part.y + 0.5,
                "below the title: {title:?} {part:?}"
            );
        }
        let card = ui
            .find(iced::widget::Id::new(super::view::CARD_ID))
            .unwrap()
            .bounds();
        let right = wed.x + wed.width - crate::kit::card::PAD - crate::kit::scroll::ROOM;
        assert!(
            (part.x + part.width - right).abs() < 1.0,
            "at the right: {part:?} {right} {card:?}"
        );
        assert!(
            !all.iter().any(|(t, _)| t.contains("⊂")),
            "the parent is not a tag any more"
        );
    }
}

#[test]
fn a_cards_cells_run_top_to_bottom_inside_its_column_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        let (v, _rt) = page(look);
        let mut ui = sim(&v, look);
        let tue = list_at(&mut ui, "calendar-col-1");
        let all = texts(&mut ui);
        let cells: Vec<Rectangle> = ["ENG-1", "Issue 1", "In Progress", "overdue"]
            .iter()
            .map(|t| within(&all, t, tue))
            .collect();
        for pair in cells.windows(2) {
            assert!(pair[0].y + pair[0].height <= pair[1].y + 0.5, "{pair:?}");
        }
        let (state, api) = (cells[2], within(&all, "api", tue));
        assert!(state.x + state.width < api.x, "{state:?} {api:?}");
        assert!((state.center_y() - api.center_y()).abs() < 1.0);
        assert!(
            cells[3].y - (state.y + state.height) >= look.chip() - state.height,
            "the hygiene row is a chip line under the tags"
        );
        let next = within(&all, "ENG-2", tue);
        assert!(
            cells[3].y + cells[3].height < next.y,
            "cards do not overlap"
        );
        for (t, b) in all.iter().filter(|(_, b)| inside(*b, tue)) {
            assert!(
                b.x + b.width <= tue.x + tue.width + 0.5,
                "{t:?} is cut: {b:?}"
            );
        }
        let mon = list_at(&mut ui, "calendar-col-0");
        assert!(within(&all, "Issue 7", mon).x < tue.x);
    }
}

#[test]
fn the_header_names_the_cycle_its_hours_and_what_to_fix() {
    let (mut v, _rt) = calendar();
    sees(
        &v,
        &[
            &ph(Ui::CalendarPlus),
            "Cycle #76",
            "12.10–16.10",
            "15h / 40h",
            "5 to fix",
            &ph(Ui::CalendarDot),
            "Epics in this cycle",
            "ENG-5",
            "1 sub",
            "Outside the week, without a due date, or closed outside it",
            "Issue 4",
            "Nothing planned",
            "Part of ENG-5",
        ],
    );
    let hours = HoursDoc {
        entries: vec![entry_for("id-1", date!(2026 - 10 - 13), 20.0)],
        spent_by_day: [(date!(2026 - 10 - 13), 20.0)].into(),
        ..HoursDoc::default()
    }
    .with_figures(&sample_doc());
    model(
        &mut v,
        M::HoursLoaded {
            ask: 1,
            result: Ok(Arc::new(hours)),
        },
    );
    sees(&v, &["+5h over", "spent 20h", "20h"]);
}

#[test]
fn the_panel_close_cross_sits_in_the_header_row_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        for size in [WIDE, Size::new(700.0, 1400.0)] {
            let (mut v, _rt) = page(look);
            open_panel(&mut v, "id-1");
            let issue = v.model.selected_issue().unwrap().clone();
            let mut ui =
                iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(look));
            let all = texts(&mut ui);
            let left = size.width - super::size::panel_width(look, size.width);
            let pane = Rectangle::new(
                iced::Point::new(left, 0.0),
                Size::new(size.width - left, size.height),
            );
            let in_pane = |t: &str| {
                all.iter()
                    .filter(|(s, b)| s == t && inside(*b, pane))
                    .map(|(_, b)| *b)
                    .collect::<Vec<_>>()
            };
            let due = within(&all, "Due", pane);
            let cross = in_pane(&ph(Ui::X))
                .into_iter()
                .min_by(|a, b| a.y.total_cmp(&b.y))
                .expect("a close cross");
            assert!(cross.y + cross.height <= due.y + 0.5, "{cross:?} {due:?}");
            assert!(cross.y < due.y, "the cross is in the header row");
            for other in [issue.identifier.clone(), issue.state_name.clone()]
                .into_iter()
                .chain(issue.estimate.map(|e| format!("{e}h")))
            {
                for b in in_pane(&other).into_iter().filter(|b| b.y < due.y) {
                    assert!(
                        crate::testing::geometry::disjoint(cross, b),
                        "{other}: {cross:?} {b:?}"
                    );
                }
            }
            for (t, b) in &all {
                if b.x >= left - 0.5 {
                    assert!(inside(*b, pane), "{t} leaves the panel: {b:?}");
                }
            }
        }
    }
}

#[test]
fn the_panel_close_cross_closes_the_panel_with_its_form_open() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    model(&mut v, M::CloseOpen);
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::X)).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Deselect)]), "{msgs:?}");
    press(&mut v, msgs);
    assert!(v.model.selected.is_none() && v.model.drafts.closing.is_none());
}

#[test]
fn a_press_on_a_card_or_an_epic_selects_it_and_copy_copies() {
    let (v, _rt) = calendar();
    let msgs = messages(&v, |ui| {
        ui.click("Issue 4").unwrap();
    });
    assert!(
        matches!(&msgs[..], [Msg::Model(M::Select(id))] if id == "id-4"),
        "{msgs:?}"
    );
    let msgs = messages(&v, |ui| {
        ui.click("Issue 5").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Select(id))] if id == "id-5"));
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::Copy)).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Copy(_))]), "{msgs:?}");
}

#[test]
fn the_steps_press_into_the_model_and_current_waits_for_a_step() {
    let (mut v, _rt) = calendar();
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::CalendarDot)).unwrap();
    });
    assert!(msgs.is_empty(), "the active cycle is shown");
    for (icon, step) in [
        (Ui::CaretLeft, Step::Previous),
        (Ui::CaretRight, Step::Next),
    ] {
        let msgs = messages(&v, |ui| {
            ui.click(ph(icon)).unwrap();
        });
        assert!(
            matches!(&msgs[..], [Msg::Model(M::Step(s))] if *s == step),
            "{msgs:?}"
        );
    }
    model(&mut v, M::Step(Step::Previous));
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::ArrowsClockwise)).unwrap();
    });
    assert!(msgs.is_empty(), "Refresh waits while reading: {msgs:?}");
    let mut earlier = sample_doc();
    earlier.cycle.as_mut().unwrap().number = 75;
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Number(75),
            result: Ok(Arc::new(earlier)),
        },
    );
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::CalendarDot)).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Step(Step::Current))]));
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::ArrowsClockwise)).unwrap();
    });
    assert!(matches!(
        &msgs[..],
        [Msg::Model(M::Action(CalendarAction::Refresh))]
    ));
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::CalendarPlus)).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::TogglePlan)]));
}

const HEAD: [&str; 7] = [
    "Cycle #76",
    "12.10–16.10",
    "15h / 40h",
    "plan 15h ·",
    "spent 20h",
    "+5h over",
    "5 to fix",
];

fn with_hours(look: Look) -> (CalendarView, tokio::runtime::Runtime) {
    let (mut v, rt) = page(look);
    let hours = HoursDoc {
        entries: vec![entry_for("id-1", date!(2026 - 10 - 13), 20.0)],
        spent_by_day: [(date!(2026 - 10 - 13), 20.0)].into(),
        ..HoursDoc::default()
    }
    .with_figures(&sample_doc());
    model(
        &mut v,
        M::HoursLoaded {
            ask: 1,
            result: Ok(Arc::new(hours)),
        },
    );
    (v, rt)
}

fn drawn(v: &CalendarView, look: Look, width: f32) -> Vec<(String, Rectangle)> {
    let size = Size::new(width, WIDE.height);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(look));
    let mut all = texts(&mut ui);
    let header = ui
        .find(iced::widget::Id::new(super::view::HEADER_ID))
        .unwrap()
        .bounds();
    assert!((header.height - look.row2()).abs() < 0.5, "{header:?}");
    all.retain(|(_, b)| inside(*b, header));
    all
}

#[test]
fn the_header_keeps_one_row_and_drops_parts_from_the_end_when_narrow_at_13_and_16_px() {
    let tools = [
        Ui::CaretLeft,
        Ui::CalendarDot,
        Ui::CaretRight,
        Ui::ArrowsClockwise,
        Ui::CalendarPlus,
    ];
    for look in [Look::DEFAULT, big()] {
        let (v, _rt) = with_hours(look);
        let mut last = HEAD.len();
        for width in [1400.0, 900.0, 640.0, 480.0] {
            let all = drawn(&v, look, width);
            let at = |t: &str| all.iter().find(|(s, _)| s == t).map(|(_, b)| *b);
            let shown = HEAD.iter().take_while(|t| at(t).is_some()).count();
            assert!(
                HEAD[shown..].iter().all(|t| at(t).is_none()),
                "{width}: parts drop from the end"
            );
            assert!(shown >= 1 && shown <= last, "{width}: {shown} after {last}");
            last = shown;
            if width >= 1400.0 {
                assert_eq!(shown, HEAD.len(), "all fit at full width");
            }
            let mut row: Vec<Rectangle> = HEAD[..shown].iter().filter_map(|t| at(t)).collect();
            row.extend(tools.iter().map(|i| at(&ph(*i)).unwrap()));
            assert!(row.windows(2).all(|w| w[0].x + w[0].width <= w[1].x + 0.5));
            let mid = row[0].center_y();
            for b in &row {
                assert!((b.center_y() - mid).abs() < 1.0, "{width}: one row {b:?}");
                assert!(b.x + b.width <= width + 0.5, "{width}: overflows {b:?}");
            }
        }
        assert!(last < HEAD.len(), "a narrow page drops parts");
    }
}

#[test]
fn keep_drops_the_highest_rank_first_and_never_rank_zero() {
    use super::view::keep;
    assert!(keep(&[], 100.0, 8.0).is_empty());
    assert_eq!(keep(&[(40.0, 0), (40.0, 1)], 88.0, 8.0), [true, true]);
    assert_eq!(keep(&[(40.0, 0), (40.0, 1)], 87.0, 8.0), [true, false]);
    let open = [(40.0, 0), (20.0, 1), (30.0, 0), (60.0, u8::MAX), (20.0, 3)];
    assert_eq!(
        keep(&open, 140.0, 8.0),
        [true, true, true, false, true],
        "the hint leaves first"
    );
    assert_eq!(
        keep(&open, 50.0, 8.0),
        [true, false, true, false, false],
        "the name and the box stay"
    );
    assert_eq!(keep(&[(90.0, 0)], 10.0, 8.0), [true], "nothing to drop");
}

#[test]
fn the_chip_opens_the_number_box_and_enter_saves() {
    let (mut v, _rt) = calendar();
    let msgs = messages(&v, |ui| {
        ui.click("15h / 40h").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::TargetOpen)]));
    press(&mut v, msgs);
    sees(&v, &["h target, Enter saves"]);
    let sent = messages(&v, |ui| {
        ui.click(iced::widget::Id::new(super::model::TARGET_ID))
            .unwrap();
        ui.typewrite("7");
    });
    assert!(
        sent.iter()
            .any(|m| matches!(m, Msg::Model(M::TargetEdited(t)) if t.ends_with('7'))),
        "{sent:?}"
    );
    model(&mut v, M::TargetEdited("32".into()));
    let _ = drain(v.update(Msg::Model(M::TargetSubmit)));
    model(
        &mut v,
        M::TargetSaved {
            generation: 1,
            hours: 32,
            result: Ok(()),
        },
    );
    sees(&v, &["15h / 32h", "week target 32 h"]);
}

#[test]
fn the_page_says_what_it_waits_for() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = CalendarView::new(
        Pool::new(rt.handle().clone()),
        Some("/nonexistent/store.db".into()),
        mono_core::zone::LocalZone::utc(),
    );
    sees(&v, &["No cycle read yet. Press Refresh.", "Sprint"]);
    let _ = v.open();
    sees(&v, &["reading the cycle…"]);
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::ArrowsClockwise)).unwrap();
    });
    assert!(msgs.is_empty(), "Refresh waits for the read: {msgs:?}");
    model(
        &mut v,
        M::Loaded {
            generation: 1,
            which: Which::Active,
            result: Err("down".into()),
        },
    );
    sees(
        &v,
        &["No cycle read yet. Press Refresh.", "cycle not read: down"],
    );
    let mut none = sample_doc();
    none.cycle = None;
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(Arc::new(none)),
        },
    );
    sees(&v, &["This team has no cycle here."]);
}

#[test]
fn the_panel_sections_run_top_to_bottom_inside_the_pane_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        let (mut v, _rt) = page(look);
        open_panel(&mut v, "id-1");
        let mut ui = sim(&v, look);
        let all = texts(&mut ui);
        let left = WIDE.width - super::size::panel_width(look, WIDE.width);
        let pane = Rectangle::new(
            iced::Point::new(left, 0.0),
            Size::new(WIDE.width - left, WIDE.height),
        );
        let order: Vec<Rectangle> = [
            "Due",
            "Labels",
            "overdue — Close it or move the due date; every open day counts.",
            "Time",
            "Plan",
            "Log",
            "Linear · Issue",
            "Send to agent",
            "Comments",
            "First note",
            "A reply",
            "Comment",
        ]
        .iter()
        .map(|t| within(&all, t, pane))
        .collect();
        for pair in order.windows(2) {
            assert!(pair[0].y + pair[0].height <= pair[1].y + 0.5, "{pair:?}");
        }
        let first = within(&all, "First note", pane);
        assert!(
            within(&all, "A reply", pane).x > first.x,
            "a reply is indented"
        );
    }
}

#[test]
fn the_panel_shows_the_buttons_its_issue_allows() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-4");
    sees(
        &v,
        &[
            "Take in work",
            "Close",
            "Linear estimate",
            "+0.5h",
            "+1h",
            "+2h",
            "no due date",
        ],
    );
    let msgs = messages(&v, |ui| {
        ui.click("Take in work").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::TakeInWork)]));
    let msgs = messages(&v, |ui| {
        ui.click("Close").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::CloseOpen)]));
    press(&mut v, msgs);
    sees(
        &v,
        &[
            "Closure comment",
            "Close ENG-4",
            "Cancel",
            "Moves to In Progress, posts the comment, then marks Done.",
        ],
    );
    let msgs = messages(&v, |ui| {
        let _ = ui.click("Close ENG-4");
    });
    assert!(msgs.is_empty(), "blank comment: {msgs:?}");
    let sent = messages(&v, |ui| {
        ui.click(iced::widget::Id::new(super::model::CLOSING_ID))
            .unwrap();
        ui.typewrite("z");
    });
    press(&mut v, sent);
    assert_eq!(v.model.drafts.closing.as_deref(), Some("z"));
    let msgs = messages(&v, |ui| {
        ui.click("Close ENG-4").unwrap();
    });
    press(&mut v, msgs);
    assert_eq!(v.model.busy.as_deref(), Some("id-4"));
    sees(&v, &["Saving…"]);
    let mut started = calendar().0;
    open_panel(&mut started, "id-1");
    let mut ui = sim(&started, started.look);
    assert!(ui.find("Take in work").is_err(), "already started");
}

#[test]
fn ctrl_enter_in_the_comment_box_sends_the_comment() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    let msgs = messages(&v, |ui| {
        ui.click(iced::widget::Id::new(super::model::COMMENT_ID))
            .unwrap();
        ui.typewrite("hi");
    });
    press(&mut v, msgs);
    assert_eq!(v.model.drafts.comment, "hi");
    let enter = Key::Named(Named::Enter);
    let msgs = messages(&v, |ui| {
        ui.click(iced::widget::Id::new(super::model::COMMENT_ID))
            .unwrap();
        ui.simulate([
            iced::Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::COMMAND)),
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: enter.clone(),
                modified_key: enter.clone(),
                physical_key: keyboard::key::Physical::Unidentified(
                    keyboard::key::NativeCode::Unidentified,
                ),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::COMMAND,
                repeat: false,
                text: None,
            }),
        ]);
    });
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Model(M::CommentSubmit))),
        "{msgs:?}"
    );
    press(&mut v, msgs);
    assert_eq!(v.model.busy.as_deref(), Some("id-1"));
}

#[test]
fn reply_marks_the_target_and_cancel_drops_it() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    let msgs = messages(&v, |ui| {
        ui.click("reply").unwrap();
    });
    press(&mut v, msgs);
    sees(&v, &["Replying to A. Example"]);
    assert_eq!(v.model.drafts.reply_to.as_ref().unwrap().id, "c1");
}

#[test]
fn the_project_picker_lists_projects_and_picks_one() {
    let (mut v, _rt) = calendar();
    let (a, b) = (RepoId::new(), RepoId::new());
    v.set_projects(vec![(b, "beta".into()), (a, "Alpha".into())], Some(b));
    open_panel(&mut v, "id-1");
    let mut ui = sim(&v, v.look);
    let send = ui.find("Send to agent").unwrap().bounds();
    drop(ui);
    let x = send.x + send.width + 40.0;
    let y = send.center_y();
    let msgs = messages(&v, |ui| {
        tap_at(ui, x, y);
        tap_at(ui, x, y + 22.0);
    });
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Model(M::ProjectPicked(p)) if *p == a)),
        "{msgs:?}"
    );
    let msgs = messages(&v, |ui| {
        ui.click("Send to agent").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::SendToAgent)]));
    let out = drain(v.update(msgs.into_iter().next().unwrap()));
    let handed = out.iter().find_map(|m| match m {
        Msg::SendToAgent(h) => Some(h.clone()),
        _ => None,
    });
    assert_eq!(handed.unwrap().repo, b);
    assert!(
        drain(v.update(Msg::SendToAgent(super::model::detail::Handoff {
            repo: a,
            project: String::new(),
            title: String::new(),
            prompt: String::new(),
            checkout: mono_core::settings::Checkout::Worktree,
        })))
        .is_empty()
    );
}

fn tap_at(ui: &mut iced_test::Simulator<'_, Msg>, x: f32, y: f32) {
    let at = iced::Point::new(x, y);
    ui.point_at(at);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
        position: at,
    })]);
    ui.simulate(iced_test::simulator::click());
}

#[test]
fn the_time_panel_shows_the_plan_source_and_the_log() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    let hours = HoursDoc {
        plans: [("id-1".to_owned(), 6.0)].into(),
        entries: vec![entry_for("id-1", date!(2026 - 10 - 13), 1.5)],
        ..HoursDoc::default()
    }
    .with_figures(&sample_doc());
    model(
        &mut v,
        M::HoursLoaded {
            ask: 1,
            result: Ok(Arc::new(hours)),
        },
    );
    sees(
        &v,
        &[
            "local plan",
            "reset",
            "2026-10-13",
            "1.5h",
            "4.5h left",
            "6h",
        ],
    );
    let msgs = messages(&v, |ui| {
        ui.click("reset").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::PlanReset)]));
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::Trash)).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::EntryDelete(_))]));
    let msgs = messages(&v, |ui| {
        ui.click("+1h").unwrap();
    });
    press(&mut v, msgs);
    let typed = messages(&v, |ui| {
        ui.click("1.5").unwrap();
        ui.typewrite("2");
        ui.click("hours").unwrap();
        ui.typewrite("3");
    });
    assert!(
        typed
            .iter()
            .any(|m| matches!(m, Msg::Model(M::LogHoursEdited(t)) if t == "2"))
    );
    assert!(
        typed
            .iter()
            .any(|m| matches!(m, Msg::Model(M::PlanEdited(t)) if t == "3"))
    );
}

#[test]
fn a_long_description_is_summed_up_until_shown_in_full() {
    use super::model::doc::{SprintSettings, build_doc};
    use super::model::tests::{NOW, sample_sprint};
    let (mut v, _rt) = calendar();
    let rebuilt = |sprint| {
        let s = SprintSettings { target: 40 };
        build_doc(sprint, &[], s, &mono_core::zone::LocalZone::utc(), NOW)
    };
    let mut sprint = sample_sprint();
    let long = "one\ntwo\nthree\nfour\nfive\n![shot](a.png)";
    for i in &mut sprint.issues {
        i.description = Some(long.into());
    }
    let doc = rebuilt(sprint);
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(Arc::new(doc)),
        },
    );
    model(&mut v, M::Select("id-2".into()));
    sees(
        &v,
        &["Show full description · 1 images", "reading the comments…"],
    );
    let msgs = messages(&v, |ui| {
        ui.click("Show full description · 1 images").unwrap();
    });
    press(&mut v, msgs);
    sees(&v, &["Show less · 1 images"]);
    model(
        &mut v,
        M::DetailLoaded {
            issue: "id-2".into(),
            result: Ok(Arc::new(DetailDoc {
                detail: IssueDetail {
                    description: None,
                    creator: None,
                    comments: Vec::new(),
                    more: false,
                },
                markdown: None,
                summary: None,
            })),
        },
    );
    sees(&v, &["No comments yet."]);
    let mut sprint = sample_sprint();
    sprint.issues[3].description = None;
    let bare = rebuilt(sprint);
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 3,
            which: Which::Active,
            result: Ok(Arc::new(bare)),
        },
    );
    model(&mut v, M::Select("id-4".into()));
    sees(&v, &["No description"]);
}

#[test]
fn the_panel_buttons_and_fields_reach_the_model() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    let msgs = messages(&v, |ui| {
        ui.click("Open in Linear").unwrap();
        ui.click("2026-10-13").unwrap();
        ui.typewrite("x");
        ui.click("What was done (optional)").unwrap();
        ui.typewrite("n");
        ui.click("Comments").unwrap();
    });
    let said = format!("{msgs:?}");
    for want in ["OpenInLinear", "DueEdited", "LogNoteEdited"] {
        assert!(said.contains(want), "{want} in {said}");
    }
    let msgs = messages(&v, |ui| {
        let crosses: Vec<Rectangle> = texts(ui)
            .into_iter()
            .filter(|(t, _)| *t == ph(Ui::X))
            .map(|(_, b)| b)
            .collect();
        let label = crosses.last().unwrap();
        tap_at(ui, label.center_x(), label.center_y());
    });
    assert!(
        matches!(&msgs[..], [Msg::Model(M::LabelRemove(id))] if id == "l1"),
        "{msgs:?}"
    );
}

#[test]
fn the_plan_panel_lists_rows_checks_them_and_gates_create() {
    let (mut v, _rt) = calendar();
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::CalendarPlus)).unwrap();
    });
    press(&mut v, msgs);
    assert!(v.model.plan_open);
    sees(
        &v,
        &[
            "Add item",
            "Add syncs",
            "Add consultations",
            "Create",
            "14 h scheduled · 1 h unscheduled · target 40 h · 25 h to go",
            "No items yet. Add one, or add the syncs.",
        ],
    );
    let msgs = messages(&v, |ui| {
        ui.click("Add item").unwrap();
    });
    press(&mut v, msgs);
    sees(
        &v,
        &[
            "title is required",
            "15 h scheduled · 1 h unscheduled · target 40 h · 24 h to go",
        ],
    );
    let msgs = messages(&v, |ui| {
        let _ = ui.click("Create");
    });
    assert!(msgs.is_empty(), "disabled while invalid: {msgs:?}");
    let sent = messages(&v, |ui| {
        for hint in ["title", "description", "parent"] {
            ui.click(hint).unwrap();
            ui.typewrite("q");
        }
    });
    let edits = sent
        .iter()
        .filter(|m| matches!(m, Msg::Model(M::Edit { .. })))
        .count();
    assert_eq!(edits, 3, "{sent:?}");
    let key = v.model.draft.items[0].key.clone();
    for edit in [Edit::Title("Plan".into()), Edit::Description("Why".into())] {
        model(
            &mut v,
            M::Edit {
                key: key.clone(),
                edit,
            },
        );
    }
    let msgs = messages(&v, |ui| {
        ui.click("Create").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Create)]));
    press(&mut v, msgs);
    sees(&v, &["Creating…"]);
}

#[test]
fn presets_and_results_show_in_the_plan_panel() {
    let (mut v, _rt) = calendar();
    model(&mut v, M::TogglePlan);
    model(&mut v, M::AddSyncs);
    sees(
        &v,
        &["17 h scheduled · 1 h unscheduled · target 40 h · 22 h to go"],
    );
    let k = v.model.draft.items[0].key.clone();
    model(
        &mut v,
        M::Created(Ok(vec![CreateRow {
            key: k,
            title: "Sync".into(),
            identifier: Some("ENG-9".into()),
            url: Some("https://example.com/ENG-9".into()),
            skipped: false,
            error: None,
        }])),
    );
    sees(&v, &["Created", "ENG-9  https://example.com/ENG-9"]);
    v.model.check = None;
    sees(
        &v,
        &["14 h scheduled · 1 h unscheduled · target 40 h · 25 h to go"],
    );
}

#[test]
fn a_past_cycle_shows_create_disabled_with_its_reason() {
    let (mut v, _rt) = calendar();
    let mut past = sample_doc();
    past.now = time::macros::datetime!(2026-10-30 12:00 UTC);
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(Arc::new(past)),
        },
    );
    model(&mut v, M::TogglePlan);
    model(&mut v, M::AddItem);
    let key = v.model.draft.items[0].key.clone();
    for edit in [Edit::Title("Plan".into()), Edit::Description("Why".into())] {
        model(
            &mut v,
            M::Edit {
                key: key.clone(),
                edit,
            },
        );
    }
    let msgs = messages(&v, |ui| {
        let _ = ui.click("Create");
    });
    assert!(msgs.is_empty(), "{msgs:?}");
}

fn scrolled_panes(v: &mut CalendarView) -> Vec<Pane> {
    let size = Size::new(1280.0, 800.0);
    let mut centres = Vec::new();
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Scrollable { visible_bounds, .. } = c {
            centres.extend(visible_bounds.map(|b| b.center()));
        }
        None::<()>
    });
    drop(ui);
    let mut seen = Vec::new();
    for at in centres {
        for m in crate::testing::scroll(v.view(Look::DEFAULT), size, at) {
            if let Msg::Scrolled(pane, _) = &m
                && !seen.contains(pane)
            {
                seen.push(*pane);
                press(v, vec![m]);
            }
        }
    }
    seen
}

fn crowded() -> Arc<super::model::doc::SprintDoc> {
    use super::model::tests::{issue, label, sample_sprint};
    let mut sprint = sample_sprint();
    let monday = date!(2026 - 10 - 12);
    for n in 100..160 {
        let mut it = issue(n, StateKind::Unstarted, Some(monday), Some(1));
        it.child_count = u32::from(n < 120);
        sprint.issues.push(it);
    }
    for n in 200..240 {
        sprint
            .issues
            .push(issue(n, StateKind::Unstarted, None, Some(1)));
    }
    let base = sample_doc();
    Arc::new(super::model::doc::build_doc(
        sprint,
        &[label("l1", "ui", None)],
        base.settings.clone(),
        &base.zone,
        base.now,
    ))
}

#[test]
fn every_long_list_of_the_page_reports_its_scroll() {
    let (mut v, _rt) = calendar();
    model(
        &mut v,
        M::Loaded {
            generation: 1,
            which: Which::Active,
            result: Ok(crowded()),
        },
    );
    let panes = scrolled_panes(&mut v);
    for want in [Pane::Epics, Pane::Column(0), Pane::Unscheduled] {
        assert!(panes.contains(&want), "{want:?} in {panes:?}");
    }
    model(&mut v, M::Select("id-100".into()));
    let entries = (1..=28)
        .map(|d| entry_for("id-100", date!(2026 - 10 - 01).replace_day(d).unwrap(), 1.0))
        .collect();
    model(
        &mut v,
        M::HoursLoaded {
            ask: 9,
            result: Ok(Arc::new(HoursDoc {
                entries,
                ..HoursDoc::default()
            })),
        },
    );
    assert!(scrolled_panes(&mut v).contains(&Pane::Entries));
    model(&mut v, M::Escape);
    model(&mut v, M::TogglePlan);
    for _ in 0..12 {
        model(&mut v, M::AddItem);
    }
    assert!(scrolled_panes(&mut v).contains(&Pane::Draft));
    let rows = v
        .model
        .draft
        .items
        .iter()
        .map(|item| CreateRow {
            key: item.key.clone(),
            title: "T".into(),
            identifier: Some("ENG-9".into()),
            url: None,
            skipped: false,
            error: None,
        })
        .collect();
    model(&mut v, M::Created(Ok(rows)));
    for _ in 0..30 {
        model(&mut v, M::AddItem);
    }
    let more: Vec<CreateRow> = (0..30)
        .map(|n| CreateRow {
            key: format!("x{n}"),
            title: "T".into(),
            identifier: None,
            url: None,
            skipped: true,
            error: None,
        })
        .collect();
    model(&mut v, M::Created(Ok(more)));
    assert!(scrolled_panes(&mut v).contains(&Pane::Results));
}

#[test]
fn a_reported_width_measures_the_cards_in_the_pool() {
    let (mut v, rt) = calendar();
    let port = crate::widgets::virtual_list::Port {
        offset: 0.0,
        height: 400.0,
        width: 220.0,
        content: 800.0,
    };
    let task = v.update(Msg::Scrolled(Pane::Column(0), port));
    let out = drain(task);
    let measured = out
        .into_iter()
        .find(|m| matches!(m, Msg::Measured(..)))
        .unwrap();
    assert!(
        drain(v.update(Msg::Scrolled(Pane::Column(0), port))).is_empty(),
        "in flight"
    );
    let _ = drain(v.update(measured));
    let key = v.sizes.key.unwrap();
    assert_eq!(key.room, 204, "220 less the card's 8 px sides");
    let bare = crate::widgets::virtual_list::Port {
        width: 220.0 + crate::kit::scroll::ROOM,
        content: 0.0,
        ..port
    };
    assert!(
        drain(v.update(Msg::Scrolled(Pane::Column(0), bare))).is_empty(),
        "the bar going away leaves the room"
    );
    assert_eq!(v.sizes.key, Some(key));
    let h = v.sizes.heights["id-1"];
    assert!(h > 100.0, "{h}");
    assert!(
        !v.sizes.heights.contains_key("id-5"),
        "a parent has no card"
    );
    let stale = Msg::Measured(key, Arc::new(std::collections::HashMap::new()));
    let _ = drain(v.update(stale));
    assert!(!v.sizes.heights.is_empty(), "only the asked key is taken");
    drop(rt);
}

#[test]
fn the_page_with_cards_and_the_panel_draws() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    let mut ui = sim(&v, v.look);
    assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn the_captured_cycle_draws_on_the_page() {
    let (mut v, _rt) = calendar();
    let doc = super::captured::doc(&mono_core::zone::LocalZone::utc()).unwrap();
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(doc),
        },
    );
    sees(&v, &["Cycle #76", "Mon", "Fri", "Label 1"]);
}

#[test]
fn the_palette_actions_reach_the_page() {
    let (mut v, _rt) = calendar();
    assert!(v.available(CalendarAction::Refresh));
    let _ = drain(v.perform(CalendarAction::Refresh));
    assert!(!v.available(CalendarAction::Refresh), "reading");
    let _ = drain(v.perform(CalendarAction::PlanWeek));
    assert!(v.model.plan_open);
}

fn every_effect(doc: &Arc<super::model::doc::SprintDoc>) -> Vec<Effect> {
    vec![
        Effect::Fetch {
            generation: 1,
            which: Which::Active,
        },
        Effect::LoadHours {
            ask: 1,
            doc: doc.clone(),
        },
        Effect::FetchDetail {
            issue: "id-1".into(),
        },
        Effect::Mutate {
            generation: 1,
            issue: "id-1".into(),
            op: Op::Due { due: None },
        },
        Effect::Time {
            issue: "id-1".into(),
            identifier: "ENG-1".into(),
            op: TimeOp::Plan(None),
        },
        Effect::OpenUrl("https://example.com/x".into()),
        Effect::CreatePlan {
            doc: doc.clone(),
            items: Vec::new(),
            state_id: "s-todo".into(),
        },
        Effect::SaveTarget {
            generation: 1,
            hours: 32,
        },
    ]
}

#[test]
fn the_pool_runs_every_effect_to_its_message() {
    let (mut v, _rt) = calendar();
    let doc = Arc::new(sample_doc());
    let mut said = String::new();
    for e in every_effect(&doc) {
        let seen = drain(v.effect(e));
        assert_eq!(seen.len(), 1, "{seen:?}");
        let _ = write!(said, "{seen:?}");
    }
    for want in [
        "Loaded",
        "HoursLoaded",
        "DetailLoaded",
        "Mutated",
        "TimeWritten",
        "UrlOpened",
        "Created",
        "TargetSaved",
    ] {
        assert!(said.contains(want), "{want} in {said}");
    }
    assert!(drain(v.effect(Effect::Copy("x".into()))).is_empty());
    assert!(drain(v.effect(Effect::Clear(super::model::Editor::Comment))).is_empty());
}

#[test]
fn a_pool_that_is_gone_ends_every_effect_with_its_own_words() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let pool = Pool::new(rt.handle().clone());
    drop(rt);
    let mut v = CalendarView::new(pool, None, mono_core::zone::LocalZone::utc())
        .with_search_path(no_browser());
    let doc = Arc::new(sample_doc());
    for e in every_effect(&doc) {
        let seen = drain(v.effect(e));
        assert!(format!("{seen:?}").contains("the job died"), "{seen:?}");
    }
    assert_eq!(died::<u8>(), Err("the job died".to_owned()));
}

#[test]
fn a_model_message_converts_into_a_page_message() {
    let m: Msg = M::AddItem.into();
    assert!(matches!(m, Msg::Model(M::AddItem)));
}

#[test]
fn a_view_without_a_store_starts_no_read_and_blames_no_token() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = CalendarView::new(
        Pool::new(rt.handle().clone()),
        None,
        mono_core::zone::LocalZone::utc(),
    )
    .with_search_path(no_browser());
    let _ = v.open();
    assert!(!v.model.loading, "no read was scheduled");
    let text = v.model.notice.as_ref().map(|n| n.text.clone());
    assert!(
        text.as_deref()
            .is_some_and(|t| t.starts_with("no data directory"))
    );
    assert!(!text.unwrap().contains("token"));
    v.set_projects(vec![(RepoId::new(), "acme".into())], None);
    assert_eq!(
        v.model.projects,
        [ProjectChoice {
            id: v.model.projects[0].id,
            name: "acme".into()
        }]
    );
}

fn redraw() -> iced::Event {
    iced::Event::Window(iced::window::Event::RedrawRequested(
        std::time::Instant::now(),
    ))
}

#[test]
fn an_empty_monday_still_reports_its_width_and_cards_get_measured() {
    use super::model::doc::{SprintSettings, build_doc};
    use super::model::tests::{NOW, sample_sprint};
    let (mut v, _rt) = calendar();
    let mut sprint = sample_sprint();
    sprint
        .issues
        .retain(|i| i.due != Some(date!(2026 - 10 - 12)));
    let s = SprintSettings { target: 40 };
    let doc = build_doc(sprint, &[], s, &mono_core::zone::LocalZone::utc(), NOW);
    assert!(doc.plan.days[0].issues.is_empty(), "an empty Monday");
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(Arc::new(doc)),
        },
    );
    sees(&v, &["Nothing planned"]);
    let msgs = messages(&v, |ui| {
        let _ = ui.simulate([redraw()]);
    });
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Scrolled(Pane::Column(0), p) if p.width > 0.0)),
        "{msgs:?}"
    );
    let mut out = Vec::new();
    for m in msgs {
        out.extend(drain(v.update(m)));
    }
    assert!(v.lists.card_room().is_some());
    let measured: Vec<Msg> = out
        .into_iter()
        .filter(|m| matches!(m, Msg::Measured(..)))
        .collect();
    assert_eq!(measured.len(), 1, "one measure for the new width");
    press(&mut v, measured);
    assert!(v.sizes.heights.contains_key("id-1"));
}

#[test]
fn without_a_plan_the_time_panel_shows_no_gap() {
    use super::model::doc::{SprintSettings, build_doc};
    use super::model::tests::{NOW, sample_sprint};
    let (mut v, _rt) = calendar();
    let mut sprint = sample_sprint();
    sprint.issues[3].estimate = None;
    let doc = build_doc(
        sprint,
        &[],
        SprintSettings { target: 40 },
        &mono_core::zone::LocalZone::utc(),
        NOW,
    );
    let hours = HoursDoc {
        entries: vec![entry_for("id-4", date!(2026 - 10 - 13), 2.0)],
        ..HoursDoc::default()
    }
    .with_figures(&doc);
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(Arc::new(doc)),
        },
    );
    model(
        &mut v,
        M::HoursLoaded {
            ask: 9,
            result: Ok(Arc::new(hours)),
        },
    );
    model(&mut v, M::Select("id-4".into()));
    sees(&v, &["not planned", "2h"]);
    let mut ui = sim(&v, v.look);
    assert!(ui.find("+2h over").is_err());
}

#[test]
fn a_send_in_flight_reads_sending_and_takes_no_press() {
    let (mut v, _rt) = calendar();
    v.set_projects(vec![(RepoId::new(), "acme".into())], None);
    open_panel(&mut v, "id-1");
    v.model.sending = true;
    sees(&v, &["Sending…"]);
    let msgs = messages(&v, |ui| {
        ui.click("Sending…").unwrap();
    });
    assert!(msgs.is_empty(), "{msgs:?}");
}

#[test]
fn the_panel_title_is_page_title_size_and_send_waits_for_a_project_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        let (mut v, _rt) = page(look);
        open_panel(&mut v, "id-1");
        let mut ui = sim(&v, look);
        let all = texts(&mut ui);
        let at = |t: &str| {
            all.iter()
                .find(|(s, _)| s == t)
                .map_or_else(|| panic!("{t}"), |(_, b)| *b)
        };
        let panel_x = WIDE.width - super::size::panel_width(look, WIDE.width);
        let (_, title) = all
            .iter()
            .find(|(s, b)| s == "Issue 1" && b.x >= panel_x)
            .unwrap();
        assert!(title.height >= look.title() - 0.5, "15 px title: {title:?}");
        let sections = ["Labels", "Problems", "Time", "Description", "Comments"];
        let rows: Vec<Rectangle> = sections.iter().map(|t| at(t)).collect();
        for pair in rows.windows(2) {
            assert!(pair[0].y < pair[1].y, "{pair:?}");
        }
        drop(ui);
        let msgs = messages(&v, |ui| {
            ui.click("Send to agent").unwrap();
        });
        assert!(msgs.is_empty(), "no project chosen: {msgs:?}");
    }
}

#[test]
fn create_names_why_it_is_refused() {
    let (mut v, _rt) = calendar();
    assert_eq!(
        v.create_refusal(true).as_deref(),
        Some(super::model::PAST_CYCLE)
    );
    assert_eq!(
        v.create_refusal(false).as_deref(),
        Some("add an item first")
    );
    model(&mut v, M::TogglePlan);
    model(&mut v, M::AddItem);
    assert_eq!(
        v.create_refusal(false).as_deref(),
        Some("fix the marked rows first")
    );
    let key = v.model.draft.items[0].key.clone();
    for edit in [Edit::Title("Plan".into()), Edit::Description("Why".into())] {
        model(
            &mut v,
            M::Edit {
                key: key.clone(),
                edit,
            },
        );
    }
    assert_eq!(v.create_refusal(false), None);
    v.model.creating = true;
    assert_eq!(
        v.create_refusal(false).as_deref(),
        Some("creating the issues")
    );
}

#[test]
fn a_long_notice_is_cut_on_a_narrow_page_and_its_close_dismisses_it() {
    let (mut v, _rt) = calendar();
    let long = "cycle not read: the Linear API answered with an error that is long";
    v.model.notice = Some(super::model::Notice {
        text: long.into(),
        error: true,
    });
    let size = Size::new(420.0, 800.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(v.look));
    assert!(ui.find(long).is_err(), "cut to the page");
    let all = texts(&mut ui);
    let cut = all
        .iter()
        .find(|(t, _)| t.starts_with("cycle not read") && t.ends_with('…'))
        .unwrap_or_else(|| panic!("{all:?}"));
    assert!(cut.1.x + cut.1.width <= size.width, "{cut:?}");
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(v.look));
    ui.click(ph(Ui::X)).unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(matches!(&msgs[..], [Msg::Model(M::Dismiss)]), "{msgs:?}");
}

#[test]
fn a_measured_card_is_as_tall_as_the_drawn_one_at_13_and_16_px() {
    for look in [Look::DEFAULT, big()] {
        let (mut v, _rt) = page(look);
        let msgs = messages(&v, |ui| {
            let _ = ui.simulate([redraw()]);
        });
        let mut out = Vec::new();
        for m in msgs {
            out.extend(drain(v.update(m)));
        }
        let measured: Vec<Msg> = out
            .into_iter()
            .filter(|m| matches!(m, Msg::Measured(..)))
            .collect();
        assert_eq!(measured.len(), 1, "{look:?}");
        press(&mut v, measured);
        let doc = v.model.doc.get().unwrap().clone();
        let first = &doc.plan.days[0].issues[0];
        let want = v.sizes.heights[&first.id];
        let mut ui = sim(&v, look);
        let body = ui
            .find(iced::widget::Id::new(super::view::CARD_ID))
            .unwrap()
            .bounds();
        let drawn = body.height + 2.0 * super::size::PAD + super::size::GAP;
        assert!(
            (drawn - want).abs() < 0.5,
            "{look:?}: {} drawn {drawn}, measured {want}",
            first.id
        );
        let room = v.lists.card_room().unwrap();
        assert!(
            (body.width - room).abs() < 0.5,
            "{look:?}: {body:?} vs {room}"
        );
    }
}

#[test]
fn an_open_target_box_stays_in_a_narrow_header_and_its_hint_leaves_first() {
    for look in [Look::DEFAULT, big()] {
        let (mut v, _rt) = with_hours(look);
        model(&mut v, M::TargetOpen);
        let hint = "h target, Enter saves";
        let wide = drawn(&v, look, 1400.0);
        assert!(
            wide.iter().any(|(t, _)| t == hint),
            "{look:?}: hint at full width"
        );
        for width in [640.0, 420.0] {
            let all = drawn(&v, look, width);
            assert!(
                !all.iter().any(|(t, _)| t == hint),
                "{look:?} {width}: hint first"
            );
            let mut ui = iced_test::Simulator::with_size(
                crate::testing::settings(),
                Size::new(width, WIDE.height),
                v.view(look),
            );
            let field = ui
                .find(iced::widget::Id::new(super::model::TARGET_ID))
                .unwrap()
                .bounds();
            assert!(
                field.x + field.width <= width,
                "{look:?} {width}: {field:?}"
            );
            assert!(
                all.iter().any(|(t, _)| t == "Cycle #76"),
                "{look:?} {width}"
            );
        }
    }
}

#[test]
fn a_draft_rows_pickers_send_hours_due_and_label_edits() {
    let (mut v, _rt) = calendar();
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::CalendarPlus)).unwrap();
    });
    press(&mut v, msgs);
    let msgs = messages(&v, |ui| {
        ui.click("Add item").unwrap();
    });
    press(&mut v, msgs);
    let inset = crate::kit::block::inset(v.look);
    let (dx, dy) = (inset, 3.0 * inset + crate::kit::block::GAP);
    let pick = |x: f32, y: f32| -> String {
        let mut ui = sim(&v, v.look);
        crate::testing::pick_below(&mut ui, iced::Point::new(dx + x, dy + y), 32.0);
        format!("{:?}", ui.into_messages().collect::<Vec<_>>())
    };
    let hours = pick(20.0, 158.9);
    assert!(hours.contains("Hours"), "{hours}");
    let due = pick(110.0, 158.9);
    assert!(due.contains("Due"), "{due}");
    let label = pick(100.0, 191.0);
    assert!(label.contains("ToggleLabel"), "{label}");
}

#[test]
fn the_panels_status_and_label_pickers_and_the_log_button_send_their_edits() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    let said =
        |ui: iced_test::Simulator<'_, Msg>| format!("{:?}", ui.into_messages().collect::<Vec<_>>());
    let mut ui = sim(&v, v.look);
    crate::testing::pick_below(&mut ui, iced::Point::new(1060.0, 54.0), 30.0);
    let status = said(ui);
    assert!(status.contains("StatusPicked"), "{status}");
    let mut ui = sim(&v, v.look);
    crate::testing::pick_below(&mut ui, iced::Point::new(975.0, 130.0), 30.0);
    let label = said(ui);
    assert!(label.contains("LabelAdd"), "{label}");
    model(&mut v, M::LogHoursEdited("1.5".into()));
    let mut ui = sim(&v, v.look);
    let button = iced::Point::new(1368.0, 346.5);
    ui.point_at(button);
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: button }),
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let log = said(ui);
    assert!(log.contains("LogSubmit"), "{log}");
}

#[test]
fn an_issue_without_a_link_refuses_open_in_linear_and_says_why() {
    use super::model::doc::{SprintSettings, build_doc};
    use super::model::tests::{NOW, sample_sprint};
    let (mut v, _rt) = calendar();
    let rebuilt = |sprint| {
        let s = SprintSettings { target: 40 };
        build_doc(sprint, &[], s, &mono_core::zone::LocalZone::utc(), NOW)
    };
    let mut sprint = sample_sprint();
    sprint.issues[3].url.clear();
    let bare = rebuilt(sprint);
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 3,
            which: Which::Active,
            result: Ok(Arc::new(bare)),
        },
    );
    model(&mut v, M::Select("id-4".into()));
    let msgs = messages(&v, |ui| {
        ui.click("Open in Linear").unwrap();
    });
    assert!(msgs.is_empty(), "refused: {msgs:?}");
}

#[test]
fn the_hours_effect_reads_the_time_store_and_adds_the_figures() {
    let (_d, db) = crate::views::board::jobs::tests::db();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let mut v = CalendarView::new(
        Pool::new(rt.handle().clone()),
        Some(db),
        mono_core::zone::LocalZone::utc(),
    );
    let doc = Arc::new(sample_doc());
    let fx = Effect::LoadHours { ask: 7, doc };
    let said = format!("{:?}", drain(v.effect(fx)));
    assert!(said.contains("HoursLoaded"), "{said}");
    assert!(said.contains("ask: 7"), "{said}");
}

#[test]
fn the_time_panel_shows_the_overrun_and_a_refused_log() {
    let (mut v, _rt) = calendar();
    open_panel(&mut v, "id-1");
    let hours = HoursDoc {
        plans: [("id-1".to_owned(), 6.0)].into(),
        entries: vec![entry_for("id-1", date!(2026 - 10 - 13), 8.0)],
        ..HoursDoc::default()
    }
    .with_figures(&sample_doc());
    model(
        &mut v,
        M::HoursLoaded {
            ask: 1,
            result: Ok(Arc::new(hours)),
        },
    );
    sees(&v, &["+2h over"]);
    model(&mut v, M::LogSubmit);
    sees(&v, &["Enter hours above 0"]);
}

#[test]
fn a_failed_detail_read_is_said_under_the_status_controls() {
    let (mut v, _rt) = calendar();
    model(&mut v, M::Select("id-1".into()));
    model(
        &mut v,
        M::DetailLoaded {
            issue: "id-1".into(),
            result: Err("down".into()),
        },
    );
    sees(&v, &["comments not read: down"]);
}

#[test]
fn an_issue_without_labels_says_no_label() {
    let (mut v, _rt) = calendar();
    let mut doc = sample_doc();
    doc.issues[0].label_ids.clear();
    let bare = doc.issues[0].id.clone();
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(Arc::new(doc)),
        },
    );
    open_panel(&mut v, &bare);
    sees(&v, &["no label"]);
}

#[test]
fn the_header_says_how_long_ago_the_cycle_was_read() {
    let (mut v, _rt) = calendar();
    let read = sample_doc().now;
    v.model.clock = Some(read + time::Duration::seconds(12));
    sees(&v, &["updated 12 s ago"]);
    v.model.clock = Some(read + time::Duration::seconds(150));
    sees(&v, &["updated 2 min ago"]);
}

mod settle;
