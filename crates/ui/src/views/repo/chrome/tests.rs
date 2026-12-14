use std::sync::Arc;

use iced::keyboard::key::Named;

use super::*;
use crate::views::repo::model::fixtures::loaded;
use crate::views::repo::model::{Answer, Effect, RepoModel, Segment};

const L: Look = Look::DEFAULT;

fn sim<M>(el: Element<'_, M>) -> iced_test::Simulator<'_, M> {
    iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(900.0, 400.0),
        el,
    )
}

fn same(a: &[model::Msg], b: &[model::Msg]) {
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
}

fn models(msgs: impl IntoIterator<Item = Msg>) -> Vec<model::Msg> {
    msgs.into_iter()
        .filter_map(|m| match m {
            Msg::Model(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn with_file(rel: &str, body: &str) -> RepoModel {
    let mut m = loaded();
    m.update(model::Msg::OpenAt(rel.into(), 1));
    m.update(model::Msg::DocLoaded(
        rel.into(),
        Ok(Arc::new(crate::testing::editor_model(rel, body))),
    ));
    m
}

fn apply(m: &mut RepoModel, msgs: Vec<model::Msg>) {
    let mut queue: Vec<Effect> = msgs.into_iter().flat_map(|x| m.update(x)).collect();
    for _ in 0..10 {
        let mut next = Vec::new();
        for e in std::mem::take(&mut queue) {
            if let Effect::Find(group, rel, job) = e {
                next.extend(m.update(model::Msg::Found {
                    group,
                    rel,
                    found: Arc::new(job.run()),
                }));
            }
        }
        if next.is_empty() {
            return;
        }
        queue = next;
    }
}

fn bar_of<'a>(m: &'a RepoModel, rel: &str) -> Element<'a, Msg> {
    bar(
        L,
        0,
        rel,
        &m.editors.bars[&0],
        m.editors.model(rel).unwrap(),
    )
}

#[test]
fn crumbs_start_at_the_project_and_give_way_from_the_left() {
    let c = crumbs("Monochrome", "crates/core/src/events.rs");
    assert_eq!(c, ["Monochrome", "crates", "core", "src", "events.rs"]);
    assert_eq!(crumbs("acme", "README.md"), ["acme", "README.md"]);
    let all = parts(c, vec!["impl Bus".into(), "emit".into()], false);
    let files: Vec<bool> = all.iter().map(|p| p.file).collect();
    assert_eq!(files, [false, false, false, false, true, false, false]);
    assert_eq!(all[5].symbol, Some(0));
    assert_eq!(all[6].symbol, Some(1));
    #[allow(clippy::cast_precision_loss, reason = "short labels")]
    let w = |p: &Part| p.text.chars().count() as f32 + if p.file { 2.0 } else { 0.0 };
    let texts = |(cut, ps): (bool, Vec<Part>)| {
        let mut out: Vec<String> = ps.into_iter().map(|p| p.text).collect();
        if cut {
            out.insert(0, "…".into());
        }
        out
    };
    let fit_in = |room: f32| texts(fit(&all, room, 1.0, &w));
    assert_eq!(fit_in(200.0).len(), 7, "all fit");
    assert_eq!(fit_in(30.0), ["…", "events.rs", "impl Bus", "emit"]);
    assert_eq!(fit_in(10.0), ["…", "emit"]);
    let one = parts(vec!["a_very_long_file_name.rs".into()], Vec::new(), false);
    let cut = texts(fit(&one, 8.0, 1.0, &w));
    assert_eq!(cut.len(), 2);
    assert!(
        cut[1].ends_with("rs") && cut[1].chars().count() <= 5,
        "{cut:?}"
    );
    let real = ui_width("Monochrome tests fixtures ui pipeline.yml", 12.0);
    assert!(real > 100.0 && real < 41.0 * 12.0 * 0.6, "{real}");
}

#[test]
fn the_breadcrumb_shows_path_icon_and_symbols_and_no_action_alone() {
    let seti = Look {
        files: mono_core::settings::FileIcons::SetiGrey,
        ..L
    };
    let ps = parts(
        crumbs("Monochrome", "crates/core/src/events.rs"),
        vec!["impl Bus".into(), "emit".into()],
        false,
    );
    let el = breadcrumb(seti, ps.clone(), Icon::Rust, Some("read-only".into()), None);
    let mut ui = sim(el);
    for want in [
        "Monochrome",
        "core",
        "events.rs",
        "impl Bus",
        "emit",
        "read-only",
    ] {
        assert!(ui.find(want).is_ok(), "{want}");
    }
    assert!(ui.find(Icon::Rust.glyph().to_string()).is_ok());
    let caret = Ui::CaretRight.glyph().to_string();
    assert!(ui.find(caret.as_str()).is_ok(), "Phosphor separators");
    assert!(ui.find("Open in editor").is_err(), "no per-file action");
    assert!(ui.into_messages().next().is_none());
    let el = breadcrumb(seti, ps, Icon::Rust, None, Some((3, "a.rs".into())));
    let mut ui = sim(el);
    ui.click("emit").unwrap();
    let msgs = models(ui.into_messages());
    assert!(
        matches!(
            msgs.as_slice(),
            [model::Msg::SymbolMenu { group: 3, rel, part: 1, .. }] if rel == "a.rs"
        ),
        "{msgs:?}"
    );
}

#[test]
fn a_path_part_press_sends_nothing() {
    let ps = parts(crumbs("acme", "src/a.rs"), vec!["main".into()], false);
    let mut ui = sim(breadcrumb(
        L,
        ps,
        Icon::Rust,
        None,
        Some((0, "src/a.rs".into())),
    ));
    ui.click("src").unwrap();
    assert!(ui.into_messages().next().is_none(), "path parts need I/O");
}

#[test]
fn typing_in_the_find_bar_counts_and_enter_steps() {
    let mut m = with_file("a.txt", "bus x bus\n");
    apply(
        &mut m,
        vec![model::Msg::Bar {
            group: 0,
            act: BarAct::Open(BarKind::Find),
        }],
    );
    let mut ui = sim(bar_of(&m, "a.txt"));
    ui.click("Find").unwrap();
    ui.typewrite("b");
    let typed = models(ui.into_messages());
    same(
        &typed,
        &[model::Msg::Bar {
            group: 0,
            act: BarAct::Query("b".into()),
        }],
    );
    apply(
        &mut m,
        vec![model::Msg::Bar {
            group: 0,
            act: BarAct::Query("bus".into()),
        }],
    );
    let mut ui = sim(bar_of(&m, "a.txt"));
    assert!(ui.find("2 matches").is_ok());
    ui.click("bus").unwrap();
    ui.tap_key(Named::Enter);
    let entered = models(ui.into_messages());
    apply(&mut m, entered);
    let mut ui = sim(bar_of(&m, "a.txt"));
    assert!(ui.find("1 of 2").is_ok());
    for (label, want) in [
        ("Aa", BarAct::Case(true)),
        ("W", BarAct::Word(true)),
        ("↑", BarAct::Step { back: true }),
        ("↓", BarAct::Step { back: false }),
        ("×", BarAct::Close),
    ] {
        let mut ui = sim(bar_of(&m, "a.txt"));
        ui.click(label).unwrap();
        same(
            &models(ui.into_messages()),
            &[model::Msg::Bar {
                group: 0,
                act: want,
            }],
        );
    }
}

#[test]
fn the_replace_row_sends_one_and_all() {
    let mut m = with_file("a.txt", "a a\n");
    apply(
        &mut m,
        vec![model::Msg::Bar {
            group: 0,
            act: BarAct::Open(BarKind::Replace),
        }],
    );
    for (label, want) in [
        ("Replace", BarAct::ReplaceOne),
        ("Replace all", BarAct::ReplaceAll),
    ] {
        let mut ui = sim(bar_of(&m, "a.txt"));
        ui.click(label).unwrap();
        same(
            &models(ui.into_messages()),
            &[model::Msg::Bar {
                group: 0,
                act: want,
            }],
        );
    }
    let mut ui = sim(bar_of(&m, "a.txt"));
    ui.click("Replace with").unwrap();
    ui.typewrite("b");
    let typed = models(ui.into_messages());
    assert!(typed.iter().any(|x| matches!(
        x,
        model::Msg::Bar {
            act: BarAct::Replacement(t),
            ..
        } if t == "b"
    )));
}

#[test]
fn go_to_line_typed_and_entered_moves_the_cursor() {
    let mut m = with_file("a.txt", &"x\n".repeat(20));
    apply(
        &mut m,
        vec![model::Msg::Bar {
            group: 0,
            act: BarAct::Open(BarKind::GoTo),
        }],
    );
    let mut ui = sim(bar_of(&m, "a.txt"));
    ui.click("line or line:column").unwrap();
    ui.typewrite("7");
    ui.tap_key(Named::Enter);
    let msgs = models(ui.into_messages());
    same(
        &msgs,
        &[
            model::Msg::Bar {
                group: 0,
                act: BarAct::Line("7".into()),
            },
            model::Msg::Bar {
                group: 0,
                act: BarAct::GoTo,
            },
        ],
    );
    apply(&mut m, msgs);
    let doc = m.editors.model("a.txt").unwrap().doc();
    assert_eq!(doc.line_col(doc.selection().head), (6, 0));
    apply(
        &mut m,
        vec![
            model::Msg::Bar {
                group: 0,
                act: BarAct::Open(BarKind::GoTo),
            },
            model::Msg::Bar {
                group: 0,
                act: BarAct::GoTo,
            },
        ],
    );
    let mut ui = sim(bar_of(&m, "a.txt"));
    assert!(ui.find("a line number, or line:column").is_ok());
}

#[test]
fn the_external_bar_offers_its_answers() {
    assert!(external_bar(L, "a.txt", External::None).is_none());
    for (state, title, buttons) in [
        (
            External::Changed,
            "Changed on disk",
            [
                ("Reload", ExternalAct::Reload),
                ("Keep mine", ExternalAct::Keep),
            ],
        ),
        (
            External::Deleted,
            "Deleted on disk",
            [("Close", ExternalAct::Close), ("Keep", ExternalAct::Keep)],
        ),
    ] {
        for (label, act) in buttons {
            let mut ui = sim(external_bar(L, "a.txt", state).unwrap());
            assert!(ui.find(title).is_ok());
            ui.click(label).unwrap();
            same(
                &models(ui.into_messages()),
                &[model::Msg::External {
                    rel: "a.txt".into(),
                    act,
                }],
            );
        }
    }
}

#[test]
fn the_save_question_sends_each_answer() {
    for (label, want) in [
        ("Save", Answer::Save),
        ("Don't save", Answer::Discard),
        ("Cancel", Answer::Cancel),
    ] {
        let files = vec!["src/a.rs".to_owned()];
        let mut ui = sim(ask(L, &files, false, |a| a));
        assert!(ui.find("Save changes to a.rs?").is_ok());
        ui.click(label).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [want], "{label}");
    }
    let many: Vec<String> = (0..14).map(|i| format!("f{i}.txt")).collect();
    let mut ui = sim(ask(L, &many, true, |a| a));
    assert!(ui.find("Save changes to 14 files?").is_ok());
    assert!(ui.find("f3.txt").is_ok() && ui.find("and 2 more").is_ok());
    assert!(ui.find("saving…").is_ok());
    assert!(ui.click("Save").is_err(), "no buttons while saving");
}

#[test]
fn the_lint_item_shows_both_counts_and_one_press_opens_the_problems() {
    let counts = LintCounts {
        errors: 2,
        warnings: 5,
    };
    let mut ui = sim(lint_item(L, counts).unwrap());
    let xs: Vec<f32> = [
        crate::testing::ph(Ui::XCircle),
        "2".to_owned(),
        crate::testing::ph(Ui::Warning),
        "5".to_owned(),
    ]
    .iter()
    .map(|t| ui.find(t.as_str()).unwrap().bounds().x)
    .collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}");
    ui.click("5").unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(matches!(msgs.as_slice(), [Msg::ShowProblems]), "{msgs:?}");
}

