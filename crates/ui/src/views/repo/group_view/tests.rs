use std::fmt::Write as _;

use super::*;
use crate::icons::ui::Ui;
use crate::testing::simulator;
use crate::views::repo::diff::DiffKey;
use crate::views::repo::model::fixtures::{at, land, loaded};
use crate::views::repo::model::{Effect, Msg as M, PdfDoc, Section};
use crate::views::repo::tests::{
    click_main, main, open_doc, pump, view_with_model as view_with, wheel,
};
use crate::views::repo::*;

#[test]
fn a_diff_tab_waits_names_a_vanished_change_and_a_background_one_asks_for_a_press() {
    let (v, _rt) = view_with(loaded());
    let waiting = DiffKey::Commit("0123456789abcdef".into());
    let mut ui = simulator(v.diff_tab(Look::DEFAULT, &waiting));
    assert!(ui.find("reading diff…").is_ok());
    let gone = DiffKey::Path {
        section: Section::Unstaged,
        path: "src/gone.rs".into(),
    };
    let mut ui = simulator(v.diff_tab(Look::DEFAULT, &gone));
    assert!(ui.find("no longer changed in this snapshot").is_ok());
    let (mut v, _rt) = view_with(loaded());
    v.model.tabs.open(Tab::Diff(waiting));
    v.model.tabs.act(crate::tabs::SplitAct::Split(
        mono_core::layout::splits::Axis::Row,
    ));
    let right = v.model.tabs.focus_group();
    v.model.tabs.act(crate::tabs::SplitAct::Focus(
        mono_core::layout::splits::Dir::Left,
    ));
    assert_ne!(v.model.tabs.focus_group(), right);
    let behind = right;
    let backdrop = empty::Backdrop::PLAIN;
    let mut ui = simulator(v.group_view(Look::DEFAULT, behind, false, &backdrop));
    assert!(ui.find("press the tab to show this diff").is_ok());
}

#[test]
fn a_file_that_failed_to_open_shows_its_card_in_the_tab() {
    let (mut v, _rt) = view_with(loaded());
    v.model.tabs.open(Tab::File("a.rs".into()));
    v.model.editors.docs.insert(
        "a.rs".into(),
        model::Doc::Failed(ErrorCard::plain("Cannot open a.rs", "acme: no access")),
    );
    let mut ui = simulator(main(&v));
    assert!(ui.find("Cannot open a.rs").is_ok());
    assert!(ui.find("acme: no access").is_ok());
}

#[test]
fn a_file_that_would_not_survive_a_save_says_it_is_read_only() {
    let (mut v, _rt) = view_with(loaded());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    crate::testing::put(&path, b"\xEF\xBB\xBFa\xFF");
    let lossy = mono_core::editor::EditorModel::load(&path, "a.txt").unwrap();
    v.model.tabs.open(Tab::File("a.txt".into()));
    let doc = model::Doc::Open(Box::new(lossy));
    v.model.editors.docs.insert("a.txt".into(), doc);
    let mut ui = simulator(main(&v));
    assert!(ui.find("read-only: not valid in its encoding").is_ok());
}

