use std::fs;
use std::time::Duration;

use iced::widget::{Id, Row, container};
use iced::{Rectangle, Size};

use super::*;
use crate::pool::Pool;
use crate::testing::simulator;
use crate::views::repo::model;
use crate::views::repo::model::fixtures::at;
use crate::views::session::model::Header;
use mono_agents::harness::SessionEvent;
use mono_core::events::Bus;

const L: Look = Look::DEFAULT;
const WIN: Size = Size::new(1000.0, 700.0);
const NOW: i64 = 1_800_000_000;

fn window(name: &str, used: Option<f64>, reset: Option<i64>) -> Window {
    Window {
        name: name.into(),
        used,
        resets_at: reset,
    }
}

fn limits() -> Limits {
    Limits {
        windows: vec![
            window("five_hour", Some(11.0), Some(NOW + 4 * 3600 + 37 * 60)),
            window(
                "seven_day",
                Some(65.0),
                Some(NOW + 2 * 86_400 + 9 * 3600 + 120),
            ),
        ],
        limited: false,
        refused: None,
    }
}

const TITLE: &str = "Fix limits window";

const TEXT_MUTED: &Status = &Status {
    state: Refresh::Idle,
    unavailable: false,
};

fn status(state: Refresh) -> Status {
    Status {
        state,
        unavailable: false,
    }
}

fn seen(limits: Limits) -> Seen {
    Seen {
        limits,
        account: "acme".into(),
        stored: false,
        fetched: false,
        at: Some(NOW),
        title: TITLE.into(),
        session: None,
    }
}

fn view_with(limits: Option<Limits>) -> (RepoView, tokio::runtime::Runtime) {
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
    crate::testing::load_fonts();
    v.model.snapshot = Some(at(1));
    if let Some(limits) = limits {
        seat(&mut v, Some("acme"), limits);
    }
    (v, rt)
}

fn seat(v: &mut RepoView, profile: Option<&str>, limits: Limits) {
    let events = vec![SessionEvent::Limits(limits)];
    v.session_page
        .seat_agent(Header::default(), profile, events);
    v.refresh_usage();
}

fn open(v: &mut RepoView) {
    let _ = v.update(Msg::ToggleUsage);
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<String> {
    let mut ui = simulator(el);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages().map(|m| format!("{m:?}")).collect()
}

fn bounds_of(el: Element<'_, Msg>, size: Size, id: &'static str) -> Rectangle {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    ui.find(Id::new(id)).unwrap().bounds()
}

fn look(ui: f32) -> Look {
    Look {
        ui,
        ..Look::DEFAULT
    }
}

#[test]
fn the_tone_is_muted_amber_then_red() {
    assert_eq!(level_tone(Look::DEFAULT, Level::Calm), theme::TEXT_MUTED);
    assert_eq!(level_tone(Look::DEFAULT, Level::Warn), theme::MODIFIED);
    assert_eq!(level_tone(Look::DEFAULT, Level::Alert), theme::ERROR);
}

#[test]
fn the_texts_of_a_window_are_used_remaining_or_a_dash() {
    let w = window("five_hour", Some(11.4), None);
    assert_eq!(used_text(&w), "11 % used");
    assert_eq!(remaining_text(&w).as_deref(), Some("89 % remaining"));
    let none = window("five_hour", None, None);
    assert_eq!(used_text(&none), "—");
    assert_eq!(remaining_text(&none), None);
}

#[test]
fn the_card_is_as_wide_as_the_font_asks() {
    assert!((width(look(13.0)) - 320.0).abs() < 0.5);
    assert!(width(look(16.0)) > width(look(13.0)));
}

#[test]
fn a_report_opens_the_popover_and_the_same_one_keeps_its_time() {
    let mut u = Usage::default();
    u.toggle();
    assert!(!u.is_open(), "nothing to show");
    let t0 = Instant::now();
    u.absorb(Some(seen(limits())), t0);
    u.toggle();
    assert!(u.is_open());
    let later = t0 + Duration::from_secs(60);
    u.absorb(Some(seen(limits())), later);
    assert_eq!(u.seen.as_ref().unwrap().1, t0, "unchanged: same time");
    let mut next = limits();
    next.windows[0].used = Some(12.0);
    u.absorb(Some(seen(next)), later);
    assert_eq!(u.seen.as_ref().unwrap().1, later, "changed: new time");
    u.absorb(None, later);
    assert!(u.seen.is_some(), "no report keeps the last one");
    assert!(u.close());
    assert!(!u.close(), "already closed");
}

#[test]
fn without_a_report_there_is_no_chip_and_no_popover() {
    let (mut v, _rt) = view_with(None);
    assert!(v.usage_item(L).is_none());
    open(&mut v);
    assert!(v.usage_view(L).is_none());
}

#[test]
fn the_source_is_the_agent_tab_with_the_newest_report_and_its_profile() {
    let (v, _rt) = view_with(Some(limits()));
    let s = v.usage_source().unwrap();
    assert_eq!(s.account, "acme");
    assert_eq!(s.limits, limits());
    let (own, _rt) = view_with(None);
    assert!(own.usage_source().is_none());
}

#[test]
fn a_tab_whose_report_has_no_windows_is_no_source() {
    let (v, _rt) = view_with(Some(Limits::default()));
    assert!(v.usage_source().is_none());
}

#[test]
fn limits_come_only_from_the_window_profile_and_reset_on_a_switch() {
    use mono_agents::harness::profiles::Profile;
    let (mut v, _rt) = view_with(None);
    let named = |n: &str| Profile {
        name: n.into(),
        config_dir: format!("/home/u/.claude-{n}").into(),
        git: None,
    };
    v.session_page.choose(crate::views::session::Launch {
        profiles: vec![named("Work"), named("Home")],
        ..crate::views::session::Launch::default()
    });
    seat(&mut v, Some("Home"), limits());
    let _ = v.set_window_profile(Some("Work".into()));
    assert_eq!(
        v.usage_source(),
        None,
        "Home's limits never show under Work"
    );
    {
        let mut ui = simulator(v.usage_item(L).unwrap());
        assert!(ui.find(format!("Work · {NO_DATA}").as_str()).is_ok());
    }
    let _ = v.set_window_profile(Some("Home".into()));
    assert_eq!(v.usage_source().unwrap().account, "Home");
}

#[test]
fn the_chip_reads_account_bar_and_summary_in_order_and_a_press_toggles() {
    let (v, _rt) = view_with(Some(limits()));
    let mut ui = simulator(v.usage_item(L).unwrap());
    let account = ui.find("acme").unwrap().bounds();
    let fill = ui.find(Id::new(CHIP_BAR_ID)).unwrap().bounds();
    let summary = ui.find("5h 11% · 7d 65%").unwrap().bounds();
    assert!(account.x + account.width <= fill.x, "{account:?} {fill:?}");
    assert!(fill.x + fill.width <= summary.x, "{fill:?} {summary:?}");
    let sent = click(v.usage_item(L).unwrap(), "5h 11% · 7d 65%");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("ToggleUsage"), "{sent:?}");
}

