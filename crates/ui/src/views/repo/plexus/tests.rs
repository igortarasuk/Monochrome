use std::time::{Duration, Instant};

use iced::widget::canvas::Program;
use iced::{Point, Rectangle, Size, mouse, window};

use super::*;
use crate::theme::Look;

const SIZES: [(f32, f32); 5] = [
    (640.0, 480.0),
    (1100.0, 700.0),
    (360.0, 640.0),
    (1920.0, 1080.0),
    (3840.0, 2160.0),
];

fn layout(w: f32, h: f32, seed: u64) -> Layout {
    let size = Size::new(w, h);
    Layout {
        size,
        seed,
        still: still_zone(size, Size::new(280.0, 300.0), 24.0),
        label_w: vec![80.0, 56.0, 120.0, 64.0, 90.0, 56.0, 70.0],
        label_h: 16.0,
        gap: 4.0,
        fade: 44.0,
    }
}

fn times() -> impl Iterator<Item = f32> {
    (0u16..240).map(|i| f32::from(i) * 0.5 + 0.013)
}

#[test]
fn a_frame_is_a_pure_function_of_time_size_and_seed() {
    for (w, h) in SIZES {
        let l = layout(w, h, 7);
        for t in [0.0, 1.5, 33.0, 600.0] {
            assert_eq!(frame(t, &l, None), frame(t, &l, None), "{w}x{h} at {t}");
        }
        assert_ne!(frame(0.0, &l, None), frame(10.0, &l, None), "it moves");
        assert_ne!(
            frame(3.0, &l, None),
            frame(3.0, &layout(w, h, 8), None),
            "the seed places it"
        );
    }
}

#[test]
fn nothing_is_drawn_outside_the_pane_or_inside_the_still_zone() {
    for (w, h) in SIZES {
        let l = layout(w, h, 42);
        let pane = Rectangle::with_size(l.size);
        for t in times() {
            let s = frame(t, &l, None);
            assert!(s.nodes.len() <= NODES);
            for n in &s.nodes {
                assert!(pane.contains(n.at), "{w}x{h} {t}: {n:?}");
                let r = NODE / 2.0;
                assert!(n.at.x - r >= 0.0 && n.at.x + r <= w, "{n:?}");
                assert!(n.at.y - r >= 0.0 && n.at.y + r <= h, "{n:?}");
                assert!(!l.still.contains(n.at), "{w}x{h} {t}: {n:?} is still");
            }
            for (a, b, alpha) in &s.edges {
                let (a, b) = (s.nodes[*a].at, s.nodes[*b].at);
                assert!(!crosses(a, b, l.still), "{t}: edge {a:?}-{b:?}");
                assert!(*alpha > 0.0 && *alpha <= EDGE_ALPHA);
            }
            for (ix, b, _) in &s.labels {
                assert!(*ix < l.label_w.len());
                assert!(b.x >= 0.0 && b.y >= 0.0, "{b:?}");
                assert!(b.x + b.width <= w && b.y + b.height <= h, "{b:?}");
                assert!(b.intersection(&l.still).is_none(), "{t}: {b:?}");
            }
        }
    }
}

#[test]
fn a_node_drifts_at_ambient_speed_and_fades_instead_of_jumping() {
    for (w, h) in SIZES {
        let l = layout(w, h, 3);
        let fastest = motion::AMBIENT_MIN.as_secs_f32();
        let dt = motion::AMBIENT_TICK.as_secs_f32();
        let step = (w / fastest).hypot(h / fastest) * dt + 0.01;
        for t in times() {
            let (a, b) = (frame(t, &l, None), frame(t + dt, &l, None));
            for n in &a.nodes {
                match b.nodes.iter().find(|m| m.ix == n.ix) {
                    Some(m) => {
                        assert!(n.at.distance(m.at) <= step, "{w}x{h} {t}: {n:?} {m:?}");
                        assert!((n.fade - m.fade).abs() < 0.2, "{n:?} {m:?}");
                    }
                    None => assert!(n.fade < 0.2, "{t}: {n:?} vanished"),
                }
            }
        }
    }
}

#[test]
fn every_node_moves_over_an_ambient_pass() {
    let l = layout(1100.0, 700.0, 11);
    let (a, b) = (frame(0.0, &l, None), frame(15.0, &l, None));
    let moved = a
        .nodes
        .iter()
        .filter(|n| {
            b.nodes
                .iter()
                .any(|m| m.ix == n.ix && m.at.distance(n.at) > 50.0)
        })
        .count();
    assert!(moved * 2 > a.nodes.len(), "{moved} of {}", a.nodes.len());
}

