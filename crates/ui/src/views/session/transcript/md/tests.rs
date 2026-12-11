use super::*;

fn texts(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Row::Md { segs, .. } => segs.iter().map(|s| s.text.as_str()).collect(),
            other => panic!("not a Markdown row: {other:?}"),
        })
        .collect()
}

fn segs(rows: &[Row], ix: usize) -> &[Seg] {
    match &rows[ix] {
        Row::Md { segs, .. } => segs,
        other => panic!("not a Markdown row: {other:?}"),
    }
}

fn seg<'a>(rows: &'a [Row], ix: usize, text: &str) -> &'a Seg {
    segs(rows, ix)
        .iter()
        .find(|s| s.text == text)
        .unwrap_or_else(|| panic!("no {text:?} in {:?}", segs(rows, ix)))
}

#[test]
fn a_wrapped_row_knows_its_hanging_lead() {
    let r = rows("- one two three", Tone::Plain, 0, 10);
    let conts: Vec<Option<usize>> = r
        .iter()
        .map(|r| match r {
            Row::Md { cont, .. } => *cont,
            _ => None,
        })
        .collect();
    assert_eq!(conts, [None, Some(2)]);
}

#[test]
fn markers_go_and_styles_stay() {
    let r = rows(
        "Use **bold**, *em*, ~~old~~ and `code`.",
        Tone::Plain,
        0,
        80,
    );
    assert_eq!(texts(&r), ["Use bold, em, old and code."]);
    let bold = seg(&r, 0, "bold");
    assert!(bold.bold);
    assert_eq!(bold.color, Some(theme::TEXT_STRONG));
    assert!(seg(&r, 0, "em").italic);
    assert!(seg(&r, 0, "old").strike);
    assert!(seg(&r, 0, "code").code);
    assert_eq!(seg(&r, 0, "Use ").color, None);
}

#[test]
fn strong_keeps_the_tone_off_plain_text() {
    let r = rows("a **b**", Tone::Thinking, 0, 80);
    assert_eq!(seg(&r, 0, "b").color, None);
    assert!(matches!(
        r[0],
        Row::Md {
            tone: Tone::Thinking,
            ..
        }
    ));
}

#[test]
fn a_heading_is_bold_and_blocks_are_spaced() {
    let r = rows("## Plan\nfirst\nsecond\n\nnext", Tone::Plain, 0, 80);
    assert_eq!(texts(&r), ["Plan", "", "first", "second", "", "next"]);
    assert!(seg(&r, 0, "Plan").bold);
}

#[test]
fn lists_hang_under_their_markers() {
    let r = rows(
        "- one two three four\n- [x] done\n\n1. a\n2. b\n   - inner",
        Tone::Plain,
        0,
        12,
    );
    assert_eq!(
        texts(&r),
        [
            "• one two ",
            "  three four",
            "☑ done",
            "",
            "1. a",
            "2. b",
            "   • inner",
        ]
    );
    assert_eq!(seg(&r, 0, "• ").color, Some(theme::TEXT_MUTED));
}

#[test]
fn an_empty_item_keeps_its_marker() {
    assert_eq!(texts(&rows("-\n- b", Tone::Plain, 0, 40)), ["• ", "• b"]);
}

#[test]
fn a_fence_is_code_rows_in_syntax_colours() {
    let r = rows("x\n\n```rust\nfn main() {}\n```", Tone::Plain, 0, 40);
    assert_eq!(texts(&r), ["x", "", "fn main() {}"]);
    assert!(matches!(r[2], Row::Md { code: true, .. }));
    assert!(matches!(r[0], Row::Md { code: false, .. }));
    assert_eq!(seg(&r, 2, "fn").color, Some(theme::SYN_KEYWORD));
}

#[test]
fn a_quote_has_a_bar_on_every_row() {
    let r = rows("> one\n>\n> two", Tone::Plain, 0, 40);
    assert_eq!(texts(&r), ["│ one", "│ ", "│ two"]);
}

#[test]
fn a_rule_spans_the_room() {
    let r = rows("a\n\n---", Tone::Plain, 0, 10);
    assert_eq!(texts(&r)[2], "─".repeat(10));
}

#[test]
fn a_table_aligns_and_wraps_its_cells() {
    let md = "| name | note |\n|---|---|\n| a | short |\n| bb | a much longer note |";
    let r = rows(md, Tone::Plain, 0, 80);
    assert_eq!(
        texts(&r),
        [
            "name │ note              ",
            "─────┼───────────────────",
            "a    │ short             ",
            "bb   │ a much longer note",
        ]
    );
    assert!(seg(&r, 0, "name").bold);
    let narrow = rows(md, Tone::Plain, 0, 16);
    assert_eq!(
        &texts(&narrow)[3..],
        ["bb   │ a much   ", "     │ longer   ", "     │ note     "]
    );
    assert!(
        texts(&narrow)
            .iter()
            .all(|t| !t.contains('…') && t.chars().count() <= 16),
        "nothing is cut and nothing overflows"
    );
}

