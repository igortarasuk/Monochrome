use std::sync::Arc;

use crate::testing::{ph, simulator};

use super::*;
use crate::views::repo::diff::{self, CommitCard, HLine, HunkOp};
use crate::views::repo::model::fixtures::{GAPS, doc, loaded, unstaged_key};

fn ctx(m: &RepoModel) -> Ctx<'_> {
    Ctx {
        l: Look::DEFAULT,
        m,
        doc: m.diff_state.diff.get().unwrap(),
        mode: m.diff_state.mode(),
        generation: m.diff_state.diff.generation(),
        action: m.hunk_label(),
        file_act: Some(("Stage file", RepoAction::Stage)),
        marks: None,
        cols: columns(Look::DEFAULT, None, m.diff_state.mode()),
        width: None,
        review: None,
        wrap: None,
        seen: (0.0, f32::INFINITY),
    }
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<model::Msg> {
    let mut ui = simulator(el);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages()
        .filter_map(|m| match m {
            Msg::Model(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn gaps() -> RepoModel {
    let mut m = loaded();
    m.update(model::Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), GAPS, HunkOp::Stage)),
    ));
    m
}

#[test]
fn pieces_split_syntax_runs_where_tints_start_and_end() {
    let red = theme::alpha(theme::REMOVED, WORD_TINT);
    let spans = [highlight::Span {
        range: 0..3,
        class: 0,
    }];
    let got = pieces(Look::DEFAULT, "let x = 1;", &spans, &[(8..9, red)]);
    let cuts: Vec<(Range<usize>, Option<Color>)> =
        got.iter().map(|(r, _, bg)| (r.clone(), *bg)).collect();
    assert_eq!(
        cuts,
        [(0..3, None), (3..8, None), (8..9, Some(red)), (9..10, None)]
    );
    assert_eq!(got[1].1, highlight::TEXT);
    let odd = pieces(Look::DEFAULT, "äx", &[], &[(1..3, red)]);
    assert_eq!((odd.len(), odd[0].0.clone()), (1, 0..3));
    assert!(pieces(Look::DEFAULT, "", &[], &[]).is_empty());
}

#[test]
fn a_paired_line_tints_its_word_span_and_a_match() {
    let m = gaps();
    let mut c = ctx(&m);
    let ix = c
        .doc
        .lines
        .iter()
        .position(|l| l.text == "line 6 changed")
        .unwrap();
    assert_eq!(c.doc.lines[ix].word.len(), 1);
    assert_eq!(c.doc.lines[ix].word[0], 7..14);
    let green = theme::alpha(theme::ADDED, WORD_TINT);
    let text = &c.doc.lines[ix].text;
    let tints = line_tints(c, ix, LineKind::Added);
    assert_eq!(tints, [(7..14, green)]);
    assert_eq!(&text[7..14], "changed");
    let marks = std::collections::HashMap::from([(ix, std::iter::once(0..4).collect())]);
    c.marks = Some(&marks);
    let found = line_tints(c, ix, LineKind::Added);
    assert_eq!(found.len(), 2);
    assert_eq!(found[1].0, 0..4);
}

#[test]
fn every_row_of_both_layouts_draws() {
    let mut m = gaps();
    for mode in [Mode::Mirror, Mode::Stacked] {
        m.diff_state.diff_tabs.default = mode;
        let c = ctx(&m);
        for r in 0..c.doc.len(mode) {
            let mut ui = simulator(row_view(c, r));
            assert!(ui.snapshot(&iced::Theme::Dark).is_ok(), "{mode:?} row {r}");
        }
    }
}

#[test]
fn an_edge_asks_for_more_lines_at_its_generation() {
    let m = gaps();
    let c = ctx(&m);
    let msgs = click(row_view(c, 1), "2 more lines");
    assert!(
        matches!(
            msgs.as_slice(),
            [model::Msg::DiffView(DiffMsg::Expand {
                generation: 1,
                revision: 0,
                file: 0,
                hunk: 0,
                side: Side::Top
            })]
        ),
        "{msgs:?}"
    );
    let one = edge(c, (0, 0), Side::Bottom, 1);
    assert!(simulator(one).find("1 more line").is_ok());
}