#[test]
fn one_frame_at_the_largest_scene_stays_under_the_work_cap() {
    let (w, h) = SIZES[SIZES.len() - 1];
    let l = layout(w, h, 5);
    let pull = Some(Pull {
        at: Point::new(w / 3.0, h / 3.0),
        amount: 1.0,
    });
    for t in times() {
        let s = frame(t, &l, pull);
        assert!(s.work <= WORK_CAP, "{t}: {} steps", s.work);
        assert!(s.edges.len() <= NODES * (NODES - 1) / 2);
        assert!(s.labels.len() <= LABELS);
    }
    assert_eq!(LABELS * LABEL_EVERY, NODES, "a quarter of the nodes");
}

#[test]
fn labels_go_on_a_quarter_of_the_nodes_and_none_without_rows() {
    let mut l = layout(1920.0, 1080.0, 9);
    let mut seen = std::collections::HashSet::new();
    for t in times() {
        for (ix, _, _) in frame(t, &l, None).labels {
            seen.insert(ix);
        }
    }
    assert!(seen.len() >= 5, "labels show: {seen:?}");
    l.label_w.clear();
    assert!(times().all(|t| frame(t, &l, None).labels.is_empty()));
}

#[test]
fn geometry_helpers_measure_distances() {
    let r = Rectangle::new(Point::new(10.0, 10.0), Size::new(10.0, 10.0));
    assert!(to_rect(Point::new(15.0, 15.0), r).abs() < 1e-6);
    assert!((to_rect(Point::new(23.0, 24.0), r) - 5.0).abs() < 1e-4);
    assert!(crosses(Point::new(0.0, 15.0), Point::new(30.0, 15.0), r));
    assert!(!crosses(Point::new(0.0, 0.0), Point::new(30.0, 0.0), r));
    assert!(!crosses(Point::new(0.0, 5.0), Point::new(5.0, 5.0), r));
    assert!((segment_to_rect(Point::new(0.0, 0.0), Point::new(30.0, 0.0), r) - 10.0).abs() < 1e-4);
    assert!(
        (to_segment(Point::new(5.0, 5.0), Point::ORIGIN, Point::ORIGIN) - 50f32.sqrt()).abs()
            < 1e-4
    );
    let far = Rectangle::new(Point::new(23.0, 24.0), Size::new(2.0, 2.0));
    assert!((between(r, far) - 5.0).abs() < 1e-4);
    assert!((fade(0.0, 10.0)).abs() < 1e-6 && (fade(20.0, 10.0) - 1.0).abs() < 1e-6);
    assert!((fade(1.0, 0.0) - 1.0).abs() < 1e-6 && fade(0.0, 0.0).abs() < 1e-6);
    assert!((tri(0.25) - 0.25).abs() < 1e-6 && (tri(1.5) - 0.5).abs() < 1e-6);
    assert!((tri(-0.25) - 0.25).abs() < 1e-6);
    let mut a = 1;
    let mut b = 1;
    assert_eq!(mix(&mut a), mix(&mut b));
    assert!((0.0..1.0).contains(&unit(&mut a)));
    assert!((to_f32(28) - 28.0).abs() < 1e-6);
}

#[test]
fn a_label_is_dropped_where_it_would_leave_the_pane() {
    let l = layout(640.0, 480.0, 1);
    let (b, shown) = label_box(Point::new(630.0, 20.0), 80.0, &l);
    assert!(shown.abs() < 1e-6, "{b:?}");
    let (b, shown) = label_box(Point::new(20.0, 20.0), 40.0, &l);
    assert!(shown > 0.0 && (b.x - (20.0 + NODE + l.gap)).abs() < 1e-6);
}

#[test]
fn the_zone_is_centred_and_the_graph_goes_first_when_small() {
    let z = still_zone(Size::new(400.0, 300.0), Size::new(200.0, 100.0), 10.0);
    assert_eq!(
        z,
        Rectangle::new(Point::new(90.0, 90.0), Size::new(220.0, 120.0))
    );
    let l = Look::DEFAULT;
    let block = Size::new(280.0, 320.0);
    assert!(fits(l, Size::new(1100.0, 700.0), block));
    assert!(!fits(l, Size::new(360.0, 700.0), block), "narrow: no graph");
    assert!(!fits(l, Size::new(1100.0, 340.0), block), "short: no graph");
    let empty = frame(1.0, &layout(2.0, 2.0, 1), None);
    assert!(empty.nodes.is_empty() && empty.work == 0);
}

