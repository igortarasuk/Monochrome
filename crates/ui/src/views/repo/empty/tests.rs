use iced::{Rectangle, Size};

use super::*;
use crate::testing::geometry::{disjoint, inside};
use crate::views::repo::plexus::{Clock, frame};

const WIDTHS: [f32; 6] = [640.0, 1100.0, 360.0, 240.0, 160.0, 120.0];
const HEIGHT: f32 = 700.0;
const HEIGHTS: [f32; 4] = [300.0, 200.0, 120.0, 60.0];

fn look(ui: f32) -> Look {
    crate::testing::load_fonts();
    Look {
        ui,
        mono: ui + 1.0,
        ..Look::DEFAULT
    }
}

fn graph(l: Look, labels: Vec<(String, f32)>) -> Plexus {
    Plexus {
        look: l,
        seed: seed(mono_core::domain::RepoId::new(), 0),
        block: Size::ZERO,
        labels,
        live: true,
    }
}

#[test]
fn the_rows_are_the_keymap_bindings_of_the_listed_actions() {
    let table = keymap::bindings();
    let rows = rows();
    assert!((6..=8).contains(&rows.len()), "{rows:?}");
    assert_eq!(rows.len(), SHORTCUTS.len(), "every listed action has keys");
    for (action, (title, keys)) in SHORTCUTS.iter().zip(&rows) {
        let (_, chord) = table.iter().find(|(a, _)| a == action).unwrap();
        let chord = chord.unwrap();
        assert_eq!((title, keys), (&action.title(), &chord.label()));
        assert_eq!(
            keymap::action_for(&chord),
            Some(*action),
            "{keys} runs {title}"
        );
    }
}

#[test]
fn a_narrow_pane_stacks_elides_and_shrinks_the_wordmark() {
    let rows = rows();
    for ui in [13.0, 16.0] {
        let l = look(ui);
        let tall = |w| plan(l, &rows, Size::new(w, HEIGHT));
        let wide = tall(1100.0);
        assert!(wide.two && wide.more.is_none(), "{ui} px");
        assert_eq!(wide.rows, rows, "all rows, uncut");
        let narrow = tall(240.0);
        assert!(!narrow.two, "{ui} px");
        assert!(narrow.block.height > wide.block.height);
        let tiny = tall(160.0);
        let (big, small) = (wide.mark.unwrap().0, tiny.mark.map_or(0.0, |m| m.0));
        assert!(small < big, "the wordmark shrinks or goes");
        for w in WIDTHS {
            let p = tall(w);
            let room = w - 2.0 * pad(w);
            assert!(p.block.width <= room + 0.5, "{ui} px at {w}: {:?}", p.block);
            for (a, k) in &p.rows {
                assert!(ui_width(a, l.ui) <= p.action_w + 0.5, "{a} fits");
                assert!(tag_width(l, k, false) <= p.keys_w + 0.5, "{k} fits");
            }
            let left = rows.len() - p.rows.len();
            if left > 0 {
                assert_eq!(p.more.as_deref(), Some(more_line(left).as_str()));
            }
        }
    }
    let bare = plan(look(13.0), &[], Size::new(400.0, 400.0));
    assert!(bare.rows.is_empty() && bare.more.is_none());
    assert!((bare.block.height - bare.mark.unwrap().1).abs() < 1e-3);
}

#[test]
fn a_short_pane_loses_the_wordmark_then_rows_from_the_bottom() {
    let rows = rows();
    for ui in [13.0, 16.0] {
        let l = look(ui);
        let mut last = plan(l, &rows, Size::new(640.0, HEIGHT));
        for h in HEIGHTS {
            let p = plan(l, &rows, Size::new(640.0, h));
            assert!(p.block.height <= h - 2.0 * pad(h) + 0.5, "{ui} px at {h}");
            assert!(p.rows.len() <= last.rows.len(), "{h}: rows only go");
            if p.mark.is_some() {
                assert_eq!(p.rows.len(), rows.len(), "{h}: rows go after the mark");
            }
            assert_eq!(&rows[..p.rows.len()], &p.rows[..], "{h}: the top ones stay");
            let left = rows.len() - p.rows.len();
            if p.more.is_some() || !p.rows.is_empty() {
                assert_eq!(p.more.is_some(), left > 0, "{h}: the count is honest");
            }
            last = p;
        }
        assert!(last.mark.is_none() && last.rows.len() < rows.len(), "{ui}");
    }
}

fn found(ui: &mut iced_test::Simulator<'_, ()>, t: &str) -> Rectangle {
    ui.find(t)
        .unwrap_or_else(|_| panic!("{t} is drawn"))
        .bounds()
}