#[test]
fn a_card_header_folds_stages_and_opens_its_file() {
    let m = gaps();
    let c = ctx(&m);
    let head = || file_header(c, 0, 2, 2);
    let l = Look::DEFAULT;
    let el: Element<'_, Msg> = container(head()).id("head").into();
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(600.0, 100.0),
        el,
    );
    let b = ui.find(iced::widget::Id::new("head")).unwrap().bounds();
    assert!((b.height - l.row_h()).abs() < 0.5, "a row high: {b:?}");
    let caret = ui.find(ph(Ui::CaretDown).as_str()).unwrap().bounds();
    let name = ui.find("notes.txt").unwrap().bounds();
    let added = ui.find("+2").unwrap().bounds();
    let removed = ui.find("−2").unwrap().bounds();
    let stage = ui.find(ph(Ui::PlusCircle).as_str()).unwrap().bounds();
    let open = ui.find(ph(Ui::ArrowSquareOut).as_str()).unwrap().bounds();
    let xs = [caret.x, name.x, added.x, removed.x, stage.x, open.x];
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right: {xs:?}");
    assert!(name.height < l.ui * 1.4, "the path is meta text: {name:?}");
    assert!(
        open.x + open.width <= b.width - 8.0 + 0.5,
        "{open:?} 8 px in"
    );
    assert!(
        caret.x >= 8.0 - 0.5 && caret.x - b.x < 12.0,
        "8 px in: {caret:?}"
    );
    for word in ["Stage file", "Open File", "Alt+Enter"] {
        assert!(ui.find(word).is_err(), "{word} is a tooltip, not drawn");
    }
    assert!(matches!(
        click(head(), &ph(Ui::CaretDown)).as_slice(),
        [model::Msg::DiffView(DiffMsg::FoldFile(0))]
    ));
    assert!(matches!(
        click(head(), &ph(Ui::PlusCircle)).as_slice(),
        [model::Msg::Action {
            action: RepoAction::Stage,
            ..
        }]
    ));
    assert!(matches!(
        click(head(), &ph(Ui::ArrowSquareOut)).as_slice(),
        [model::Msg::DiffView(DiffMsg::OpenFile {
            generation: 1,
            file: 0
        })]
    ));
}

#[test]
fn a_commits_card_has_its_author_and_open_file_is_greyed() {
    let mut m = loaded();
    let key = DiffKey::Commit("ab".repeat(20));
    m.diff_state.selection = Some(key.clone());
    let files = mono_git::parse::diff::parse_diff(GAPS).unwrap();
    let card = CommitCard {
        id: "ab".repeat(20),
        author: "Acme Dev".into(),
        date: "16 Oct 2026 09:05".into(),
        email: "dev@example.com".into(),
        subject: "Fix ENG-1".into(),
        body: vec!["Why.".into()],
    };
    let d = diff::build(
        key.clone(),
        Some(card),
        files,
        HunkOp::None,
        diff::LONG_LINE,
    );
    m.update(model::Msg::Diff(1, key, Ok(Arc::new(d))));
    let c = ctx(&m);
    let mut ui = simulator(row_view(c, 0));
    assert!(ui.find("Acme Dev").is_ok());
    assert!(ui.find("16 Oct 2026 09:05 · dev@example.com").is_ok());
    assert!(simulator(row_view(c, 1)).find("Fix ENG-1").is_ok());
    assert!(simulator(row_view(c, 2)).find("Why.").is_ok());
    let header = c.doc.header_row(c.mode, 0).unwrap();
    let msgs = {
        let mut ui = simulator(row_view(c, header));
        let _ = ui.click(ph(Ui::ArrowSquareOut).as_str());
        ui.into_messages().count()
    };
    assert_eq!(msgs, 0, "greyed: a commit's file has no tab");
    let bar = toolbar(c, false, 4, None);
    let mut ui = simulator(bar);
    assert!(ui.find("Commit ababab…").is_err() && ui.find("Commit abababa").is_ok());
    assert!(matches!(
        click(toolbar(c, false, 4, None), &ph(Ui::Copy)).as_slice(),
        [model::Msg::DiffView(DiffMsg::CopyId)]
    ));
}

#[test]
fn the_toolbar_folds_all_and_switches_layouts() {
    let m = gaps();
    let c = ctx(&m);
    let mut ui = simulator(toolbar(c, false, 4, None));
    assert!(ui.find("+2").is_ok() && ui.find("−2").is_ok());
    let table = [
        (Ui::CaretUpDown, DiffMsg::FoldAll),
        (
            Ui::List,
            DiffMsg::Layout {
                mode: Mode::Stacked,
                top: 4,
            },
        ),
        (
            Ui::TextColumns,
            DiffMsg::Layout {
                mode: Mode::Mirror,
                top: 4,
            },
        ),
        (Ui::MagnifyingGlass, DiffMsg::Find(FindAct::Open)),
    ];
    for (glyph, want) in table {
        let msgs = click(toolbar(c, false, 4, None), &ph(glyph));
        let [model::Msg::DiffView(got)] = msgs.as_slice() else {
            panic!("{glyph:?}: {msgs:?}");
        };
        assert_eq!(format!("{got:?}"), format!("{want:?}"), "{glyph:?}");
    }
    let l = Look::DEFAULT;
    let el: Element<'_, Msg> = container(toolbar(c, false, 4, None)).id("bar").into();
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(800.0, 100.0),
        el,
    );
    let bar = ui.find(iced::widget::Id::new("bar")).unwrap().bounds();
    assert!((bar.height - l.ctrl()).abs() < 0.5, "{bar:?}");
    let mut at = |g: Ui| ui.find(ph(g).as_str()).unwrap().bounds();
    let (fold, stacked, mirror, find) = (
        at(Ui::CaretUpDown),
        at(Ui::List),
        at(Ui::TextColumns),
        at(Ui::MagnifyingGlass),
    );
    for g in [fold, stacked, mirror, find] {
        assert!((g.height - l.icon()).abs() < 0.5, "{g:?}");
    }
    assert!(fold.x < stacked.x && stacked.x < mirror.x && mirror.x < bar.width / 2.0);
    assert!(find.x > bar.width / 2.0, "find at the right: {find:?}");
    for word in ["Fold all files", "Stacked", "Side by side", "Find in diff"] {
        assert!(ui.find(word).is_err(), "{word} is a tooltip");
    }
}