#[test]
fn the_chip_bar_is_forty_pixels_and_filled_as_the_worst_share() {
    for (share, want) in [(65.0, 26.0), (100.0, 40.0), (10.0, 4.0)] {
        let l = Limits {
            windows: vec![
                window("five_hour", Some(5.0), None),
                window("seven_day", Some(share), None),
            ],
            limited: false,
            refused: None,
        };
        let el = container(chip(L, &seen(l), NOW, Msg::ToggleUsage));
        let mut ui = simulator(el);
        let fill = ui.find(Id::new(CHIP_BAR_ID)).unwrap().bounds();
        assert!((fill.width - want).abs() < 0.6, "{share}: {fill:?}");
        assert!((fill.height - CHIP_BAR_H).abs() < 0.5, "{fill:?}");
    }
}

#[test]
fn a_chip_without_a_share_has_no_bar() {
    let l = Limits {
        windows: vec![window("five_hour", None, None)],
        limited: false,
        refused: None,
    };
    let mut ui = simulator(chip(L, &seen(l), NOW, Msg::ToggleUsage));
    assert!(ui.find(Id::new(CHIP_BAR_ID)).is_err());
    assert!(ui.find("5h").is_ok());
}

#[test]
fn the_chip_x_is_where_the_status_bar_draws_the_chip() {
    for (ui_px, with_ci) in [(13.0, false), (13.0, true), (16.0, false), (16.0, true)] {
        let l = look(ui_px);
        let (mut v, _rt) = view_with(Some(limits()));
        if with_ci {
            let _ = v.apply(model::Msg::Pipeline(Some(Box::new((1, pipeline())))));
        }
        let bar = Row::with_children(v.status_left(l)).spacing(status::SPACING);
        let mut ui = simulator(container(bar).padding([0.0, status::EDGE]));
        let account = ui.find("acme").unwrap().bounds();
        let x = v.usage_chip_x(l);
        assert!(
            (account.x - status::PAD - x).abs() < 0.5,
            "{ui_px} {with_ci}: {account:?} {x}"
        );
    }
}

#[test]
fn the_popover_shows_every_line_the_owner_asked_for() {
    let close = Msg::ToggleUsage;
    let mut s = seen(limits());
    s.at = Some(NOW - 180);
    let mut ui = simulator(body(L, &s, (NOW, &LocalZone::utc()), TEXT_MUTED, &close));
    for text in [
        "Claude Code usage",
        "Updated 07:57 · 3m ago",
        "Live session · Fix limits window",
        "Account acme",
        "5-hour limit",
        "11 % used",
        "89 % remaining",
        "Resets in 4h 37m",
        "Weekly limit",
        "65 % used",
        "35 % remaining",
        "Resets in 2d 9h",
    ] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
    assert!(ui.find("a request was refused for this limit").is_err());
}

