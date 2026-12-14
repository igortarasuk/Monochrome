use super::*;

fn cells(f: &Frame) -> impl Iterator<Item = (usize, usize, u8)> + '_ {
    f.iter()
        .enumerate()
        .flat_map(|(y, row)| row.iter().enumerate().map(move |(x, t)| (x, y, *t)))
}

fn count(f: &Frame, t: u8) -> usize {
    cells(f).filter(|c| c.2 == t).count()
}

fn idle(a: Animal) -> &'static Frame {
    &frames(a, State::Idle)[0]
}

#[test]
fn every_animal_has_every_state_with_the_frames_the_state_says() {
    for a in Animal::ALL {
        for s in State::ALL {
            let fs = frames(a, s);
            assert_eq!(fs.len(), s.frame_count(), "{a:?} {s:?}");
            assert_eq!(s.moves(), fs.len() > 1, "{s:?}");
            for f in fs {
                assert!(count(f, tone::CLEAR) < GRID * GRID, "{a:?} {s:?} is empty");
                assert!(
                    cells(f).all(|c| c.2 <= tone::MAX),
                    "{a:?} {s:?} has a tone out of range"
                );
            }
        }
    }
    assert_eq!(
        State::ALL.map(State::frame_count),
        [4, 4, 4, 16, 1, 1, 1, 1],
        "working, waiting, question and done loops and the four still states"
    );
}

#[test]
fn a_moving_state_changes_between_frames_and_a_loop_repeats() {
    for a in Animal::ALL {
        for s in [State::Working, State::Waiting, State::Question, State::Done] {
            let fs = frames(a, s);
            assert!(fs.windows(2).any(|w| w[0] != w[1]), "{a:?} {s:?} is still");
            let n = u64::try_from(fs.len()).unwrap();
            assert_eq!(frame_at(a, s, 0), frame_at(a, s, n), "{a:?} {s:?} loops");
            assert_eq!(frame_at(a, s, 3), frame_at(a, s, 3 + 5 * n));
        }
    }
}

#[test]
fn only_the_marked_states_carry_the_mark_and_the_idle_one_is_plain() {
    for a in Animal::ALL {
        assert_eq!(count(idle(a), tone::MARK), 0, "{a:?}");
        for s in [
            State::Waiting,
            State::Question,
            State::Failed,
            State::Stopped,
        ] {
            assert!(count(&frames(a, s)[0], tone::MARK) >= 5, "{a:?} {s:?}");
        }
        assert!(
            frames(a, State::Working)
                .iter()
                .all(|f| count(f, tone::MARK) == 0),
            "{a:?} working has no mark"
        );
        assert!(
            frames(a, State::Done)
                .iter()
                .any(|f| count(f, tone::MARK) > 0),
            "{a:?} the sleeper's z shows"
        );
    }
}

#[test]
fn the_accent_is_the_collar_the_blanket_and_the_screen_glow() {
    for a in Animal::ALL {
        assert!(
            count(&frames(a, State::Working)[1], tone::ACCENT)
                > count(&frames(a, State::Working)[0], tone::ACCENT),
            "{a:?} the glow pulses"
        );
        assert!(count(idle(a), tone::ACCENT) >= 8, "{a:?} has a collar");
        assert!(
            frames(a, State::Done)
                .iter()
                .all(|f| count(f, tone::ACCENT_DIM) > 0),
            "{a:?} the blanket has its stripe"
        );
    }
}

#[test]
fn the_eight_animals_share_head_eyes_and_outline() {
    for a in Animal::ALL {
        let f = idle(a);
        for (x, y) in [(5, 5), (10, 5), (5, 6), (10, 6)] {
            assert_eq!(f[y][x], tone::INK, "{a:?} eye at {x},{y}");
        }
        assert!(
            f[3][3..=12].iter().all(|t| *t != tone::CLEAR),
            "{a:?} head top"
        );
        for (x, y, t) in cells(f) {
            if t == tone::CLEAR || t == tone::INK {
                continue;
            }
            for (dx, dy) in [(-1_i32, 0_i32), (1, 0), (0, -1), (0, 1)] {
                let nx = i32::try_from(x).unwrap() + dx;
                let ny = i32::try_from(y).unwrap() + dy;
                let (Ok(nx), Ok(ny)) = (usize::try_from(nx), usize::try_from(ny)) else {
                    continue;
                };
                if nx < GRID && ny < GRID {
                    assert_ne!(f[ny][nx], tone::CLEAR, "{a:?} outline gap at {nx},{ny}");
                }
            }
        }
    }
}

#[test]
fn the_animals_differ_in_silhouette() {
    for (i, a) in Animal::ALL.into_iter().enumerate() {
        for b in &Animal::ALL[i + 1..] {
            assert_ne!(idle(a), idle(*b), "{a:?} and {b:?} look alike");
        }
    }
}