#[test]
fn the_hunk_action_shows_on_an_excerpts_first_row() {
    let m = gaps();
    let c = ctx(&m);
    assert_eq!(c.action, Some("Stage hunk"));
    let first = (0..c.doc.len(c.mode))
        .find(|r| c.doc.hunk_starts(c.mode, *r) == Some((0, 1)))
        .unwrap();
    let msgs = click(row_view(c, first), "Stage hunk");
    assert!(
        matches!(msgs.as_slice(), [model::Msg::Hunk(0, 0, 1)]),
        "{msgs:?}"
    );
    assert!(
        simulator(row_view(c, first + 1))
            .find("Stage hunk")
            .is_err()
    );
}

#[test]
fn the_find_bar_counts_steps_and_closes() {
    let mut m = gaps();
    m.update(model::Msg::DiffView(DiffMsg::Find(FindAct::Open)));
    let find = &m.diff_state.diff_tabs.find;
    let mut ui = simulator(find_bar(Look::DEFAULT, find, Mode::Mirror, 3));
    assert!(ui.find("Find in diff").is_ok());
    let act = |g: Ui| click(find_bar(Look::DEFAULT, find, Mode::Mirror, 3), &ph(g));
    assert!(matches!(
        act(Ui::CaretDown).as_slice(),
        [model::Msg::DiffView(DiffMsg::Find(FindAct::Step {
            back: false,
            top: 3
        }))]
    ));
    assert!(matches!(
        act(Ui::CaretUp).as_slice(),
        [model::Msg::DiffView(DiffMsg::Find(FindAct::Step {
            back: true,
            top: 3
        }))]
    ));
    assert!(matches!(
        act(Ui::X).as_slice(),
        [model::Msg::DiffView(DiffMsg::Find(FindAct::Close))]
    ));
    let mut f = find.clone();
    f.query = "line".into();
    assert!(
        simulator(find_bar(Look::DEFAULT, &f, Mode::Mirror, 0))
            .find("searching…")
            .is_ok()
    );
    let d = m.diff_state.diff.get().unwrap().clone();
    f.hits = Some(Arc::new(diff::search(&d, "changed", 1)));
    assert!(
        simulator(find_bar(Look::DEFAULT, &f, Mode::Mirror, 0))
            .find("2 matches")
            .is_ok()
    );
}

#[test]
fn a_new_side_number_opens_the_file_but_not_for_a_commit() {
    let m = gaps();
    let c = ctx(&m);
    let row = (0..c.doc.len(Mode::Mirror))
        .find(|r| matches!(c.doc.rows(Mode::Mirror)[*r], Row::Pair { .. }))
        .unwrap();
    let press = open_at(c.doc, 1, Mode::Mirror, row, Some(3));
    assert!(
        matches!(&press, Some(Msg::Model(model::Msg::OpenFromDiff { rel, line: 3, generation: 1 })) if rel == "notes.txt"),
        "{press:?}"
    );
    assert!(
        open_at(c.doc, 1, Mode::Mirror, row, None).is_none(),
        "a removed line"
    );
    let mut commit = (*c.doc).clone();
    commit.key = DiffKey::Commit("abc".into());
    assert!(open_at(&commit, 1, Mode::Mirror, row, Some(3)).is_none());
}

pub(super) fn pixels(el: Element<'_, Msg>, size: iced::Size, at: iced::Point) -> (Vec<u8>, usize) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.png");
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    ui.point_at(at);
    ui.snapshot(&iced::Theme::Dark)
        .unwrap()
        .matches_image(&path)
        .unwrap();
    let written = dir
        .path()
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut reader = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&written).unwrap(),
    ))
    .read_info()
    .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    (buf, info.width as usize)
}

#[test]
fn a_long_line_does_not_paint_over_the_hover_button() {
    let m = gaps();
    let c = ctx(&m);
    let first = (0..c.doc.len(c.mode))
        .find(|r| c.doc.hunk_starts(c.mode, *r).is_some())
        .unwrap();
    let Row::Pair {
        right: Some(cell), ..
    } = c.doc.rows(c.mode)[first]
    else {
        panic!("a context pair starts the excerpt");
    };
    let mut long = c.doc.clone();
    long.lines[cell.line].text = "pub fn start(path: &Path, bus: Bus) ".repeat(8);
    long.lines[cell.line].spans.clear();
    let size = iced::Size::new(480.0, 30.0);
    let at = iced::Point::new(470.0, 10.0);
    let (a, w) = pixels(row_view(c, first), size, at);
    let lc = Ctx { doc: &long, ..c };
    let (b, _) = pixels(row_view(lc, first), size, at);
    let label = {
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), size, row_view(c, first));
        ui.point_at(at);
        ui.find("Stage hunk").unwrap().bounds().x
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a pixel column of a test image"
    )]
    let from = (label * 2.0) as usize;
    let differs = (0..a.len() / (w * 4)).any(|y| {
        let r = y * w * 4;
        a[r + from * 4..r + w * 4] != b[r + from * 4..r + w * 4]
    });
    assert!(!differs, "the long line shows through the button");
}

