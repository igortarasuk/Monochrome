use std::sync::Arc;

use super::*;
use crate::views::repo::model::parse_markdown;

const L: Look = Look::DEFAULT;

#[test]
#[allow(clippy::float_cmp, reason = "the sizes compared are exact")]
fn the_style_sizes_follow_the_owner_s_screenshot() {
    let ui = L.ui;
    let sizes: Vec<f32> = (1..=6).map(|n| heading_size(L, n)).collect();
    assert_eq!(
        sizes,
        [1.6 * ui, 1.4 * ui, 1.2 * ui, 1.1 * ui, ui, ui],
        "H1 to H6"
    );
    assert_eq!(heading_size(L, 0), sizes[0], "clamped");
    assert_eq!(heading_size(L, 9), sizes[5], "clamped");
    let table = [
        (MAX_TEXT_W, 760.0),
        (theme::DOC_PAD, 24.0),
        (theme::DOC_CODE_PAD, 12.0),
        (CELL_PAD[0], 6.0),
        (CELL_PAD[1], 10.0),
        (CHIP_PAD[0], 2.0),
        (CHIP_PAD[1], 4.0),
        (INDENT, 16.0),
    ];
    for (got, want) in table {
        assert_eq!(got, want);
    }
    let row = L.row_h();
    let half = (row / 2.0).round();
    let h = Block::Heading(2, Vec::new());
    let p = Block::Para(Vec::new());
    assert_eq!(margins(L, &h, false), (row, half));
    assert_eq!(margins(L, &h, true), (0.0, half), "not at the top");
    assert_eq!(margins(L, &p, false), (0.0, half));
}

#[test]
#[allow(clippy::float_cmp, reason = "the paddings compared are exact")]
fn spans_carry_the_chip_the_bold_the_italic_and_the_link() {
    let doc = parse_markdown("plain **bold** *it* `chip` [site](https://example.com)\n");
    let Block::Para(runs) = &doc.blocks[0] else {
        panic!()
    };
    let got = spans(L, runs, theme::TEXT, false);
    let find = |t: &str| got.iter().find(|s| &*s.text == t).unwrap();
    assert_eq!(find("plain ").color, Some(color(theme::TEXT)));
    let bold = find("bold");
    assert_eq!(bold.color, Some(color(theme::TEXT_STRONG)));
    assert_eq!(bold.font.unwrap().weight, Weight::Bold);
    assert_eq!(find("it").font.unwrap().style, FontStyle::Italic);
    let chip = find("\u{2009}chip\u{2009}");
    assert_eq!(chip.font, Some(theme::mono_font()));
    let hl = chip.highlight.unwrap();
    assert_eq!(hl.background, color(L.raised()).into());
    assert_eq!(
        hl.border.radius,
        L.radius_row().into(),
        "an element radius (H1)"
    );
    let pad = chip.padding;
    assert_eq!((pad.top, pad.bottom), (CHIP_PAD[0], CHIP_PAD[0]));
    assert_eq!((pad.left, pad.right), (0.0, 0.0));
    let link = find("site");
    assert_eq!(link.color, Some(color(theme::ACCENT)));
    assert_eq!(link.link.as_deref(), Some("https://example.com"));
    let head = spans(L, runs, theme::TEXT_STRONG, true);
    assert_eq!(head[0].font.unwrap().weight, Weight::Bold);
}

#[test]
fn a_link_press_names_the_preview_it_came_from() {
    let press = on_link("README.md");
    let msg = press("docs/guide.md".into());
    assert!(
        matches!(&msg, Msg::Model(model::Msg::Preview(PreviewMsg::Link { rel, url }))
            if rel == "README.md" && url == "docs/guide.md"),
        "{msg:?}"
    );
}

#[test]
fn list_markers_are_bullets_numbers_or_task_boxes() {
    assert_eq!(marker(None, None, 3), "•");
    assert_eq!(marker(None, Some(7), 0), "7.");
    assert_eq!(marker(None, Some(7), 2), "9.");
    assert_eq!(marker(Some(false), Some(1), 0), "☐");
    assert_eq!(marker(Some(true), None, 0), "☑");
}