#[test]
fn a_count_above_zero_colours_its_glyph_and_zero_is_left_out() {
    let tones = |errors, warnings| -> Vec<(u32, u32)> {
        lint_parts(Look::DEFAULT, LintCounts { errors, warnings })
            .iter()
            .map(|p| (p.icon_tone, p.label_tone))
            .collect()
    };
    let m = theme::TEXT_MUTED;
    assert_eq!(tones(0, 0), []);
    assert_eq!(tones(1, 0), [(theme::ERROR, m)]);
    assert_eq!(tones(0, 2), [(theme::MODIFIED, m)]);
    assert_eq!(tones(1, 2), [(theme::ERROR, m), (theme::MODIFIED, m)]);
    assert!(lint_item(L, LintCounts::default()).is_none());
}

#[test]
fn a_segment_press_opens_its_picker_and_a_choice_applies() {
    let mut m = with_file("a.txt", "a\n");
    let doc = m.editors.model("a.txt").unwrap();
    let mut ui = sim(iced::widget::Row::with_children(segments(L, doc)).into());
    let xs: Vec<f32> = ["Plain Text", "LF", "UTF-8", "Spaces: 4", "Ln 1, Col 1"]
        .iter()
        .map(|t| ui.find(*t).unwrap().bounds().x)
        .collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "language first: {xs:?}");
    ui.click("LF").unwrap();
    let msgs: Vec<model::Msg> = models(ui.into_messages());
    same(&msgs, &[model::Msg::Segment(Segment::LineEnding)]);
    apply(&mut m, msgs);
    let doc = m.editors.model("a.txt").unwrap();
    let mut ui = sim(menu(
        L,
        model::menu_items(Segment::LineEnding, doc),
        Nav::default(),
        None,
    ));
    assert!(ui.find("•").is_ok(), "the current choice is marked");
    ui.click("CRLF").unwrap();
    let msgs = models(ui.into_messages());
    same(
        &msgs,
        &[model::Msg::Pick(Choice::LineEnding { crlf: true })],
    );
    apply(&mut m, msgs);
    assert_eq!(m.editors.model("a.txt").unwrap().line_ending_name(), "CRLF");
    assert_eq!(m.menu.as_ref().map(|x| x.seg), None);
}