pub(super) fn view_over(m: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        crate::pool::Pool::new(rt.handle().clone()),
        mono_core::events::Bus::new(),
        crate::testing::wiring(),
    );
    v.model = m;
    (v, rt)
}

#[test]
fn the_find_box_sends_what_is_typed() {
    let mut m = gaps();
    m.update(model::Msg::DiffView(DiffMsg::Find(FindAct::Open)));
    let find = &m.diff_state.diff_tabs.find;
    let mut ui = simulator(find_bar(Look::DEFAULT, find, Mode::Mirror, 0));
    ui.click("Find in diff").unwrap();
    ui.typewrite("c");
    let sent: Vec<_> = ui.into_messages().collect();
    assert!(
        sent.iter().any(|m| matches!(
            m,
            Msg::Model(model::Msg::DiffView(DiffMsg::Find(FindAct::Query(q)))) if q == "c"
        )),
        "{sent:?}"
    );
}

#[test]
fn a_pane_with_find_hits_marks_its_rows_and_the_popup_is_drawn() {
    let mut m = gaps();
    m.update(model::Msg::DiffView(DiffMsg::Find(FindAct::Open)));
    let d = m.diff_state.diff.get().unwrap().clone();
    m.diff_state.diff_tabs.find.query = "changed".into();
    m.diff_state.diff_tabs.find.hits = Some(Arc::new(diff::search(&d, "changed", 1)));
    let (v, _rt) = view_over(m);
    let mut ui = simulator(v.diff_pane(Look::DEFAULT));
    assert!(ui.find("2 matches").is_ok());
    let theme = Look::DEFAULT.iced_theme();
    assert!(ui.snapshot(&theme).is_ok());
    assert!(
        simulator(kit::tip::tip_box::<Msg>(Look::DEFAULT, "why".into()))
            .snapshot(&theme)
            .is_ok()
    );
}

const OLD_LINE: &str = "//! the Board, Calendar and Search pages and the settings overlay.";
const NEW_LINE: &str = "//! the Board, Calendar, Search and session pages, the settings overlay.";

fn differing_columns(old: &str, new: &str) -> ((usize, usize), (usize, usize)) {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    ((head, a.len() - tail), (head, b.len() - tail))
}

#[test]
#[allow(
    clippy::cast_precision_loss,
    clippy::float_cmp,
    reason = "short test lines, exact sums"
)]
fn the_word_tint_of_the_owner_pair_covers_exactly_the_differing_columns() {
    let tint = theme::alpha(theme::MODIFIED, WORD_TINT);
    let advance = 8.0;
    let width = |t: &str| t.chars().count() as f32 * advance;
    let (want_old, want_new) = differing_columns(OLD_LINE, NEW_LINE);
    let (wo, wn) = diff::word_runs(OLD_LINE, NEW_LINE);
    for (text, words, want) in [(OLD_LINE, wo, want_old), (NEW_LINE, wn, want_new)] {
        let tints: Vec<_> = words.iter().map(|w| (w.clone(), tint)).collect();
        let runs = tint_runs(text, &tints, &width);
        assert_eq!(runs.len(), words.len(), "{text}");
        for (run, word) in runs.iter().zip(&words) {
            let (start, end) = (run.x / advance, (run.x + run.w) / advance);
            assert_eq!((start, end), (word.start as f32, word.end as f32), "{text}");
            assert!(word.start >= want.0 && word.end <= want.1, "{text}");
            assert_eq!(run.color, tint);
        }
    }
}

#[test]
#[allow(
    clippy::cast_precision_loss,
    clippy::float_cmp,
    reason = "short test lines, exact sums"
)]
fn a_tint_edge_is_the_measured_x_of_a_char_at_both_sizes() {
    use crate::views::repo::chrome::mono_width;
    crate::testing::load_fonts();
    let tint = theme::alpha(theme::MODIFIED, WORD_TINT);
    for size in [14.0, 17.0] {
        let width = |t: &str| mono_width(t, size);
        let (wo, _) = diff::word_runs(OLD_LINE, NEW_LINE);
        let tints: Vec<_> = wo.iter().map(|w| (w.clone(), tint)).collect();
        let runs = tint_runs(OLD_LINE, &tints, &width);
        assert_eq!(runs.len(), wo.len(), "{size}");
        for (run, span) in runs.iter().zip(&wo) {
            assert_eq!(run.x, width(&OLD_LINE[..span.start]), "{size}");
            assert_eq!(run.x + run.w, width(&OLD_LINE[..span.end]), "{size}");
        }
    }
}

#[test]
#[allow(
    clippy::cast_precision_loss,
    clippy::float_cmp,
    reason = "short test lines, exact sums"
)]
fn tint_runs_merge_neighbours_of_one_colour_and_keep_two_apart() {
    let (red, blue) = (
        theme::alpha(theme::REMOVED, 0.3),
        theme::alpha(theme::ACCENT, 0.3),
    );
    let width = |t: &str| t.chars().count() as f32 * 10.0;
    let got = tint_runs("abcdefgh", &[(1..3, red), (3..5, red)], &width);
    assert_eq!(
        got,
        [Run {
            x: 10.0,
            w: 40.0,
            color: red
        }]
    );
    let got = tint_runs("abcdefgh", &[(1..3, red), (3..5, blue)], &width);
    assert_eq!(got.len(), 2);
    assert!(tint_runs("abc", &[], &width).is_empty());
    let wide = tint_runs("äx", &[(2..3, red)], &width);
    assert_eq!(wide.len(), 1);
    assert_eq!(
        (wide[0].x, wide[0].w),
        (10.0, 10.0),
        "x counts chars, not bytes"
    );
}

