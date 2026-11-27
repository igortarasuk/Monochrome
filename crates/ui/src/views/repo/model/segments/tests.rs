use std::sync::Arc;

use super::super::fixtures::{kinds, loaded};
use super::super::{Doc, Msg};
use super::*;
use crate::widgets::menu::Key as MenuKey;

fn with_file(rel: &str, body: &str) -> RepoModel {
    let mut m = loaded();
    m.update(Msg::OpenAt(rel.into(), 1));
    m.update(Msg::DocLoaded(
        rel.into(),
        Ok(Arc::new(crate::testing::editor_model(rel, body))),
    ));
    m
}

fn doc<'a>(m: &'a RepoModel, rel: &str) -> &'a EditorModel {
    m.editors.model(rel).unwrap()
}

#[test]
fn the_segments_say_language_line_ending_encoding_indent_and_position() {
    let mut m = with_file("src/a.rs", "fn a() {\n\tx;\n}\n");
    let texts = |m: &RepoModel| -> Vec<String> {
        segments(doc(m, "src/a.rs"))
            .into_iter()
            .map(|(_, t)| t)
            .collect()
    };
    assert_eq!(texts(&m), ["Rust", "LF", "UTF-8", "Tabs", "Ln 1, Col 1"]);
    if let Some(Doc::Open(d)) = m.editors.docs.get_mut("src/a.rs") {
        d.select_range(9..11);
    }
    assert_eq!(texts(&m)[4], "Ln 2, Col 3 (2 selected)");
    let plain = with_file("notes", "a\r\nb\r\n");
    let t: Vec<String> = segments(doc(&plain, "notes"))
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    assert_eq!(
        t,
        ["Plain Text", "CRLF", "UTF-8", "Spaces: 4", "Ln 1, Col 1"]
    );
}

#[test]
fn each_picker_lists_its_choices_and_marks_the_current_one() {
    let m = with_file("a.py", "x = 1\n");
    let d = doc(&m, "a.py");
    let current = |seg| -> Vec<String> {
        choices(seg, d)
            .into_iter()
            .filter(|(_, _, on)| *on)
            .map(|(l, _, _)| l)
            .collect()
    };
    assert_eq!(current(Segment::Indent), ["Spaces: 4"]);
    assert_eq!(current(Segment::LineEnding), ["LF"]);
    assert_eq!(current(Segment::Encoding), ["Save with UTF-8"]);
    assert_eq!(current(Segment::Language), ["Python"]);
    assert_eq!(choices(Segment::Indent, d).len(), 4);
    assert_eq!(choices(Segment::Language, d).len(), 1 + Lang::ALL.len());
    assert_eq!(
        choices(Segment::Encoding, d).len(),
        2,
        "UTF-8 needs no third"
    );
    assert!(choices(Segment::Position, d).is_empty());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.txt");
    crate::testing::put(&path, b"\xF0\xFF\xE4\xEE\xEA\n");
    let legacy = EditorModel::load(&path, "c.txt").unwrap();
    let enc = choices(Segment::Encoding, &legacy);
    assert_eq!(enc.len(), 3);
    assert_eq!(enc[2].0, "Save with windows-1251 (as opened)");
    assert!(enc[2].2);
}

#[test]
fn a_press_opens_the_picker_and_the_position_opens_go_to() {
    let mut m = with_file("a.txt", "a\n");
    assert!(m.update(Msg::Segment(Segment::Indent)).is_empty());
    assert_eq!(m.menu.as_ref().map(|x| x.seg), Some(Segment::Indent));
    m.update(Msg::Segment(Segment::Indent));
    assert_eq!(
        m.menu.as_ref().map(|x| x.seg),
        None,
        "a second press closes it"
    );
    m.update(Msg::Segment(Segment::Encoding));
    let fx = m.update(Msg::Segment(Segment::Position));
    assert_eq!(kinds(&fx), ["focus"]);
    assert_eq!(m.menu.as_ref().map(|x| x.seg), None);
    assert_eq!(m.editors.bars[&0].kind, super::super::BarKind::GoTo);
    m.update(Msg::Segment(Segment::LineEnding));
    m.update(Msg::Escape);
    assert_eq!(m.menu.as_ref().map(|x| x.seg), None);
    let mut d = loaded();
    assert!(d.focused_file().is_none());
    assert!(d.update(Msg::Segment(Segment::Indent)).is_empty());
    assert_eq!(d.menu.as_ref().map(|x| x.seg), None);
    assert!(
        d.update(Msg::Pick(Choice::LineEnding { crlf: true }))
            .is_empty()
    );
}