#[test]
fn a_window_without_a_share_shows_the_title_and_a_dash_only() {
    let l = Limits {
        windows: vec![window("seven_day_opus", None, None)],
        limited: false,
        refused: None,
    };
    let close = Msg::ToggleUsage;
    let mut ui = simulator(body(
        L,
        &seen(l),
        (NOW, &LocalZone::utc()),
        TEXT_MUTED,
        &close,
    ));
    assert!(ui.find("Weekly opus limit").is_ok());
    assert!(ui.find("—").is_ok());
    assert!(ui.find(Id::new(BAR_IDS[0])).is_err(), "no bar");
    assert!(ui.find("Updated 08:00 · just now").is_ok());
}

#[test]
fn a_refused_request_is_a_red_line_under_the_worst_window_only() {
    let mut l = limits();
    l.limited = true;
    let close = Msg::ToggleUsage;
    let col = body(L, &seen(l), (NOW, &LocalZone::utc()), TEXT_MUTED, &close);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WIN, col);
    let line = ui
        .find("a request was refused for this limit")
        .unwrap()
        .bounds();
    let weekly = ui.find("Weekly limit").unwrap().bounds();
    let five = ui.find("5-hour limit").unwrap().bounds();
    assert!(line.y > weekly.y && line.y > five.y, "{line:?}");
    let remaining = ui.find("35 % remaining").unwrap().bounds();
    assert!(line.y > remaining.y, "the weekly card holds it");
}

#[test]
fn a_reset_in_the_past_says_when_and_that_the_share_is_outdated() {
    let l = Limits {
        windows: vec![window("five_hour", Some(97.0), Some(NOW - 5))],
        limited: false,
        refused: None,
    };
    let close = Msg::ToggleUsage;
    let mut ui = simulator(body(
        L,
        &seen(l),
        (NOW, &LocalZone::utc()),
        TEXT_MUTED,
        &close,
    ));
    assert!(ui.find("Reset at 07:59").is_ok());
    assert!(ui.find(OUTDATED).is_ok());
    assert!(ui.find("97 % used").is_ok(), "the old share stays, muted");
    assert!(ui.find("Resets now").is_err());
    assert!(ui.find("3 % remaining").is_err());
}

#[test]
fn the_x_sends_the_toggle() {
    let close = Msg::ToggleUsage;
    let sent = click(
        body(
            L,
            &seen(limits()),
            (NOW, &LocalZone::utc()),
            TEXT_MUTED,
            &close,
        ),
        "×",
    );
    assert!(sent[0].contains("ToggleUsage"), "{sent:?}");
}

#[test]
fn each_bar_fills_its_share_of_the_card_at_13_and_16_px() {
    for ui in [13.0, 16.0] {
        let l = look(ui);
        let close = Msg::ToggleUsage;
        let el = popover::card(
            l,
            CARD_ID,
            body(
                l,
                &seen(limits()),
                (NOW, &LocalZone::utc()),
                TEXT_MUTED,
                &close,
            ),
            width(l),
            900.0,
        );
        let mut sim = iced_test::Simulator::with_size(crate::testing::settings(), WIN, el);
        let card = sim.find(Id::new(CARD_ID)).unwrap().bounds();
        assert!((card.width - width(l)).abs() < 0.5, "{card:?}");
        let five = sim.find(Id::new(BAR_IDS[0])).unwrap().bounds();
        let week = sim.find(Id::new(BAR_IDS[1])).unwrap().bounds();
        let ratio = week.width / five.width;
        assert!((ratio - 65.0 / 11.0).abs() < 0.05, "{ui}: {ratio}");
        assert!(
            five.x >= card.x && week.x + week.width <= card.x + card.width,
            "{ui}"
        );
        assert!((five.height - BAR_H).abs() < 0.5, "{five:?}");
        assert!(five.y < week.y, "five-hour card first");
        assert!(card.height <= 900.0, "{ui}: {card:?}");
    }
}

#[test]
fn the_larger_font_makes_the_card_taller_and_wider() {
    let close = Msg::ToggleUsage;
    let size = |l: Look| {
        let el = popover::card(
            l,
            CARD_ID,
            body(
                l,
                &seen(limits()),
                (NOW, &LocalZone::utc()),
                TEXT_MUTED,
                &close,
            ),
            width(l),
            900.0,
        );
        let mut sim = iced_test::Simulator::with_size(crate::testing::settings(), WIN, el);
        sim.find(Id::new(CARD_ID)).unwrap().bounds()
    };
    let (small, big) = (size(look(13.0)), size(look(16.0)));
    assert!(
        big.width > small.width && big.height > small.height,
        "{small:?} {big:?}"
    );
}