#[test]
fn a_link_shows_its_address_unless_it_is_the_text() {
    let r = rows(
        "see [docs](https://example.com/d) or <https://example.com>",
        Tone::Plain,
        0,
        80,
    );
    assert_eq!(
        texts(&r),
        ["see docs (https://example.com/d) or https://example.com"]
    );
    assert_eq!(seg(&r, 0, "docs").color, Some(theme::ACCENT));
    assert_eq!(
        seg(&r, 0, " (https://example.com/d)").color,
        Some(theme::TEXT_MUTED)
    );
}

#[test]
fn indent_leads_every_row() {
    let r = rows("a\n\nb", Tone::Thinking, 4, 40);
    assert_eq!(texts(&r), ["    a", "    ", "    b"]);
}

#[test]
fn empty_text_is_one_empty_row() {
    assert_eq!(texts(&rows("", Tone::Plain, 0, 40)), [""]);
    assert_eq!(texts(&rows("  ", Tone::Plain, 2, 40)), ["  "]);
}

#[test]
fn a_cut_document_says_so() {
    let long = "x\n\n".repeat(crate::views::repo::model::MAX_BLOCKS + 5);
    let r = rows(&long, Tone::Plain, 0, 40);
    assert_eq!(texts(&r).last().unwrap(), "… text cut");
}

#[test]
fn wrap_segs_breaks_at_spaces_and_keeps_styles() {
    let a = Seg::plain("one two ");
    let b = Seg {
        bold: true,
        ..Seg::plain("three\nfour")
    };
    let lines = wrap_segs(&[a, b.clone()], 8);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], (vec![Seg::plain("one two ")], false));
    assert_eq!(
        lines[1],
        (
            vec![Seg {
                text: "three".into(),
                ..b
            }],
            true
        )
    );
    assert_eq!(
        lines[2],
        (
            vec![Seg {
                text: "four".into(),
                ..b
            }],
            false
        )
    );
    let cut = wrap_segs(&[Seg::plain("abcdefghij")], 8);
    assert_eq!(cut[1], (vec![Seg::plain("ij")], true));
    assert_eq!(wrap_segs(&[Seg::plain("a\r\n\nb")], 8).len(), 3);
}

#[test]
fn regroup_merges_equal_styles() {
    let segs = [Seg::plain("a"), Seg::plain("b"), Seg::muted("c")];
    let out = regroup(&segs, &[('a', 0), ('b', 1), ('c', 2)]);
    assert_eq!(out, [Seg::plain("ab"), Seg::muted("c")]);
}

#[test]
fn a_cell_pads_to_its_width_and_wraps_at_spaces_keeping_its_styles() {
    assert_eq!(width(&pad(&[Seg::plain("ab")], 4)), 4);
    let code = Seg {
        text: "deploy:test".into(),
        code: true,
        ..Seg::default()
    };
    let lines = wrap_cell(&[Seg::plain("run "), code, Seg::plain(" now")], 6);
    let text = |l: &Vec<Seg>| l.iter().map(|s| s.text.as_str()).collect::<String>();
    assert_eq!(
        lines.iter().map(text).collect::<Vec<_>>(),
        ["run ", "deploy", ":test ", "now"],
        "a word longer than the column is split, never cut"
    );
    assert!(
        lines[1].iter().all(|s| s.code),
        "the code span keeps its style"
    );
    assert_eq!(wrap_cell(&[], 5), [Vec::<Seg>::new()]);
    assert_eq!(flat(&[Seg::plain("a\nb")])[0].text, "a b");
}

#[test]
fn link_text_joins_the_group() {
    let run = |t: &str, link: Option<&str>| crate::views::repo::model::Run {
        text: t.into(),
        link: link.map(Into::into),
        ..Default::default()
    };
    let runs = vec![run("x ", None), run("a", Some("u")), run("b", Some("u"))];
    assert_eq!(link_text(&runs, 2), "ab");
}

#[test]
fn a_table_and_a_rule_stay_monospace_inside_prose() {
    let rows = rows("a | b\n--|--\n1 | 2\n\n---\n\nplain", Tone::Plain, 0, 40);
    let mono: Vec<bool> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Md { segs, .. } if !segs.is_empty() => Some(segs.iter().all(|s| s.mono)),
            _ => None,
        })
        .collect();
    assert_eq!(
        mono,
        [true, true, true, true, false],
        "head, rule, row, ---, then text"
    );
}