#[test]
fn symbols_of_an_older_text_are_marked_faint_and_paths_never() {
    let ps = parts(crumbs("acme", "a.rs"), vec!["main".into()], true);
    let faint: Vec<bool> = ps.iter().map(|p| p.faint).collect();
    assert_eq!(faint, [false, false, true]);
    assert!(
        parts(crumbs("acme", "a.rs"), vec!["main".into()], false)
            .iter()
            .all(|p| !p.faint)
    );
    let mut ui = sim(breadcrumb(L, ps, Icon::Rust, None, None));
    assert!(ui.find("main").is_ok(), "still drawn, only fainter");
}

#[test]
fn no_parts_and_no_room_fit_as_nothing() {
    let w = |_: &Part| 10.0;
    assert_eq!(fit(&[], -40.0, 1.0, &w), (false, Vec::new()));
    let one = parts(vec!["a.rs".into()], Vec::new(), false);
    let (cut, shown) = fit(&one, -40.0, 1.0, &w);
    assert!(cut && shown.len() == 1, "the file stays, cut");
}

#[test]
fn the_status_bar_shows_progress_only_while_a_file_loads() {
    let m = with_file("a.txt", "a\n");
    assert!(loading_item(L, m.editors.model("a.txt").unwrap()).is_none());
    let body = "line ......
"
    .repeat(160_000);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    crate::testing::put(&path, body);
    let mono_core::editor::Opened::Text { model, rest } =
        EditorModel::open(&path, "b.txt").unwrap()
    else {
        panic!("text");
    };
    assert!(rest.is_some());
    assert!(loading_item(L, &model).is_some());
}