#[test]
fn the_popover_opens_at_the_chip_and_ends_at_the_status_bar_top() {
    let (mut v, _rt) = view_with(Some(limits()));
    open(&mut v);
    let b = bounds_of(v.usage_view(L).unwrap(), WIN, CARD_ID);
    let x = v.usage_chip_x(L);
    assert!((b.x - x).abs() < 0.5, "{b:?} {x}");
    let top = WIN.height - L.status() - 1.0;
    assert!((b.y + b.height - top).abs() < 0.5, "{b:?} {top}");
}

#[test]
fn the_popover_stays_inside_a_narrow_window() {
    let (mut v, _rt) = view_with(Some(limits()));
    open(&mut v);
    let narrow = Size::new(340.0, 700.0);
    let b = bounds_of(v.usage_view(L).unwrap(), narrow, CARD_ID);
    assert!(b.x >= 0.0 && b.x + b.width <= narrow.width + 0.5, "{b:?}");
}

#[test]
fn the_popover_is_drawn_only_while_open() {
    let (mut v, _rt) = view_with(Some(limits()));
    assert!(v.usage_view(L).is_none());
    open(&mut v);
    assert!(v.usage_view(L).is_some());
    open(&mut v);
    assert!(v.usage_view(L).is_none());
}

#[test]
fn escape_closes_the_popover_and_a_second_one_is_not_taken() {
    let (mut v, _rt) = view_with(Some(limits()));
    open(&mut v);
    let _ = v.apply(model::Msg::Escape);
    assert!(v.usage_view(L).is_none());
}

#[test]
fn opening_the_popover_closes_the_ci_jobs() {
    let (mut v, _rt) = view_with(Some(limits()));
    let _ = v.apply(model::Msg::Pipeline(Some(Box::new((1, pipeline())))));
    let _ = v.apply(model::Msg::ToggleCi);
    assert!(v.model.ci_open());
    open(&mut v);
    assert!(!v.model.ci_open() && v.usage_view(L).is_some());
}

#[test]
fn after_a_pipeline_the_chip_starts_after_the_ci_item() {
    let (mut v, _rt) = view_with(Some(limits()));
    let bare = v.usage_chip_x(L);
    assert!((bare - v.ci_chip_x(L)).abs() < f32::EPSILON);
    let _ = v.apply(model::Msg::Pipeline(Some(Box::new((1, pipeline())))));
    assert!(v.usage_chip_x(L) > bare + 40.0);
}

fn pipeline() -> mono_agents::forge::Pipeline {
    use mono_agents::forge::{Pipeline, Status};
    Pipeline {
        number: 12,
        url: "https://forge.example.com/acme/x/-/pipelines/12".into(),
        branch: "feat/x".into(),
        status: Status::Success,
        stages: Vec::new(),
        jobs: Vec::new(),
    }
}

#[test]
fn the_refusal_stands_under_the_window_the_event_names() {
    let mut l = limits();
    l.limited = true;
    l.refused = Some("five_hour".into());
    let col = body(
        L,
        &seen(l),
        (NOW, &LocalZone::utc()),
        TEXT_MUTED,
        &Msg::ToggleUsage,
    );
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WIN, col);
    let line = ui
        .find("a request was refused for this limit")
        .unwrap()
        .bounds();
    let five = ui.find("11 % used").unwrap().bounds();
    let weekly = ui.find("Weekly limit").unwrap().bounds();
    assert!(line.y > five.y && line.y < weekly.y, "{line:?} {weekly:?}");
}

#[test]
fn a_stored_report_says_so_with_the_date_it_was_recorded() {
    let mut s = seen(limits());
    s.stored = true;
    s.at = Some(NOW - 2 * 86_400);
    let mut ui = simulator(body(
        L,
        &s,
        (NOW, &LocalZone::utc()),
        TEXT_MUTED,
        &Msg::ToggleUsage,
    ));
    assert!(ui.find("Stored session · Fix limits window").is_ok());
    assert!(ui.find("Updated 01-13 08:00 · 2d ago").is_ok());
    s.at = None;
    let mut ui = simulator(body(
        L,
        &s,
        (NOW, &LocalZone::utc()),
        TEXT_MUTED,
        &Msg::ToggleUsage,
    ));
    assert!(ui.find("Updated: time unknown").is_ok());
    assert!(ui.find("Updated 08:00 · just now").is_err());
}

#[test]
fn a_replayed_tab_is_a_stored_source_and_a_live_tab_wins() {
    use mono_agents::harness::Replayed;
    use mono_core::domain::SessionId;
    let (mut v, _rt) = view_with(None);
    let events = vec![Replayed::Event(SessionEvent::Limits(limits()))];
    let _ = v.session_page.model.open_stored(
        "t".into(),
        SessionId::new(),
        events,
        crate::views::session::model::Origin::default(),
    );
    v.refresh_usage();
    assert!(v.usage_source().unwrap().stored);
    let mut live = limits();
    live.windows[0].used = Some(50.0);
    seat(&mut v, Some("acme"), live.clone());
    let s = v.usage_source().unwrap();
    assert!(!s.stored && s.limits == live);
}