fn scene(l: Look, size: Size, labels: &[(String, f32)]) {
    let rows = rows();
    let p = plan(l, &rows, size);
    let block = plexus::still_zone(size, p.block, 0.0);
    let pane = Rectangle::with_size(size);
    let at = format!("{} px at {}x{}", l.ui, size.width, size.height);
    assert!(inside(block, pane), "{at}: {block:?}");
    let el = view::<()>(l, rows.clone(), Some(graph(l, labels.to_vec())));
    let mut sim = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    if p.mark.is_some() {
        let mark = found(&mut sim, WORDMARK);
        assert!(inside(mark, block), "{at}: {mark:?}");
    } else {
        assert!(sim.find(WORDMARK).is_err(), "{at}: the mark is gone");
    }
    let mut drawn: Vec<Rectangle> = Vec::new();
    for (title, keys) in &p.rows {
        let t = found(&mut sim, title);
        let k = found(&mut sim, keys);
        for b in [t, k] {
            assert!(inside(b, block) && inside(b, pane), "{at}: {title} {b:?}");
        }
        assert!(
            t.width + 0.5 >= ui_width(title, l.ui),
            "{at}: {title} uncut"
        );
        assert!(
            k.width + 0.5 >= ui_width(keys, l.meta()),
            "{at}: {keys} uncut"
        );
        assert!(k.height <= l.chip(), "the chip holds {keys}");
        if p.two {
            assert!(disjoint(t, k) && t.x < k.x, "{title} beside {keys}");
        } else {
            assert!(t.y < k.y, "{title} above {keys}");
        }
        let row = t.union(&k);
        for other in &drawn {
            assert!(disjoint(row, *other), "{at}: {title} overlaps {other:?}");
        }
        drawn.push(row);
    }
    if let Some(more) = &p.more {
        let m = found(&mut sim, more);
        assert!(inside(m, block) && inside(m, pane), "{at}: {m:?}");
        for other in &drawn {
            assert!(disjoint(m, *other), "{at}: {more} overlaps {other:?}");
        }
    }
    for (title, _) in rows.iter().skip(p.rows.len()) {
        if !p.rows.iter().any(|(t, _)| t == title) {
            assert!(sim.find(title.as_str()).is_err(), "{at}: {title} left out");
        }
    }
    assert!(sim.snapshot(&l.iced_theme()).is_ok());
    if plexus::fits(l, size, p.block) {
        let g = Plexus {
            block: p.block,
            ..graph(l, labels.to_vec())
        };
        for secs in [0u16, 7, 31, 59] {
            let s = if secs == 0 {
                g.scene(&Clock::default(), size)
            } else {
                frame(f32::from(secs), &g.layout(size), None)
            };
            for n in &s.nodes {
                assert!(!block.contains(n.at), "{at}: {n:?}");
            }
            for (_, b, _) in &s.labels {
                assert!(disjoint(*b, block), "{at}: {b:?}");
            }
        }
    }
}

#[test]
fn scenes_keep_the_shortcuts_legible_and_inside_a_narrow_pane() {
    let names = vec![
        "acme-platform-with-a-very-long-repository-name".to_owned(),
        "docs".to_owned(),
    ];
    for ui in [13.0, 16.0] {
        let l = look(ui);
        let labels = labels(l, &names, &["0a1b2c3d".to_owned()]);
        for w in WIDTHS {
            let size = Size::new(w, HEIGHT);
            scene(l, size, &labels);
            let p = plan(l, &rows(), size);
            assert_eq!(plexus::fits(l, size, p.block), w > 400.0, "{ui} at {w}");
        }
    }
}

#[test]
fn scenes_keep_the_rows_apart_and_inside_a_short_pane() {
    for ui in [13.0, 16.0] {
        let l = look(ui);
        for h in HEIGHTS {
            scene(l, Size::new(640.0, h), &[]);
            scene(l, Size::new(1100.0, h), &[]);
        }
        scene(l, Size::new(120.0, 120.0), &[]);
    }
}

#[test]
fn labels_alternate_projects_and_sessions_elided_and_capped() {
    let l = look(13.0);
    let long = "a-very-long-project-name-that-cannot-fit-in-half-a-column".to_owned();
    let projects = vec![long, "acme".to_owned()];
    let sessions = vec!["0a1b2c3d".to_owned(), "4e5f6071".to_owned()];
    let got = labels(l, &projects, &sessions);
    let texts: Vec<&str> = got.iter().map(|(t, _)| t.as_str()).collect();
    assert!(texts[0].ends_with('…'), "{texts:?}");
    assert_eq!(&texts[1..], ["0a1b2c3d", "acme", "4e5f6071"]);
    for (t, w) in &got {
        assert!(*w <= l.side() / 2.0 + 1.0, "{t} is {w}");
        assert!((ui_width(t, l.meta()).ceil() - w).abs() < 1e-3);
    }
    let many: Vec<String> = (0..20).map(|i| format!("p{i}")).collect();
    assert_eq!(labels(l, &many, &[]).len(), plexus::LABELS);
    assert!(labels(l, &[], &[]).is_empty(), "no rows, no labels");
}

#[test]
fn a_session_label_is_eight_hex_digits_and_the_seed_is_stable() {
    let id = mono_core::domain::SessionId::parse("0192f1c2-7b3a-7c4d-8e5f-60718293a4b5").unwrap();
    assert_eq!(session_label(id), "8293a4b5");
    let repo = mono_core::domain::RepoId::parse("0192f1c2-7b3a-7c4d-8e5f-60718293a4b5").unwrap();
    assert_eq!(seed(repo, 1), seed(repo, 1));
    assert_ne!(seed(repo, 1), seed(repo, 2), "each group its own graph");
}

#[test]
fn without_a_graph_the_block_still_draws_centred() {
    let l = look(13.0);
    let size = Size::new(640.0, 480.0);
    let rows = rows();
    let p = plan(l, &rows, size);
    let mut sim = iced_test::Simulator::with_size(
        crate::testing::settings(),
        size,
        view::<()>(l, rows, None),
    );
    let mark = found(&mut sim, WORDMARK);
    let block = plexus::still_zone(size, p.block, 0.0);
    assert!(inside(mark, block), "{mark:?} in {block:?}");
    assert!(
        ((mark.x + mark.width / 2.0) - size.width / 2.0).abs() < 1.0,
        "centred"
    );
    assert!(Backdrop::PLAIN.focused && Backdrop::PLAIN.picture.is_none());
    assert!((pad(1000.0) - theme::DOC_PAD).abs() < 1e-6 && (pad(120.0) - 12.0).abs() < 1e-6);
}
