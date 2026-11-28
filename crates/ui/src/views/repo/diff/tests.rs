use super::*;
use mono_git::parse::diff::{Content, parse_diff};
use std::fmt::Write as _;

const CACHED: &[u8] = include_bytes!("../../../../../../tests/fixtures/git/diff/diff-cached.txt");
const WORKTREE: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-worktree.txt");
const GAPS: &[u8] = include_bytes!("../../../../../../tests/fixtures/git/diff/diff-gaps.txt");
const GAPS_NEW: &[u8] = include_bytes!("../../../../../../tests/fixtures/git/diff/gaps-new.txt");

fn key(section: Section) -> DiffKey {
    DiffKey::Path {
        section,
        path: "x".into(),
    }
}

fn doc_of(raw: &[u8], section: Section) -> DiffDoc {
    let op = HunkOp::for_section(section);
    build(key(section), None, parse_diff(raw).unwrap(), op, LONG_LINE)
}

fn doc() -> DiffDoc {
    doc_of(CACHED, Section::Staged)
}

fn file(d: &DiffDoc, path: &str) -> usize {
    d.files.iter().position(|f| f.path() == path).unwrap()
}

fn content(d: &DiffDoc, mode: Mode, f: usize) -> Vec<Row> {
    let from = d.header_row(mode, f).unwrap();
    let to = d.header_row(mode, f + 1).unwrap_or(d.len(mode));
    d.rows(mode)[from..to]
        .iter()
        .filter(|r| matches!(r, Row::Pair { .. } | Row::Line { .. }))
        .cloned()
        .collect()
}

#[test]
fn mirror_rows_pair_removed_with_added_and_leave_the_rest_single() {
    let d = doc();
    let shape: Vec<(Option<u32>, Option<u32>, bool)> =
        content(&d, Mode::Mirror, file(&d, "main.rs"))
            .into_iter()
            .map(|r| match r {
                Row::Pair { left, right } => (
                    left.map(|c| c.no),
                    right.map(|c| c.no),
                    left.is_some() && right.is_some(),
                ),
                other => panic!("{other:?}"),
            })
            .collect();
    assert_eq!(
        shape,
        [
            (Some(1), Some(1), true),
            (Some(2), Some(2), true),
            (None, Some(3), false),
            (Some(3), Some(4), true),
        ]
    );
}

