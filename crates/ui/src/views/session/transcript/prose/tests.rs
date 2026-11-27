use super::super::md::{wrap_fit, wrap_segs};
use super::*;

fn plain(t: &str) -> Seg {
    Seg {
        text: t.into(),
        ..Seg::default()
    }
}

fn joined(lines: &[(Vec<Seg>, bool)]) -> Vec<String> {
    lines
        .iter()
        .map(|(segs, _)| segs.iter().map(|s| s.text.as_str()).collect())
        .collect()
}

fn chars_of(segs: &[Seg]) -> Vec<(char, usize)> {
    segs.iter()
        .enumerate()
        .flat_map(|(ix, s)| s.text.chars().map(move |c| (c, ix)))
        .collect()
}

#[test]
fn prose_wraps_by_its_measured_width_not_its_letters() {
    let fit = Fit::of(Look::DEFAULT);
    let text = "iiiiii iiiiii iiiiii WWWWWW WWWWWW WWWWWW";
    let room = fit.px(20);
    let lines = wrap_fit(&[plain(text)], &fit, room);
    let by_cols = wrap_segs(&[plain(text)], 20);
    assert_ne!(joined(&lines), joined(&by_cols), "narrow letters fit more");
    for (segs, _) in &lines {
        assert!(fit.width(segs, &chars_of(segs)) <= room + 0.5, "{segs:?}");
    }
    assert_eq!(joined(&lines).concat(), text, "no letter lost");
    assert!(!lines[0].1 && lines[1..].iter().all(|l| l.1));
}

#[test]
fn a_word_longer_than_the_room_is_cut_inside() {
    let fit = Fit::of(Look::DEFAULT);
    let long = "W".repeat(80);
    let lines = wrap_fit(&[plain(&long)], &fit, fit.px(10));
    assert!(lines.len() > 1);
    assert_eq!(joined(&lines).concat(), long);
}

#[test]
fn code_and_tables_stay_monospace_and_the_rest_is_prose() {
    let row = |segs: Vec<Seg>, code: bool| Row::Md {
        segs,
        tone: super::super::Tone::Plain,
        code,
        cont: None,
    };
    assert!(prose(&row(vec![plain("words")], false)));
    assert!(!prose(&row(vec![plain("fn main")], true)), "a code block");
    let cell = Seg {
        mono: true,
        ..plain("a │ b")
    };
    assert!(!prose(&row(vec![cell], false)), "a table row");
    let fit = Fit::of(Look::DEFAULT);
    let code = Seg {
        code: true,
        ..plain("abc")
    };
    let chip = width_in("abc", fit.mono - 2.0, theme::mono_font()) + 2.0 * fit.chip;
    assert!(
        (fit.seg(&code, "abc") - chip).abs() < 0.01,
        "inline code is a small mono chip"
    );
    assert!(
        fit.seg(&plain("iii"), "iii") < fit.seg(&code, "iii"),
        "prose is narrower"
    );
}

#[test]
fn a_caret_lands_on_the_nearest_letter_edge_and_back() {
    let fit = Fit::of(Look::DEFAULT);
    let segs = [plain("hello "), plain("world")];
    assert_eq!(caret(&fit, &segs, -5.0), 0);
    for n in [0, 3, 6, 11] {
        let x = x_of(&fit, &segs, n);
        assert_eq!(caret(&fit, &segs, x), n, "column {n} at {x}");
    }
    assert_eq!(caret(&fit, &segs, 9_999.0), 11);
    assert!((x_of(&fit, &segs, usize::MAX) - x_of(&fit, &segs, 11)).abs() < 0.01);
}

#[test]
fn columns_round_up_to_cover_the_pixels() {
    let fit = Fit::of(Look::DEFAULT);
    assert_eq!(fit.cols(0.0), 0);
    assert_eq!(fit.cols(fit.cell * 2.5), 3);
    assert_eq!(fit.cols(fit.px(4)), 4);
}

fn scanned(fit: &Fit, segs: &[Seg], x: f32) -> usize {
    let chars = chars_of(segs);
    let mut best = (0, x.abs());
    for n in 1..=chars.len() {
        let d = (fit.width(segs, &chars[..n]) - x).abs();
        if d < best.1 {
            best = (n, d);
        }
    }
    best.0
}

#[test]
fn the_caret_lands_where_the_scan_did_without_measuring_every_prefix() {
    let fit = Fit::of(Look::DEFAULT);
    let bold = |t: &str| Seg {
        text: t.into(),
        bold: true,
        ..Seg::default()
    };
    let segs = [plain("say "), bold("Wide words"), plain(" and iii narrow")];
    let full = fit.width(&segs, &chars_of(&segs));
    for step in -2..=60 {
        #[allow(clippy::cast_precision_loss, reason = "a few steps")]
        let x = full * step as f32 / 50.0;
        assert_eq!(caret(&fit, &segs, x), scanned(&fit, &segs, x), "x={x}");
    }
    let long = [plain(&"word ".repeat(200)), bold(&"Bold ".repeat(200))];
    let t = std::time::Instant::now();
    let _ = caret(&fit, &long, fit.px(300));
    assert!(
        t.elapsed() < std::time::Duration::from_millis(500),
        "one mouse move took {:?}",
        t.elapsed()
    );
}
