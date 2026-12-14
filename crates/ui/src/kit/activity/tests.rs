use std::time::{Duration, Instant};

use iced::widget::canvas::{Event, Program};
use iced::{Rectangle, Size, mouse, window};

use super::*;
use crate::theme::Look;

const ALL: [Mark; 7] = [
    Mark::Thinking,
    Mark::Tool,
    Mark::Waiting,
    Mark::Question,
    Mark::Done,
    Mark::Failed,
    Mark::Idle,
];

const BOUNDS: Rectangle = Rectangle {
    x: 0.0,
    y: 0.0,
    width: 64.0,
    height: 16.0,
};

fn at(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn redraw(now: Instant) -> Event {
    Event::Window(window::Event::RedrawRequested(now))
}

fn look(motion: bool) -> Look {
    Look {
        motion,
        ..Look::DEFAULT
    }
}

#[test]
fn only_running_work_moves_and_each_mark_has_its_colour() {
    let moving: Vec<Mark> = ALL.into_iter().filter(|m| m.moves()).collect();
    assert_eq!(moving, [Mark::Thinking, Mark::Tool]);
    let tones = ALL.map(|m| m.tone(Look::DEFAULT));
    assert_eq!(
        tones,
        [
            theme::TEXT_MUTED,
            theme::ACCENT,
            theme::WAITING,
            theme::QUESTION,
            theme::ADDED,
            theme::ERROR,
            theme::TEXT_FAINT
        ]
    );
}

#[test]
fn the_light_crosses_the_words_at_constant_speed_and_starts_again() {
    let width = 120.0;
    assert!((light(at(0), width) + LIGHT).abs() < 1e-4, "enters left");
    let end = light(at(2199), width);
    assert!(end > width + LIGHT - 1.0, "leaves right: {end}");
    let quarter = light(PASS / 4, width) - light(at(0), width);
    let half = light(PASS / 2, width) - light(PASS / 4, width);
    assert!((quarter - half).abs() < 1e-3, "linear");
    assert!(
        (light(PASS, width) - light(at(0), width)).abs() < 1e-3,
        "again"
    );
}

#[test]
fn a_light_passes_only_with_motion_on() {
    let now = Instant::now();
    let light = |motion| Light {
        font: crate::theme::ui_font(),
        look: look(motion),
        text: "working…".into(),
    };
    let ask = |l: &Light| {
        Program::<()>::update(
            l,
            &mut Clock::default(),
            &redraw(now),
            BOUNDS,
            mouse::Cursor::Unavailable,
        )
        .map(|a| a.into_inner().1)
    };
    assert_eq!(
        ask(&light(true)),
        Some(window::RedrawRequest::At(now + motion::AMBIENT_TICK))
    );
    assert_eq!(ask(&light(false)), None);
}

#[test]
fn the_words_stay_text_moving_or_still() {
    for mark in ALL {
        let el: iced::Element<'_, ()> = words(Look::DEFAULT, mark, "Bash cargo test".into());
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), Size::new(240.0, 24.0), el);
        assert!(ui.find("Bash cargo test").is_ok(), "{mark:?}");
    }
}

#[test]
fn each_status_mark_takes_its_status_token() {
    assert_eq!(
        [
            Mark::Tool,
            Mark::Waiting,
            Mark::Question,
            Mark::Done,
            Mark::Failed
        ]
        .map(|m| m.tone(Look::DEFAULT)),
        [
            theme::WORKING,
            theme::WAITING,
            theme::QUESTION,
            theme::DONE,
            theme::FAILED
        ]
    );
}

#[test]
fn the_words_draw_moving_and_still() {
    for mark in ALL {
        for motion in [true, false] {
            let l = look(motion);
            let el: iced::Element<'_, ()> = words(l, mark, "Bash cargo test".into());
            let mut ui = iced_test::Simulator::with_size(
                crate::testing::settings(),
                Size::new(240.0, 24.0),
                el,
            );
            assert!(
                ui.snapshot(&l.iced_theme()).is_ok(),
                "{mark:?} motion {motion}"
            );
        }
    }
}