#[test]
fn names_round_trip_and_fit_the_stored_glyph_rule() {
    assert_eq!(Animal::ALL.map(Animal::name), NAMES);
    for a in Animal::ALL {
        assert_eq!(animal_for(a.name()), Some(a));
        let n = a.name();
        assert!((1..=24).contains(&n.len()));
        assert!(n.chars().all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_')));
    }
    for old in ["crab", "ufo", "ghost", "folder", "", "Cat", "CAT"] {
        assert_eq!(animal_for(old), None, "{old:?}");
    }
}

#[test]
fn the_hash_is_fnv1a_and_auto_pick_is_stable() {
    assert_eq!(fnv1a(""), 2_166_136_261);
    assert_eq!(fnv1a("a"), 3_826_002_220);
    assert_eq!(fnv1a("foobar"), 3_214_735_720);
    for name in ["acme", "ops-infra", "docs", "monochrome", "ß"] {
        assert_eq!(auto_pick(name), auto_pick(name));
    }
}

#[test]
fn auto_pick_spreads_over_all_eight_animals() {
    let mut seen = std::collections::HashSet::new();
    for i in 0..64 {
        seen.insert(auto_pick(&format!("project-{i}")));
    }
    assert_eq!(seen.len(), Animal::ALL.len(), "{seen:?}");
}

#[test]
fn a_sleeper_breathes_and_its_z_leaves() {
    let fs = frames(Animal::Cat, State::Done);
    let rows = |f: &Frame| {
        f.iter()
            .filter(|r| r[1] == tone::ACCENT || r[1] == tone::ACCENT_DIM)
            .count()
    };
    assert_ne!(rows(&fs[0]), rows(&fs[3]), "the blanket's top moves");
    assert_eq!(
        count(&fs[15], tone::MARK),
        0,
        "the z is gone before the loop ends"
    );
    assert!(count(&fs[0], tone::MARK) > 0);
}

#[test]
fn the_names_are_the_stores_list_and_the_frame_rate_is_eight() {
    assert_eq!(NAMES, mono_core::domain::AVATAR_NAMES);
    assert_eq!(FPS, 8);
}

#[test]
fn every_tone_has_a_colour_the_mark_follows_the_state_and_clear_has_none() {
    use crate::theme;
    assert_eq!(tone_rgb(Look::DEFAULT, tone::CLEAR, State::Idle, 1), None);
    for t in tone::INK..=tone::MAX {
        assert!(
            tone_rgb(Look::DEFAULT, t, State::Idle, theme::ACCENT).is_some(),
            "{t}"
        );
    }
    assert_eq!(
        tone_rgb(Look::DEFAULT, tone::ACCENT, State::Idle, 1_193_046),
        Some(1_193_046)
    );
    let mark = |s| tone_rgb(Look::DEFAULT, tone::MARK, s, theme::ACCENT);
    assert_eq!(mark(State::Waiting), Some(theme::WAITING));
    assert_eq!(mark(State::Failed), Some(theme::FAILED));
    assert_eq!(mark(State::Question), Some(theme::QUESTION));
    assert_ne!(
        mark(State::Question),
        mark(State::Waiting),
        "a question is not a permission"
    );
    assert_eq!(
        mark(State::Stopped),
        Some(theme::TEXT_MUTED),
        "stopped is grey"
    );
    assert_eq!(mark(State::Done), Some(theme::DONE));
    let (a, b) = (theme::TEXT_STRONG, theme::BG_BLACK);
    assert_eq!(mix(a, b, 0), a);
    assert_eq!(mix(a, b, 100), b);
    assert_eq!(mix(a, a, 50), a);
}

#[test]
fn a_stored_animal_wins_and_anything_else_is_the_automatic_one() {
    let auto = auto_pick("acme");
    assert_eq!(animal_of(Some("owl"), "acme"), Animal::Owl);
    assert_eq!(animal_of(None, "acme"), auto);
    for old in ["crab", "ufo", "", "OWL"] {
        assert_eq!(animal_of(Some(old), "acme"), auto, "{old:?}");
    }
}

mod widget {
    use std::time::{Duration, Instant};

    use iced::widget::canvas::{Event, Program};
    use iced::{Rectangle, Size, mouse, window};

    use super::super::view::{Avatar, Own};
    use super::super::{Animal, FPS, Face, State, side, view};
    use crate::theme::{Look, motion};

    fn avatar(motion: bool, state: State) -> Avatar {
        Avatar {
            look: Look {
                motion,
                ..Look::DEFAULT
            },
            face: Face {
                animal: Animal::Fox,
                plate: Some(crate::theme::LANES[0]),
            },
            state,
            cell: 1.0,
            margin: 2,
        }
    }

    fn redraw(now: Instant) -> Event {
        Event::Window(window::Event::RedrawRequested(now))
    }

    fn bounds() -> Rectangle {
        Rectangle::with_size(Size::new(20.0, 20.0))
    }

    fn tick(a: &Avatar, own: &mut Own, event: &Event) -> Option<window::RedrawRequest> {
        Program::<()>::update(a, own, event, bounds(), mouse::Cursor::Unavailable)
            .map(|act| act.into_inner().1)
    }

    #[test]
    fn a_moving_avatar_asks_for_the_next_frame_and_a_still_one_for_none() {
        let now = Instant::now();
        let every = Duration::from_millis(1000 / u64::from(FPS));
        for state in [State::Working, State::Waiting, State::Question, State::Done] {
            assert_eq!(
                tick(&avatar(true, state), &mut Own::default(), &redraw(now)),
                Some(window::RedrawRequest::At(now + every)),
                "{state:?}"
            );
        }
        for state in [State::Failed, State::Stopped, State::Idle, State::Ended] {
            assert_eq!(
                tick(&avatar(true, state), &mut Own::default(), &redraw(now)),
                None,
                "{state:?}"
            );
        }
        assert!(every > motion::AMBIENT_TICK, "slower than the light's tick");
    }

    #[test]
    fn motion_off_draws_frame_zero_and_asks_for_nothing() {
        let a = avatar(false, State::Working);
        let mut own = Own::default();
        assert_eq!(tick(&a, &mut own, &redraw(Instant::now())), None);
        assert_eq!(a.tick(&own), 0);
    }

    #[test]
    fn an_unfocused_window_pauses_the_avatars_and_focus_resumes_them() {
        let a = avatar(true, State::Working);
        let mut own = Own::default();
        let unfocused = Event::Window(window::Event::Unfocused);
        assert_eq!(tick(&a, &mut own, &unfocused), None);
        assert_eq!(tick(&a, &mut own, &redraw(Instant::now())), None);
        let focused = Event::Window(window::Event::Focused);
        assert_eq!(
            tick(&a, &mut own, &focused),
            Some(window::RedrawRequest::NextFrame)
        );
        assert!(tick(&a, &mut own, &redraw(Instant::now())).is_some());
    }

    #[test]
    fn an_ended_session_shows_a_dimmed_avatar_and_every_other_state_a_whole_one() {
        for state in State::ALL {
            let want = if state == State::Ended { 0.55 } else { 1.0 };
            assert!(
                (avatar(true, state).opacity() - want).abs() < 1e-6,
                "{state:?}"
            );
        }
    }

    #[test]
    fn the_avatar_draws_in_every_state_with_motion_on_and_off() {
        for state in State::ALL {
            for motion in [true, false] {
                let l = Look {
                    motion,
                    ..Look::DEFAULT
                };
                let face = Face {
                    animal: Animal::Owl,
                    plate: None,
                };
                let el: iced::Element<'_, ()> = view(l, face, state);
                let mut ui = iced_test::Simulator::with_size(
                    crate::testing::settings(),
                    Size::new(side(l), side(l)),
                    el,
                );
                assert!(
                    ui.snapshot(&l.iced_theme()).is_ok(),
                    "{state:?} motion {motion}"
                );
            }
        }
    }

    #[test]
    fn one_avatar_size_draws_20_px_art_in_a_plate_and_follows_the_icon_size() {
        let l = Look::DEFAULT;
        assert!((side(l) - 20.0).abs() < 1e-6, "one 20 px slot");
        let bare = Face {
            animal: Animal::Owl,
            plate: None,
        };
        let plated = Face {
            plate: Some(crate::theme::ACCENT),
            ..bare
        };
        assert!(
            (super::super::view::cell(l, bare) - 1.25).abs() < 1e-6,
            "art fills the slot"
        );
        assert!(
            (super::super::view::cell(l, plated) - 1.0).abs() < 1e-6,
            "a plate sits inside the same 20 px, the art shrinks to 16"
        );
        assert!(
            side(l) + 4.0 <= l.header(),
            "it fits the 36 px header with room"
        );
        let bigger = Look { ui: 26.0, ..l };
        assert!(side(bigger) > side(l), "a larger UI font grows it");
    }
}

#[test]
fn every_tone_is_drawn_as_the_looks_theme_draws_it() {
    let black = Look {
        theme: mono_core::settings::Theme::Black,
        ..Look::DEFAULT
    };
    for t in tone::INK..=tone::MAX {
        for state in [State::Idle, State::Waiting, State::Question, State::Done] {
            let main = tone_rgb(Look::DEFAULT, t, state, crate::theme::ACCENT);
            assert_eq!(
                tone_rgb(black, t, state, crate::theme::ACCENT),
                main.map(|c| black.themed(c)),
                "{t} {state:?}"
            );
        }
    }
}