#[test]
fn a_tint_is_drawn_behind_the_text_not_as_a_span_background() {
    let m = gaps();
    let c = ctx(&m);
    let ix = c
        .doc
        .lines
        .iter()
        .position(|l| l.text == "line 6 changed")
        .unwrap();
    let d = drawn(c, ix, LineKind::Added);
    assert!(
        line_spans(Look::DEFAULT, &d)
            .iter()
            .all(|s| s.highlight.is_none())
    );
    let tints = line_tints(c, ix, LineKind::Added);
    assert_eq!(tints.len(), 1);
    assert_eq!(&c.doc.lines[ix].text[tints[0].0.clone()], "changed");
}

const NON_ASCII: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-non-ascii.txt");

fn tinted_pairs(diff: &[u8]) -> Vec<(String, Vec<Range<usize>>, Vec<Run>)> {
    use crate::views::repo::chrome::mono_width;
    crate::testing::load_fonts();
    let mut m = loaded();
    m.update(model::Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), diff, HunkOp::Stage)),
    ));
    let c = ctx(&m);
    let mut out = Vec::new();
    for (ix, line) in c.doc.lines.iter().enumerate() {
        if line.word.is_empty() {
            continue;
        }
        let kind = if line.text.contains("ðářóľł\"") {
            LineKind::Added
        } else {
            LineKind::Removed
        };
        let d = drawn(c, ix, kind);
        let runs = tint_runs(d.text, &d.tints, &|t| mono_width(t, c.l.mono));
        let words = d.tints.iter().map(|t| t.0.clone()).collect();
        out.push((d.text.to_owned(), words, runs));
    }
    out
}

#[test]
#[allow(clippy::float_cmp, reason = "the same measure on both sides")]
fn a_tint_edge_is_the_measured_prefix_on_the_non_ascii_pair() {
    use crate::views::repo::chrome::mono_width;
    let pairs = tinted_pairs(NON_ASCII);
    assert_eq!(pairs.len(), 2, "both lines of the pair carry a tint");
    for (text, words, runs) in pairs {
        assert_eq!(runs.len(), 2, "{text}: the word and the digit");
        let size = Look::DEFAULT.mono;
        for (run, word) in runs.iter().zip(&words) {
            assert_eq!(run.x, mono_width(&text[..word.start], size), "{text}");
            assert_eq!(run.x + run.w, mono_width(&text[..word.end], size), "{text}");
        }
    }
}

#[test]
#[allow(clippy::float_cmp, reason = "the same measure on both sides")]
fn a_tint_edge_is_the_measured_prefix_after_cjk_emoji_and_combining_marks() {
    use crate::views::repo::chrome::mono_width;
    crate::testing::load_fonts();
    let tint = theme::alpha(theme::MODIFIED, WORD_TINT);
    let size = Look::DEFAULT.mono;
    let pairs = [
        ("汉字 old}", "汉字 new}"),
        ("🙂 old}", "🙂 new}"),
        ("e\u{301}e\u{301} old}", "e\u{301}e\u{301} new}"),
    ];
    for (a, b) in pairs {
        let (wa, wb) = diff::word_runs(a, b);
        assert_eq!((wa.len(), wb.len()), (1, 1), "{a} -> {b}");
        for (text, word) in [(a, wa[0].clone()), (b, wb[0].clone())] {
            let runs = tint_runs(text, &[(word.clone(), tint)], &|t| mono_width(t, size));
            assert_eq!(runs.len(), 1, "{text}");
            assert_eq!(runs[0].x, mono_width(&text[..word.start], size), "{text}");
            assert_eq!(
                runs[0].x + runs[0].w,
                mono_width(&text[..word.end], size),
                "{text}"
            );
        }
    }
}

#[test]
fn a_cell_shapes_only_the_columns_it_can_show() {
    use crate::widgets::virtual_list::px;
    crate::testing::load_fonts();
    let l = Look::DEFAULT;
    assert_eq!(columns(l, None, Mode::Mirror), BOOT_COLS);
    let advance = mono_width("0", l.mono);
    for (mode, cell) in [(Mode::Mirror, 800.0), (Mode::Stacked, 1600.0)] {
        let n = columns(l, Some(1600.0), mode);
        assert_eq!(n % COL_STEP, 0, "{mode:?}");
        assert!(px(n, advance) >= cell, "{mode:?} covers its cell");
        assert!(px(n - COL_STEP, advance) < cell, "{mode:?} a step at most");
    }
    assert_eq!(
        columns(l, Some(1601.0), Mode::Stacked),
        columns(l, Some(1600.0), Mode::Stacked),
        "a small resize keeps the shapes"
    );
}