#[test]
fn stacked_rows_put_each_removed_line_above_its_added_line() {
    use LineKind::{Added, Context, Removed};
    let d = doc();
    let rows = content(&d, Mode::Stacked, file(&d, "main.rs"));
    let got: Vec<(LineKind, Option<u32>, Option<u32>, bool)> = rows
        .iter()
        .map(|r| match r {
            Row::Line {
                kind,
                old,
                new,
                line,
            } => (*kind, *old, *new, d.lines[*line].paired),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        got,
        [
            (Context, Some(1), Some(1), false),
            (Removed, Some(2), None, true),
            (Added, None, Some(2), true),
            (Added, None, Some(3), false),
            (Context, Some(3), Some(4), false),
        ]
    );
    let letters = content(&d, Mode::Stacked, file(&d, "letters.txt"));
    assert_eq!(letters.len(), 12, "two hunks of five lines and a pair each");
}

#[test]
fn headers_count_each_files_lines_and_the_toolbar_the_total() {
    let d = doc();
    let table = [
        ("added.txt", 1, 0),
        ("blob.bin", 0, 0),
        ("gone.txt", 0, 1),
        ("letters.txt", 2, 2),
        ("main.rs", 2, 1),
        ("nonl.txt", 1, 1),
        ("renamed.txt", 1, 0),
    ];
    for (path, added, removed) in table {
        let f = file(&d, path);
        assert_eq!(d.stats[f], (added, removed), "{path}");
        for mode in [Mode::Mirror, Mode::Stacked] {
            let head = d.header_row(mode, f).unwrap();
            assert_eq!(
                d.rows(mode)[head],
                Row::FileHeader {
                    file: f,
                    added,
                    removed
                }
            );
        }
    }
    assert_eq!(d.totals, (7, 5));
    assert_eq!(d.name_and_dir(file(&d, "main.rs")), ("main.rs", ""));
    assert!(
        d.rows(Mode::Mirror)
            .contains(&Row::Note("binary file, not shown".into()))
    );
}

fn edges(d: &DiffDoc) -> Vec<Row> {
    d.rows(Mode::Mirror)
        .iter()
        .filter(|r| matches!(r, Row::ExcerptEdge { .. } | Row::Rule))
        .cloned()
        .collect()
}

fn edge(hunk: usize, side: Side, more: u32) -> Row {
    Row::ExcerptEdge {
        file: 0,
        hunk,
        side,
        more,
    }
}

#[test]
fn edges_sit_where_the_file_goes_on_and_count_what_a_press_reveals() {
    let gaps = doc_of(GAPS, Section::Unstaged);
    assert_eq!(
        edges(&gaps),
        [
            edge(0, Side::Top, 2),
            edge(0, Side::Bottom, 10),
            Row::Rule,
            edge(1, Side::Top, 10),
            edge(1, Side::Bottom, 10),
        ]
    );
    assert_eq!(
        gaps.ends,
        [None],
        "three trailing lines: the end is not shown"
    );
    let cached = doc();
    let letters = file(&cached, "letters.txt");
    let only: Vec<Row> = edges(&cached)
        .into_iter()
        .filter(|r| !matches!(r, Row::ExcerptEdge { file, .. } if *file != letters))
        .collect();
    let between = Row::ExcerptEdge {
        file: letters,
        hunk: 1,
        side: Side::Top,
        more: 4,
    };
    assert_eq!(only, [Row::Rule, between]);
    assert_eq!(cached.ends[letters], Some(14));
    assert_eq!(
        edges(&doc_of(WORKTREE, Section::Unstaged)),
        [edge(0, Side::Bottom, 10)]
    );
    assert!(
        edges(&doc_of(GAPS, Section::Untracked))
            .iter()
            .all(|r| *r == Row::Rule)
    );
    assert!(
        edges(&doc_of(GAPS, Section::Conflicted))
            .iter()
            .all(|r| *r == Row::Rule)
    );
}

#[test]
fn text_splits_at_newlines_and_marks_a_missing_last_one() {
    let t = Text::of(b"a\nb\n");
    assert_eq!((t.count(), t.no_newline), (2, false));
    let t = Text::of(b"a\nb");
    assert_eq!(
        (t.lines, t.no_newline),
        (vec![b"a".to_vec(), b"b".to_vec()], true)
    );
    assert_eq!(Text::of(b"").count(), 0);
}

#[test]
fn edges_grow_excerpts_until_they_meet_and_reach_the_end() {
    let text = Text::of(GAPS_NEW);
    assert_eq!(text.count(), 40);
    let d = doc_of(GAPS, Section::Unstaged);
    let d = d.expanded(0, 0, Side::Top, &text).unwrap();
    assert_eq!(d.files[0].hunks[0].new_start, 1);
    assert_eq!(edges(&d)[0], edge(0, Side::Bottom, 10), "no top edge left");
    let d = d.expanded(0, 0, Side::Bottom, &text).unwrap();
    assert_eq!(
        edges(&d),
        [Row::Rule, edge(1, Side::Top, 2), edge(1, Side::Bottom, 10)]
    );
    let d = d.expanded(0, 1, Side::Top, &text).unwrap();
    assert_eq!(d.files[0].hunks.len(), 1, "the excerpts merged");
    assert_eq!(d.ends, [Some(40)]);
    assert_eq!(edges(&d), [edge(0, Side::Bottom, 10)]);
    let d = d.expanded(0, 0, Side::Bottom, &text).unwrap();
    assert_eq!(edges(&d), [edge(0, Side::Bottom, 2)]);
    let d = d.expanded(0, 0, Side::Bottom, &text).unwrap();
    assert!(edges(&d).is_empty(), "the end of the file");
    let patch = String::from_utf8(d.files[0].hunk_patch(0).unwrap()).unwrap();
    assert!(patch.contains("@@ -1,40 +1,40 @@"), "{patch}");
    let rows = content(&d, Mode::Mirror, 0);
    assert_eq!(rows.len(), 40);
    assert!(d.expanded(0, 7, Side::Top, &text).is_none(), "no such hunk");
    assert!(d.expanded(3, 0, Side::Top, &text).is_none(), "no such file");
}

#[test]
fn a_file_without_its_last_newline_marks_the_spliced_line() {
    let text = Text::of(b"a\nb\nc\nd\ne\nf\ng");
    let raw = b"diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -1,5 +1,5 @@\n a\n-x\n+b\n c\n d\n e\n";
    let d = doc_of(raw, Section::Unstaged);
    assert_eq!(d.ends, [None]);
    let d = d.expanded(0, 0, Side::Bottom, &text).unwrap();
    let last = d.files[0].hunks[0].lines.last().unwrap();
    assert!(last.no_newline && last.raw == b"g");
    assert!(edges(&d).is_empty());
}

#[test]
fn a_folded_card_shows_only_its_header() {
    let d = doc();
    let letters = file(&d, "letters.txt");
    for mode in [Mode::Mirror, Mode::Stacked] {
        let all = Shown::new(&d, mode, &BTreeSet::new());
        assert_eq!(all.count(), d.len(mode));
        assert_eq!(all.doc_row(5), Some(5));
        let folded = Shown::new(&d, mode, &BTreeSet::from([letters]));
        let head = d.header_row(mode, letters).unwrap();
        let next = d.header_row(mode, letters + 1).unwrap();
        assert_eq!(folded.count(), d.len(mode) - (next - head - 1));
        assert_eq!(folded.position(head), Some(head));
        assert_eq!(
            folded.doc_row(head + 1),
            Some(next),
            "the next card follows"
        );
        assert_eq!(folded.position(head + 1), None, "hidden");
        assert_eq!(folded.position(next), Some(head + 1));
        assert_eq!(folded.doc_row(folded.count()), None);
        for ix in 0..folded.count() {
            let r = folded.doc_row(ix).unwrap();
            assert_eq!(folded.position(r), Some(ix), "{mode:?} {ix}");
        }
        let last = d.files.len() - 1;
        let tail = Shown::new(&d, mode, &BTreeSet::from([last, 99]));
        assert_eq!(tail.count(), d.header_row(mode, last).unwrap() + 1);
        let every: BTreeSet<usize> = (0..d.files.len()).collect();
        assert_eq!(Shown::new(&d, mode, &every).count(), d.files.len());
    }
}

#[test]
fn cards_sit_after_their_rows_fold_with_their_file_and_end_after_a_note() {
    let d = doc();
    let letters = file(&d, "letters.txt");
    let mode = Mode::Stacked;
    let head = d.header_row(mode, letters).unwrap();
    let at = |after, card| CardAt { after, card };
    let cards = [
        at(Some(head + 2), 0),
        at(None, 1),
        at(Some(1), 2),
        at(Some(head + 2), 3),
    ];
    let open = Shown::new(&d, mode, &BTreeSet::new()).with_cards(&cards);
    assert_eq!(open.count(), d.len(mode) + 5, "four cards and the note");
    assert_eq!(open.entry(1), Some(Entry::Row(1)));
    assert_eq!(open.entry(2), Some(Entry::Card(2)), "under row 1");
    assert_eq!(open.doc_row(2), Some(1), "a card answers its row");
    assert_eq!(open.position(2), Some(3), "rows below shift by one");
    let under = open.position(head + 2).unwrap();
    assert_eq!(open.entry(under + 1), Some(Entry::Card(0)), "in list order");
    assert_eq!(open.entry(under + 2), Some(Entry::Card(3)));
    assert_eq!(open.position(head + 3), Some(under + 3));
    let n = open.count();
    assert_eq!(
        open.entry(n - 2),
        Some(Entry::Note),
        "the note, then the end"
    );
    assert_eq!(open.entry(n - 1), Some(Entry::Card(1)));
    assert_eq!(open.entry(n), None);
    assert_eq!(open.doc_row(n - 1), Some(d.len(mode) - 1));
    let extras: Vec<usize> = open.extras().map(|(p, _)| p).collect();
    assert_eq!(extras, [2, under + 1, under + 2, n - 2, n - 1]);
    for r in 0..d.len(mode) {
        let p = open.position(r).unwrap();
        assert_eq!(open.entry(p), Some(Entry::Row(r)), "row {r}");
    }
    let folded = Shown::new(&d, mode, &BTreeSet::from([letters])).with_cards(&cards);
    let hidden = folded.extras().filter(|(_, e)| *e == Entry::Card(0));
    assert_eq!(hidden.count(), 0, "a fold hides the card with its file");
    assert_eq!(folded.count(), folded.len + 3);
}

#[test]
fn hunk_file_and_line_lookups_work_in_both_layouts() {
    let d = doc();
    let letters = file(&d, "letters.txt");
    for mode in [Mode::Mirror, Mode::Stacked] {
        let starts: Vec<(usize, (usize, usize))> = (0..d.len(mode))
            .filter_map(|ix| Some((ix, d.hunk_starts(mode, ix)?)))
            .collect();
        let hunks: usize = d.files.iter().map(|f| f.hunks.len()).sum();
        assert_eq!(starts.len(), hunks, "{mode:?}: one first row per hunk");
        let (row, _) = starts
            .iter()
            .find(|(_, h)| *h == (letters, 1))
            .copied()
            .unwrap();
        assert_eq!(d.hunk_at(mode, row + 2), Some((letters, 1)));
        assert_eq!(d.file_at(mode, row + 2), Some(letters));
        assert_eq!(d.line_at(mode, row), 10);
        assert_eq!(d.hunk_at(mode, d.header_row(mode, letters).unwrap()), None);
        for (ix, h) in &starts {
            assert_eq!(d.hunk_at(mode, *ix), Some(*h));
        }
    }
    let empty = build(
        DiffKey::Commit("c0ffee".into()),
        None,
        Vec::new(),
        HunkOp::None,
        LONG_LINE,
    );
    assert_eq!(empty.file_at(Mode::Mirror, 0), None, "no file at all");
    assert_eq!(empty.line_at(Mode::Stacked, 0), 1);
    let gaps = doc_of(GAPS, Section::Unstaged);
    assert_eq!(
        gaps.line_at(Mode::Mirror, 1),
        3,
        "the top edge names its hunk"
    );
}

#[test]
fn a_modified_pair_carries_its_word_spans() {
    let d = doc();
    let span = |text: &str| {
        let l = d.lines.iter().find(|l| l.text == text).unwrap();
        let chars = |r: Range<usize>| {
            l.text
                .chars()
                .skip(r.start)
                .take(r.len())
                .collect::<String>()
        };
        l.word.iter().cloned().map(chars).collect::<Vec<_>>()
    };
    assert_eq!(span("    println!(\"hi\");"), ["hi"]);
    assert_eq!(span("    println!(\"ðřýŵíť\");"), ["ðřýŵíť"]);
    assert!(span("    let x = 1;").is_empty(), "single-sided");
    assert!(span("m").is_empty(), "nothing shared");
}

#[test]
fn rust_lines_are_highlighted_on_both_sides() {
    let d = doc();
    let fn_line = d.lines.iter().find(|l| l.text == "fn main() {").unwrap();
    assert!(!fn_line.spans.is_empty());
    let accented = d.lines.iter().find(|l| l.text.contains("ðřýŵíť")).unwrap();
    assert!(!accented.spans.is_empty());
    let removed = d.lines.iter().find(|l| l.text.contains("\"hi\"")).unwrap();
    assert!(!removed.spans.is_empty());
    let plain = d.lines.iter().find(|l| l.text == "new file").unwrap();
    assert!(plain.spans.is_empty());
}

fn one_file(path: &str, new_start: u32, lines: &[(LineKind, &str)]) -> FileDiff {
    use mono_git::parse::diff::{Hunk, Line};
    FileDiff {
        old_path: None,
        new_path: Some(path.into()),
        status: FileStatus::Added,
        content: Content::Text,
        header: Vec::new(),
        hunks: vec![Hunk {
            old_start: 0,
            old_lines: 0,
            new_start,
            new_lines: 1,
            section: String::new(),
            lines: lines
                .iter()
                .map(|(kind, t)| Line {
                    kind: *kind,
                    raw: t.as_bytes().to_vec(),
                    no_newline: false,
                })
                .collect(),
        }],
    }
}

fn coloured(files: Vec<FileDiff>) -> Vec<bool> {
    let d = build(
        key(Section::Staged),
        None,
        files,
        HunkOp::Unstage,
        LONG_LINE,
    );
    d.lines.iter().map(|l| !l.spans.is_empty()).collect()
}

#[test]
fn the_diff_view_highlights_the_d7_languages_and_a_shebang() {
    use LineKind::{Added, Context};
    let any = |v: Vec<bool>| v.contains(&true);
    assert!(any(coloured(vec![one_file(
        "Dockerfile",
        1,
        &[(Added, "FROM alpine")]
    )])));
    assert!(any(coloured(vec![one_file(
        "a.py",
        1,
        &[(Added, "def f():"), (Added, "    return 1")]
    )])));
    let script = |start, first| {
        one_file(
            "bin/run",
            start,
            &[
                (first, "#!/usr/bin/env bash"),
                (Added, "if true; then :; fi"),
            ],
        )
    };
    assert!(any(coloured(vec![script(1, Added)])), "shebang on line 1");
    assert!(!any(coloured(vec![script(5, Context)])), "not line 1");
    assert!(
        !any(coloured(vec![script(1, LineKind::Removed)])),
        "removed"
    );
}

#[test]
fn long_lines_and_tabs_are_cut_for_display() {
    assert_eq!(display("\tx"), "    x");
    let long = "ä".repeat(MAX_LINE + 5);
    let shown = display(&long);
    assert_eq!(shown.chars().count(), MAX_LINE + 1);
    assert!(shown.ends_with('…'));
}

#[test]
fn ten_thousand_line_diff_builds() {
    let mut raw = String::from(
        "diff --git a/big.rs b/big.rs\nindex 1111111..2222222 100644\n--- a/big.rs\n+++ b/big.rs\n@@ -0,0 +1,10000 @@\n",
    );
    for i in 0..10_000 {
        writeln!(raw, "+fn f{i}() -> u32 {{ {i} }}").unwrap();
    }
    let files = parse_diff(raw.as_bytes()).unwrap();
    let d = build(
        DiffKey::Commit("c".into()),
        None,
        files,
        HunkOp::None,
        LONG_LINE,
    );
    assert_eq!(d.len(Mode::Mirror), 10_001);
    assert_eq!(d.len(Mode::Stacked), 10_001);
    assert!(d.lines.iter().all(|l| !l.spans.is_empty()));
}

#[test]
fn a_commit_starts_with_its_card() {
    let commit = mono_git::parse::log::Commit {
        id: "c0ffee".repeat(6) + "c0ff",
        parents: Vec::new(),
        author: "Acme Dev".into(),
        time: time::macros::datetime!(2026-10-16 09:05 +03:00),
        subject: "Fix ENG-1".into(),
        refs: Vec::new(),
    };
    let header = CommitHeader {
        email: "dev@example.com".into(),
        subject: "Fix ENG-1".into(),
        body: vec!["Why.".into(), String::new(), "More.".into()],
    };
    let card = CommitCard::new(&commit, Some(header));
    assert_eq!(card.date, "16 Oct 2026 09:05");
    assert_eq!(card.email, "dev@example.com");
    let d = build(
        DiffKey::Commit(card.id.clone()),
        Some(card),
        Vec::new(),
        HunkOp::None,
        LONG_LINE,
    );
    assert_eq!(
        d.rows(Mode::Mirror),
        [
            Row::Author,
            Row::Subject,
            Row::Body(0),
            Row::Body(1),
            Row::Body(2),
            Row::Note("no changes".into())
        ]
    );
    let bare = CommitCard::new(&commit, None);
    assert!(bare.email.is_empty() && bare.body.is_empty());
}

#[test]
fn layouts_name_the_setting_and_each_other() {
    assert_eq!(Mode::of(DiffLayout::Mirror), Mode::Mirror);
    assert_eq!(Mode::of(DiffLayout::Stacked), Mode::Stacked);
    assert_eq!(Mode::Mirror.other(), Mode::Stacked);
    assert_eq!(Mode::Stacked.other(), Mode::Mirror);
    assert_eq!((Mode::Mirror.ix(), Mode::Stacked.ix()), (0, 1));
    assert_eq!(Mode::default(), Mode::Mirror);
}

#[test]
fn find_marks_lines_of_both_sides_and_their_rows() {
    let d = doc();
    let hits = search(&d, "PRINTLN", 7);
    assert_eq!(hits.seq, 7);
    assert_eq!(hits.marks.len(), 2, "the removed and the added line");
    let main = file(&d, "main.rs");
    let pair = d.header_row(Mode::Mirror, main).unwrap() + 2;
    assert_eq!(
        hits.rows[Mode::Mirror.ix()],
        [pair],
        "one mirror row holds both"
    );
    assert_eq!(hits.rows[Mode::Stacked.ix()].len(), 2);
    assert!(search(&d, "", 1).marks.is_empty());
    assert_eq!(find::matches("aXa xa", "xa"), [1..3, 4..6]);
    let kept = find::matches("İx", "x");
    assert_eq!((kept.len(), kept.first()), (1, Some(&(2..3))), "case kept");
}

fn pair_diff(old: &str, new: &str) -> Vec<FileDiff> {
    let raw = format!(
        "diff --git a/a.rs b/a.rs\nindex 1111111..2222222 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n fn main() {{}}\n-{old}\n+{new}\n"
    );
    parse_diff(raw.as_bytes()).unwrap()
}

#[test]
fn a_line_past_the_cap_is_cut_counted_and_left_plain() {
    let old = format!("let s = \"{}\";", "a".repeat(300));
    let new = format!("let s = \"{}b\";", "a".repeat(300));
    let d = build(
        key(Section::Staged),
        None,
        pair_diff(&old, &new),
        HunkOp::Unstage,
        100,
    );
    let cut: Vec<&HLine> = d.lines.iter().filter(|l| l.cut > 0).collect();
    assert_eq!(cut.len(), 2, "both halves of the pair");
    for l in &cut {
        assert_eq!(l.text.chars().count(), 100);
        assert!(l.spans.is_empty(), "no colours past the cap");
        assert!(l.word.is_empty(), "no word diff past the cap");
        assert!(l.paired, "still a modified pair");
    }
    assert_eq!(cut[0].cut, old.chars().count() - 100);
    assert_eq!(cut[1].cut, new.chars().count() - 100);
    let short = d.lines.iter().find(|l| l.text == "fn main() {}").unwrap();
    assert!(!short.spans.is_empty(), "a short line keeps its colours");
    let raw = &d.files[0].hunks[0].lines[2].raw;
    assert_eq!(String::from_utf8_lossy(raw), new);
    let whole = build(
        key(Section::Staged),
        None,
        pair_diff(&old, &new),
        HunkOp::Unstage,
        400,
    );
    assert!(whole.lines.iter().all(|l| l.cut == 0));
    assert!(whole.lines[2].paired && whole.lines[2].word.is_empty());
}

#[test]
fn word_spans_syntax_spans_and_find_marks_are_char_offsets() {
    let (old, new) = ("let s = \"ðřýŵíť\"; x", "let s = \"ðřýŵíť\"; y");
    let d = build(
        key(Section::Staged),
        None,
        pair_diff(old, new),
        HunkOp::Unstage,
        LONG_LINE,
    );
    let line = d.lines.iter().position(|l| l.text == new).unwrap();
    assert_eq!(d.lines[line].word.len(), 1);
    assert_eq!(d.lines[line].word[0], 18..19, "the 19th char, not byte");
    let last = d.lines[line]
        .spans
        .iter()
        .map(|s| s.range.end)
        .max()
        .unwrap();
    assert!(last <= new.chars().count(), "spans within the chars");
    let hits = search(&d, "y", 1);
    assert_eq!(hits.marks[&line].first(), Some(&(18..19)));
}

#[test]
fn the_cap_counts_source_chars_and_expands_only_what_is_kept() {
    assert_eq!(capped("\tab\tc", 3), ("    ab".to_owned(), 2));
    assert_eq!(capped("\tab", 9), ("    ab".to_owned(), 0));
    assert_eq!(capped("äää", 1), ("ä".to_owned(), 2));
}

#[test]
fn a_review_document_gives_each_file_its_own_op_and_no_edges() {
    let id = mono_core::domain::SessionId::new();
    let mut files: Vec<(FileDiff, HunkOp)> = parse_diff(CACHED)
        .unwrap()
        .into_iter()
        .map(|f| (f, HunkOp::None))
        .collect();
    let n = files.len();
    files.extend(
        parse_diff(WORKTREE)
            .unwrap()
            .into_iter()
            .map(|f| (f, HunkOp::Stage)),
    );
    let d = build_review(DiffKey::Session(id), files, LONG_LINE);
    assert_eq!(d.op_of(0), HunkOp::None);
    assert_eq!(d.op_of(n), HunkOp::Stage);
    assert_eq!(
        d.op_of(d.files.len() + 3),
        HunkOp::None,
        "past the end: the doc's"
    );
    assert!(d.offers(HunkOp::Stage) && !d.offers(HunkOp::Unstage));
    for mode in [Mode::Mirror, Mode::Stacked] {
        let edges = d
            .rows(mode)
            .iter()
            .filter(|r| matches!(r, Row::ExcerptEdge { .. }));
        assert_eq!(edges.count(), 0, "its files live in another work tree");
    }
    let empty = build_review(DiffKey::Session(id), Vec::new(), LONG_LINE);
    let note = Row::Note("no changes in the session's worktree".into());
    assert_eq!(empty.rows(Mode::Mirror), [note]);
    let plain = doc();
    assert!(plain.file_ops.is_empty());
    assert_eq!(plain.op_of(0), HunkOp::Unstage, "the doc's own op");
    let grown = plain.expanded(0, 0, Side::Top, &Text::of(b"x\n"));
    assert!(grown.is_none_or(|g| g.file_ops.is_empty()));
}

#[test]
fn rows_that_wrap_take_their_longer_side_and_only_those_are_walked() {
    let old = "x".repeat(30);
    let new = format!("{} y", "z".repeat(47));
    let d = build(
        key(Section::Staged),
        None,
        pair_diff(&old, &new),
        HunkOp::Unstage,
        LONG_LINE,
    );
    let mirror = d.wraps(Mode::Mirror, 20, 8);
    assert_eq!(mirror.len(), 1, "one pair row, the context fits");
    assert_eq!(mirror[0].1, 3, "the new side, 49 chars");
    let stacked = d.wraps(Mode::Stacked, 20, 8);
    assert_eq!(stacked.iter().map(|w| w.1).collect::<Vec<_>>(), [2, 3]);
    assert!(stacked[0].0 < stacked[1].0, "by row");
    assert!(
        d.wraps(Mode::Mirror, 49, 8).is_empty(),
        "a line as wide fits"
    );
    assert_eq!(d.wraps(Mode::Mirror, 48, 8), [(mirror[0].0, 2)]);
    let most = |cap: usize| d.wraps(Mode::Mirror, 5, cap).iter().map(|w| w.1).max();
    assert_eq!(most(8), Some(8), "at most the cap");
    assert_eq!(most(0), Some(2), "a cap keeps two lines");
}

#[test]
fn a_tail_names_the_cut_chars_or_the_missing_newline() {
    let old = format!("let s = \"{}\";", "a".repeat(300));
    let new = format!("let s = \"{}b\";", "a".repeat(300));
    let d = build(
        key(Section::Staged),
        None,
        pair_diff(&old, &new),
        HunkOp::Unstage,
        100,
    );
    let cut = d.lines.iter().find(|l| l.cut > 0).unwrap();
    assert_eq!(tail(cut).as_deref(), Some("  … +211 chars"));
    let tails = 14;
    assert_eq!(
        d.wraps(Mode::Stacked, 100 + tails, 8).len(),
        0,
        "kept and tail fit"
    );
    assert_eq!(
        d.wraps(Mode::Stacked, 100 + tails - 1, 8)[0].1,
        2,
        "the tail goes down"
    );
    let mut eol = cut.clone();
    eol.cut = 0;
    eol.no_newline = true;
    assert_eq!(tail(&eol).as_deref(), Some(EOL));
    eol.no_newline = false;
    assert_eq!(tail(&eol), None);
}

const CHANGES_TAB: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-changes-tab.txt");

#[test]
fn the_combined_tab_heads_each_hunk_and_a_file_diff_does_not() {
    let files = parse_diff(CHANGES_TAB).unwrap();
    let ops = [HunkOp::None, HunkOp::Stage];
    let both = files.iter().cloned().zip(ops).collect();
    let all = build_review(DiffKey::Changes, both, LONG_LINE);
    assert_eq!((all.files.len(), all.totals), (2, (3, 1)));
    for mode in [Mode::Mirror, Mode::Stacked] {
        let heads: Vec<&Row> = all
            .rows(mode)
            .iter()
            .filter(|r| matches!(r, Row::HunkHead { .. }))
            .collect();
        assert_eq!(
            heads,
            [
                &Row::HunkHead { file: 0, hunk: 0 },
                &Row::HunkHead { file: 1, hunk: 0 }
            ]
        );
        let rows = all.rows(mode);
        let at = rows
            .iter()
            .position(|r| *r == Row::HunkHead { file: 1, hunk: 0 });
        let header = all.header_row(mode, 1).unwrap();
        assert!(at.unwrap() > header, "{mode:?}");
    }
    let path = all.files[1].path();
    assert_eq!(all.name_and_dir(1), ("main.yml", &path[..path.len() - 9]));
    assert_eq!(all.name_and_dir(0), ("stats", "credentials"));
    let one = build(
        key(Section::Unstaged),
        None,
        files,
        HunkOp::Stage,
        LONG_LINE,
    );
    assert!(
        !one.rows(Mode::Mirror)
            .iter()
            .any(|r| matches!(r, Row::HunkHead { .. }))
    );
    let empty = build_review(DiffKey::Changes, Vec::new(), LONG_LINE);
    assert_eq!(
        empty.rows(Mode::Mirror),
        [Row::Note("working tree clean".into())]
    );
}

#[test]
fn a_diff_git_printed_too_much_of_is_a_note_not_an_empty_diff() {
    let e = TooLarge {
        what: "the diff",
        limit: 32 << 20,
    };
    let key = DiffKey::Path {
        section: Section::Unstaged,
        path: "big.lock".into(),
    };
    let d = too_large(key, None, &e);
    let note = Row::Note("diff too large to display (over 32 MiB)".into());
    assert_eq!(d.rows(Mode::Mirror), std::slice::from_ref(&note));
    assert_eq!(d.rows(Mode::Stacked), [note]);
    assert!(d.files.is_empty());
}

fn left_out(path: &str) -> FileDiff {
    FileDiff {
        content: Content::TooLarge(TooLarge {
            what: "the file",
            limit: 8 << 20,
        }),
        ..FileDiff {
            old_path: Some(path.into()),
            new_path: Some(path.into()),
            status: FileStatus::Modified,
            content: Content::Text,
            header: Vec::new(),
            hunks: Vec::new(),
        }
    }
}

#[test]
fn a_file_left_out_as_too_large_is_a_note_in_its_place_in_both_modes() {
    let normal = one_file("a.rs", 1, &[(LineKind::Added, "fn a() {}")]);
    let files = vec![normal, left_out("lock.json")];
    let commit = mono_git::parse::log::Commit {
        id: "a".repeat(40),
        parents: Vec::new(),
        author: "Acme Dev".into(),
        time: time::macros::datetime!(2026-10-16 09:05 +03:00),
        subject: "Add a lock file".into(),
        refs: Vec::new(),
    };
    let card = CommitCard::new(&commit, None);
    let key = DiffKey::Commit(card.id.clone());
    let d = build(key, Some(card), files, HunkOp::None, LONG_LINE);
    let note = Row::Note("file too large to display (over 8 MiB)".into());
    for mode in [Mode::Mirror, Mode::Stacked] {
        let rows = d.rows(mode);
        assert_eq!(rows[0], Row::Author, "the commit card stays");
        let head = d.header_row(mode, 1).unwrap();
        assert!(matches!(rows[head], Row::FileHeader { file: 1, .. }));
        assert_eq!(rows[head + 1], note);
        assert_eq!(rows.len(), head + 2, "nothing else follows the note");
        assert!((head..rows.len()).all(|ix| d.hunk_at(mode, ix).is_none()));
        assert_eq!(d.file_at(mode, head + 1), Some(1));
    }
    assert_eq!(d.stats[1], (0, 0));
}

#[test]
fn no_hunk_action_is_offered_for_a_file_left_out_as_too_large() {
    let only = build(
        DiffKey::Changes,
        None,
        vec![left_out("lock.json")],
        HunkOp::Stage,
        LONG_LINE,
    );
    assert!(!only.offers(HunkOp::Stage));
    assert!(only.files[0].hunk_patch(0).is_none());
    assert!(
        !only
            .rows(Mode::Mirror)
            .iter()
            .any(|r| matches!(r, Row::HunkHead { .. }))
    );
    let both = build_review(
        DiffKey::Changes,
        vec![
            (
                one_file("a.rs", 1, &[(LineKind::Added, "x")]),
                HunkOp::Unstage,
            ),
            (left_out("lock.json"), HunkOp::Stage),
        ],
        LONG_LINE,
    );
    assert!(both.offers(HunkOp::Unstage));
    assert!(
        !both.offers(HunkOp::Stage),
        "the only unstaged file has no hunks"
    );
}