#[test]
fn opening_the_jobs_from_the_palette_or_the_chip_closes_the_usage_popover() {
    use crate::views::repo::model::RepoAction;
    let (mut v, _rt) = view_with(Some(limits()));
    let _ = v.apply(model::Msg::Pipeline(Some(Box::new((1, pipeline())))));
    open(&mut v);
    assert!(v.usage_view(L).is_some());
    let _ = v.perform(RepoAction::ToggleCiJobs);
    assert!(v.model.ci_open() && v.usage_view(L).is_none());
    open(&mut v);
    let _ = v.apply(model::Msg::ToggleCi);
    assert!(v.usage_view(L).is_none());
}

#[test]
fn escape_closes_the_topmost_card_first() {
    let (mut v, _rt) = view_with(Some(limits()));
    open(&mut v);
    let _ = v.apply(model::Msg::Finder(model::FinderMsg::Open));
    assert!(v.model.above_status_open());
    let _ = v.apply(model::Msg::Escape);
    assert!(!v.model.above_status_open(), "the finder closed first");
    assert!(v.usage_view(L).is_some(), "the usage popover stays");
    let _ = v.apply(model::Msg::Escape);
    assert!(v.usage_view(L).is_none());
}

const SESSION: &str = include_str!("../../../../../../tests/fixtures/claude/session.jsonl");
const TWO_TURNS: &str = include_str!("../../../../../../tests/fixtures/claude/two-turns.jsonl");

fn replayed(lines: &str) -> Vec<mono_agents::harness::Replayed> {
    let mut turns = mono_agents::harness::claude::Turns::default();
    lines
        .lines()
        .flat_map(|l| turns.events(l).unwrap_or_default())
        .map(mono_agents::harness::Replayed::Event)
        .collect()
}

fn open_stored(v: &mut RepoView, title: &str, lines: &str) {
    let _ = v.session_page.model.open_stored(
        title.into(),
        mono_core::domain::SessionId::new(),
        replayed(lines),
        crate::views::session::model::Origin::default(),
    );
}

fn of_profile(dir: &std::path::Path, name: &str, profile: &str) {
    let store = mono_core::store::Store::open(&dir.join("m.db")).unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO session (id, harness, model, started_at, transcript_path, profile) \
             VALUES (?1, 'claude', 'm', '2026-11-15T00:00:00Z', ?2, ?3)",
            rusqlite::params![name, format!("{name}.jsonl"), profile],
        )
        .unwrap();
}

fn on_disk_of(dir: &std::path::Path, lines: &str, profile: &str) -> std::path::PathBuf {
    let name = mono_core::domain::SessionId::new().0.to_string();
    of_profile(dir, &name, profile);
    on_disk(dir, &name, lines)
}

fn under(v: &mut RepoView, name: &str, config: &std::path::Path) {
    let p = mono_agents::harness::profiles::Profile {
        name: name.into(),
        config_dir: config.to_owned(),
        git: None,
    };
    v.session_page.choose(crate::views::session::Launch {
        profile: Some(p.clone()),
        profiles: vec![p.clone()],
        ..crate::views::session::Launch::default()
    });
    let _ = crate::views::repo::tests::pump(v, |v| v.set_window_profile(Some(name.into())));
    let mut loaded = (*v.start.loaded).clone();
    loaded.profiles = vec![p];
    v.start.loaded = std::sync::Arc::new(loaded);
}

fn on_disk(dir: &std::path::Path, name: &str, lines: &str) -> std::path::PathBuf {
    let sessions = dir.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    let path = sessions.join(format!("{name}.jsonl"));
    fs::write(&path, lines).unwrap();
    path
}

#[test]
fn a_local_clock_is_the_time_today_and_the_date_on_another_day() {
    let kyiv = LocalZone::fixed(time::UtcOffset::from_hms(2, 0, 0).unwrap());
    assert_eq!(clock(NOW - 60, NOW, &LocalZone::utc()), "07:59");
    assert_eq!(clock(NOW - 60, NOW, &kyiv), "09:59");
    assert_eq!(clock(NOW - 9 * 3600, NOW, &LocalZone::utc()), "01-14 23:00");
    assert_eq!(clock(NOW - 9 * 3600, NOW, &kyiv), "01:00");
}

#[test]
fn a_replayed_report_keeps_the_time_of_its_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = on_disk(dir.path(), "a", SESSION);
    let (_, want) = limits::last_in(&path, 1 << 20).unwrap().unwrap();
    let (mut v, _rt) = view_with(None);
    open_stored(&mut v, "Old one", SESSION);
    let s = v.usage_source().unwrap();
    assert!(want.is_some());
    assert_eq!(s.at, want, "the same time as the disk scan");
    assert!(s.stored);
    assert_eq!(s.title, "Old one");
}