#[test]
#[allow(clippy::float_cmp, reason = "the widths compared are exact")]
fn the_widest_column_fills_and_the_rest_fit_their_content() {
    let w = column_widths(&[40.0, 300.0, 80.0], MAX_TEXT_W);
    assert_eq!((w[0], w[2]), (40.0, 80.0));
    assert!((table_width(&w) - MAX_TEXT_W).abs() < 0.01, "{w:?}");
    let w = column_widths(&[900.0, 500.0], MAX_TEXT_W);
    assert_eq!(w, [COL_MAX.max(MAX_TEXT_W - COL_MAX - 3.0), COL_MAX]);
    let wide = column_widths(&[300.0; 10], MAX_TEXT_W);
    assert!(wide.iter().all(|c| *c == 300.0));
    assert!(table_width(&wide) > MAX_TEXT_W);
    assert!(column_widths(&[], MAX_TEXT_W).is_empty());
    let cell = vec![model::Run {
        text: "abcd".into(),
        ..model::Run::default()
    }];
    let w = cell_width(L, &cell);
    assert!((w - (4.0 * L.ui * 0.6 + 20.0)).abs() < 0.01, "{w}");
    let chip = vec![model::Run {
        text: "abcd".into(),
        code: true,
        ..model::Run::default()
    }];
    let w = cell_width(L, &chip);
    assert!((w - (4.0 * L.mono * 0.6 + 8.0 + 20.0)).abs() < 0.01, "{w}");
}

#[test]
fn every_block_kind_lays_out_with_its_markers() {
    let doc = parse_markdown(
        "# Head\n\nsome **bold** and `chip`\n\n- one\n  - two\n\n7. seven\n\n> said\n\n\
         ```rust\nlet x = 1;\n```\n\n---\n\n| K | V |\n|---|---|\n| a | b |\n\n- [ ] todo\n",
    );
    assert_eq!(doc.blocks.len(), 9);
    let mut ui = crate::testing::simulator(document(L, "docs/a.md", &doc));
    for want in ["•", "7.", "☐"] {
        assert!(ui.find(want).is_ok(), "{want}");
    }
    assert!(ui.find(truncated_line()).is_err(), "not cut");
}

#[test]
fn a_cut_document_ends_with_the_truncation_line() {
    let src = "p\n\n".repeat(MAX_BLOCKS + 1);
    let doc = parse_markdown(&src);
    assert_eq!(truncated_line(), "document truncated at 2000 blocks");
    let mut ui = crate::testing::simulator(document(L, "a.md", &doc));
    assert!(ui.find(truncated_line()).is_ok());
}

#[test]
fn the_tab_shows_rendering_then_the_document_and_its_notice() {
    use crate::views::repo::model::fixtures::loaded;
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
        crate::wiring::AgentWiring::default(),
    );
    v.model = loaded();
    let rel = "a.md";
    let mut ui = crate::testing::simulator(v.preview_tab(L, 0, rel));
    assert!(ui.find("rendering…").is_ok());
    drop(ui);
    v.model.update(model::Msg::OpenAt(rel.into(), 1));
    let m = Arc::new(crate::testing::editor_model(rel, "- shown\n"));
    v.model.update(model::Msg::DocLoaded(rel.into(), Ok(m)));
    let fx = v.model.update(model::Msg::Preview(PreviewMsg::Open {
        rel: rel.into(),
        group: 0,
        split: false,
    }));
    let job = fx
        .into_iter()
        .find_map(|e| match e {
            model::Effect::PreviewParse(j) => Some(j),
            _ => None,
        })
        .unwrap();
    v.model.update(model::Msg::Preview(PreviewMsg::Parsed {
        rel: rel.into(),
        version: job.version,
        doc: Some(Arc::new(job.run())),
    }));
    v.model.update(model::Msg::Preview(PreviewMsg::Link {
        rel: rel.into(),
        url: "#x".into(),
    }));
    let mut ui = crate::testing::simulator(v.preview_tab(L, 0, rel));
    assert!(ui.find("•").is_ok(), "the list is drawn");
    assert!(ui.find("rendering…").is_err());
    assert!(
        ui.find("links within the document are not followed")
            .is_ok()
    );
}

#[test]
fn a_wide_table_scrolls_and_columns_keep_their_alignment() {
    assert_eq!(cell_align(model::Align::Left), Horizontal::Left);
    assert_eq!(cell_align(model::Align::Center), Horizontal::Center);
    assert_eq!(cell_align(model::Align::Right), Horizontal::Right);
    let head = "| a column ".repeat(12);
    let rule = "|---:".repeat(12);
    let row = "| 1 ".repeat(12);
    let doc = parse_markdown(&format!("{head}|\n{rule}|\n{row}|\n\n- after\n"));
    let Block::Table { align, .. } = &doc.blocks[0] else {
        panic!()
    };
    assert!(align.iter().all(|a| *a == model::Align::Right));
    let mut ui = crate::testing::simulator(document(L, "a.md", &doc));
    assert!(ui.find("•").is_ok());
}