#[test]
fn a_long_line_draws_the_chars_that_fit_and_a_cut_one_its_marker() {
    let m = gaps();
    let c = ctx(&m);
    let ix = c
        .doc
        .lines
        .iter()
        .position(|l| l.text == "line 6 changed")
        .unwrap();
    let mut long = c.doc.clone();
    long.lines[ix].text = format!("line 6 cä{}", "x".repeat(500));
    long.lines[ix].cut = 5_000;
    let lc = Ctx {
        doc: &long,
        cols: 10,
        ..c
    };
    let d = drawn(lc, ix, LineKind::Added);
    assert_eq!(d.text, "line 6 cäx", "ten chars, not ten bytes");
    let green = theme::alpha(theme::ADDED, WORD_TINT);
    assert_eq!(
        d.tints,
        [(7..11, green)],
        "the word tint, clipped, in bytes"
    );
    assert!(d.tail.is_none() && d.cut);
    assert_eq!(d.marker.as_deref(), Some("… +5499 chars"));
    let r = (0..long.len(c.mode))
        .find(|r| matches!(long.rows(c.mode)[*r], Row::Pair { right: Some(x), .. } if x.line == ix))
        .unwrap();
    let mut ui = simulator(row_view(lc, r));
    assert!(ui.find("… +5499 chars").is_ok(), "the marker is drawn");
    let mut plain = simulator(row_view(c, r));
    assert!(
        plain.find("… +5499 chars").is_err(),
        "a whole line has none"
    );
}

fn cut_doc(m: &RepoModel) -> (DiffDoc, usize, usize) {
    let c = ctx(m);
    let ix = c
        .doc
        .lines
        .iter()
        .position(|l| l.text == "line 6 changed")
        .unwrap();
    let mut long = c.doc.clone();
    long.lines[ix].text = "x".repeat(510);
    long.lines[ix].cut = 5_000;
    let r = (0..long.len(Mode::Mirror))
        .find(|r| {
            matches!(long.rows(Mode::Mirror)[*r],
            Row::Pair { right: Some(x), .. } if x.line == ix)
        })
        .unwrap();
    (long, ix, r)
}

#[test]
fn the_marker_counts_the_chars_past_the_visible_edge_and_stays_in_its_cell() {
    crate::testing::load_fonts();
    let m = gaps();
    let (long, ix, r) = cut_doc(&m);
    let big = Look {
        mono: 16.0,
        ..Look::DEFAULT
    };
    for (l, width) in [
        (Look::DEFAULT, 1600.0),
        (big, 1600.0),
        (Look::DEFAULT, crate::widgets::splits::MIN_PANE),
        (big, crate::widgets::splits::MIN_PANE),
    ] {
        let c = Ctx {
            l,
            doc: &long,
            cols: columns(l, Some(width), Mode::Mirror),
            width: Some(width),
            ..ctx(&m)
        };
        let d = drawn(c, ix, LineKind::Added);
        let size = iced::Size::new(width, l.row_h());
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), size, row_view(c, r));
        let Some(words) = d.marker.clone() else {
            assert!(width < 400.0, "elided only in a narrow pane");
            assert!(ui.find("chars").is_err());
            continue;
        };
        let shown = d.text.chars().count();
        assert_eq!(words, format!("… +{} chars", 5_510 - shown), "{width}");
        let at = ui.find(words.as_str()).unwrap().bounds();
        let half = iced::Rectangle::new(
            iced::Point::new(width / 2.0, 0.0),
            iced::Size::new(width / 2.0, l.row_h()),
        );
        assert!(
            crate::testing::geometry::inside(at, half),
            "{} px at {width}: {at:?} outside {half:?}",
            l.mono
        );
        let gutter = BAR_W + NO_W + code_pad(l);
        let end = half.x + gutter + mono_width(d.text, l.mono);
        assert!(
            end <= at.x + 0.5,
            "the code ends before it: {end} > {}",
            at.x
        );
    }
}

#[test]
fn changed_rows_take_the_semantic_palette_and_doc_12_alphas() {
    assert_eq!(number_tone(Look::DEFAULT, LineKind::Added), theme::ADDED);
    assert_eq!(
        number_tone(Look::DEFAULT, LineKind::Removed),
        theme::REMOVED
    );
    assert_eq!(
        number_tone(Look::DEFAULT, LineKind::Context),
        theme::TEXT_FAINT
    );
    assert_eq!(
        line_bg(LineKind::Added),
        Some(theme::alpha(theme::ADDED, 0.14))
    );
    assert_eq!(
        line_bg(LineKind::Removed),
        Some(theme::alpha(theme::REMOVED, 0.14))
    );
    assert_eq!(line_bg(LineKind::Context), None);
    assert!((WORD_TINT - 0.32).abs() < f32::EPSILON);
    assert_eq!(bar_tone(LineKind::Added, true), Some(theme::MODIFIED));
    assert_eq!(file_act_icon(RepoAction::Stage), Ui::PlusCircle);
    assert_eq!(file_act_icon(RepoAction::Unstage), Ui::MinusCircle);
}