fn plexus(motion: bool, live: bool) -> Plexus {
    Plexus {
        look: Look {
            motion,
            ..Look::DEFAULT
        },
        seed: 77,
        block: Size::new(260.0, 300.0),
        labels: vec![("acme".into(), 30.0), ("1a2b3c4d".into(), 52.0)],
        live,
    }
}

fn redraw(now: Instant) -> Event {
    Event::Window(window::Event::RedrawRequested(now))
}

const BOUNDS: Rectangle = Rectangle {
    x: 0.0,
    y: 0.0,
    width: 1100.0,
    height: 700.0,
};

#[test]
fn a_running_plexus_asks_for_the_next_tick_and_advances() {
    let p = plexus(true, true);
    let mut clock = Clock::default();
    let start = Instant::now();
    let action = Program::<()>::update(
        &p,
        &mut clock,
        &redraw(start),
        BOUNDS,
        mouse::Cursor::Unavailable,
    );
    let (_, ask, _) = action.expect("a tick").into_inner();
    assert_eq!(ask, window::RedrawRequest::At(start + motion::AMBIENT_TICK));
    let next = start + Duration::from_millis(33);
    let _ = Program::<()>::update(
        &p,
        &mut clock,
        &redraw(next),
        BOUNDS,
        mouse::Cursor::Unavailable,
    );
    assert_eq!(clock.t, Duration::from_millis(33));
    let late = next + Duration::from_secs(5);
    let _ = Program::<()>::update(
        &p,
        &mut clock,
        &redraw(late),
        BOUNDS,
        mouse::Cursor::Unavailable,
    );
    assert_eq!(clock.t, Duration::from_millis(33) + motion::AMBIENT_STEP);
}

#[test]
fn an_unfocused_window_pauses_the_drift() {
    let p = plexus(true, false);
    let mut clock = Clock {
        t: Duration::from_secs(4),
        last: Some(Instant::now()),
        ..Clock::default()
    };
    let now = Instant::now() + Duration::from_secs(1);
    let none = Program::<()>::update(
        &p,
        &mut clock,
        &redraw(now),
        BOUNDS,
        mouse::Cursor::Unavailable,
    );
    assert!(none.is_none(), "no tick while unfocused");
    assert_eq!((clock.t, clock.last), (Duration::from_secs(4), None));
    let live = plexus(true, true);
    let _ = Program::<()>::update(
        &live,
        &mut clock,
        &redraw(now),
        BOUNDS,
        mouse::Cursor::Unavailable,
    );
    assert_eq!(clock.t, Duration::from_secs(4));
}

#[test]
fn the_pull_eases_in_fast_and_out_at_base() {
    let p = plexus(true, true);
    let mut clock = Clock::default();
    let at = Point::new(400.0, 200.0);
    let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
    let _ = Program::<()>::update(&p, &mut clock, &moved, BOUNDS, mouse::Cursor::Available(at));
    assert!(clock.pull().is_none(), "nothing yet at the start");
    clock.t = motion::FAST / 2;
    let half = clock.pull().unwrap().amount;
    assert!(half > 0.5 && half < 1.0, "ease-out leads: {half}");
    clock.t = motion::FAST;
    assert!((clock.pull().unwrap().amount - 1.0).abs() < 1e-6);
    let left = Event::Mouse(mouse::Event::CursorLeft);
    let _ = Program::<()>::update(&p, &mut clock, &left, BOUNDS, mouse::Cursor::Unavailable);
    clock.t = motion::FAST + motion::BASE / 2;
    let out = clock.pull().unwrap().amount;
    assert!(out > 0.5 && out < 1.0, "ease-in trails: {out}");
    clock.t = motion::FAST + motion::BASE;
    assert!(clock.pull().is_none(), "released");
}

#[test]
fn the_plexus_draws_at_every_size() {
    for (w, h) in SIZES.into_iter().take(3) {
        let canvas = iced::widget::Canvas::new(plexus(true, true))
            .width(iced::Length::Fill)
            .height(iced::Length::Fill);
        let el: iced::Element<'_, ()> = canvas.into();
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), Size::new(w, h), el);
        assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok(), "{w}x{h}");
    }
}

