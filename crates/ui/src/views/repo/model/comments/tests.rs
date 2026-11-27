use mono_core::domain::SessionId;
use mono_git::parse::diff::parse_diff;

use super::*;
use crate::views::repo::diff::{self as d, DiffKey, HunkOp};

const A: &str = "diff --git a/src/a.rs b/src/a.rs
index 1111111..2222222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,4 +1,5 @@ fn main
 one
-two
+TWO
+extra
 three
 four
@@ -10,3 +11,3 @@ fn other
 ten
-eleven
+ELEVEN
 twelve
";

const B: &str = "diff --git a/b.txt b/b.txt
index 3333333..4444444 100644
--- a/b.txt
+++ b/b.txt
@@ -1,6 +1,6 @@
 x
-y
+z
 x
 w
 x
 v
";

const C: &str = "diff --git a/src/c.rs b/src/c.rs
index 5555555..6666666 100644
--- a/src/c.rs
+++ b/src/c.rs
@@ -8,4 +8,5 @@ fn main
 w
-y
+z
+)
 )
 h
";

const CLOSE: &str = "@@ -8,4 +8,5 @@ fn main";

fn around(mut c: ReviewComment, before: Option<&str>, after: Option<&str>) -> ReviewComment {
    c.anchor_before = before.map(str::to_owned);
    c.anchor_after = after.map(str::to_owned);
    c
}

fn doc(texts: &[&str], parts: &[CommentPart]) -> DiffDoc {
    let files: Vec<_> = texts
        .iter()
        .flat_map(|t| parse_diff(t.as_bytes()).unwrap())
        .map(|f| (f, HunkOp::None))
        .collect();
    assert_eq!(files.len(), parts.len());
    d::build_review(DiffKey::Session(SessionId::new()), files, d::LONG_LINE)
}

fn comment(path: &str, side: CommentSide, line: u32, anchor: &str, hunk: &str) -> ReviewComment {
    ReviewComment {
        id: ReviewCommentId(7),
        session: SessionId::new(),
        path: path.into(),
        side,
        line,
        part: CommentPart::Unstaged,
        hunk: hunk.into(),
        anchor: anchor.into(),
        anchor_before: None,
        anchor_after: None,
        body: "why?".into(),
        created_at: time::macros::datetime!(2026-01-03 00:00:00 UTC),
        edited_at: None,
        sent_at: None,
        outdated: false,
    }
}

fn text_at(doc: &DiffDoc, mode: Mode, row: usize, side: CommentSide) -> String {
    let ix = match (&doc.rows(mode)[row], side) {
        (Row::Pair { left, .. }, CommentSide::Old) => left.unwrap().line,
        (Row::Pair { right, .. }, CommentSide::New) => right.unwrap().line,
        (Row::Line { line, .. }, _) => *line,
        (other, _) => panic!("not a line row: {other:?}"),
    };
    doc.lines[ix].text.clone()
}

const MAIN: &str = "@@ -1,4 +1,5 @@ fn main";
const OTHER: &str = "@@ -10,3 +11,3 @@ fn other";
const PLAIN: &str = "@@ -1,6 +1,6 @@";