#[test]
fn an_edge_button_is_faint_until_touched() {
    let l = Look::DEFAULT;
    let rest = ghost_style(l, button::Status::Active);
    assert_eq!(rest.text_color, color(theme::TEXT_FAINT));
    assert_eq!(rest.background, None);
    let hot = ghost_style(l, button::Status::Hovered);
    assert_eq!(hot.text_color, color(theme::TEXT));
    assert_eq!(hot.background, Some(color(l.raised()).into()));
    let m = gaps();
    let c = ctx(&m);
    let mut ui = simulator(edge(c, (0, 0), Side::Top, 2));
    assert!(ui.find(ph(Ui::ArrowLineUp).as_str()).is_ok());
    let mut ui = simulator(edge(c, (0, 0), Side::Bottom, 2));
    assert!(ui.find(ph(Ui::ArrowLineDown).as_str()).is_ok());
}

const TINT_PAIRS: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-word-tint.txt");

#[allow(
    clippy::cast_precision_loss,
    reason = "small pixel coordinates of a test frame"
)]
fn differ(a: &(Vec<u8>, usize), b: &(Vec<u8>, usize)) -> Vec<f32> {
    let w = a.1;
    let mut cols: Vec<f32> = (0..w)
        .filter(|x| {
            (0..a.0.len() / (w * 4)).any(|y| {
                let at = (y * w + x) * 4;
                a.0[at..at + 3]
                    .iter()
                    .zip(&b.0[at..at + 3])
                    .any(|(p, q)| p.abs_diff(*q) > 8)
            })
        })
        .map(|x| x as f32 / 2.0)
        .collect();
    cols.dedup();
    cols
}

fn masked(text: &str, keep: &Range<usize>, inside: bool) -> String {
    text.chars()
        .enumerate()
        .map(|(i, ch)| if keep.contains(&i) == inside { ch } else { ' ' })
        .collect()
}

pub(super) fn row_of(doc: &DiffDoc, mode: Mode, ix: usize) -> usize {
    (0..doc.len(mode))
        .find(|r| match &doc.rows(mode)[*r] {
            Row::Pair { left, right } => [left, right]
                .iter()
                .any(|c| c.is_some_and(|c| c.line == ix)),
            Row::Line { line, .. } => *line == ix,
            _ => false,
        })
        .unwrap()
}

struct Measured {
    tint: Option<(f32, f32)>,
    changed: Option<(f32, f32)>,
    unchanged: Vec<f32>,
    bearing: f32,
    clip: f32,
}

fn measure(m: &RepoModel, l: Look, mode: Mode, width: f32, (ix, run): (usize, usize)) -> Measured {
    let base = m.diff_state.diff.get().unwrap();
    let r = row_of(base, mode, ix);
    let left = matches!(base.rows(mode)[r], Row::Pair { left: Some(c), .. } if c.line == ix);
    let clip = if left { (width - 1.0) / 2.0 } else { width };
    let word = base.lines[ix].word[run].clone();
    let draw = |edit: &dyn Fn(&mut HLine)| {
        let mut d = (**base).clone();
        edit(&mut d.lines[ix]);
        let c = Ctx {
            l,
            doc: &d,
            mode,
            cols: columns(l, Some(width), mode),
            width: Some(width),
            ..ctx(m)
        };
        let size = iced::Size::new(width, l.row_h());
        pixels(row_view(c, r), size, iced::Point::new(-50.0, -50.0))
    };
    let tinted = draw(&|h| h.word = vec![word.clone()]);
    let plain = draw(&|h| h.word.clear());
    let only = |inside: bool| {
        let word = word.clone();
        move |h: &mut HLine| {
            h.text = masked(&h.text, &word, inside);
            h.spans.clear();
            h.word.clear();
        }
    };
    let blank = draw(&|h| {
        h.text = " ".repeat(h.text.chars().count());
        h.spans.clear();
        h.word.clear();
    });
    let span = |v: Vec<f32>| Some((*v.first()?, v.last()? + 0.5));
    Measured {
        tint: span(differ(&tinted, &plain)),
        changed: span(differ(&draw(&only(true)), &blank)),
        unchanged: differ(&draw(&only(false)), &blank),
        bearing: mono_width("0", l.mono) / 2.0,
        clip: clip - code_pad(l) - 1.0,
    }
}

fn measured(raw: &[u8], monos: &[f32], width: f32) -> Vec<(String, Measured)> {
    let mut m = loaded();
    m.update(model::Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), raw, HunkOp::Stage)),
    ));
    let d = m.diff_state.diff.get().unwrap();
    let lines: Vec<(usize, usize)> = (0..d.lines.len())
        .flat_map(|i| (0..d.lines[i].word.len()).map(move |r| (i, r)))
        .collect();
    let _ = measure(&m, Look::DEFAULT, Mode::Mirror, width, lines[0]);
    let mut out = Vec::new();
    for &mono in monos {
        let l = Look {
            mono,
            ..Look::DEFAULT
        };
        for mode in [Mode::Mirror, Mode::Stacked] {
            for &(ix, run) in &lines {
                let text = &d.lines[ix].text;
                let what = format!("{mono} px {mode:?} at {width}: {text:?} run {run}");
                out.push((what, measure(&m, l, mode, width, (ix, run))));
            }
        }
    }
    out
}