#[test]
fn a_choice_applies_to_the_focused_file() {
    let mut m = with_file("a.txt", "a\n");
    m.update(Msg::Segment(Segment::Indent));
    m.update(Msg::Pick(Choice::Indent(Indent::Tabs)));
    assert_eq!(m.menu.as_ref().map(|x| x.seg), None);
    assert_eq!(doc(&m, "a.txt").indent(), Indent::Tabs);
    m.update(Msg::Segment(Segment::LineEnding));
    m.update(Msg::Pick(Choice::LineEnding { crlf: true }));
    assert_eq!(doc(&m, "a.txt").line_ending_name(), "CRLF");
    assert!(doc(&m, "a.txt").is_dirty(), "a save would change the file");
    m.update(Msg::Segment(Segment::Encoding));
    m.update(Msg::Pick(Choice::Encoding(SaveEncoding::Utf8Bom)));
    assert_eq!(doc(&m, "a.txt").encoding_name(), "UTF-8 BOM");
    m.update(Msg::Segment(Segment::Language));
    let fx = m.update(Msg::Pick(Choice::Language(Some(Lang::Python))));
    assert_eq!(kinds(&fx), ["parse"], "highlighted in the picked language");
    assert_eq!(doc(&m, "a.txt").lang(), Some(Lang::Python));
    assert_eq!(lang_name(None), "Plain Text");
}

#[test]
fn a_read_only_file_refuses_a_line_ending_with_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.txt");
    crate::testing::put(&path, b"\xEF\xBB\xBFa\xFF");
    let mut m = loaded();
    m.update(Msg::OpenAt("x.txt".into(), 1));
    m.update(Msg::DocLoaded(
        "x.txt".into(),
        Ok(Arc::new(EditorModel::load(&path, "x.txt").unwrap())),
    ));
    m.update(Msg::Segment(Segment::LineEnding));
    let before = m.errors.len();
    m.update(Msg::Pick(Choice::LineEnding { crlf: true }));
    assert_eq!(m.errors.len(), before + 1);
    assert_eq!(m.errors.last().unwrap().title, "Not changed");
}

#[test]
fn a_choice_applies_to_the_file_the_picker_was_opened_for() {
    let mut m = with_file("a.txt", "a\n");
    m.update(Msg::Segment(Segment::LineEnding));
    m.update(Msg::OpenAt("b.txt".into(), 1));
    m.update(Msg::DocLoaded(
        "b.txt".into(),
        Ok(Arc::new(crate::testing::editor_model("b.txt", "b\n"))),
    ));
    m.update(Msg::Pick(Choice::LineEnding { crlf: true }));
    assert_eq!(doc(&m, "a.txt").line_ending_name(), "CRLF");
    assert_eq!(doc(&m, "b.txt").line_ending_name(), "LF");
    assert!(
        m.update(Msg::Pick(Choice::LineEnding { crlf: true }))
            .is_empty(),
        "closed"
    );
}

#[test]
fn the_open_picker_moves_with_the_arrows_picks_with_enter_and_closes_with_esc() {
    let mut m = with_file("a.py", "x = 1\n");
    let key = |m: &mut RepoModel, k| m.update(Msg::MenuKey(k));
    assert!(key(&mut m, MenuKey::Down).is_empty());
    m.update(Msg::Segment(Segment::Indent));
    assert!(m.menu_nav.path().is_empty());
    key(&mut m, MenuKey::Down);
    assert_eq!(m.menu_nav.path(), [0], "the first choice, Spaces: 2");
    m.update(Msg::MenuHover(vec![3]));
    assert_eq!(m.menu_nav.path(), [3]);
    key(&mut m, MenuKey::Enter);
    assert!(m.menu.is_none() && m.menu_nav.path().is_empty());
    assert_eq!(doc(&m, "a.py").indent(), Indent::Tabs);
    m.update(Msg::Segment(Segment::Indent));
    key(&mut m, MenuKey::Down);
    key(&mut m, MenuKey::Esc);
    assert!(m.menu.is_none(), "Esc closes the picker");
    assert!(m.menu_nav.path().is_empty());
    m.update(Msg::Segment(Segment::Indent));
    m.menu = Some(Menu {
        seg: Segment::Indent,
        group: 0,
        rel: "gone.py".into(),
        at: None,
    });
    assert!(key(&mut m, MenuKey::Down).is_empty());
    m.menu = Some(Menu {
        seg: Segment::Indent,
        group: 0,
        rel: "a.py".into(),
        at: None,
    });
    key(&mut m, MenuKey::Down);
    m.update(Msg::Escape);
    assert!(m.menu.is_none() && m.menu_nav.path().is_empty());
}