#[test]
fn the_cursor_pulls_each_near_node_at_most_a_quarter_of_the_way() {
    let l = layout(1100.0, 700.0, 2);
    let reach = reach(l.size);
    let free = frame(4.0, &l, None);
    let at = free.nodes.iter().find(|n| n.fade >= 1.0).unwrap().at;
    let at = Point::new(at.x + 30.0, at.y + 10.0);
    let pulled = frame(4.0, &l, Some(Pull { at, amount: 1.0 }));
    let mut moved_any = false;
    for n in &free.nodes {
        let Some(m) = pulled.nodes.iter().find(|m| m.ix == n.ix) else {
            continue;
        };
        let d = n.at.distance(at);
        let moved = n.at.distance(m.at);
        assert!(moved <= PULL * d + 1e-3, "{n:?} moved {moved} of {d}");
        assert!(m.at.distance(at) <= d + 1e-3, "{n:?} moved away");
        if d >= reach {
            assert!(moved < 1e-3, "{n:?} is beyond reach");
        }
        moved_any |= moved > 1.0;
    }
    assert!(moved_any, "a near node came closer");
    let none = frame(4.0, &l, Some(Pull { at, amount: 0.0 }));
    assert_eq!(none, free, "no pull, no change");
}

#[test]
fn every_node_crosses_its_main_axis_in_one_ambient_pass() {
    let mut state = 99;
    for _ in 0..500 {
        let values = [(); 4].map(|()| unit(&mut state));
        let (vx, vy) = velocity(values);
        let crossing = 1.0 / vx.abs().max(vy.abs());
        let (lo, hi) = (
            motion::AMBIENT_MIN.as_secs_f32(),
            motion::AMBIENT_MAX.as_secs_f32(),
        );
        assert!(
            crossing >= lo - 1e-3 && crossing <= hi + 1e-3,
            "{values:?}: {crossing} s"
        );
    }
}

#[test]
fn no_two_labels_overlap() {
    for (w, h) in SIZES {
        let mut l = layout(w, h, 13);
        l.label_w = vec![200.0; LABELS];
        for t in times() {
            let s = frame(t, &l, None);
            for (i, (_, a, _)) in s.labels.iter().enumerate() {
                for (_, b, _) in &s.labels[i + 1..] {
                    assert!(a.intersection(b).is_none(), "{w}x{h} {t}: {a:?} {b:?}");
                }
            }
        }
    }
}

fn tick(p: &Plexus, clock: &mut Clock, now: Instant) -> bool {
    let event = redraw(now);
    Program::<()>::update(p, clock, &event, BOUNDS, mouse::Cursor::Unavailable).is_some()
}

#[test]
fn motion_off_freezes_the_frame_where_it_was_and_on_resumes_it() {
    let (on, off) = (plexus(true, true), plexus(true, true));
    let off = Plexus {
        look: Look {
            motion: false,
            ..off.look
        },
        ..off
    };
    let size = BOUNDS.size();
    let mut clock = Clock::default();
    let start = Instant::now();
    assert!(tick(&on, &mut clock, start));
    assert!(tick(&on, &mut clock, start + Duration::from_millis(80)));
    let held = clock.t;
    let shown = on.scene(&clock, size);
    assert_eq!(
        off.scene(&clock, size),
        shown,
        "off keeps the frame: no teleport"
    );
    for secs in [1, 17, 45, 3600] {
        assert!(
            !tick(&off, &mut clock, start + Duration::from_secs(secs)),
            "no ticks"
        );
        assert_eq!((clock.t, clock.last), (held, None));
        assert_eq!(off.scene(&clock, size), shown, "{secs} s: still");
    }
    let back = start + Duration::from_secs(4000);
    assert!(tick(&on, &mut clock, back));
    assert_eq!(clock.t, held, "on again: no jump");
    assert!(tick(&on, &mut clock, back + Duration::from_millis(33)));
    assert_eq!(clock.t, held + Duration::from_millis(33));
    let fresh = off.scene(&Clock::default(), size);
    let zero = frame(0.0, &off.layout(size), None);
    assert_eq!(
        fresh, zero,
        "a pane opened with motion off is the still graph"
    );
}