fn assert_on_ink(what: &str, got: &Measured) {
    let (Some(tint), Some(ink)) = (got.tint, got.changed) else {
        assert!(got.tint.is_none() && got.changed.is_none(), "{what}");
        return;
    };
    let (left, right) = (ink.0 - tint.0, tint.1 - ink.1);
    let near = 0.0..got.bearing;
    let clipped = tint.1 >= got.clip;
    assert!(
        near.contains(&left) && (clipped || near.contains(&right)),
        "{what}: tint {tint:?}, changed ink {ink:?}"
    );
    let over: Vec<&f32> = got
        .unchanged
        .iter()
        .filter(|x| **x >= tint.0 && **x < tint.1 - 0.5)
        .collect();
    assert!(over.is_empty(), "{what}: tint {tint:?} over {over:?}");
}

fn word_texts(raw: &[u8]) -> Vec<String> {
    let d = doc(unstaged_key(), raw, HunkOp::Stage);
    let chars = |t: &str, r: &Range<usize>| t.chars().skip(r.start).take(r.len()).collect();
    d.lines
        .iter()
        .flat_map(|l| l.word.iter().map(|r| chars(&l.text, r)))
        .collect()
}

#[test]
fn the_word_tint_sits_on_the_ink_of_the_changed_glyphs() {
    let whole = [
        "22.04",
        "24.04",
        "24.04",
        "26.04",
        "22.04",
        "24.04",
        "22.04",
        "24.04",
        "widget-22.04.conf",
        "widget-24.04.conf",
    ];
    assert_eq!(word_texts(TINT_PAIRS), whole, "whole tokens");
    let mut all = measured(TINT_PAIRS, &[13.0, 16.0], 1280.0);
    assert_eq!(all.len(), 2 * 2 * 10, "four pairs carry ten word runs");
    for width in [720.0, 1987.0] {
        all.extend(measured(TINT_PAIRS, &[14.0], width));
    }
    for (what, got) in &all {
        assert_on_ink(what, got);
    }
}

#[test]
fn the_word_tint_sits_on_the_ink_of_the_non_ascii_pair() {
    assert_eq!(word_texts(NON_ASCII), ["ðářóľłķéĵ", "9", "ðářóľł", "6"]);
    let all = measured(NON_ASCII, &[13.0, 16.0], 1280.0);
    assert_eq!(all.len(), 2 * 2 * 4, "one pair carries four word runs");
    for (what, got) in &all {
        assert_on_ink(what, got);
    }
}

const WORD_RUNS: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-word-runs.txt");

#[test]
fn each_word_run_of_a_line_sits_on_its_own_changed_glyphs() {
    let words = word_texts(WORD_RUNS);
    let want = [
        "the end-of-file marker",
        "code",
        "draws",
        "from measurement",
        "its faint tail",
        "drawn_text",
        "measures",
        "d.eol",
        "\"  ⏎ no newline at end of file\"",
        "let Some(t) = &d.tail",
        "t.clone()",
    ];
    assert_eq!(words, want, "only the changed tokens, several a line");
    let all = measured(WORD_RUNS, &[13.0, 15.0, 16.0], 1280.0);
    assert_eq!(all.len(), 3 * 2 * words.len());
    for (what, got) in &all {
        assert_on_ink(what, got);
    }
}

#[test]
fn a_drag_over_diff_lines_copies_only_their_code() {
    use super::select::{Geo, Side, select};
    let m = gaps();
    let l = Look::DEFAULT;
    let shown = m.shown().unwrap();
    let geo = || Geo {
        look: l,
        doc: m.diff_state.diff.get().unwrap(),
        mode: m.diff_state.mode(),
        shown: shown.clone(),
        extra: Vec::new(),
        pitch: l.row_h(),
        offset: 0.0,
        wrap: None,
    };
    let g = geo();
    let side = Side::New;
    let text = |ix: usize| {
        let line = g.line_of(ix, side).unwrap();
        g.doc.lines[line].text.clone()
    };
    let ix = (0..shown.count())
        .find(|ix| {
            [*ix, ix + 1].iter().all(|i| {
                g.line_of(*i, side)
                    .is_some_and(|n| g.doc.lines[n].text.chars().count() > 2)
            })
        })
        .expect("two code lines in a row");
    let row = |i: usize| crate::widgets::virtual_list::px(i, l.row_h());
    let (w, h) = (900.0, 40.0 + row(ix + 4));
    let adv = mono_width("0", l.mono);
    let half = l.row_h() / 2.0;
    let from = iced::Point::new(g.code_x(side, w) + adv * 2.0, row(ix) + half);
    let to = iced::Point::new(w - 4.0, row(ix + 1) + half);
    let content = container(space()).width(w).height(h).into();
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(w, h),
        select(geo(), 0, content),
    );
    ui.point_at(from);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Left,
    ))]);
    ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: to }),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let copied: Vec<String> = ui
        .into_messages()
        .filter_map(|m| match m {
            Msg::DiffCopy(t) => Some(t),
            _ => None,
        })
        .collect();
    let first: String = text(ix).chars().skip(2).collect();
    assert_eq!(copied, [format!("{first}\n{}", text(ix + 1))]);
}