fn previewed() -> (RepoView, tokio::runtime::Runtime, model::PreviewJob) {
    use crate::views::repo::model::fixtures::loaded;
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
        crate::wiring::AgentWiring::default(),
    );
    v.model = loaded();
    v.model.update(model::Msg::OpenAt("a.md".into(), 1));
    let m = Arc::new(crate::testing::editor_model("a.md", "# A\n"));
    v.model.update(model::Msg::DocLoaded("a.md".into(), Ok(m)));
    let fx = v.model.update(model::Msg::Preview(PreviewMsg::Open {
        rel: "a.md".into(),
        group: 0,
        split: false,
    }));
    let job = fx
        .into_iter()
        .find_map(|e| match e {
            model::Effect::PreviewParse(j) => Some(j),
            _ => None,
        })
        .unwrap();
    (v, rt, job)
}

#[test]
fn a_preview_shown_again_or_redrawn_gets_its_scroll_back() {
    let (mut v, _rt, job) = previewed();
    let at = |y: f32| vec![("a.md".to_owned(), y)];
    assert_eq!(v.previews_to_restore(), at(0.0), "shown for the first time");
    assert!(v.previews_to_restore().is_empty(), "nothing changed");
    v.model.update(model::Msg::Preview(PreviewMsg::Scrolled {
        rel: "a.md".into(),
        y: 80.0,
    }));
    assert!(
        v.previews_to_restore().is_empty(),
        "a scroll is not a redraw"
    );
    v.model.update(model::Msg::Preview(PreviewMsg::Parsed {
        rel: "a.md".into(),
        version: job.version,
        doc: Some(Arc::new(job.run())),
    }));
    assert_eq!(v.previews_to_restore(), at(80.0), "a newer parse");
    let source = PreviewMsg::Source {
        rel: "a.md".into(),
        group: 0,
        split: false,
    };
    v.model.update(model::Msg::Preview(source));
    assert!(v.previews_to_restore().is_empty());
    let open = PreviewMsg::Open {
        rel: "a.md".into(),
        group: 0,
        split: false,
    };
    v.model.update(model::Msg::Preview(open));
    assert_eq!(v.previews_to_restore(), at(80.0));
}

#[test]
fn the_pool_parses_and_checks_links_against_the_work_tree() {
    use super::super::tests::{pump, real_view};
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = real_view(dir.path());
    std::fs::create_dir_all(dir.path().join("repo/docs")).unwrap();
    crate::testing::put(dir.path().join("repo/docs/guide.md"), "# G\n");
    let check = |target: &str| model::Effect::PreviewCheck {
        rel: "README.md".into(),
        target: target.into(),
    };
    let checked = |seen: &[Msg]| {
        seen.iter()
            .find_map(|m| match m {
                Msg::Model(model::Msg::Preview(PreviewMsg::Checked { target, file, .. })) => {
                    Some((target.clone(), *file))
                }
                _ => None,
            })
            .unwrap()
    };
    let seen = pump(&mut v, |v| v.effect(check("docs/guide.md")));
    assert_eq!(checked(&seen), ("docs/guide.md".into(), true));
    let seen = pump(&mut v, |v| v.effect(check("docs")));
    assert_eq!(
        checked(&seen),
        ("docs".into(), false),
        "a folder is not a file"
    );
    let seen = pump(&mut v, |v| v.effect(check("gone.md")));
    assert_eq!(checked(&seen), ("gone.md".into(), false));
    let (_, _rt2, job) = previewed();
    let version = job.version;
    let seen = pump(&mut v, |v| v.effect(model::Effect::PreviewParse(job)));
    assert!(seen.iter().any(|m| matches!(m,
        Msg::Model(model::Msg::Preview(PreviewMsg::Parsed { version: got, doc: Some(_), .. }))
            if *got == version)));
}

fn messages(preview: bool, click: &str) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(toggle(L, "a.md", 3, preview));
    ui.click(click).unwrap();
    ui.into_messages().collect()
}