#[test]
fn among_stored_tabs_the_newest_report_wins_not_the_last_tab() {
    let (mut v, _rt) = view_with(None);
    open_stored(&mut v, "Newer", TWO_TURNS);
    open_stored(&mut v, "Older", SESSION);
    v.refresh_usage();
    let s = v.usage_source().unwrap();
    assert_eq!(s.title, "Newer");
    let (shown, _) = v.usage.seen.as_ref().unwrap();
    assert_eq!(shown.title, "Newer");
}

#[test]
fn an_older_report_never_replaces_a_newer_one() {
    let mut u = Usage::default();
    let now = Instant::now();
    assert!(u.absorb(Some(seen(limits())), now));
    let mut old = seen(limits());
    old.at = Some(NOW - 600);
    old.limits.windows[0].used = Some(3.0);
    assert!(!u.absorb(Some(old), now));
    assert_eq!(u.seen.as_ref().unwrap().0.at, Some(NOW));
    let mut new = seen(limits());
    new.at = Some(NOW + 60);
    assert!(u.absorb(Some(new), now));
    assert_eq!(u.seen.as_ref().unwrap().0.at, Some(NOW + 60));
}

#[test]
fn the_refresh_button_stands_left_of_the_x_and_sends_a_refresh() {
    let close = Msg::ToggleUsage;
    let glyph = Ui::ArrowsClockwise.glyph().to_string();
    let el = body(
        L,
        &seen(limits()),
        (NOW, &LocalZone::utc()),
        TEXT_MUTED,
        &close,
    );
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WIN, el);
    let refresh = ui.find(glyph.as_str()).unwrap().bounds();
    let x = ui.find("×").unwrap().bounds();
    assert!(refresh.x + refresh.width <= x.x, "{refresh:?} {x:?}");
    assert!(
        (refresh.center_y() - x.center_y()).abs() < 4.0,
        "{refresh:?} {x:?}"
    );
    let sent = click(
        body(
            L,
            &seen(limits()),
            (NOW, &LocalZone::utc()),
            TEXT_MUTED,
            &close,
        ),
        &glyph,
    );
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("RefreshUsage"), "{sent:?}");
}

#[test]
fn a_running_refresh_says_so_and_takes_no_second_press() {
    let close = Msg::ToggleUsage;
    let glyph = Ui::ArrowsClockwise.glyph().to_string();
    let running = status(Refresh::Running);
    let mut ui = simulator(body(
        L,
        &seen(limits()),
        (NOW, &LocalZone::utc()),
        &running,
        &close,
    ));
    assert!(ui.find(REFRESHING).is_ok());
    let _ = ui.click(glyph.as_str());
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_failed_refresh_is_a_line_and_a_check_says_nothing_newer() {
    let close = Msg::ToggleUsage;
    let failed = status(Refresh::Failed(
        "cannot read the transcripts: denied".into(),
    ));
    let mut ui = simulator(body(
        L,
        &seen(limits()),
        (NOW, &LocalZone::utc()),
        &failed,
        &close,
    ));
    assert!(ui.find("cannot read the transcripts: denied").is_ok());
    let checked = status(Refresh::Checked(NOW));
    let mut ui = simulator(body(
        L,
        &seen(limits()),
        (NOW, &LocalZone::utc()),
        &checked,
        &close,
    ));
    assert!(ui.find("Checked 08:00 · nothing newer").is_ok());
}

#[test]
fn reading_the_disk_finds_the_newest_report_and_names_its_profile() {
    let dir = tempfile::tempdir().unwrap();
    on_disk_of(dir.path(), SESSION, "Work");
    let newer = on_disk_of(dir.path(), TWO_TURNS, "Work");
    let (_, want) = limits::last_in(&newer, 1 << 20).unwrap().unwrap();
    let s = read_newest(&dir.path().join("m.db")).unwrap().unwrap();
    assert!(!s.fetched);
    assert_eq!(s.at, want);
    assert!(s.stored && s.account == "Work", "{s:?}");
    let stray = tempfile::tempdir().unwrap();
    on_disk(
        stray.path(),
        &mono_core::domain::SessionId::new().0.to_string(),
        TWO_TURNS,
    );
    assert_eq!(
        read_newest(&stray.path().join("m.db")).unwrap(),
        None,
        "a transcript of no profile is nobody's limits"
    );
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(read_newest(&empty.path().join("m.db")).unwrap(), None);
}

fn disk_view(dir: &std::path::Path) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        Some(dir.join("m.db")),
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    crate::testing::load_fonts();
    v.model.snapshot = Some(at(1));
    (v, rt)
}