#[test]
fn a_file_pane_draws_its_chrome_and_its_editor_sends_input() {
    let (mut v, _rt) = view_with(loaded());
    open_doc(&mut v, "a.txt", "bus x bus\n");
    let _ = v.apply(model::Msg::Bar {
        group: 0,
        act: model::BarAct::Open(model::BarKind::Find),
    });
    let fx = v.model.update(model::Msg::Bar {
        group: 0,
        act: model::BarAct::Query("bus".into()),
    });
    for e in fx {
        if let Effect::Find(group, rel, job) = e {
            let found = Arc::new(job.run());
            v.model.update(model::Msg::Found { group, rel, found });
        }
    }
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(900.0, 400.0),
        main(&v),
    );
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    assert!(ui.find("2 matches").is_ok() && ui.find("a.txt").is_ok());
    ui.point_at(iced::Point::new(200.0, 200.0));
    ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    ui.typewrite("z");
    let edits = ui
        .into_messages()
        .filter(|m| matches!(m, Msg::Model(model::Msg::Edit { .. })))
        .count();
    assert!(edits >= 2, "{edits}");
    let _ = v.apply(model::Msg::Edit {
        group: 0,
        rel: "a.txt".into(),
        input: model::EditorInput {
            input: model::Input::Command(mono_core::editor::Command::Type("q".into())),
            rows: 10,
            cols: 40,
        },
    });
    let _ = v.apply(model::Msg::CloseTab(Tab::File("a.txt".into())));
    let mut ui = crate::testing::simulator(v.ask_view(Look::DEFAULT).unwrap());
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    ui.click("Cancel").unwrap();
    for m in ui.into_messages() {
        let _ = v.update(m);
    }
    assert!(v.model.ask.is_none());
    let _ = v.apply(model::Msg::Segment(model::Segment::Indent));
    let mut ui = crate::testing::simulator(v.menu_view(Look::DEFAULT).unwrap());
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    ui.click("Tabs").unwrap();
    for m in ui.into_messages() {
        let _ = v.update(m);
    }
    assert_eq!(
        v.model.editors.model("a.txt").unwrap().indent(),
        mono_core::editor::text::Indent::Tabs
    );
}

#[test]
fn a_press_on_the_minimap_scrolls_the_editor_beside_it() {
    let mut long = String::new();
    for i in 0..400 {
        let _ = writeln!(long, "line {i}");
    }
    let (mut v, _rt) = view_with(loaded());
    open_doc(&mut v, "long.txt", &long);
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(900.0, 400.0),
        main(&v),
    );
    ui.point_at(iced::Point::new(880.0, 300.0));
    let press = iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left));
    let _ = ui.simulate([press]);
    let scrolls = ui
        .into_messages()
        .filter(|m| {
            matches!(
                m,
                Msg::Model(model::Msg::Edit {
                    input: model::EditorInput {
                        input: model::Input::Scroll { .. } | model::Input::ScrollRows { .. },
                        ..
                    },
                    ..
                })
            )
        })
        .count();
    assert_eq!(scrolls, 1, "the minimap scrolled the editor");
}

#[test]
fn a_file_with_mixed_line_endings_says_so() {
    let (mut v, _rt) = view_with(loaded());
    open_doc(&mut v, "m.txt", "a\r\nb\r\nc\n");
    let right = iced::widget::Row::with_children(v.status_right(Look::DEFAULT));
    let mut ui = crate::testing::simulator(right);
    assert!(ui.find("Mixed").is_ok());
    assert!(v.menu_view(Look::DEFAULT).is_none() && v.ask_view(Look::DEFAULT).is_none());
}

#[test]
fn a_background_is_drawn_behind_the_empty_state_and_only_there() {
    let mut m = RepoModel::default();
    m.update(model::Msg::Opened {
        snapshot: at(1),
        policy: None,
        watch_error: None,
    });
    let (v, _rt) = view_with(m);
    let hint = empty::WORDMARK;
    let pix = Arc::new(crate::widgets::pixmap::Pixmap::glyph(
        &crate::glyphs::folder(),
        theme::TEXT_MUTED,
    ));
    let group = v.model.tabs.focus_group();
    let picture = empty::Backdrop {
        picture: Some(&pix),
        ..empty::Backdrop::PLAIN
    };
    let mut ui = simulator(v.group_view(Look::DEFAULT, group, true, &picture));
    assert!(ui.find(hint).is_ok(), "the hint stays readable on it");
    assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
    assert!(
        simulator(v.group_view(Look::DEFAULT, group, true, &empty::Backdrop::PLAIN))
            .find(hint)
            .is_ok()
    );
}

fn drawn() -> Arc<crate::pdf::Page> {
    Arc::new(crate::pdf::Page {
        w: 2,
        h: 2,
        rgba: [220, 20, 20, 255].repeat(4),
    })
}

fn a4(n: usize) -> Vec<crate::pdf::Size> {
    vec![crate::pdf::Size { w: 595.0, h: 842.0 }; n]
}