fn press(rel: &str) -> Msg {
    Msg::SymbolMenu {
        group: 0,
        rel: rel.into(),
        part: 0,
        at: iced::Point::new(40.0, 30.0),
    }
}

fn items(m: &RepoModel, rel: &str) -> Vec<(String, Choice, bool)> {
    let seg = m.menu.as_ref().expect("an open menu").seg;
    choices(seg, doc(m, rel))
}

fn parse(m: &mut RepoModel, rel: &str) {
    if let Some(Doc::Open(d)) = m.editors.docs.get_mut(rel) {
        d.job_lost();
        if let Some(job) = d.parse_job(0..50) {
            d.parsed(job.run());
        }
    }
}

#[test]
fn a_symbol_press_lists_its_siblings_and_a_pick_jumps_there() {
    let src = "fn a() {}\nfn b() {}\nfn c() {}\n";
    let mut m = with_file("a.rs", src);
    let s = doc(&m, "a.rs").symbols().expect("the path at the cursor");
    assert_eq!(s.path[0].name, "a");
    assert!(m.update(press("a.rs")).is_empty());
    let menu = m.menu.clone().expect("the siblings' menu");
    assert_eq!(menu.at, Some(iced::Point::new(40.0, 30.0)));
    let items = items(&m, "a.rs");
    let labels: Vec<(&str, bool)> = items.iter().map(|(l, _, on)| (l.as_str(), *on)).collect();
    assert_eq!(labels, [("a", true), ("b", false), ("c", false)]);
    let jump = items[2].1;
    let Choice::Jump { pos, .. } = jump else {
        panic!("{items:?}")
    };
    m.update(Msg::Pick(jump));
    assert_eq!(doc(&m, "a.rs").doc().selection().head, pos);
    assert!(m.menu.is_none());
    parse(&mut m, "a.rs");
    m.update(press("a.rs"));
    m.update(press("a.rs"));
    assert!(m.menu.is_none(), "a second press closes it");
}

#[test]
fn a_jump_drawn_before_an_edit_is_refused_with_a_notice() {
    let mut m = with_file("a.rs", "fn a() {}\nfn b() {}\n");
    m.update(press("a.rs"));
    let jump = items(&m, "a.rs")[1].1;
    if let Some(Doc::Open(d)) = m.editors.docs.get_mut("a.rs") {
        d.command(mono_core::editor::Command::Type("x".into()));
    }
    let head = doc(&m, "a.rs").doc().selection().head;
    m.update(Msg::Pick(jump));
    assert_eq!(doc(&m, "a.rs").doc().selection().head, head, "not moved");
    assert_eq!(m.notice(), Some(STALE_JUMP));
}

#[test]
fn symbols_moving_forward_under_an_open_menu_close_it() {
    let src = "fn a() {}\nfn b() {}\n";
    let mut m = with_file("a.rs", src);
    m.update(press("a.rs"));
    let jump = items(&m, "a.rs")[1].1;
    if let Some(Doc::Open(d)) = m.editors.docs.get_mut("a.rs") {
        d.command(mono_core::editor::Command::Type("x".into()));
    }
    parse(&mut m, "a.rs");
    m.update(Msg::Segment(Segment::Indent));
    m.update(Msg::Segment(Segment::Indent));
    assert!(m.menu.is_none(), "the old path's menu is gone");
    let head = doc(&m, "a.rs").doc().selection().head;
    m.update(Msg::Pick(jump));
    assert_eq!(doc(&m, "a.rs").doc().selection().head, head);
    m.update(press("a.rs"));
    assert!(m.menu.is_some());
    let b = src.find("b()").unwrap() + 1;
    if let Some(Doc::Open(d)) = m.editors.docs.get_mut("a.rs") {
        d.command(mono_core::editor::Command::Click(b, false));
    }
    parse(&mut m, "a.rs");
    m.update(Msg::MenuHover(vec![0]));
    assert!(m.menu.is_none(), "another part's siblings are never listed");
    let plain = with_file("n.txt", "a\n");
    let seg = Segment::Symbol {
        part: 0,
        version: 0,
        offset: 0,
    };
    assert!(choices(seg, doc(&plain, "n.txt")).is_empty());
}

#[test]
fn symbol_labels_mark_maps_and_lists() {
    use mono_core::syntax::{Symbol, SymbolKind};
    let s = |kind| Symbol {
        name: "k".into(),
        kind,
        start: 0,
    };
    assert_eq!(symbol_label(&s(SymbolKind::Object)), "{} k");
    assert_eq!(symbol_label(&s(SymbolKind::Array)), "[ ] k");
    assert_eq!(symbol_label(&s(SymbolKind::Function)), "k");
}