#[test]
fn a_refresh_press_replaces_an_old_report_with_the_newest_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    on_disk_of(dir.path(), TWO_TURNS, "Work");
    let (mut v, _rt) = disk_view(dir.path());
    under(&mut v, "Work", &dir.path().join("no-config"));
    seat(&mut v, Some("Work"), limits());
    open(&mut v);
    let before = v.usage.seen.as_ref().unwrap().0.at;
    let sent = crate::views::repo::tests::pump(&mut v, |v| v.update(Msg::RefreshUsage));
    assert!(
        sent.iter()
            .any(|m| matches!(m, Msg::UsageRead(Ok(r)) if r.seen.is_some())),
        "{sent:?}"
    );
    let (now, _) = v.usage.seen.as_ref().unwrap();
    assert!(now.at > before, "{:?} > {before:?}", now.at);
    assert_eq!(v.usage.status.state, Refresh::Idle);
    let again = crate::views::repo::tests::pump(&mut v, |v| v.update(Msg::RefreshUsage));
    assert!(!again.is_empty());
    assert!(
        matches!(v.usage.status.state, Refresh::Checked(_)),
        "{:?}",
        v.usage.status.state
    );
}

#[test]
fn a_failed_read_is_an_error_line_and_a_second_press_waits_for_the_first() {
    let (mut v, _rt) = view_with(Some(limits()));
    under(&mut v, "acme", std::path::Path::new("/srv/acme"));
    let _ = v.update(Msg::RefreshUsage);
    assert_eq!(v.usage.status.state, Refresh::Running);
    let _ = v.update(Msg::RefreshUsage);
    assert_eq!(v.usage.status.state, Refresh::Running);
    let _ = v.update(Msg::UsageRead(Err("no session store".into())));
    assert_eq!(
        v.usage.status,
        Status {
            state: Refresh::Failed("no session store".into()),
            unavailable: true,
        }
    );
}

const CACHED: &str = include_str!("../../../../../../tests/fixtures/claude/cached-usage.json");
const FETCHED: i64 = 1_794_757_500;

fn config_body() -> String {
    format!(r#"{{"numStartups": 3, "cachedUsageUtilization": {CACHED}}}"#)
}

fn config_dir_with(body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".claude.json"), body).unwrap();
    dir
}

#[test]
fn a_refresh_reads_the_account_data_first_and_the_transcripts_without_it() {
    let config = config_dir_with(&config_body());
    let cache = config.path().join(".claude.json");
    let r = read_refresh(Some(&cache), None, "acme".into()).unwrap();
    assert!(r.account_data);
    let s = r.seen.unwrap();
    assert!(s.fetched && !s.stored && s.account == "acme", "{s:?}");
    assert_eq!(s.at, Some(FETCHED));
    assert_eq!(s.limits.summary(), "5h 59% · 7d 76% · 7d Fable 33%");
    let disk = tempfile::tempdir().unwrap();
    on_disk_of(disk.path(), SESSION, "acme");
    let db = disk.path().join("m.db");
    let missing = disk.path().join("none.json");
    let r = read_refresh(Some(&missing), Some(&db), "acme".into()).unwrap();
    assert!(!r.account_data);
    assert!(r.seen.is_some_and(|s| s.stored && !s.fetched));
    let other = read_refresh(Some(&missing), Some(&db), "Personal".into()).unwrap();
    assert_eq!(
        other.seen, None,
        "acme's transcript is not Personal's limits"
    );
    assert_eq!(
        read_refresh(None, None, "acme".into()),
        Err("no session store".to_owned())
    );
}

#[test]
fn the_account_data_names_its_source_and_fetch_time() {
    let mut s = seen(limits());
    s.fetched = true;
    s.title = String::new();
    s.at = Some(NOW - 120);
    let mut ui = simulator(body(
        L,
        &s,
        (NOW, &LocalZone::utc()),
        TEXT_MUTED,
        &Msg::ToggleUsage,
    ));
    assert!(ui.find("Account data from Claude Code").is_ok());
    assert!(ui.find("Updated 07:58 · 2m ago").is_ok());
    assert!(ui.find(UNAVAILABLE).is_err());
    let fell_back = Status {
        state: Refresh::Idle,
        unavailable: true,
    };
    let mut ui = simulator(body(
        L,
        &seen(limits()),
        (NOW, &LocalZone::utc()),
        &fell_back,
        &Msg::ToggleUsage,
    ));
    assert!(ui.find(UNAVAILABLE).is_ok());
}

#[test]
fn the_cache_of_the_window_profile_is_read_and_never_the_home_one() {
    let (mut v, _rt) = view_with(Some(limits()));
    v.wiring.home = mono_agents::harness::profiles::Home(Some("/home/u".into()));
    assert_eq!(v.usage_cache("own"), None, "no such profile, no home file");
    assert_eq!(v.usage_cache("acme"), None, "no such profile");
    let work = std::path::PathBuf::from("/srv/work");
    under(&mut v, "acme", &work);
    assert_eq!(v.usage_cache("acme"), Some(work.join(".claude.json")));
}