fn open_of(v: &RepoView) -> &model::PdfOpen {
    match v.model.editors.pdfs.get("doc.pdf") {
        Some(PdfDoc::Open(o)) => o,
        other => panic!("not open: {other:?}"),
    }
}

fn open_pdf(v: &mut RepoView, n: usize) {
    v.model.update(M::OpenAt("doc.pdf".into(), 1));
    let b = mono_core::editor::load::Binary {
        size: 1024,
        kind: mono_core::editor::text::BinaryKind::Pdf,
    };
    v.model.update(M::DocBinary("doc.pdf".into(), b));
    v.model.update(M::PdfOpened("doc.pdf".into(), Ok(a4(n))));
}

#[test]
fn a_pdf_tab_shows_the_page_in_view_and_the_zoom() {
    let (mut v, _rt) = view_with(loaded());
    v.model.update(M::OpenAt("doc.pdf".into(), 1));
    let b = mono_core::editor::load::Binary {
        size: 1024,
        kind: mono_core::editor::text::BinaryKind::Pdf,
    };
    v.model.update(M::DocBinary("doc.pdf".into(), b));
    {
        let mut ui = crate::testing::simulator(main(&v));
        assert!(ui.find("reading the document…").is_ok());
    }
    v.model.update(M::PdfOpened("doc.pdf".into(), Ok(a4(3))));
    {
        let mut ui = crate::testing::simulator(main(&v));
        assert!(ui.find("Page 1 of 3").is_ok());
        assert!(ui.find("100%").is_ok());
        assert!(ui.find(FIT).is_ok());
    }
    v.model.update(M::PdfWanted {
        rel: "doc.pdf".into(),
        width: 500.0,
        offset: 0.0,
        height: 800.0,
    });
    let scale = match v.model.editors.pdfs.get("doc.pdf") {
        Some(PdfDoc::Open(o)) => o.scale(0),
        other => panic!("not open: {other:?}"),
    };
    land(
        &mut v.model,
        M::PdfDrawn("doc.pdf".into(), 0, scale, Ok(drawn())),
    );
    let mut ui = crate::testing::simulator(main(&v));
    assert!(ui.find("Page 1 of 3").is_ok());
}

#[test]
fn the_zoom_controls_ask_the_model_and_stop_at_the_bounds() {
    let (mut v, _rt) = view_with(loaded());
    open_pdf(&mut v, 2);
    let got = click_main(&v, &crate::testing::ph(Ui::Plus));
    assert!(
        matches!(&got[..], [M::PdfZoom(rel, 1)] if rel == "doc.pdf"),
        "{got:?}"
    );
    let out = click_main(&v, &crate::testing::ph(Ui::Minus));
    assert!(matches!(&out[..], [M::PdfZoom(_, -1)]), "{out:?}");
    for _ in 0..20 {
        v.model.update(M::PdfZoom("doc.pdf".into(), 1));
    }
    {
        let mut ui = crate::testing::simulator(main(&v));
        assert!(ui.find(zoom_label(model::MAX_ZOOM).as_str()).is_ok());
    }
    let at_max = click_main(&v, &crate::testing::ph(Ui::Plus));
    assert!(
        !at_max.iter().any(|m| matches!(m, M::PdfZoom(..))),
        "the way in at the largest zoom: {at_max:?}"
    );
    assert_eq!(zoom_label(1.0), "100%");
}