#[test]
fn the_control_marks_preview_active_on_the_preview_and_source_on_the_file() {
    assert!(messages(true, "Preview").is_empty());
    assert!(matches!(
        &messages(true, "Source")[..],
        [Msg::Model(model::Msg::Preview(PreviewMsg::Source {
            group: 3,
            split: false,
            ..
        }))]
    ));
    assert!(messages(false, "Source").is_empty());
    assert!(matches!(
        &messages(false, "Preview")[..],
        [Msg::Model(model::Msg::Preview(PreviewMsg::Open {
            group: 3,
            split: false,
            ..
        }))]
    ));
}

#[test]
fn the_tooltips_name_the_chord_and_the_alt_click() {
    let chord = crate::keymap::keys("Ctrl+Shift+V");
    let click = crate::keymap::keys("Alt+click to split");
    for tip in [&*PREVIEW_TIP, &*SOURCE_TIP] {
        assert!(tip.contains(&chord) && tip.contains(&click), "{tip}");
    }
    assert!(PREVIEW_TIP.starts_with("Preview") && SOURCE_TIP.starts_with("Source"));
}

#[test]
fn the_preview_tab_floats_the_control_over_its_body() {
    let (v, _rt, job) = previewed();
    let mut v = v;
    v.model.update(model::Msg::Preview(PreviewMsg::Parsed {
        rel: "a.md".into(),
        version: job.version,
        doc: Some(Arc::new(job.run())),
    }));
    let mut ui = crate::testing::simulator(v.preview_tab(L, 0, "a.md"));
    assert!(ui.find("Preview").is_ok() && ui.find("Source").is_ok());
    assert!(ui.find("rendering…").is_err(), "the document is drawn");
}

#[test]
fn the_file_tab_floats_the_control_and_the_breadcrumb_has_no_eye() {
    let (v, _rt, _job) = previewed();
    let mut v = v;
    v.model.update(model::Msg::Preview(PreviewMsg::Source {
        rel: "a.md".into(),
        group: 0,
        split: false,
    }));
    let mut ui = crate::testing::simulator(v.file_pane(L, 0, "a.md", false));
    assert!(ui.find("Preview").is_ok() && ui.find("Source").is_ok());
    assert!(ui.find("◉").is_err(), "the eye button is gone");
    ui.click("Preview").unwrap();
    assert!(matches!(
        &ui.into_messages().collect::<Vec<_>>()[..],
        [Msg::Model(model::Msg::Preview(PreviewMsg::Open { .. }))]
    ));
}

#[test]
fn rules_tables_code_and_quotes_are_drawn() {
    let doc = parse_markdown(
        "# Head\n\n> said\n\n```rust\nlet x = 1;\n```\n\n---\n\n| K | V |\n|---|---|\n| a | b |\n",
    );
    let mut ui = crate::testing::simulator(document(L, "docs/a.md", &doc));
    assert!(ui.snapshot(&L.iced_theme()).is_ok());
}

#[test]
fn a_scrolled_preview_reports_its_offset_by_path() {
    let (mut v, _rt, job) = previewed();
    let long = parse_markdown(&"paragraph\n\n".repeat(200));
    v.model.update(model::Msg::Preview(PreviewMsg::Parsed {
        rel: "a.md".into(),
        version: job.version,
        doc: Some(Arc::new(long)),
    }));
    let size = iced::Size::new(800.0, 400.0);
    let seen = crate::testing::scroll(
        v.preview_tab(L, 0, "a.md"),
        size,
        iced::Point::new(400.0, 200.0),
    );
    assert!(
        seen.iter().any(|m| matches!(
            m,
            Msg::Model(model::Msg::Preview(PreviewMsg::Scrolled { rel, .. })) if rel == "a.md"
        )),
        "{seen:?}"
    );
}

#[test]
fn previews_in_two_groups_come_back_in_path_order() {
    let (mut v, _rt, _job) = previewed();
    let m = Arc::new(crate::testing::editor_model("b.md", "# B\n"));
    v.model.update(model::Msg::OpenAt("b.md".into(), 1));
    v.model.update(model::Msg::DocLoaded("b.md".into(), Ok(m)));
    v.model.update(model::Msg::Preview(PreviewMsg::Open {
        rel: "b.md".into(),
        group: 0,
        split: true,
    }));
    v.model
        .update(model::Msg::FocusTab(crate::tabs::Tab::Preview(
            "a.md".into(),
        )));
    let back = v.previews_to_restore();
    let names: Vec<&str> = back.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(names, ["a.md", "b.md"], "{back:?}");
}