#[test]
fn a_refresh_press_shows_the_account_data_when_it_is_newer() {
    let disk = tempfile::tempdir().unwrap();
    let config = config_dir_with(&config_body());
    let (mut v, _rt) = disk_view(disk.path());
    under(&mut v, "Work", config.path());
    seat(&mut v, Some("Work"), limits());
    open(&mut v);
    let _ = crate::views::repo::tests::pump(&mut v, |v| v.update(Msg::RefreshUsage));
    let (shown, _) = v.usage.seen.as_ref().unwrap();
    assert!(shown.fetched, "{shown:?}");
    assert_eq!(shown.at, Some(FETCHED));
    assert_eq!(v.usage.status, status(Refresh::Idle));
}

#[test]
fn without_account_data_the_refresh_says_so_and_reads_the_transcripts() {
    let disk = tempfile::tempdir().unwrap();
    on_disk_of(disk.path(), TWO_TURNS, "Work");
    let config = config_dir_with(r#"{"numStartups": 3}"#);
    let (mut v, _rt) = disk_view(disk.path());
    under(&mut v, "Work", config.path());
    seat(&mut v, Some("Work"), Limits::default());
    open_stored(&mut v, "Older", SESSION);
    v.refresh_usage();
    let _ = crate::views::repo::tests::pump(&mut v, |v| v.update(Msg::RefreshUsage));
    assert!(v.usage.status.unavailable);
    let (shown, _) = v.usage.seen.as_ref().unwrap();
    assert!(shown.stored && !shown.fetched, "{shown:?}");
}

#[test]
fn the_chip_names_a_reset_window_outdated_and_bars_only_fresh_ones() {
    let l = Limits {
        windows: vec![
            window("five_hour", Some(97.0), Some(NOW - 5)),
            window("seven_day", Some(35.0), Some(NOW + 3600)),
        ],
        limited: false,
        refused: None,
    };
    assert_eq!(chip_summary(&l, NOW), "5h outdated · 7d 35%");
    assert_eq!(
        chip_summary(&l, NOW - 10),
        l.summary(),
        "before the reset: as before"
    );
    assert_eq!(
        fresh_worst(&l, NOW).map(|w| w.name.as_str()),
        Some("seven_day")
    );
    let mut ui = simulator(container(chip(L, &seen(l.clone()), NOW, Msg::ToggleUsage)));
    assert!(ui.find("5h outdated · 7d 35%").is_ok());
    let fill = ui.find(Id::new(CHIP_BAR_ID)).unwrap().bounds();
    assert!((fill.width - CHIP_BAR * 0.35).abs() < 0.6, "{fill:?}");
    let mut all = l;
    all.windows[1].resets_at = Some(NOW - 1);
    assert_eq!(chip_summary(&all, NOW), "5h outdated · 7d outdated");
    let mut ui = simulator(container(chip(L, &seen(all), NOW, Msg::ToggleUsage)));
    assert!(
        ui.find(Id::new(CHIP_BAR_ID)).is_err(),
        "no fresh share, no bar"
    );
}

#[test]
fn a_switch_to_a_profile_shows_its_account_data_without_a_press() {
    let disk = tempfile::tempdir().unwrap();
    let work = config_dir_with(&config_body());
    let personal = config_dir_with(r#"{"numStartups": 3}"#);
    let (mut v, _rt) = disk_view(disk.path());
    let profile = |name: &str, dir: &std::path::Path| mono_agents::harness::profiles::Profile {
        name: name.into(),
        config_dir: dir.to_owned(),
        git: None,
    };
    v.session_page.choose(crate::views::session::Launch {
        profiles: vec![
            profile("Work", work.path()),
            profile("Personal", personal.path()),
        ],
        ..crate::views::session::Launch::default()
    });
    let _ = crate::views::repo::tests::pump(&mut v, |v| v.set_window_profile(Some("Work".into())));
    let (shown, _) = v.usage.seen.as_ref().expect("Work's account data");
    assert!(shown.fetched && shown.account == "Work", "{shown:?}");
    assert_eq!(shown.at, Some(FETCHED));
    let _ =
        crate::views::repo::tests::pump(&mut v, |v| v.set_window_profile(Some("Personal".into())));
    assert_eq!(v.usage.seen, None, "Personal has no data, Work's is gone");
    let mut ui = simulator(v.usage_item(L).unwrap());
    assert!(ui.find(format!("Personal · {NO_DATA}").as_str()).is_ok());
}

#[test]
fn a_clock_and_a_card_date_wear_the_offset_of_their_own_side_of_a_switch() {
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    let summer = 1_784_116_800;
    assert_eq!(clock(summer, summer, &kyiv), "15:00");
    let winter = 1_768_478_400;
    assert_eq!(clock(winter, winter, &kyiv), "14:00");
    assert_eq!(clock(summer - 200 * 86_400, summer, &kyiv), "12-27 14:00");
}