#[test]
fn the_pane_draws_the_pages_it_has_and_keeps_room_for_the_rest() {
    let (mut v, _rt) = view_with(loaded());
    open_pdf(&mut v, 4);
    let fx = v.sync_sources();
    drop(fx);
    v.model.update(M::PdfWanted {
        rel: "doc.pdf".into(),
        width: 500.0,
        offset: 0.0,
        height: 800.0,
    });
    let open = match v.model.editors.pdfs.get("doc.pdf") {
        Some(PdfDoc::Open(o)) => o,
        other => panic!("not open: {other:?}"),
    };
    let (scale, heights) = (open.scale(0), open.heights());
    assert_eq!(heights.len(), 4);
    land(
        &mut v.model,
        M::PdfDrawn("doc.pdf".into(), 0, scale, Ok(drawn())),
    );
    let open = open_of(&v);
    assert!(open.drawn.contains_key(&0) && !open.drawn.contains_key(&3));
    assert!((open.heights()[0] - open.heights()[3]).abs() < 1e-3);
    assert_eq!(open.heights(), heights, "the rows did not move");
    let mut shown = crate::testing::simulator(main(&v));
    assert!(shown.find("Page 1 of 4").is_ok());
    drop(shown);
    let seen = wheel(|| v.pdf_pane(Look::DEFAULT, "doc.pdf", open_of(&v)));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Scrolled(List::Pdf, _))),
        "{seen:?}"
    );
    let far = crate::widgets::virtual_list::Port {
        offset: 2000.0,
        height: 800.0,
        width: 524.0,
        content: 4000.0,
    };
    let _ = v.update(Msg::Scrolled(List::Pdf, far));
    let open = open_of(&v);
    assert!(
        (2..4).all(|ix| open.asked.contains(&ix) || open.drawn.contains_key(&ix)),
        "the pages in view are drawn: asked {:?}",
        open.asked
    );
    land(
        &mut v.model,
        M::PdfDrawn("doc.pdf".into(), 1, scale, Err("page 2 is damaged".into())),
    );
    let mut ui = crate::testing::simulator(main(&v));
    assert!(ui.find("page 2 is damaged").is_ok());
}

#[test]
fn closing_the_tab_tells_the_pool_which_documents_it_may_let_go() {
    let (mut v, _rt) = view_with(loaded());
    open_pdf(&mut v, 2);
    let seen = super::tests::pump(&mut v, |v| {
        v.apply(M::CloseTab(crate::tabs::Tab::File("doc.pdf".into())))
    });
    assert!(v.model.editors.pdfs.is_empty(), "{seen:?}");
    let kept = super::tests::pump(&mut v, |v| v.update(Msg::PdfsKept(Some(0))));
    assert!(kept.is_empty(), "{kept:?}");
}

#[test]
fn a_pdf_that_cannot_be_read_says_why_and_another_binary_keeps_its_notice() {
    let (mut v, _rt) = view_with(loaded());
    open_pdf(&mut v, 1);
    v.model
        .update(M::PdfOpened("doc.pdf".into(), Err("damaged PDF".into())));
    assert!(matches!(
        v.model.editors.pdfs.get("doc.pdf"),
        Some(PdfDoc::Failed(_))
    ));
    let mut ui = crate::testing::simulator(main(&v));
    assert!(ui.find("doc.pdf: damaged PDF").is_ok());
    drop(ui);
    let (mut v, _rt) = view_with(loaded());
    v.model.update(M::OpenAt("a.bin".into(), 1));
    let b = mono_core::editor::load::Binary {
        size: 2048,
        kind: mono_core::editor::text::BinaryKind::Elf,
    };
    v.model.update(M::DocBinary("a.bin".into(), b));
    let mut ui = crate::testing::simulator(main(&v));
    let notice = "a.bin: ELF executable, 2.0 KiB: not shown as text";
    assert!(ui.find(notice).is_ok(), "the notice is kept");
}

#[test]
fn the_projects_face_reaches_its_tabs_and_its_session_rows() {
    use crate::kit::avatar::{Animal, Face, State};
    let (mut v, _rt) = view_with(loaded());
    let _ = v.session_page.model.start_agent("claude", false);
    let face = Face {
        animal: Animal::Rat,
        plate: Some(theme::LANES[2]),
    };
    v.set_face(face);
    assert_eq!(v.session_page.model.face, face, "the tabs wear it");
    v.refresh_rows();
    let live: Vec<_> = v.model.sessions.iter().collect();
    assert!(!live.is_empty(), "the started tab is a row");
    assert!(live.iter().all(|r| r.face == face), "{live:?}");
    assert!(live.iter().all(|r| r.avatar == State::Working));
    v.set_face(face);
    assert_eq!(v.session_page.model.face, face);
}