enum Want {
    At(u32, &'static str),
    Gone(Option<usize>),
}

#[test]
fn each_case_places_its_comment_or_marks_it_outdated() {
    use CommentSide::{New, Old};
    let one = [CommentPart::Unstaged, CommentPart::Unstaged];
    let base = doc(&[A, B], &one);
    let three = [CommentPart::Unstaged; 3];
    let closing = doc(&[A, B, C], &three);
    let bracket = || comment("src/c.rs", New, 10, ")", CLOSE);
    let range_then_own = [CommentPart::Range, CommentPart::Unstaged];
    let parted = doc(&[A, A], &range_then_own);
    let mut back = comment("src/a.rs", New, 4, "three", MAIN);
    back.outdated = true;
    let mut ranged = comment("src/a.rs", New, 2, "TWO", MAIN);
    ranged.part = CommentPart::Range;
    let table: Vec<(&str, &DiffDoc, &[CommentPart], ReviewComment, Want)> = vec![
        (
            "same line",
            &base,
            &one,
            comment("src/a.rs", New, 2, "TWO", MAIN),
            Want::At(2, MAIN),
        ),
        (
            "shifted inside its hunk",
            &base,
            &one,
            comment("src/a.rs", New, 4, "extra", MAIN),
            Want::At(3, MAIN),
        ),
        (
            "moved to another hunk",
            &base,
            &one,
            comment("src/a.rs", New, 3, "ELEVEN", MAIN),
            Want::At(12, OTHER),
        ),
        (
            "duplicate text picks the nearest, ties the lower",
            &base,
            &one,
            comment("b.txt", New, 4, "x", PLAIN),
            Want::At(3, PLAIN),
        ),
        (
            "old side on a removed line",
            &base,
            &one,
            comment("src/a.rs", Old, 2, "two", MAIN),
            Want::At(2, MAIN),
        ),
        (
            "the range copy is apart from the worktree's",
            &parted,
            &range_then_own,
            comment("src/a.rs", New, 2, "TWO", MAIN),
            Want::At(2, MAIN),
        ),
        (
            "a range comment stays on the range file",
            &parted,
            &range_then_own,
            ranged,
            Want::At(2, MAIN),
        ),
        (
            "file gone",
            &base,
            &one,
            comment("src/gone.rs", New, 2, "TWO", MAIN),
            Want::Gone(None),
        ),
        (
            "line gone",
            &base,
            &one,
            comment("src/a.rs", New, 2, "nothing like it", MAIN),
            Want::Gone(Some(0)),
        ),
        (
            "text changed: the old text is not on the new side",
            &base,
            &one,
            comment("src/a.rs", New, 2, "two", MAIN),
            Want::Gone(Some(0)),
        ),
        (
            "an insert above puts another `)` on its line: it follows its own",
            &closing,
            &three,
            around(bracket(), Some("y"), Some("h")),
            Want::At(11, CLOSE),
        ),
        (
            "its text without either neighbour is not it",
            &closing,
            &three,
            around(bracket(), Some("q"), Some("r")),
            Want::Gone(Some(2)),
        ),
        (
            "a neighbour at an edge is not needed when the other matches",
            &closing,
            &three,
            around(bracket(), None, Some("h")),
            Want::At(11, CLOSE),
        ),
        (
            "outdated comes back when its text returns",
            &base,
            &one,
            back,
            Want::At(4, MAIN),
        ),
    ];
    for (name, doc, parts, c, want) in table {
        let got = place(std::slice::from_ref(&c), doc, parts);
        let [p] = &got[..] else {
            panic!("{name}: one each")
        };
        assert_eq!(p.id, c.id, "{name}");
        match want {
            Want::At(line, hunk) => {
                let Place::Row(rows) = p.at else {
                    panic!("{name}: outdated {p:?}")
                };
                assert_eq!((p.line, p.hunk.as_str()), (line, hunk), "{name}");
                for mode in [Mode::Mirror, Mode::Stacked] {
                    let text = text_at(doc, mode, rows[mode.ix()], c.side);
                    assert_eq!(text, c.anchor, "{name} in {mode:?}");
                    let file = doc.file_at(mode, rows[mode.ix()]).unwrap();
                    assert_eq!(parts[file], c.part, "{name}: its part's file");
                }
            }
            Want::Gone(file) => {
                assert_eq!(p.at, Place::Outdated { file }, "{name}");
                assert_eq!((p.line, &p.hunk), (c.line, &c.hunk), "{name}: kept");
            }
        }
    }
}

#[test]
fn a_placement_is_moved_when_line_hunk_or_mark_differ() {
    let c = comment("src/a.rs", CommentSide::New, 2, "TWO", MAIN);
    let mut p = Placed {
        id: c.id,
        at: Place::Row([1, 1]),
        line: 2,
        hunk: MAIN.into(),
    };
    assert!(!p.moved(&c));
    p.line = 3;
    assert!(p.moved(&c), "line");
    p.line = 2;
    p.hunk = OTHER.into();
    assert!(p.moved(&c), "hunk");
    p.hunk = MAIN.into();
    p.at = Place::Outdated { file: None };
    assert!(p.moved(&c), "mark");
    let card = CommentCard::new(c.clone(), &p, "just now".into());
    assert!(card.comment.outdated && card.age == "just now");
    p.at = Place::Row([1, 1]);
    p.line = 9;
    let card = CommentCard::new(c, &p, String::new());
    assert_eq!((card.comment.line, card.comment.outdated), (9, false));
}

#[test]
fn a_hunk_names_itself_and_its_section_reads_back() {
    let files = parse_diff(A.as_bytes()).unwrap();
    assert_eq!(hunk_text(&files[0].hunks[0]), MAIN);
    let plain = parse_diff(B.as_bytes()).unwrap();
    assert_eq!(hunk_text(&plain[0].hunks[0]), PLAIN);
    assert_eq!(section_of(MAIN), "fn main");
    assert_eq!(section_of(PLAIN), "");
    assert_eq!(section_of("not a hunk"), "");
}

#[test]
fn every_line_has_one_row_per_layout() {
    let doc = doc(&[A], &[CommentPart::Unstaged]);
    let rows = line_rows(&doc);
    for mode in [Mode::Mirror, Mode::Stacked] {
        let of = &rows[mode.ix()];
        assert_eq!(of.len(), doc.lines.len());
        assert!(of.iter().all(|r| *r != NO_ROW), "{mode:?}");
    }
    let removed = doc.lines.iter().position(|l| l.text == "two").unwrap();
    let added = doc.lines.iter().position(|l| l.text == "TWO").unwrap();
    let m = &rows[Mode::Mirror.ix()];
    assert_eq!(m[removed], m[added], "a pair shares its row");
    let s = &rows[Mode::Stacked.ix()];
    assert_eq!(s[removed] + 1, s[added], "stacked: one under the other");
}

#[test]
fn the_neighbours_of_a_line_are_read_on_its_side_within_its_hunk() {
    let doc = doc(&[A], &[CommentPart::Unstaged]);
    let rows = line_rows(&doc);
    let ix = |t: &str| doc.lines.iter().position(|l| l.text == t).unwrap();
    let got = |side, t| neighbours(&doc, &rows, side, ix(t));
    let s = |t: &str| Some(t.to_owned());
    assert_eq!(got(CommentSide::New, "TWO"), (s("one"), s("extra")));
    assert_eq!(got(CommentSide::Old, "two"), (s("one"), s("three")));
    assert_eq!(
        got(CommentSide::New, "one"),
        (None, s("TWO")),
        "a hunk edge"
    );
    assert_eq!(
        got(CommentSide::New, "ten"),
        (None, s("ELEVEN")),
        "the next hunk"
    );
    assert_eq!(got(CommentSide::New, "twelve"), (s("ELEVEN"), None));
    assert_eq!(neighbours(&doc, &rows, CommentSide::New, 999), (None, None));
}
