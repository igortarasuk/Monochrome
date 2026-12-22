use super::*;
use crate::kit::row::row3;
use crate::testing::geometry::{disjoint, first_overlap, inside, row_order};
use crate::views::repo::diff;
use crate::views::repo::model::RepoAction;
use iced::{Rectangle, Size};
use iced_test::selector::{Candidate, Target};

const WINDOW: Size = Size::new(1280.0, 800.0);

const LONG_NAME: &str = "an-exceptionally-long-project-name-for-the-rail";

#[derive(Clone, Copy, Debug)]
struct Cfg {
    ui: f32,
    narrow: bool,
}

const CFGS: [Cfg; 4] = [
    Cfg {
        ui: 13.0,
        narrow: false,
    },
    Cfg {
        ui: 16.0,
        narrow: false,
    },
    Cfg {
        ui: 13.0,
        narrow: true,
    },
    Cfg {
        ui: 16.0,
        narrow: true,
    },
];

fn configure(app: &mut App, cfg: Cfg) {
    let look = Look {
        ui: cfg.ui,
        mono: cfg.ui + 1.0,
        ..app.look
    };
    app.set_look(look);
    let (rail, workspace) = if cfg.narrow {
        (layout::RAIL_MIN, layout::WORKSPACE_MIN)
    } else {
        (layout::PROJECTS_W, layout::WORKSPACE_W)
    };
    app.sides.rail_splitter.restore(rail);
    app.sides.splitter.restore(workspace);
}

#[derive(Clone, Debug)]
struct Seen {
    text: String,
    bounds: Rectangle,
    height: f32,
    shown: Rectangle,
}

struct Frame {
    seen: Vec<Seen>,
    rail: Option<Rectangle>,
    workspace: Option<Rectangle>,
    main: Rectangle,
    status: Rectangle,
    title: Rectangle,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rectangle {
    Rectangle::new(iced::Point::new(x, y), Size::new(w, h))
}

fn main_room(l: Look, main: Rectangle) -> Rectangle {
    let gap = crate::kit::block::GAP;
    let i = crate::kit::block::inset(l);
    rect(
        main.x + gap + i,
        main.y + gap + i,
        main.width - 2.0 * gap - 2.0 * i,
        main.height - 2.0 * gap - 2.0 * i,
    )
}

fn side_room(l: Look, pane: Rectangle) -> Rectangle {
    let gap = crate::kit::block::GAP;
    let i = crate::kit::block::inset(l);
    rect(
        pane.x + gap + i,
        pane.y + gap + i,
        pane.width - gap - 2.0 * i,
        pane.height - 2.0 * gap - 2.0 * i,
    )
}

fn texts(app: &App, size: Size) -> Vec<Seen> {
    texts_after(app, size, |_| ())
}

fn texts_after(
    app: &App,
    size: Size,
    act: impl FnOnce(&mut iced_test::Simulator<'_, Message>),
) -> Vec<Seen> {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, app.view());
    act(&mut ui);
    let mut seen = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content,
            bounds,
            visible_bounds: Some(visible),
            ..
        } = c
            && !content.trim().is_empty()
        {
            seen.push(Seen {
                text: content.to_owned(),
                bounds: rect(bounds.x, visible.y, bounds.width, visible.height),
                height: bounds.height,
                shown: visible,
            });
        }
        None::<Target>
    });
    seen
}

fn frame(app: &App) -> Frame {
    let hair = crate::kit::line::HAIRLINE;
    let gap = crate::kit::block::GAP;
    let seen = texts(app, WINDOW);
    let bar = app.look.status();
    let bar_top = WINDOW.height - bar;
    let top = super::super::titlebar::height(app.look);
    let body_h = bar_top - hair - top;
    let mut x = 0.0;
    let mut rail = None;
    if app.sides.panes.is_open(Pane::Rail) {
        let w = app.sides.rail_splitter.width() + gap;
        rail = Some(rect(0.0, top, w, body_h));
        x = w;
    }
    let mut workspace = None;
    if app.selected().is_some() && app.sides.panes.is_open(Pane::Workspace) {
        let w = app.sides.splitter.width() + gap;
        workspace = Some(rect(x, top, w, body_h));
        x += w;
    }
    let detail = if app.selected().is_some() && app.sides.panes.is_open(Pane::Detail) {
        layout::DETAIL_W + gap
    } else {
        0.0
    };
    let main = rect(x, top, WINDOW.width - x - detail, body_h);
    Frame {
        seen,
        rail,
        workspace,
        main,
        status: rect(0.0, bar_top, WINDOW.width, bar),
        title: rect(0.0, 0.0, WINDOW.width, top),
    }
}

const ACTION_LABELS: [&str; 5] = ["Fetch", "Pull", "Create MR", "Push", "History"];
const CHANGES_TOOLS: [Ui; 4] = [
    Ui::ListBullets,
    Ui::GitDiff,
    Ui::ArrowCounterClockwise,
    Ui::Plus,
];

fn mid_y(r: Rectangle) -> f32 {
    r.y + r.height / 2.0
}

fn mid_x(r: Rectangle) -> f32 {
    r.x + r.width / 2.0
}

impl Frame {
    fn one_control_per_action(&self, what: &str) {
        for label in ACTION_LABELS {
            let n = self.seen.iter().filter(|s| s.text == label).count();
            assert!(n <= 1, "{what}: {label:?} drawn {n} times");
        }
    }

    fn get(&self, text: &str) -> &Seen {
        self.seen
            .iter()
            .find(|s| s.text == text)
            .unwrap_or_else(|| {
                let all: Vec<&str> = self.seen.iter().map(|s| s.text.as_str()).collect();
                panic!("{text:?} is not drawn; drawn: {all:?}")
            })
    }

    fn get_in(&self, text: &str, pane: Rectangle) -> &Seen {
        self.seen
            .iter()
            .find(|s| s.text == text && s.bounds.x >= pane.x && s.bounds.x < pane.x + pane.width)
            .unwrap_or_else(|| panic!("{text:?} is not drawn inside {pane:?}"))
    }

    fn has(&self, text: &str) -> bool {
        self.seen.iter().any(|s| s.text == text)
    }

    fn starting(&self, prefix: &str) -> Vec<&Seen> {
        self.seen
            .iter()
            .filter(|s| s.text.starts_with(prefix))
            .collect()
    }

    fn panes(&self) -> Vec<Rectangle> {
        [
            self.rail,
            self.workspace,
            Some(self.main),
            Some(self.status),
            Some(self.title),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn sane(&self, what: &str) {
        self.one_control_per_action(what);
        let panes = self.panes();
        for s in &self.seen {
            assert!(
                panes.iter().any(|p| inside(s.bounds, *p)),
                "{what}: {:?} at {:?} is outside every pane {panes:?}",
                s.text,
                s.bounds
            );
        }
        overlay_overlaps(&self.seen, what);
    }

    fn above(&self, base: &Frame) -> Vec<Seen> {
        self.seen
            .iter()
            .filter(|s| {
                !base
                    .seen
                    .iter()
                    .any(|b| b.text == s.text && !disjoint(b.bounds, s.bounds))
            })
            .cloned()
            .collect()
    }
}

fn overlay_overlaps(texts: &[Seen], what: &str) {
    let rects: Vec<Rectangle> = texts.iter().map(|s| s.shown).collect();
    if let Some((a, b)) = first_overlap(&rects) {
        panic!(
            "{what}: {:?} {:?} overlaps {:?} {:?}",
            texts[a].text, texts[a].shown, texts[b].text, texts[b].shown
        );
    }
}

fn in_window(texts: &[Seen], what: &str) {
    let window = rect(0.0, 0.0, WINDOW.width, WINDOW.height);
    for s in texts {
        assert!(
            inside(s.bounds, window),
            "{what}: {:?} leaves the window",
            s.text
        );
    }
}

fn overlay_sane(texts: &[Seen], what: &str) {
    in_window(texts, what);
    overlay_overlaps(texts, what);
}

fn loaded_on(tab: WorkspaceTab) -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.workspace = tab;
    (app, rt, ids[0])
}

fn entry(name: &str, dir: bool, ignored: bool) -> DirEntry {
    DirEntry {
        name: name.into(),
        dir,
        ignored,
        lossy: false,
    }
}

fn list(app: &mut App, id: RepoId, dir: &str, entries: Vec<DirEntry>) {
    let m = &mut project(app, id).model;
    let fx = m.update(repo_model::Msg::Listed(
        1,
        0,
        dir.into(),
        Ok(Some(Arc::new(entries))),
    ));
    for e in fx {
        if let repo_model::Effect::LayoutExplorer(input) = e {
            let doc = repo_model::layout(&input);
            m.update(repo_model::Msg::ExplorerLaid(1, Arc::new(doc)));
        }
    }
}

fn root_entries() -> Vec<DirEntry> {
    vec![
        entry("src", true, false),
        entry("target", true, true),
        entry("README.md", false, false),
        entry("a.txt", false, false),
    ]
}

fn explorer() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Explorer);
    list(&mut app, id, "", root_entries());
    let _ = project(&mut app, id).apply(repo_model::Msg::ExpandDir("src".into()));
    list(
        &mut app,
        id,
        "src",
        vec![
            entry("a.rs", false, false),
            entry("lib.rs", false, false),
            entry("main.rs", false, false),
        ],
    );
    (app, rt, id)
}

const RUST: (&str, u32) = ("crates/core/src/events.rs", 30);

fn rust_text() -> String {
    let mut text =
        String::from("use std::sync::Arc;\n\npub struct Bus {\n    names: Vec<Arc<str>>,\n}\n\n");
    text.push_str("impl Bus {\n");
    text.extend((0..8).map(|n| {
        format!(
            "    pub fn emit_{n}(&self, value: u32) -> u32 {{\n        if value > {n} {{\n            return value - {n};\n        }}\n        value\n    }}\n"
        )
    }));
    text.push_str("}\n");
    text
}

fn open_text(app: &mut App, id: RepoId, rel: &str, text: &str, line: u32) {
    let v = project(app, id);
    let _ = v.apply(repo_model::Msg::OpenAt(rel.into(), line));
    let doc = Arc::new(crate::testing::editor_model(rel, text));
    let _ = v.apply(repo_model::Msg::DocLoaded(rel.into(), Ok(doc)));
}

fn each_cfg(
    make: impl Fn() -> (App, tokio::runtime::Runtime, RepoId),
    check: impl Fn(&mut App, RepoId, Cfg),
) {
    for cfg in CFGS {
        let (mut app, _rt, id) = make();
        configure(&mut app, cfg);
        check(&mut app, id, cfg);
    }
}

fn scene(app: &App, cfg: Cfg, name: &str) -> Frame {
    let f = frame(app);
    f.sane(&format!("{name} {cfg:?}"));
    f
}

fn rects(f: &Frame, labels: &[&str]) -> Vec<Rectangle> {
    labels.iter().map(|l| f.get(l).bounds).collect()
}

fn all_inside(f: &Frame, labels: &[&str], pane: Rectangle, what: &str) {
    for l in labels {
        let b = f.get(l).bounds;
        assert!(inside(b, pane), "{what}: {l:?} {b:?} leaves {pane:?}");
    }
}

fn two_projects() -> (App, tokio::runtime::Runtime, RepoId) {
    let (app, rt, ids) = with_projects(&["acme", LONG_NAME]);
    (app, rt, ids[0])
}

#[test]
fn the_projects_scene_elides_the_long_name_and_keeps_the_rows_in_order() {
    each_cfg(two_projects, |app, _, cfg| {
        let f = scene(app, cfg, "projects");
        let rail = f.rail.unwrap();
        let long = f.starting("an-");
        assert_eq!(long.len(), 1, "{cfg:?}");
        assert!(long[0].text.ends_with('…'), "{cfg:?}: {}", long[0].text);
        assert!(!f.has(LONG_NAME), "{cfg:?}: cut, not drawn whole");
        assert!(
            inside(long[0].bounds, rail),
            "{cfg:?}: {:?}",
            long[0].bounds
        );
        let search: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| s.text == "Search" && inside(s.bounds, rail))
            .collect();
        assert_eq!(search.len(), 1, "{cfg:?}: the search box");
        let glass = ph(Ui::MagnifyingGlass);
        let lens = f.get_in(&glass, rail);
        assert!(
            lens.bounds.x + lens.bounds.width <= search[0].bounds.x,
            "{cfg:?}: the magnifier leads the box"
        );
        for key in f.starting(crate::keymap::keys("Ctrl+K").as_str()) {
            assert!(
                inside(key.bounds, rail),
                "{cfg:?}: the key stays in the rail"
            );
            assert!(
                disjoint(search[0].bounds, key.bounds),
                "{cfg:?}: label and key"
            );
        }
        let mut rows = vec![search[0].bounds];
        rows.extend(rects(
            &f,
            &[
                "Notes",
                "Assistants",
                "Calendar",
                "Audit",
                "Monos",
                "Projects",
            ],
        ));
        let acme: Vec<&Seen> = f.seen.iter().filter(|s| s.text == "acme").collect();
        assert_eq!(acme.len(), 2, "{cfg:?}");
        assert!(inside(acme[0].bounds, f.title), "{cfg:?}: {:?}", acme[0]);
        assert!(inside(acme[1].bounds, rail), "{cfg:?}: {:?}", acme[1]);
        rows.push(acme[1].bounds);
        rows.push(long[0].bounds);
        assert!(row_order(&rows), "{cfg:?}: {rows:?}");
        all_inside(
            &f,
            &["Monos", "Projects", "Assistants", "Audit"],
            rail,
            "rail",
        );
        let plus = ph(Ui::Plus);
        let pluses: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| s.text == plus && inside(s.bounds, rail))
            .collect();
        assert_eq!(pluses.len(), 2, "{cfg:?}: Monos and Projects");
        for (p, label) in pluses.iter().zip(["Monos", "Projects"]) {
            let l = f.get(label).bounds;
            assert!(
                p.bounds.x > l.x + l.width,
                "{cfg:?}: {label}'s + at its right"
            );
            assert!(
                (p.bounds.center_y() - l.center_y()).abs() < 1.5,
                "{cfg:?}: {label}'s + on its line"
            );
        }
        assert!(!f.has("+ Add project"), "{cfg:?}: the + adds a project");
        assert!(
            !f.has("Settings"),
            "{cfg:?}: Settings is the title bar's gear"
        );
        if cfg.narrow {
            assert!((app.sides.rail_splitter.width() - layout::RAIL_MIN).abs() < f32::EPSILON);
        }
    });
}

#[test]
fn a_press_on_the_cut_name_selects_that_project() {
    let (mut app, _rt, id) = two_projects();
    let other = app
        .rail
        .model
        .rows()
        .iter()
        .find_map(|r| match r {
            projects::model::Row::Project(p) if p.name == LONG_NAME => Some(p.id),
            _ => None,
        })
        .unwrap();
    assert_eq!(app.rail.model.selected(), Some(id));
    let cut = frame(&app).starting("an-")[0].text.clone();
    let msgs = clicked(&app, &cut);
    apply(&mut app, msgs);
    assert_eq!(app.rail.model.selected(), Some(other));
}

#[test]
fn the_explorer_scene_lists_rows_top_down_inside_the_workspace_pane() {
    each_cfg(explorer, |app, _, cfg| {
        let f = scene(app, cfg, "explorer");
        let ws = side_room(app.look, f.workspace.unwrap());
        let l = app.look;
        let order = [
            "src",
            "a.rs",
            "lib.rs",
            "main.rs",
            "target",
            "README.md",
            "a.txt",
        ];
        let rows = rects(&f, &order);
        assert!(row_order(&rows), "{cfg:?}");
        all_inside(&f, &order, ws, "explorer rows");
        let (src, lib) = (f.get("src").bounds, f.get("lib.rs").bounds);
        assert!(
            (lib.x - src.x - crate::widgets::tree::INDENT).abs() < 1.0,
            "{cfg:?}: a child is a level (16 px) in under its folder"
        );
        for w in rows.windows(2) {
            let pitch = w[1].y + w[1].height / 2.0 - (w[0].y + w[0].height / 2.0);
            assert!((pitch - l.row_h()).abs() < 1.0, "{cfg:?}: {pitch}");
        }
        let header = rect(ws.x, ws.y, ws.width, l.header());
        let squeezed = cfg.narrow || cfg.ui > 15.0;
        let tabs: &[&str] = if squeezed {
            &["Sessions"]
        } else {
            &["Sessions", "Explorer", "Changes"]
        };
        all_inside(&f, tabs, header, "pill tabs");
        if !squeezed {
            let cut: Vec<&Seen> = f
                .seen
                .iter()
                .filter(|s| inside(s.bounds, header) && s.text.ends_with('…'))
                .collect();
            assert!(cut.is_empty(), "{cfg:?}: no tab label is cut: {cut:?}");
            for t in tabs {
                let r = f.get_in(t, header);
                assert!(
                    (r.shown.width - r.bounds.width).abs() < 0.5,
                    "{cfg:?}: {t} is drawn whole, not clipped: {:?}",
                    r.shown
                );
            }
        }
        assert!(
            !f.seen
                .iter()
                .any(|s| s.text.starts_with("Exp") && s.bounds.y >= header.y + header.height),
            "{cfg:?}: no Explorer header under the tabs"
        );
        assert!(!f.has("Show ignored"), "{cfg:?}: a tooltip, not a label");
        assert!(!f.has(&ph(Ui::DotsThree)), "{cfg:?}: no options menu");
        let eye = f.get_in(&ph(Ui::Eye), header).bounds;
        let graph = f.get_in(&ph(Ui::GitCommit), header).bounds;
        let edge = ws.x + ws.width - 8.0 - (l.chip() - l.icon_sm()) / 2.0;
        assert!(
            (graph.x + graph.width - edge).abs() < 1.0,
            "{cfg:?}: {graph:?}"
        );
        assert!(eye.x + eye.width < graph.x, "{cfg:?}: the eye is first");
        assert!(
            (eye.y - graph.y).abs() < 1.0,
            "{cfg:?}: one line: {eye:?} {graph:?}"
        );
        assert!(rows[0].y >= ws.y + l.header(), "{cfg:?}: {:?}", rows[0]);
        assert!(
            !f.seen
                .iter()
                .any(|s| inside(s.bounds, ws) && (s.text == "▸" || s.text == "▾")),
            "{cfg:?}: no text carets in the tree"
        );
        for (glyph, row) in [(Ui::CaretDown, rows[0]), (Ui::CaretRight, rows[4])] {
            let c = f
                .seen
                .iter()
                .find(|s| s.text == ph(glyph) && inside(s.bounds, ws) && s.bounds.x < row.x)
                .unwrap_or_else(|| panic!("{cfg:?}: no {glyph:?}"));
            let mid = |r: Rectangle| r.y + r.height / 2.0;
            assert!((mid(c.bounds) - mid(row)).abs() < 2.0, "{cfg:?}: {glyph:?}");
        }
        let m = f
            .seen
            .iter()
            .find(|s| s.text == "M" && inside(s.bounds, ws))
            .unwrap_or_else(|| panic!("{cfg:?}: no M letter"));
        let a = rows[1];
        assert!((m.bounds.y + m.bounds.height / 2.0 - (a.y + a.height / 2.0)).abs() < 2.0);
        let right = ws.x + ws.width - 4.0 - crate::kit::row::PAD - 4.0;
        assert!(
            (m.bounds.x + m.bounds.width - right).abs() < 1.0,
            "{cfg:?}: {:?} vs {right}",
            m.bounds
        );
    });
}

#[test]
fn explorer_presses_and_keys_move_the_selection_and_the_tree() {
    let (mut app, _rt, id) = explorer();
    let msgs = clicked(&app, "src");
    apply(&mut app, msgs);
    assert!(
        !project(&mut app, id)
            .model
            .explorer
            .expanded
            .contains("src")
    );
    list(&mut app, id, "", root_entries());
    assert!(!found(&app, "lib.rs"), "the folder closed on its press");
    let msgs = clicked(&app, "README.md");
    apply(&mut app, msgs);
    assert_eq!(app.active_tab(), Some(&Tab::File("README.md".into())));
    project(&mut app, id).model.explorer.focused = true;
    project(&mut app, id).model.explorer.selected = None;
    chord(&mut app, Chord::plain(Key::Down));
    assert_eq!(
        project(&mut app, id).model.explorer.selected.as_deref(),
        Some("src")
    );
    chord(&mut app, Chord::plain(Key::Down));
    assert_eq!(
        project(&mut app, id).model.explorer.selected.as_deref(),
        Some("target")
    );
    assert!(app.code_prefs.show_ignored);
    let picked = clicked(&app, &ph(Ui::Eye));
    let asked: Vec<Message> = picked
        .into_iter()
        .flat_map(|m| crate::testing::drain(app.update(m)))
        .filter(|m| {
            matches!(
                m,
                Message::Project(_, repo::Msg::Model(repo_model::Msg::ShowIgnored(_)))
            )
        })
        .collect();
    assert_eq!(asked.len(), 1, "the press asks the app once");
    apply(&mut app, asked);
    assert!(!app.code_prefs.show_ignored, "the app's choice flipped");
    let m = &project(&mut app, id).model;
    assert!(!m.explorer.show_ignored);
}

#[test]
fn the_changes_scene_stacks_its_sections_and_cuts_the_tab_row_at_the_minimum() {
    each_cfg(
        || loaded_on(WorkspaceTab::Changes),
        |app, _, cfg| {
            let f = scene(app, cfg, "changes");
            let ws = f.workspace.unwrap();
            let more = ph(Ui::DotsThree);
            let sparkle = ph(Ui::Sparkle);
            let order = [
                more.as_str(),
                sparkle.as_str(),
                "Commit",
                "CHANGES",
                "Orphan branches (2)",
            ];
            let at: Vec<Rectangle> = order.iter().map(|t| f.get_in(t, ws).bounds).collect();
            assert!(row_order(&at), "{cfg:?}: {at:?}");
            assert!(at.iter().all(|r| inside(*r, ws)), "{cfg:?}: {at:?}");
            assert!(!f.has("Changes · gen 1"), "{cfg:?}: no debug head");
            let edge = ws.x + ws.width;
            let l = app.look;
            assert!(
                at[0].x + at[0].width > edge - l.chip() - 8.0,
                "{cfg:?}: `…` right"
            );
            let tools: Vec<String> = CHANGES_TOOLS.iter().map(|g| ph(*g)).collect();
            let tools: Vec<&str> = tools.iter().map(String::as_str).collect();
            let row: Vec<Rectangle> = tools.iter().map(|t| f.get_in(t, ws).bounds).collect();
            assert!(row.iter().all(|r| inside(*r, ws)), "{cfg:?}: {row:?}");
            for w in row.windows(2) {
                assert!(w[0].x + w[0].width <= w[1].x, "{cfg:?}: in order {row:?}");
                assert!((w[0].y - w[1].y).abs() < 0.5, "{cfg:?}: one row");
            }
            assert!(
                (mid_y(row[0]) - mid_y(at[3])).abs() < 1.5,
                "{cfg:?}: on the label"
            );
            let last = row[3];
            assert!(
                last.x + last.width > edge - l.chip() - 16.0,
                "{cfg:?}: right-aligned: {last:?}"
            );
            for word in ACTION_LABELS {
                assert!(!f.has(word), "{cfg:?}: {word} is in the `…` menu");
            }
            assert!(
                !f.has("…"),
                "{cfg:?}: nothing in the tab is cut to a bare mark"
            );
            let mut tabs = vec!["Sessions", "Explorer"];
            let third = f
                .seen
                .iter()
                .find(|s| {
                    s.bounds.y < f.main.y + 30.0
                        && s.bounds.x > f.get("Explorer").bounds.x + 20.0
                        && s.text.starts_with('C')
                })
                .unwrap_or_else(|| panic!("{cfg:?}: no third tab"));
            tabs.push(&third.text);
            let tab_rects = rects(&f, &tabs);
            assert!(first_overlap(&tab_rects).is_none(), "{cfg:?}");
            assert!(inside(third.bounds, ws), "{cfg:?}: {:?}", third.bounds);
            if cfg.narrow && cfg.ui > 15.0 && third.text != "Changes" {
                assert!(third.text.ends_with('…'), "{cfg:?}: cut with the mark");
            }
            if !cfg.narrow {
                assert_eq!(third.text, "Changes", "{cfg:?}: whole when it fits");
            }
        },
    );
}

fn sessions_scene() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Sessions);
    project(&mut app, id).model.sessions = crate::views::repo::sessions::tests::fake();
    (app, rt, id)
}

fn sessions_card_scene() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = sessions_scene();
    let new = crate::views::repo::Msg::Start(crate::views::repo::start::Msg::New);
    let _ = project(&mut app, id).update(new);
    (app, rt, id)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "small pixel coordinates of a test frame"
)]
fn pixel_at(frame: &(Vec<u8>, usize), x: f32, y: f32) -> u32 {
    let (px, w) = frame;
    let at = ((y * 2.0).round() as usize * w + (x * 2.0).round() as usize) * 4;
    u32::from_be_bytes([0, px[at], px[at + 1], px[at + 2]])
}

fn painted_whole(frame: &(Vec<u8>, usize), s: &Seen, size: f32, pane: Rectangle, what: &str) {
    let want = crate::views::repo::chrome::ui_width(&s.text, size);
    painted_whole_at(frame, s, want, pane, what);
}

fn painted_whole_at(frame: &(Vec<u8>, usize), s: &Seen, want: f32, pane: Rectangle, what: &str) {
    let b = s.bounds;
    let fill = pixel_at(frame, pane.x + pane.width - 2.0, b.y + b.height / 2.0);
    let around = rect(b.x - 2.0, b.y, want.max(b.width) + 4.0, b.height);
    let (lo, hi) = ink_span(frame, around, fill)
        .unwrap_or_else(|| panic!("{what}: {:?} paints nothing", s.text));
    assert!(lo <= b.x + 2.0, "{what}: {:?} starts late: {lo}", s.text);
    assert!(
        hi >= b.x + want - 2.0,
        "{what}: {:?} ends early: {hi}, {want} wide from {b:?}",
        s.text
    );
    assert!(
        hi <= pane.x + pane.width,
        "{what}: {:?} leaves the pane",
        s.text
    );
}

#[test]
fn the_sessions_scene_lists_three_line_rows_and_cuts_only_titles() {
    let titles = ["Write the README", "Review graph", "Fix the login"];
    each_cfg(sessions_scene, |app, _, cfg| {
        let f = scene(app, cfg, "sessions");
        let ws = side_room(app.look, f.workspace.unwrap());
        let l = app.look;
        let what = format!("{cfg:?}");
        let header = rect(ws.x, ws.y, ws.width, l.header());
        let plus = f.get_in(&ph(Ui::Plus), header).bounds;
        assert!(inside(plus, header), "{what}: {plus:?}");
        assert!(plus.x > ws.x + ws.width - l.ctrl(), "{what}: at the right");
        let funnel = f.get(&ph(Ui::Funnel)).bounds;
        assert!(inside(funnel, ws), "{what}: {funnel:?}");
        assert!(!f.has("Start agent") && !f.has("Start"), "{what}");
        let found: Vec<&Seen> = titles
            .iter()
            .map(|t| {
                f.seen
                    .iter()
                    .find(|s| t.starts_with(s.text.trim_end_matches('…')) && inside(s.bounds, ws))
                    .unwrap_or_else(|| panic!("{what}: no {t}"))
            })
            .collect();
        let at: Vec<Rectangle> = found.iter().map(|s| s.bounds).collect();
        assert!(row_order(&at), "{what}");
        assert!(at[0].y >= ws.y + l.header(), "{what}: under the header");
        for w in at.windows(2) {
            let pitch = w[1].y - w[0].y;
            assert!((pitch - row3(l)).abs() < 1.0, "{what}: {pitch}");
        }
        let above = |s: &&Seen, t: Rectangle| {
            inside(s.bounds, ws) && s.bounds.y < t.y && t.y - s.bounds.y < l.row_h()
        };
        let under = |s: &&Seen, t: Rectangle| {
            inside(s.bounds, ws) && s.bounds.y > t.y && s.bounds.y - t.y < l.row_h()
        };
        let branch = ph(Ui::GitBranch);
        for t in &at {
            let one = |text: &str, up: bool| {
                f.seen
                    .iter()
                    .find(|s| s.text == text && if up { above(s, *t) } else { under(s, *t) })
                    .unwrap_or_else(|| panic!("{what}: no {text} by {t:?}"))
                    .bounds
            };
            let glyph = one(&branch, false);
            let model = f
                .seen
                .iter()
                .find(|s| s.text.starts_with("model-") && above(s, *t))
                .unwrap_or_else(|| panic!("{what}: no model by {t:?}"))
                .bounds;
            let foot = f
                .seen
                .iter()
                .find(|s| s.text.starts_with("acme") && under(s, *t))
                .unwrap_or_else(|| panic!("{what}: no branch line by {t:?}"))
                .bounds;
            assert!(row_order(&[model, *t, foot]), "{what}: three lines");
            let side = crate::kit::avatar::side(l);
            let lead = rect(t.x, model.y, side, side);
            assert!(model.x >= lead.x + lead.width, "{what}: model after it");
            let mid = |r: Rectangle| r.x + r.width / 2.0;
            assert!((mid(glyph) - mid(lead)).abs() < 1.0, "{what}: glyphs");
        }
        let body = |s: &&Seen| inside(s.bounds, ws) && s.bounds.y >= ws.y + l.header();
        let title = |s: &Seen| {
            titles
                .iter()
                .any(|t| t.starts_with(s.text.trim_end_matches('…')))
        };
        let frame = frame_pixels(app, WINDOW);
        for s in f.seen.iter().filter(body).filter(|s| !title(s)) {
            assert!(!s.text.ends_with('…'), "{what}: {:?} is cut", s.text);
            assert!(
                (s.shown.width - s.bounds.width).abs() < 0.5,
                "{what}: {:?} is clipped: {:?} of {:?}",
                s.text,
                s.shown,
                s.bounds
            );
            if s.text.ends_with("ago") {
                painted_whole(&frame, s, l.meta(), ws, &what);
            }
            if s.text.starts_with("acme") {
                let want = crate::views::repo::chrome::mono_width(&s.text, l.meta());
                painted_whole_at(&frame, s, want, ws, &what);
            }
        }
        if !cfg.narrow {
            for t in titles {
                assert!(f.has(t), "{what}: {t} whole when it fits");
            }
        }
    });
}

#[test]
fn the_card_fits_the_pane_whole_at_both_sizes_and_widths() {
    each_cfg(sessions_card_scene, |app, _, cfg| {
        let f = scene(app, cfg, "sessions card");
        let ws = f.workspace.unwrap();
        let l = app.look;
        let what = format!("{cfg:?}");
        let chips = ["model —", "Own worktree"];
        all_inside(&f, &chips, ws, "card chips");
        let start = f.get("Start").bounds;
        assert!(inside(start, ws), "{what}: {start:?}");
        for c in rects(&f, &chips) {
            assert!(row_order(&[c, start]), "{what}: chips above Start");
        }
        let search = f.get(&ph(Ui::Funnel)).bounds;
        assert!(row_order(&[start, search]), "{what}: the card on top");
        let first = f.get("Write the README").bounds;
        assert!(row_order(&[search, first]), "{what}: rows under it");
        let body = |s: &&Seen| inside(s.bounds, ws) && s.bounds.y >= ws.y + l.header();
        let frame = frame_pixels(app, WINDOW);
        for (c, size) in chips
            .iter()
            .map(|c| (*c, l.meta()))
            .chain([("Start", l.ui)])
        {
            let s = f.get(c);
            assert!((s.shown.width - s.bounds.width).abs() < 0.5, "{what}: {c}");
            painted_whole(&frame, s, size, ws, &what);
        }
        let cut: Vec<&Seen> = f
            .seen
            .iter()
            .filter(body)
            .filter(|s| s.bounds.y < first.y && s.text.ends_with('…'))
            .collect();
        assert!(
            cut.is_empty(),
            "{what}: nothing in the card is cut: {cut:?}"
        );
    });
}

#[test]
fn the_plus_opens_the_card_and_its_start_sends_the_start() {
    use crate::views::repo::{Msg as RepoMsg, start};
    let (mut app, _rt, id) = sessions_scene();
    let f = frame(&app);
    let ws = f.workspace.unwrap();
    let header = rect(ws.x, ws.y, ws.width, app.look.header());
    let plus = f.get_in(&ph(Ui::Plus), header).bounds;
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    ui.point_at(plus.center());
    let _ = ui.simulate(iced_test::simulator::click());
    let msgs: Vec<Message> = ui.into_messages().collect();
    let new = msgs
        .iter()
        .any(|m| matches!(m, Message::Project(_, RepoMsg::Start(start::Msg::New))));
    assert!(new, "{msgs:?}");
    apply(&mut app, msgs);
    assert!(project(&mut app, id).start.card.is_some(), "the card opens");
    let f = frame(&app);
    assert!(inside(f.get("Start").bounds, ws));
    let msgs = clicked(&app, "Start");
    let press = msgs
        .iter()
        .any(|m| matches!(m, Message::Project(_, RepoMsg::Start(start::Msg::Press))));
    assert!(press, "the same start as before: {msgs:?}");
    chord(&mut app, Chord::plain(Key::Escape));
    assert!(project(&mut app, id).start.card.is_none(), "Esc cancels");
}

#[test]
fn a_press_on_a_workspace_tab_and_its_chord_show_that_tab() {
    let (mut app, _rt, id) = loaded_on(WorkspaceTab::Changes);
    let msgs = clicked(&app, "Explorer");
    apply(&mut app, msgs);
    assert_eq!(
        project(&mut app, id).model.workspace,
        WorkspaceTab::Explorer
    );
    chord(&mut app, Chord::ctrl(Key::Char('1')));
    assert_eq!(
        project(&mut app, id).model.workspace,
        WorkspaceTab::Sessions
    );
    chord(&mut app, Chord::ctrl(Key::Char('3')));
    assert_eq!(project(&mut app, id).model.workspace, WorkspaceTab::Changes);
    let f = frame(&app);
    let ws = f.workspace.unwrap();
    let header = rect(ws.x, ws.y, ws.width, app.look.header());
    all_inside(
        &f,
        &["Sessions", "Explorer", "Changes"],
        header,
        "pill tabs",
    );
    let msgs = clicked(&app, "Sessions");
    apply(&mut app, msgs);
    assert_eq!(
        project(&mut app, id).model.workspace,
        WorkspaceTab::Sessions
    );
}

fn diff_in(mode: diff::Mode) -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Changes);
    if project(&mut app, id).model.diff_state.mode() != mode {
        let _ = app.update(Message::Run(Action::Repo(RepoAction::ToggleDiffMode)));
    }
    assert_eq!(project(&mut app, id).model.diff_state.mode(), mode);
    (app, rt, id)
}

#[test]
fn the_diff_scene_numbers_its_lines_one_under_the_other_and_marks_changes() {
    each_cfg(
        || diff_in(diff::Mode::Stacked),
        |app, _, cfg| {
            let f = scene(app, cfg, "diff");
            let main = f.main;
            let glyph = |g: Ui| f.get_in(&ph(g), main).bounds;
            let tools = [
                glyph(Ui::CaretUpDown),
                glyph(Ui::List),
                glyph(Ui::TextColumns),
                glyph(Ui::MagnifyingGlass),
            ];
            for t in &tools[1..] {
                assert!((t.y - tools[0].y).abs() < 0.5, "{cfg:?}: one toolbar row");
            }
            assert!(
                tools.windows(2).all(|w| w[0].x < w[1].x),
                "{cfg:?}: toolbar left to right"
            );
            let (stage, open) = (glyph(Ui::PlusCircle), glyph(Ui::ArrowSquareOut));
            assert!(
                (stage.y - open.y).abs() < 0.5 && stage.x < open.x,
                "{cfg:?}: the card's actions side by side"
            );
            assert!(
                stage.y > tools[0].y,
                "{cfg:?}: the card head under the toolbar"
            );
            assert!(
                open.x + open.width <= main.x + main.width,
                "{cfg:?}: {open:?} inside the pane"
            );
            all_inside(&f, &["Stage hunk"], main, "diff hunk action");
            for word in [
                "Stage file",
                "Open File",
                crate::keymap::keys("Alt+Enter").as_str(),
            ] {
                assert!(!f.has(word), "{cfg:?}: {word} is a tooltip");
            }
            let marker = |m: &str| {
                f.seen
                    .iter()
                    .find(|s| {
                        s.text == m && s.bounds.y > f.main.y + 100.0 && s.bounds.x >= f.main.x
                    })
                    .unwrap_or_else(|| panic!("{cfg:?}: no {m:?} marker"))
                    .bounds
            };
            assert!(
                row_order(&[marker("-"), marker("+")]),
                "{cfg:?}: removed above added"
            );
            let nos: Vec<&Seen> = f
                .seen
                .iter()
                .filter(|s| {
                    s.bounds.y > f.main.y + 100.0
                        && s.bounds.x > main.x
                        && s.text.chars().all(|c| c.is_ascii_digit())
                })
                .collect();
            assert!(nos.len() >= 6, "{cfg:?}: {}", nos.len());
            for column in [nos[0].bounds.x, nos[1].bounds.x] {
                let mut col: Vec<Rectangle> = nos
                    .iter()
                    .map(|s| s.bounds)
                    .filter(|b| (b.x - column).abs() < 1.0)
                    .collect();
                col.sort_by(|a, b| a.y.total_cmp(&b.y));
                assert!(col.len() >= 4, "{cfg:?}: a gutter column of numbers");
                assert!(row_order(&col), "{cfg:?}: numbers one under the other");
            }
        },
    );
}

#[test]
fn the_side_by_side_scene_puts_the_two_gutters_in_two_halves_on_one_row() {
    each_cfg(
        || diff_in(diff::Mode::Mirror),
        |app, _, cfg| {
            let f = scene(app, cfg, "side by side");
            let ones: Vec<&Seen> = f
                .seen
                .iter()
                .filter(|s| s.text == "1" && s.bounds.y > f.main.y + 80.0)
                .collect();
            assert_eq!(ones.len(), 2, "{cfg:?}: an old and a new number");
            let (a, b) = (ones[0].bounds, ones[1].bounds);
            assert!((a.y - b.y).abs() < 0.5, "{cfg:?}: one row");
            let mid = f.main.x + f.main.width / 2.0;
            assert!(
                a.x < mid && b.x > mid,
                "{cfg:?}: {a:?} {b:?} straddle {mid}"
            );
            assert!(
                f.seen
                    .iter()
                    .filter(|s| s.bounds.x >= f.main.x)
                    .all(|s| s.bounds.y < f.main.y + 100.0 || (s.text != "-" && s.text != "+")),
                "{cfg:?}: no marker column"
            );
        },
    );
}

#[test]
fn the_icons_of_the_strip_and_the_diff_toolbar_draw_at_the_icon_size_in_control_cells() {
    each_cfg(
        || diff_in(diff::Mode::Stacked),
        |app, _, cfg| {
            let f = scene(app, cfg, "icons");
            let (plus, split, zoom) = (ph(Ui::Plus), ph(Ui::Columns), ph(Ui::ArrowsOutSimple));
            let (fold, stacked, find) =
                (ph(Ui::CaretUpDown), ph(Ui::List), ph(Ui::MagnifyingGlass));
            let icons = [
                plus.as_str(),
                split.as_str(),
                zoom.as_str(),
                fold.as_str(),
                stacked.as_str(),
                find.as_str(),
            ];
            let drawn: Vec<&Seen> = f
                .seen
                .iter()
                .filter(|s| {
                    icons.contains(&s.text.as_str())
                        && s.bounds.y < f.main.y + 80.0
                        && s.bounds.x > f.main.x
                })
                .collect();
            for want in icons {
                assert!(drawn.iter().any(|s| s.text == want), "{cfg:?}: no {want}");
            }
            let glyph = crate::icons::ui::size(app.look);
            for s in &drawn {
                assert!((s.height - glyph).abs() < 0.5, "{cfg:?}: {:?}", s.text);
            }
            let tools: Vec<&&Seen> = drawn
                .iter()
                .filter(|s| [&fold, &stacked, &find].contains(&&s.text))
                .collect();
            let strip = drawn
                .iter()
                .filter(|s| [&plus, &split, &zoom].contains(&&s.text))
                .map(|s| s.bounds.y + s.bounds.height)
                .fold(0.0_f32, f32::max);
            let ctrl = app.look.ctrl();
            for t in &tools {
                assert!(t.bounds.y > strip, "{cfg:?}: {:?} under the strip", t.text);
                assert!(
                    (t.bounds.y - tools[0].bounds.y).abs() < 0.5,
                    "{cfg:?}: one toolbar row"
                );
            }
            let band = tools[0].bounds.y - (ctrl - glyph) / 2.0;
            assert!(
                band >= strip - 0.5 && band - strip < ctrl,
                "{cfg:?}: a {ctrl} px band right under the strip, at {band} (strip ends {strip})"
            );
        },
    );
}

#[test]
fn the_diff_toggle_flips_the_mode_and_back() {
    let (mut app, _rt, id) = diff_in(diff::Mode::Mirror);
    let _ = app.update(Message::Run(Action::Repo(RepoAction::ToggleDiffMode)));
    assert_eq!(
        project(&mut app, id).model.diff_state.mode(),
        diff::Mode::Stacked
    );
    assert!(found(&app, "-") && found(&app, "+"));
    let _ = app.update(Message::Run(Action::Repo(RepoAction::ToggleDiffMode)));
    assert_eq!(
        project(&mut app, id).model.diff_state.mode(),
        diff::Mode::Mirror
    );
}

const SEGMENTS: [&str; 5] = ["Markdown", "LF", "UTF-8", "Spaces: 4", "Ln 1, Col 1"];

fn with_open(
    rel: &'static str,
    text: String,
    line: u32,
) -> impl Fn() -> (App, tokio::runtime::Runtime, RepoId) {
    move || {
        let (mut app, rt, id) = loaded_on(WorkspaceTab::Sessions);
        open_text(&mut app, id, rel, &text, line);
        (app, rt, id)
    }
}

#[test]
fn the_file_scene_names_the_file_in_the_strip_the_crumbs_and_the_status_bar() {
    each_cfg(
        with_open("README.md", "alpha\nbeta\n".into(), 1),
        |app, id, cfg| {
            let f = scene(app, cfg, "file");
            let title = f.get("README.md");
            assert!(inside(title.bounds, f.main), "{cfg:?}");
            assert!(
                title.bounds.y < f.main.y + 40.0,
                "{cfg:?}: in the strip, over the body"
            );
            let crumb = f.get_in("acme", f.main);
            assert!(
                row_order(&[title.bounds, crumb.bounds]),
                "{cfg:?}: strip, then crumbs"
            );
            let status = f.status;
            let mut segs = Vec::new();
            for l in SEGMENTS {
                let b = f.get(l).bounds;
                assert!(inside(b, status), "{cfg:?}: {l} {b:?}");
                segs.push(b);
            }
            assert!(
                segs.windows(2).all(|w| w[0].x + w[0].width <= w[1].x),
                "{cfg:?}: left to right"
            );
            assert_eq!(
                project(app, id).model.tabs.active(),
                Some(&Tab::File("README.md".into()))
            );
        },
    );
}

#[test]
fn ctrl_w_closes_the_file_scenes_tab() {
    let (mut app, _rt, _id) = with_open("README.md", "alpha\n".into(), 1)();
    assert_eq!(app.active_tab(), Some(&Tab::File("README.md".into())));
    chord(&mut app, Chord::ctrl(Key::Char('w')));
    assert_ne!(app.active_tab(), Some(&Tab::File("README.md".into())));
    assert!(!found(&app, "README.md"));
}

fn history() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Changes);
    let v = project(&mut app, id);
    let _ = v.apply(repo_model::Msg::History(repo_model::HistoryMsg::Open {
        head: true,
    }));
    let head = v.model.history.selected.clone().unwrap();
    let doc = repo_model::fixtures::detail_as(&head);
    let read = repo_model::HistoryMsg::Detail(head, Ok(doc));
    let _ = v.apply(repo_model::Msg::History(read));
    (app, rt, id)
}

#[test]
fn the_history_scene_lays_out_the_table_and_the_detail_of_the_selection() {
    let detail_width = |l: Look| (360.0 * l.ui / 13.0).round();
    each_cfg(history, |app, _, cfg| {
        let f = scene(app, cfg, "history");
        let (main, l) = (main_room(app.look, f.main), app.look);
        let field = history_field(app);
        let case = f.get(&ph(Ui::TextAa)).bounds;
        let bar = toolbar_band(&f, l);
        for b in [field, case] {
            assert!(inside(b, bar), "{cfg:?}: {b:?} leaves the toolbar {bar:?}");
        }
        assert!((field.height - l.ctrl()).abs() < 0.5, "{cfg:?}: {field:?}");
        assert!((field.x - main.x - 8.0).abs() < 0.5, "{cfg:?}: {field:?}");
        assert!(
            field.x + field.width <= case.x,
            "{cfg:?}: input, then Match case"
        );
        let ids = ["6430e07", "0b881d7", "027cf72", "21d4106", "a3a3ae3"];
        let at = rects(&f, &ids);
        assert!(row_order(&at), "{cfg:?}");
        for w in at.windows(2) {
            assert!(
                (w[1].y - w[0].y - l.row_h()).abs() < 0.5,
                "{cfg:?}: pitch {at:?}"
            );
        }
        all_inside(&f, &ids, main, "history ids");
        for subject in ["Merge branch 'fea", "main work 10", "main work 9"] {
            let s = f.starting(subject)[0];
            assert!(inside(s.bounds, main), "{cfg:?}: {subject}");
        }
        let chip = f.starting("HEAD")[0].bounds;
        let first = f.starting("ahead")[0].bounds;
        assert!(chip.x + chip.width <= first.x, "{cfg:?}: the chip leads");
        let names = ["Graph", "Description", "Commit"];
        let heads: Vec<Rectangle> = names.iter().map(|n| f.get_in(n, main).bounds).collect();
        assert!(heads.windows(2).all(|w| w[0].x < w[1].x), "{cfg:?}");
        assert!(
            heads.iter().all(|h| (h.y - heads[0].y).abs() < 0.5),
            "{cfg:?}: one line {heads:?}"
        );
        assert!(
            heads[0].y >= bar.y + bar.height,
            "{cfg:?}: under the toolbar"
        );
        assert!(row_order(&[heads[0], at[0]]), "{cfg:?}");
        assert!(
            (heads[2].x - at[0].x).abs() < 0.5,
            "{cfg:?}: Commit over the ids"
        );
        assert!(heads[1].x <= first.x, "{cfg:?}: Description over the chips");
        let pane_x = main.x + main.width - detail_width(l);
        let pane = rect(pane_x, main.y, detail_width(l), main.height);
        let words = ["Alice Example", "Message", "3 Changed Files"];
        assert!(row_order(&rects(&f, &words)), "{cfg:?}");
        all_inside(&f, &words, pane, "detail pane");
        let message = f.get("Message").bounds;
        assert!(
            (message.x - pane_x - 8.0).abs() < 0.5,
            "{cfg:?}: {message:?}"
        );
        let label = f.get("3 Changed Files").bounds;
        let open = f.get_in(&ph(Ui::ArrowSquareOut), pane).bounds;
        assert!(inside(open, pane), "{cfg:?}: {open:?}");
        let mid = |r: Rectangle| r.y + r.height / 2.0;
        assert!(
            (mid(open) - mid(label)).abs() < 2.0,
            "{cfg:?}: on the label row"
        );
        for icon in [Ui::CaretRight, Ui::X, Ui::Copy] {
            let g = ph(icon);
            let b = f
                .seen
                .iter()
                .find(|s| s.text == g && inside(s.bounds, pane));
            let b = b
                .unwrap_or_else(|| panic!("{cfg:?}: no {icon:?} in the pane"))
                .bounds;
            assert!(b.y < label.y, "{cfg:?}: {icon:?} {b:?} above the files");
        }
        let tree = ["docs", "guide.md", "src", "main.rs", "notes.txt"];
        let tree: Vec<Rectangle> = tree.iter().map(|n| f.get_in(n, pane).bounds).collect();
        assert!(row_order(&tree), "{cfg:?}");
        for w in tree.windows(2) {
            assert!(
                (w[1].y - w[0].y - l.row_h()).abs() < 0.5,
                "{cfg:?}: {tree:?}"
            );
        }
        let id = f.get("6430e07").bounds;
        assert!(
            id.x + id.width <= pane_x,
            "{cfg:?}: the table ends before the pane"
        );
        for word in ["Open diff", "Copy", "Aa", "×", "‹", "›"] {
            assert!(!f.has(word), "{cfg:?}: {word} is drawn as a word");
        }
    });
}

fn history_field(app: &App) -> Rectangle {
    bounds_of(app, iced::widget::Id::new("repo-history-search")).expect("the search input")
}

fn toolbar_band(f: &Frame, l: Look) -> Rectangle {
    let case = f.get_in(&ph(Ui::TextAa), f.main).bounds;
    let mid = case.y + case.height / 2.0;
    rect(f.main.x, mid - l.header() / 2.0, f.main.width, l.header())
}

#[test]
fn no_history_header_label_or_toolbar_control_is_cut_at_the_default_width() {
    let make = || {
        let (mut app, rt, id) = history();
        let v = project(&mut app, id);
        let q = repo_model::HistoryMsg::Query("main".into());
        let _ = v.apply(repo_model::Msg::History(q));
        (app, rt, id)
    };
    each_cfg(make, |app, _, cfg| {
        if cfg.narrow {
            return;
        }
        let f = scene(app, cfg, "history search");
        let (main, l) = (f.main, app.look);
        let bar = toolbar_band(&f, l);
        let tools: Vec<&Seen> = f.seen.iter().filter(|s| inside(s.bounds, bar)).collect();
        let glyphs = [Ui::CaretUp, Ui::CaretDown, Ui::TextAa].map(ph);
        for g in &glyphs {
            assert!(
                tools.iter().any(|s| &s.text == g),
                "{cfg:?}: {g:?} {tools:?}"
            );
        }
        assert!(
            tools.iter().any(|s| s.text.contains('/')),
            "{cfg:?}: the count {tools:?}"
        );
        let field = history_field(app);
        assert!(inside(field, bar), "{cfg:?}: {field:?}");
        assert!(field.width >= 160.0, "{cfg:?}: {field:?}");
        let first = tools
            .iter()
            .filter(|s| s.bounds.x > field.x)
            .map(|s| s.bounds.x)
            .fold(f32::MAX, f32::min);
        assert!(
            field.x + field.width <= first,
            "{cfg:?}: the input ends before the count"
        );
        let heads = ["Graph", "Description", "Date", "Author", "Commit"];
        let mut drawn = 0;
        for s in f.seen.iter().filter(|s| heads.contains(&s.text.as_str())) {
            if !inside(s.bounds, main) {
                continue;
            }
            drawn += 1;
        }
        assert!(drawn >= 3, "{cfg:?}: {drawn} heads");
        let head_y = f.get_in("Graph", main).bounds.y;
        let checked = f.seen.iter().filter(|s| {
            inside(s.bounds, main)
                && (inside(s.bounds, bar)
                    || ((s.bounds.y - head_y).abs() < 0.5 && heads.contains(&s.text.as_str())))
        });
        for s in checked {
            assert!(!s.text.ends_with('…'), "{cfg:?}: {:?} is cut", s.text);
            assert!(
                s.shown.width >= s.bounds.width - 0.5 && s.shown.height >= s.height - 0.5,
                "{cfg:?}: {:?} is clipped: {:?} of {:?}",
                s.text,
                s.shown,
                s.bounds
            );
        }
        let mut row: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| (s.bounds.y - head_y).abs() < 0.5 && heads.contains(&s.text.as_str()))
            .collect();
        row.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        for w in row.windows(2) {
            assert!(
                w[0].bounds.x + w[0].bounds.width <= w[1].bounds.x,
                "{cfg:?}: {:?} runs into {:?}",
                w[0].text,
                w[1].text
            );
        }
    });
}

#[test]
fn a_history_row_press_selects_and_enter_opens_the_commit_diff() {
    let (mut app, _rt, id) = history();
    let before = frame(&app);
    let row = before.get("main work 10").bounds;
    let msgs = clicked(&app, "main work 10");
    apply(&mut app, msgs);
    let want = project(&mut app, id).model.log.get().unwrap().commits[4]
        .id
        .clone();
    let m = &project(&mut app, id).model;
    assert_eq!(m.history.selected.as_deref(), Some(want.as_str()));
    assert_eq!(app.active_tab(), Some(&Tab::History), "a press stays");
    let after = frame(&app);
    let pane = after.get("Message").bounds;
    let same: Vec<Rectangle> = after
        .seen
        .iter()
        .filter(|s| s.text == "main work 10")
        .map(|s| s.bounds)
        .collect();
    assert!(same.contains(&row), "the row stays: {row:?} {same:?}");
    assert!(
        same.iter()
            .any(|b| b.x >= pane.x - 0.5 && b.y > pane.y && *b != row),
        "the pane names the selection: {same:?}"
    );
    chord(&mut app, Chord::plain(Key::Down));
    let next = project(&mut app, id).model.log.get().unwrap().commits[5]
        .id
        .clone();
    let m = &project(&mut app, id).model;
    assert_eq!(m.history.selected.as_deref(), Some(next.as_str()));
    chord(&mut app, Chord::plain(Key::Enter));
    assert_eq!(
        app.active_tab(),
        Some(&Tab::Diff(diff::DiffKey::Commit(next))),
        "Enter opens the commit as the graph did"
    );
}

fn type_at_end(app: &mut App, id: RepoId, rel: &str, text: &str) {
    use mono_core::editor::{Command, document::Motion};
    let v = project(app, id);
    let group = v.model.tabs.focus_group();
    for command in [
        Command::Move(Motion::End, false),
        Command::Type(text.into()),
    ] {
        let _ = v.apply(repo_model::Msg::Edit {
            group,
            rel: rel.into(),
            input: repo_model::EditorInput {
                input: repo_model::Input::Command(command),
                rows: 40,
                cols: 120,
            },
        });
    }
}

#[test]
fn the_editor_scene_shows_a_dirty_tab_a_fold_and_the_cursor_in_the_status_bar() {
    each_cfg(with_open(RUST.0, rust_text(), RUST.1), |app, id, cfg| {
        let long = " comment long enough to run past the right edge of the editor and wrap";
        type_at_end(app, id, RUST.0, long);
        let doc = project(app, id).model.editors.model(RUST.0).unwrap();
        assert!(doc.is_dirty(), "{cfg:?}");
        let start = doc
            .fold_ranges()
            .first()
            .expect("a foldable block")
            .start_line;
        let group = project(app, id).model.tabs.focus_group();
        let _ = project(app, id).apply(repo_model::Msg::Edit {
            group,
            rel: RUST.0.into(),
            input: repo_model::EditorInput {
                input: repo_model::Input::Fold(repo_model::FoldAct::Toggle(start)),
                rows: 40,
                cols: 120,
            },
        });
        let doc = project(app, id).model.editors.model(RUST.0).unwrap();
        assert!(
            doc.folded_at(start).is_some(),
            "{cfg:?}: the block is folded"
        );
        let f = scene(app, cfg, "editor");
        let title = f.get("events.rs");
        assert!(
            inside(title.bounds, f.main) && title.bounds.y < f.main.y + 40.0,
            "{cfg:?}"
        );
        let cursor = f.starting("Ln 30,");
        assert_eq!(cursor.len(), 1, "{cfg:?}: the cursor stays on its line");
        assert!(inside(cursor[0].bounds, f.status), "{cfg:?}");
        assert!(f.has("Rust"), "{cfg:?}: the language segment");
        assert!(
            !f.has("×"),
            "{cfg:?}: a dirty tab shows its dot, not a cross"
        );
    });
}

#[test]
fn alt_z_flips_soft_wrap_in_the_editor_scene() {
    let (mut app, _rt, id) = with_open(RUST.0, rust_text(), RUST.1)();
    let wraps = |app: &mut App| {
        let v = project(app, id);
        let group = v.model.tabs.focus_group();
        v.model.editors.view(group, RUST.0).wrapping() != mono_core::editor::wrap::Wrap::None
    };
    let before = wraps(&mut app);
    chord(&mut app, Chord::alt(Key::Char('z')));
    assert_ne!(wraps(&mut app), before);
    chord(&mut app, Chord::alt(Key::Char('z')));
    assert_eq!(wraps(&mut app), before);
}

fn shape(app: &mut App, id: RepoId) -> Vec<Vec<Tab>> {
    project(app, id)
        .model
        .tabs
        .layout()
        .groups()
        .iter()
        .map(|g| g.tabs.clone())
        .collect()
}

const README: &str = "README.md";
const YAML: (&str, u32) = ("tests/fixtures/ui/pipeline.yml", 21);
const MD: &str = "tests/fixtures/ui/preview.md";

fn three_groups() -> (App, tokio::runtime::Runtime, RepoId) {
    use mono_core::layout::splits::Axis;
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Sessions);
    let split = repo_model::Msg::Split(repo_model::SplitAct::Split(Axis::Row));
    let v = project(&mut app, id);
    let _ = v.apply(split.clone());
    let _ = v.apply(repo_model::Msg::OpenAt(README.into(), 1));
    let _ = v.apply(split);
    let _ = v.apply(repo_model::Msg::OpenAt(RUST.0.into(), RUST.1));
    for (rel, text) in [(README, "alpha\nbeta\n".to_owned()), (RUST.0, rust_text())] {
        let doc = Arc::new(crate::testing::editor_model(rel, &text));
        let _ = v.apply(repo_model::Msg::DocLoaded(rel.into(), Ok(doc)));
    }
    assert_eq!(shape(&mut app, id).len(), 3);
    (app, rt, id)
}

fn settings_ready(app: &mut App) {
    use mono_core::settings::Settings;
    use mono_core::store::Store;
    let _ = app.update(Message::Run(Action::OpenSettings));
    let settings = Settings::new(Store::open_in_memory().unwrap());
    let overview = settings.overview().unwrap();
    let _ = app.update(Message::Settings(views::settings::Msg::Fetched {
        job: 1,
        result: Ok((
            views::settings::SettingsRef(std::sync::Arc::new(settings)),
            overview,
        )),
    }));
}

fn overlay_of(app: &mut App, open: impl FnOnce(&mut App)) -> Vec<Seen> {
    let base = frame(app);
    open(app);
    frame(app).above(&base)
}

fn strip_plus(f: &Frame) -> Vec<Rectangle> {
    let mut plus: Vec<Rectangle> = f
        .seen
        .iter()
        .filter(|s| s.text == ph(Ui::Plus) && s.bounds.y < f.main.y + 40.0 && s.bounds.x > f.main.x)
        .map(|s| s.bounds)
        .collect();
    plus.sort_by(|a, b| a.x.total_cmp(&b.x));
    plus
}

#[test]
fn the_splits_scene_gives_each_group_its_own_strip_in_order_inside_the_main_pane() {
    each_cfg(three_groups, |app, id, cfg| {
        let f = scene(app, cfg, "splits");
        let plus = strip_plus(&f);
        assert_eq!(plus.len(), 3, "{cfg:?}: one strip per group");
        assert!(first_overlap(&plus).is_none(), "{cfg:?}");
        for b in &plus {
            assert!(inside(*b, f.main), "{cfg:?}: {b:?}");
        }
        let caret = ph(Ui::CaretRight);
        let crumbs = f
            .seen
            .iter()
            .filter(|s| s.text == caret && s.bounds.x > f.main.x);
        assert!(crumbs.count() >= 2, "{cfg:?}: crumbs of the file groups");
        assert!(
            shape(app, id).iter().all(|g| !g.is_empty()),
            "{cfg:?}: no empty group"
        );
    });
}

#[test]
fn ctrl_shift_enter_zooms_one_group_of_the_splits_scene_and_back() {
    let (mut app, _rt, _id) = three_groups();
    assert_eq!(strip_plus(&frame(&app)).len(), 3);
    chord(&mut app, Chord::ctrl_shift(Key::Enter));
    assert_eq!(strip_plus(&frame(&app)).len(), 1, "the focused group alone");
    chord(&mut app, Chord::ctrl_shift(Key::Enter));
    assert_eq!(strip_plus(&frame(&app)).len(), 3);
}

#[test]
fn every_status_item_stays_inside_the_bar_and_none_is_cut_at_the_default_width() {
    let make = || {
        let (mut app, rt, id) = with_open(RUST.0, rust_text(), RUST.1)();
        let v = project(&mut app, id);
        let snap = v.model.snapshot.clone().unwrap();
        v.model.snapshot = Some(Arc::new(mono_git::state::Snapshot {
            head: mono_git::state::HeadState::Merging {
                into: "main".into(),
            },
            ..(*snap).clone()
        }));
        let found = |severity| mono_core::diagnostics::Diagnostic {
            path: "a.rs".into(),
            line: 1,
            col: None,
            severity,
            tool: mono_core::diagnostics::Tool::GolangciLint,
            code: "rule".into(),
            message: "m".into(),
            url: None,
        };
        let list = vec![
            found(mono_core::diagnostics::Severity::Error),
            found(mono_core::diagnostics::Severity::Warning),
        ];
        let lints: Lints = [(id, (6, Arc::new(list)))].into_iter().collect();
        let _ = app.update(Message::Diagnostics(lints));
        (app, rt, id)
    };
    each_cfg(make, |app, _, cfg| {
        if cfg.narrow {
            return;
        }
        let f = scene(app, cfg, "status");
        let xs = ph(Ui::XCircle);
        assert!(
            f.seen
                .iter()
                .any(|s| s.text == xs && inside(s.bounds, f.status)),
            "{cfg:?}: the lint counts"
        );
        let notice = "merging into main: continuing lands on the default branch main";
        for want in [
            "merging into main",
            "↑2 ↓1",
            notice,
            "Rust",
            "LF",
            "UTF-8",
            "Ln 30, Col 1",
        ] {
            let b = f.get(want).bounds;
            assert!(inside(b, f.status), "{cfg:?}: {want:?} {b:?}");
        }
        let items: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| s.bounds.y >= f.status.y - 0.5)
            .collect();
        assert!(items.len() >= 12, "{cfg:?}: {} texts", items.len());
        for s in items {
            assert!(
                inside(s.bounds, f.status),
                "{cfg:?}: {:?} leaves the bar",
                s.text
            );
            assert!(
                s.shown.width >= s.bounds.width - 0.5 && s.shown.height >= s.height - 0.5,
                "{cfg:?}: {:?} is cut: {:?} of {:?}",
                s.text,
                s.shown,
                s.bounds
            );
        }
    });
}

#[test]
fn the_yaml_scene_orders_crumbs_and_segments_and_keeps_them_inside_their_bars() {
    each_cfg(
        with_open(
            YAML.0,
            include_str!("../../../../../tests/fixtures/ui/pipeline.yml").to_owned(),
            YAML.1,
        ),
        |app, _, cfg| {
            let f = scene(app, cfg, "yaml");
            let crumbs: Vec<Rectangle> = ["acme", "tests", "fixtures", "ui", "pipeline.yml"]
                .iter()
                .map(|t| f.get_in(t, f.main).bounds)
                .collect();
            assert!(
                crumbs
                    .windows(2)
                    .all(|w| w[0].x + w[0].width <= w[1].x + 20.0),
                "{cfg:?}: crumbs run left to right"
            );
            assert!(first_overlap(&crumbs[..4]).is_none(), "{cfg:?}");
            all_inside(
                &f,
                &["Ln 21, Col 1", "Spaces: 2", "UTF-8", "LF", "YAML"],
                f.status,
                "segments",
            );
            assert!(
                f.get("pipeline.yml").bounds.y < f.main.y + 40.0,
                "{cfg:?}: in the strip"
            );
        },
    );
}

fn centred_card(app: &App, id: &'static str, width: f32, over: &[Seen], what: &str) -> Rectangle {
    let card =
        bounds_of(app, iced::widget::Id::new(id)).unwrap_or_else(|| panic!("{what}: no card"));
    let top = super::super::titlebar::height(app.look) + 4.0;
    assert!((card.width - width).abs() < 0.5, "{what}: {card:?}");
    assert!(
        (card.x + card.width / 2.0 - WINDOW.width / 2.0).abs() < 1.0,
        "{what}: centred: {card:?}"
    );
    assert!(
        (card.y - top).abs() < 1.0,
        "{what}: under the title bar: {card:?}"
    );
    assert!(card.height <= WINDOW.height * 0.6 + 0.5, "{what}: {card:?}");
    for s in over {
        assert!(inside(s.bounds, card), "{what}: {} leaves the card", s.text);
        assert!(
            s.shown.width >= s.bounds.width - 0.5,
            "{what}: {} is cut: {s:?}",
            s.text
        );
        assert!(!s.text.ends_with('…'), "{what}: cut with …: {s:?}");
    }
    card
}

fn row_texts(over: &[Seen], card: Rectangle, lead: f32) -> Vec<Seen> {
    let x = card.x + crate::kit::popover::PAD + crate::kit::row::PAD + lead;
    let mut v: Vec<Seen> = over
        .iter()
        .filter(|s| (s.bounds.x - x).abs() < 1.0)
        .cloned()
        .collect();
    v.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
    v
}

fn one_row_apart(rows: &[Seen], look: Look, what: &str) {
    assert!(rows.len() >= 2, "{what}: {rows:?}");
    for w in rows.windows(2) {
        assert!(
            (w[1].bounds.y - w[0].bounds.y - look.row_h()).abs() < 1.0,
            "{what}: one row apart: {:?} {:?}",
            w[0].text,
            w[1].text
        );
    }
}

#[test]
fn the_palette_scene_lists_its_rows_top_down_with_shortcuts_at_the_right_edge() {
    for cfg in CFGS {
        let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
        configure(&mut app, cfg);
        let over = overlay_of(&mut app, |a| {
            let _ = a.update(Message::Run(Action::OpenPalette));
        });
        overlay_sane(&over, "palette");
        let look = app.look;
        let what = format!("{cfg:?}");
        let card = centred_card(&app, palette::CARD_ID, palette::WIDTH, &over, &what);
        assert!(
            card.height > WINDOW.height * 0.6 - look.row_h() - 1.0,
            "{cfg:?}: the list fills the card: {card:?}"
        );
        let input = bounds_of(&app, iced::widget::Id::new(palette::INPUT_ID)).expect("the input");
        assert!(
            (input.x - card.x - crate::kit::popover::PAD).abs() < 1.0
                && (input.y - card.y - crate::kit::popover::PAD).abs() < 1.0,
            "{cfg:?}: {input:?} in {card:?}"
        );
        assert!(
            (input.height - look.ctrl()).abs() < 1.0,
            "{cfg:?}: {input:?}"
        );
        let name = |t: &str| {
            over.iter()
                .find(|s| s.text == t)
                .unwrap_or_else(|| panic!("{cfg:?}: no {t}"))
                .clone()
        };
        let titles = row_texts(&over, card, 0.0);
        assert!(titles[0].bounds.y > input.y + input.height, "{cfg:?}");
        one_row_apart(&titles, look, &what);
        let rows = [
            "Command palette",
            "Switch project",
            "Show Sessions",
            "Show Explorer",
            "Show Changes",
            "Settings",
        ];
        let rects: Vec<Rectangle> = rows.iter().map(|r| name(r).bounds).collect();
        assert!(row_order(&rects), "{cfg:?}");
        let right = card.x + card.width
            - crate::kit::popover::PAD
            - crate::kit::row::PAD
            - crate::kit::scroll::ROOM;
        for (label, key) in [
            (
                "Command palette",
                crate::keymap::keys("Ctrl+Shift+P").as_str(),
            ),
            ("Switch project", crate::keymap::keys("Ctrl+P").as_str()),
            ("Show Sessions", crate::keymap::keys("Ctrl+1").as_str()),
        ] {
            let (t, k) = (name(label), name(key));
            assert!(
                (k.bounds.x + k.bounds.width - right).abs() < 1.0,
                "{cfg:?}: {key} at the right edge: {:?}",
                k.bounds
            );
            assert!(k.height < t.height - 0.5, "{cfg:?}: {key} in meta size");
            let mid = |r: Rectangle| r.y + r.height / 2.0;
            assert!(
                (mid(k.shown) - mid(t.shown)).abs() < 1.0,
                "{cfg:?}: {key} on {label}'s line"
            );
            assert!(disjoint(t.bounds, k.bounds), "{cfg:?}: {label} and {key}");
        }
    }
}

#[test]
fn typing_in_the_palette_narrows_it_and_enter_runs_the_row() {
    let (mut app, _rt, id) = loaded_on(WorkspaceTab::Changes);
    let _ = app.update(Message::Run(Action::OpenPalette));
    assert_eq!(app.overlay, Some(Overlay::Palette));
    let _ = app.update(Message::PaletteInput("Show Expl".into()));
    assert!(found(&app, "Show Explorer") && !found(&app, "Show Changes"));
    let look = app.look;
    let card = bounds_of(&app, iced::widget::Id::new(palette::CARD_ID)).expect("the card");
    assert!(
        (card.height - palette::chrome(look) - look.row_h()).abs() < 1.0,
        "one row: {card:?}"
    );
    let input = bounds_of(&app, iced::widget::Id::new(palette::INPUT_ID)).expect("the input");
    let row = texts(&app, WINDOW)
        .into_iter()
        .find(|s| s.text == "Show Explorer")
        .expect("the row");
    assert!(
        row.bounds.y > input.y + input.height
            && row.bounds.y < input.y + input.height + look.row_h(),
        "{row:?} under {input:?}"
    );
    chord(&mut app, Chord::plain(Key::Enter));
    assert_eq!(app.overlay, None);
    assert_eq!(
        project(&mut app, id).model.workspace,
        WorkspaceTab::Explorer
    );
    let _ = app.update(Message::Run(Action::OpenPalette));
    chord(&mut app, Chord::plain(Key::Escape));
    assert_eq!(app.overlay, None, "Esc closes it");
}

#[test]
fn a_press_on_the_shade_closes_the_palette_and_the_settings_but_one_on_the_card_does_not() {
    let shaded = |msgs: &[Message]| msgs.iter().any(|m| matches!(m, Message::Shade));
    let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
    for open in [Action::OpenPalette, Action::OpenProjects] {
        let _ = app.update(Message::Run(open));
        assert_eq!(app.overlay, Some(Overlay::Palette));
        let on_card = press_at(&app, 960.0, 60.0);
        assert!(!shaded(&on_card), "{on_card:?}");
        let msgs = press_at(&app, 100.0, 900.0);
        assert!(shaded(&msgs), "{msgs:?}");
        apply(&mut app, msgs);
        assert_eq!(app.overlay, None, "{open:?}");
    }
    settings_ready(&mut app);
    assert_eq!(app.overlay, Some(Overlay::Settings));
    let on_card = press_at(&app, 960.0, 400.0);
    assert!(!shaded(&on_card), "{on_card:?}");
    let msgs = press_at(&app, 100.0, 900.0);
    assert!(shaded(&msgs), "{msgs:?}");
    apply(&mut app, msgs);
    assert_eq!(app.overlay, None);
    assert!(!found(&app, "Esc closes"));
}

fn finder_over(app: &mut App, id: RepoId, names: &[&str]) {
    let m = &mut project(app, id).model;
    m.update(repo_model::Msg::Finder(repo_model::FinderMsg::Open));
    let files = Arc::new(names.iter().map(std::path::PathBuf::from).collect());
    let latest = m.latest();
    let fx = m.update(repo_model::Msg::Search(repo_model::SearchMsg::Listed(
        latest,
        Ok(files),
    )));
    let job = fx
        .iter()
        .find_map(|e| match e {
            repo_model::Effect::Rank(j) => Some((**j).clone()),
            _ => None,
        })
        .expect("a rank job");
    m.update(repo_model::Msg::Finder(repo_model::FinderMsg::Ranked {
        seq: job.seq,
        generation: job.generation,
        order: Arc::new(repo_model::rank(&job.query, &job.files, &job.recent)),
        files: job.files,
    }));
}

const FINDER_FILES: [&str; 5] = [
    "README.md",
    "Cargo.toml",
    "crates/core/src/events.rs",
    "crates/ui/src/views/repo/model/finder/tests.rs",
    "tests/fixtures/ui/pipeline.yml",
];

#[test]
fn the_finder_scene_keeps_its_rows_inside_the_card_and_cuts_nothing_at_13_and_16_px() {
    for cfg in CFGS.into_iter().filter(|c| !c.narrow) {
        let (mut app, _rt, id) = loaded_on(WorkspaceTab::Changes);
        configure(&mut app, cfg);
        let over = overlay_of(&mut app, |a| finder_over(a, id, &FINDER_FILES));
        overlay_sane(&over, "finder");
        let look = app.look;
        let what = format!("{cfg:?}");
        let fid = crate::views::repo::FINDER_CARD_ID;
        let card = centred_card(&app, fid, crate::views::repo::FINDER_W, &over, &what);
        assert!(
            (card.height - palette::chrome(look) - 5.0 * look.row_h()).abs() < 1.0,
            "{cfg:?}: {card:?}"
        );
        let rows = row_texts(&over, card, look.icon() + crate::kit::row::GAP);
        let paths: Vec<&str> = rows.iter().map(|s| s.text.as_str()).collect();
        let mut want = FINDER_FILES.to_vec();
        let mut got = paths.clone();
        want.sort_unstable();
        got.sort_unstable();
        assert_eq!(got, want, "{cfg:?}: every path drawn whole after its icon");
        one_row_apart(&rows, look, &what);
        for s in &rows {
            assert!(
                s.bounds.x + s.bounds.width
                    <= card.x + card.width - crate::kit::popover::PAD - crate::kit::row::PAD,
                "{cfg:?}: {s:?} inside its row"
            );
        }
    }
}

#[test]
fn the_settings_scene_keeps_labels_hints_and_sections_in_their_columns() {
    use mono_core::settings::Section;
    for cfg in CFGS {
        let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
        configure(&mut app, cfg);
        let over = overlay_of(&mut app, settings_ready);
        overlay_sane(&over, "settings");
        let look = app.look;
        let all = |t: &str| {
            let mut v: Vec<Rectangle> = over
                .iter()
                .filter(|s| s.text == t)
                .map(|s| s.bounds)
                .collect();
            v.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert!(!v.is_empty(), "{cfg:?}: no {t}");
            v
        };
        let at = |t: &str| all(t)[0];
        let nav: Vec<Rectangle> = Section::ALL.iter().map(|s| at(s.title())).collect();
        assert!(row_order(&nav), "{cfg:?}: nav rows top-down");
        for w in nav.windows(2) {
            assert!(
                (w[1].y - w[0].y - look.row_h()).abs() < 1.0,
                "{cfg:?}: nav rows one row apart: {w:?}"
            );
            assert!((w[0].x - w[1].x).abs() < 1.0, "{cfg:?}: one nav column");
        }
        let sections: &[&str] = &["General"];
        let heads: Vec<Rectangle> = sections
            .iter()
            .map(|t| {
                let v = all(t);
                assert_eq!(v.len(), 2, "{cfg:?}: {t} as a nav row and a label");
                v[1]
            })
            .collect();
        assert!(row_order(&heads), "{cfg:?}: sections top-down");
        let nav_right = nav.iter().map(|r| r.x + r.width).fold(0.0, f32::max);
        let labels = [
            "External editor command",
            "Theme",
            "Editor colours",
            "UI font size",
        ];
        let x = at(labels[0]).x;
        assert!(nav_right < x, "{cfg:?}: the nav is left of the labels");
        for h in &heads {
            assert!(
                (h.x - x).abs() < 1.0,
                "{cfg:?}: a section label lines up with its rows' labels: {h:?}"
            );
            assert!(
                (h.height - look.meta() * 1.3).abs() < 1.5,
                "{cfg:?}: 12 px label"
            );
        }
        for l in labels {
            assert!(
                (at(l).x - x).abs() < 1.0,
                "{cfg:?}: {l} shares the label column"
            );
        }
        let hint = at("8 to 32 px");
        for l in labels {
            let b = at(l);
            assert!(
                b.x + b.width <= hint.x,
                "{cfg:?}: {l} ends before the hints"
            );
        }
        assert!(
            row_order(&[at("Theme"), at("UI font size"), at("Mono font size")]),
            "{cfg:?}"
        );
        let (grey, black) = (at("stone"), at("black"));
        assert!(
            disjoint(grey, black) && grey.x < black.x,
            "{cfg:?}: the two choices"
        );
        let (title, esc) = (at("Settings"), at("Esc closes"));
        assert!(
            title.x < x && title.y < nav[0].y,
            "{cfg:?}: the title on top"
        );
        assert!(
            (title.center_y() - esc.center_y()).abs() < 1.5 && title.x < esc.x,
            "{cfg:?}: one title line"
        );
    }
}

fn hint_whole(s: &Seen, look: Look) -> bool {
    s.bounds.width + 0.5 >= natural_width(look, &s.text, look.meta())
        || s.height > look.meta() * 1.8
}

#[test]
fn settings_hints_and_labels_stay_inside_the_window_and_are_never_cut() {
    use mono_core::settings::Setting;
    for cfg in CFGS {
        for width in [WINDOW.width, 900.0, 640.0] {
            let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
            configure(&mut app, cfg);
            settings_ready(&mut app);
            let window = rect(0.0, 0.0, width, WINDOW.height);
            let seen = texts(&app, Size::new(width, WINDOW.height));
            let mut hints = 0;
            for s in &seen {
                let hint = Setting::ALL.iter().any(|st| st.hint() == s.text);
                let label = Setting::ALL.iter().any(|st| st.label() == s.text);
                if hint {
                    hints += 1;
                    assert!(
                        hint_whole(s, app.look),
                        "{cfg:?} at {width}: {:?} is cut at {:?}",
                        s.text,
                        s.bounds
                    );
                }
                if hint || label {
                    assert!(
                        inside(s.bounds, window),
                        "{cfg:?} at {width}: {:?} {:?} leaves the window",
                        s.text,
                        s.bounds
                    );
                }
            }
            assert!(hints >= 5, "{cfg:?} at {width}: {hints} hints drawn");
        }
    }
}

fn settings_with_repo(app: &mut App) {
    use mono_core::domain::{Repo, RepoId, RepoMeta};
    use mono_core::settings::Settings;
    use mono_core::store::{Store, repos};
    let _ = app.update(Message::Run(Action::OpenSettings));
    let store = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: "/home/acme/projects/a/very/long/path/to/a/repository/checkout".into(),
        name: "acme-platform-services".into(),
        default_branch: "release/2026-long-branch-name".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let settings = Settings::new(store);
    let overview = settings.overview().unwrap();
    let _ = app.update(Message::Settings(views::settings::Msg::Fetched {
        job: 1,
        result: Ok((
            views::settings::SettingsRef(std::sync::Arc::new(settings)),
            overview,
        )),
    }));
    let _ = app.update(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::SelectRepo(repo.id),
    )));
}

#[test]
fn the_repository_rows_and_their_hints_stay_inside_the_window() {
    use mono_core::settings::Setting;
    for cfg in CFGS {
        for width in [WINDOW.width, 640.0] {
            let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
            configure(&mut app, cfg);
            settings_with_repo(&mut app);
            let window = rect(0.0, 0.0, width, WINDOW.height);
            let _ = app.update(Message::Settings(views::settings::Msg::Model(
                views::settings::model::Msg::Query("Repositories".into()),
            )));
            let id = app.settings.model.selected_repo().unwrap();
            let seq = app.settings.model.next_facts();
            let facts = views::settings::model::Facts {
                installed: mono_core::diagnostics::Tool::ALL.to_vec(),
                repos: vec![(
                    id,
                    views::settings::model::RepoFacts {
                        branch: Some("release/2026-long-branch-name".into()),
                        mr: true,
                    },
                )],
            };
            let _ = app.update(Message::Settings(views::settings::Msg::Model(
                views::settings::model::Msg::Facts { seq, facts },
            )));
            let seen = texts(&app, Size::new(width, WINDOW.height));
            let name = seen
                .iter()
                .find(|s| s.text == "acme-platform-services")
                .unwrap_or_else(|| panic!("{cfg:?} at {width}: no repository row"));
            assert!(inside(name.shown, window), "{cfg:?} at {width}: {name:?}");
            let column = seen
                .iter()
                .find(|s| s.text == "tflint")
                .unwrap_or_else(|| panic!("{cfg:?} at {width}: no tflint column"));
            assert!(
                inside(column.shown, window),
                "{cfg:?} at {width}: {column:?}"
            );
            let row = Setting::BranchPattern.label();
            let label = seen
                .iter()
                .find(|s| s.text == row)
                .unwrap_or_else(|| panic!("{cfg:?} at {width}: no {row} row"));
            assert!(
                (name.bounds.x - label.bounds.x).abs() < 1.0,
                "{cfg:?} at {width}: {name:?} vs {label:?}"
            );
            assert!(inside(label.shown, window), "{cfg:?} at {width}: {label:?}");
            let per_repo = Setting::ALL
                .iter()
                .filter(|s| s.scope_kind() != mono_core::settings::ScopeKind::Global);
            let hints: Vec<_> = per_repo.map(|s| s.hint()).collect();
            let mut checked = 0;
            let hinted = |t: &str| hints.iter().any(|h| !h.is_empty() && t.ends_with(h));
            for s in seen.iter().filter(|s| hinted(&s.text)) {
                checked += 1;
                assert!(hint_whole(s, app.look), "{cfg:?} at {width}: {s:?} is cut");
                assert!(inside(s.bounds, window), "{cfg:?} at {width}: {s:?}");
            }
            assert!(checked >= 1, "{cfg:?} at {width}: {checked} repo hints");
        }
    }
}

#[derive(Clone, Debug)]
struct Input {
    text: String,
    bounds: Rectangle,
}

fn inputs(app: &App, size: Size) -> Vec<Input> {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, app.view());
    let mut found = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::TextInput { bounds, state, .. } = c {
            found.push(Input {
                text: state.text().to_owned(),
                bounds,
            });
        }
        None::<Target>
    });
    found
}

fn frame_pixels(app: &App, size: Size) -> (Vec<u8>, usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, app.view());
    ui.snapshot(&app.look.iced_theme())
        .unwrap()
        .matches_image(dir.path().join("frame.png"))
        .unwrap();
    let written = dir.path().read_dir().unwrap().next().unwrap().unwrap();
    let mut reader = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(written.path()).unwrap(),
    ))
    .read_info()
    .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    (buf, info.width as usize)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "small pixel coordinates of a test frame"
)]
fn ink_span(frame: &(Vec<u8>, usize), inner: Rectangle, fill: u32) -> Option<(f32, f32)> {
    let (px, w) = frame;
    let scale = 2.0;
    let [_, r, g, b] = fill.to_be_bytes();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let to_px = |v: f32| (v * scale).round().max(0.0) as usize;
    for y in to_px(inner.y)..to_px(inner.y + inner.height) {
        for x in to_px(inner.x)..to_px(inner.x + inner.width) {
            let at = (y * w + x) * 4;
            let Some(p) = px.get(at..at + 3) else {
                continue;
            };
            let d = u32::from(p[0].abs_diff(r))
                + u32::from(p[1].abs_diff(g))
                + u32::from(p[2].abs_diff(b));
            if d > 40 {
                let x = x as f32 / scale;
                lo = lo.min(x);
                hi = hi.max(x + 1.0 / scale);
            }
        }
    }
    (lo <= hi).then_some((lo, hi))
}

fn settings_with_profiles(app: &mut App) {
    settings_ready(app);
    let target =
        views::settings::model::Target::global(mono_core::settings::Setting::AgentProfiles);
    let _ = app.update(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::Edit(target, "bare".into()),
    )));
    let _ = app.update(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::Query("Claude profiles".into()),
    )));
}

#[test]
fn the_profile_fields_draw_their_whole_placeholder_inside_the_box() {
    let placeholders = ["add a profile", "config dir"];
    for cfg in CFGS {
        for width in [WINDOW.width, 720.0] {
            let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
            configure(&mut app, cfg);
            settings_with_profiles(&mut app);
            let size = Size::new(width, WINDOW.height);
            let frame = frame_pixels(&app, size);
            let found: Vec<Input> = inputs(&app, size)
                .into_iter()
                .filter(|i| placeholders.contains(&i.text.as_str()))
                .collect();
            assert_eq!(found.len(), 3, "{cfg:?} at {width}: {found:?}");
            for i in found {
                let whole = natural_width(app.look, &i.text, app.look.ui);
                let corner = app.look.radius_row();
                let inner = rect(
                    i.bounds.x + corner,
                    i.bounds.y + 4.0,
                    i.bounds.width - 2.0 * corner,
                    i.bounds.height - 8.0,
                );
                let (lo, hi) = ink_span(&frame, inner, app.look.bg())
                    .unwrap_or_else(|| panic!("{cfg:?} at {width}: {i:?} draws nothing"));
                assert!(
                    hi - lo + 4.0 >= whole,
                    "{cfg:?} at {width}: {:?} drawn {:.1} px of {whole:.1} in {:?}",
                    i.text,
                    hi - lo,
                    i.bounds
                );
                assert!(
                    hi + crate::kit::input::PAD <= i.bounds.x + i.bounds.width + 0.5,
                    "{cfg:?} at {width}: {:?} ink ends at {hi} in {:?}",
                    i.text,
                    i.bounds
                );
            }
        }
    }
}

#[test]
fn every_settings_section_keeps_fields_whole_and_text_uncut() {
    use mono_core::settings::Section;
    for cfg in CFGS {
        for width in [WINDOW.width, 720.0] {
            for section in Section::ALL {
                let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
                configure(&mut app, cfg);
                let size = Size::new(width, WINDOW.height);
                let under = texts(&app, size);
                settings_with_repo(&mut app);
                let _ = app.update(Message::Settings(views::settings::Msg::Model(
                    views::settings::model::Msg::Query(section.title().into()),
                )));
                let look = app.look;
                let at = format!("{cfg:?} at {width} in {}", section.title());
                for i in inputs(&app, size) {
                    if i.text == "release/2026-long-branch-name" {
                        continue;
                    }
                    let need = natural_width(look, &i.text, look.ui) + 2.0 * crate::kit::input::PAD;
                    assert!(
                        i.bounds.width >= need,
                        "{at}: field {:?} is {:.1} px, its text needs {need:.1}",
                        i.text,
                        i.bounds.width
                    );
                    assert!(
                        i.bounds.x >= 0.0 && i.bounds.x + i.bounds.width <= width,
                        "{at}: field {:?} {:?}",
                        i.text,
                        i.bounds
                    );
                }
                let card = texts(&app, size).into_iter().filter(|s| {
                    !under
                        .iter()
                        .any(|u| u.text == s.text && !disjoint(u.bounds, s.bounds))
                });
                for s in card {
                    let repo_cell = ["acme-platform-services", "release/2026-long-branch-name"]
                        .contains(&s.text.as_str())
                        || s.text.starts_with("/home/acme")
                        || s.text == "protected";
                    let cut = s.shown.width + 0.5 < s.bounds.width;
                    assert!(repo_cell || !cut, "{at}: {:?} is cut: {s:?}", s.text);
                }
            }
        }
    }
}

#[test]
fn escape_closes_the_settings_scene() {
    let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
    settings_ready(&mut app);
    assert_eq!(app.overlay, Some(Overlay::Settings));
    assert!(found(&app, "Esc closes"));
    chord(&mut app, Chord::plain(Key::Escape));
    assert_eq!(app.overlay, None);
    assert!(!found(&app, "Esc closes"));
}

fn previewed() -> (App, tokio::runtime::Runtime, RepoId) {
    let text = include_str!("../../../../../tests/fixtures/ui/preview.md");
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Sessions);
    open_text(&mut app, id, MD, text, 1);
    let m = &mut project(&mut app, id).model;
    let fx = m.update(repo_model::Msg::Preview(repo_model::PreviewMsg::Open {
        rel: MD.into(),
        group: 0,
        split: false,
    }));
    for e in fx {
        if let repo_model::Effect::PreviewParse(job) = e {
            m.update(repo_model::Msg::Preview(repo_model::PreviewMsg::Parsed {
                rel: MD.into(),
                version: job.version,
                doc: Some(Arc::new(job.run())),
            }));
        }
    }
    assert_eq!(m.tabs.active(), Some(&Tab::Preview(MD.into())));
    (app, rt, id)
}

#[test]
fn the_preview_scene_stacks_its_list_markers_and_indents_the_nested_one() {
    each_cfg(previewed, |app, id, cfg| {
        let f = scene(app, cfg, "preview");
        let mut marks: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| ["•", "☑", "1.", "2."].contains(&s.text.as_str()) && s.bounds.x > f.main.x)
            .collect();
        marks.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
        let names: Vec<&str> = marks.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(names, ["•", "•", "•", "☑", "1.", "2."], "{cfg:?}");
        let rows: Vec<Rectangle> = marks.iter().map(|s| s.bounds).collect();
        assert!(row_order(&rows), "{cfg:?}: markers top-down");
        assert!(
            marks[1].bounds.x > marks[0].bounds.x + 8.0,
            "{cfg:?}: the nested bullet is indented"
        );
        for r in &rows {
            assert!(inside(*r, f.main), "{cfg:?}: {r:?}");
        }
        let (preview, source) = (f.get("Preview").bounds, f.get("Source").bounds);
        assert!(
            disjoint(preview, source) && preview.x < source.x,
            "{cfg:?}: the toggle"
        );
        assert!(inside(source, f.main), "{cfg:?}");
        let doc = project(app, id)
            .model
            .previews
            .get(MD)
            .and_then(|p| p.doc.clone());
        assert!(
            doc.is_some_and(|d| d.blocks.len() >= 8),
            "{cfg:?}: the document parsed"
        );
    });
}

#[test]
fn the_source_segment_swaps_the_preview_back_to_the_file() {
    let (mut app, _rt, id) = previewed();
    let msgs = clicked(&app, "Source");
    apply(&mut app, msgs);
    assert_eq!(
        project(&mut app, id).model.tabs.active(),
        Some(&Tab::File(MD.into()))
    );
}

fn searched() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    found_two(&mut app, id);
    (app, rt, id)
}

#[test]
fn the_search_scene_numbers_its_rows_down_and_keeps_the_bar_buttons_apart() {
    use crate::testing::ph;
    each_cfg(searched, |app, id, cfg| {
        let f = scene(app, cfg, "search");
        let l = app.look;
        let pad = crate::kit::row::PAD;
        let room = main_room(l, f.main);
        assert_eq!(
            project(app, id).model.tabs.active(),
            Some(&Tab::Search),
            "{cfg:?}"
        );
        let [case, word, pattern] = [Ui::TextAa, Ui::TextUnderline, Ui::Asterisk].map(ph);
        let labels = [
            case.as_str(),
            word.as_str(),
            pattern.as_str(),
            "Filters",
            "Replace",
            "1/2",
        ];
        let bar: Vec<Rectangle> = labels.iter().map(|t| f.get_in(t, f.main).bounds).collect();
        assert!(first_overlap(&bar).is_none(), "{cfg:?}: option buttons");
        assert!(
            bar.windows(2)
                .all(|w| w[0].x < w[1].x && on_line(w[0], w[1])),
            "{cfg:?}: one line, left to right"
        );
        for b in &bar {
            assert!(inside(*b, f.main), "{cfg:?}: search bar {b:?}");
        }
        for g in &bar[..3] {
            assert!((g.height - l.icon()).abs() < 0.5, "{cfg:?}: 16 px glyph");
        }
        let input = bounds_of(app, iced::widget::Id::new("search-query")).unwrap();
        assert!((input.height - l.ctrl()).abs() < 0.5, "{cfg:?}: {input:?}");
        assert!(on_line(input, bar[0]), "{cfg:?}: the toolbar is one row");
        assert!(input.x + input.width < bar[0].x, "{cfg:?}: box, then tools");
        let count = bar[5];
        assert!(
            count.x + count.width <= room.x + room.width - pad + 0.5,
            "{cfg:?}: 8 px sides"
        );
        let name = f.get_in("a.txt", f.main).bounds;
        assert!(name.y > input.y + input.height, "{cfg:?}: under the bar");
        assert!(name.height < l.ui * 1.4, "{cfg:?}: meta text {name:?}");
        let head: Vec<Rectangle> = [
            ph(Ui::CaretDown),
            "a.txt".into(),
            "2".into(),
            ph(Ui::ArrowSquareOut),
        ]
        .iter()
        .map(|t| {
            in_main(&f, t)
                .into_iter()
                .find(|s| on_line(s.bounds, name) && s.bounds.y > input.y)
                .unwrap_or_else(|| panic!("{cfg:?}: {t:?} on the head"))
                .bounds
        })
        .collect();
        assert!(
            head.windows(2).all(|w| w[0].x + w[0].width <= w[1].x),
            "{cfg:?}: caret, name, count, open"
        );
        assert!((head[0].x - room.x - pad).abs() < 0.5, "{cfg:?}: 8 px in");
        let clear = room.x + room.width - pad - crate::kit::row::SCROLLBAR;
        assert!(
            head[3].x + head[3].width <= clear + 0.5,
            "{cfg:?}: Open File clear of the scroller"
        );
        let nos: Vec<Rectangle> = ["1", "2", "3", "4", "7", "8", "9"]
            .iter()
            .map(|t| {
                in_main(&f, t)
                    .into_iter()
                    .find(|s| s.bounds.y > name.y + 1.0)
                    .unwrap_or_else(|| panic!("{cfg:?}: line {t}"))
                    .bounds
            })
            .collect();
        assert!(row_order(&nos), "{cfg:?}: context lines top-down");
        assert!(
            (nos[0].y - name.y - l.row_h()).abs() < 1.0,
            "{cfg:?}: the head is a row high"
        );
        for w in nos[..4].windows(2) {
            assert!((w[1].y - w[0].y - l.row_h()).abs() < 0.5, "{cfg:?}: pitch");
        }
        let edge = f.get_in(&ph(Ui::ArrowLineDown), f.main).bounds;
        assert!(
            (edge.height - l.icon_sm()).abs() < 0.5,
            "{cfg:?}: 14 px edge"
        );
        let tab = f.starting("Project ");
        assert_eq!(tab.len(), 1, "{cfg:?}");
        assert!(
            tab[0].text.ends_with("· 2") || tab[0].text.contains('…'),
            "{cfg:?}: {}",
            tab[0].text
        );
    });
}

#[test]
fn ctrl_shift_f_again_keeps_one_search_tab_and_escape_leaves_it() {
    each_cfg(searched, |app, id, cfg| {
        chord(app, Chord::ctrl_shift(Key::Char('f')));
        let count = |app: &mut App| {
            project(app, id).model.tabs.layout().groups()[0]
                .tabs
                .iter()
                .filter(|t| **t == Tab::Search)
                .count()
        };
        assert_eq!(count(app), 1, "{cfg:?}");
        chord(app, Chord::plain(Key::Escape));
        assert_eq!(count(app), 1, "{cfg:?}: Esc closes no tab");
        let m = &project(app, id).model;
        assert_eq!(m.tabs.active(), Some(&Tab::Search), "{cfg:?}");
        assert_eq!(m.search.fields.text, "row", "{cfg:?}: the query stays");
        let f = scene(app, cfg, "search after Esc");
        let input = bounds_of(app, iced::widget::Id::new("search-query")).unwrap();
        assert!(inside(input, f.main), "{cfg:?}: {input:?}");
        assert!((input.height - app.look.ctrl()).abs() < 0.5, "{cfg:?}");
        assert!(f.get_in("a.txt", f.main).bounds.y > input.y, "{cfg:?}");
    });
}

#[test]
fn the_branches_scene_opens_a_popover_whose_rows_and_buttons_stay_inside_it() {
    for cfg in CFGS {
        let (mut app, _rt, id) = loaded_on(WorkspaceTab::Sessions);
        configure(&mut app, cfg);
        let over = overlay_of(&mut app, |a| {
            let _ = a.update(Message::Run(Action::Branches));
        });
        assert!(
            project(&mut app, id).model.branch_state.popover().is_some(),
            "{cfg:?}"
        );
        overlay_sane(&over, "branches");
        let chip = bounds_of(&app, super::super::titlebar::chip_id()).expect("the chip");
        let card = bounds_of(&app, iced::widget::Id::new(crate::views::repo::POPOVER_ID))
            .expect("the card");
        assert!(
            (card.x - chip.x).abs() < 1.0,
            "{cfg:?}: {card:?} under {chip:?}"
        );
        assert!(
            (card.y - (chip.y + chip.height + 4.0)).abs() < 1.0,
            "{cfg:?}: {card:?} under {chip:?}"
        );
        assert!(
            inside(card, rect(0.0, 0.0, WINDOW.width, WINDOW.height)),
            "{cfg:?}"
        );
        assert!(
            card.height <= WINDOW.height * 0.6 + 0.5,
            "{cfg:?}: {card:?}"
        );
        for s in &over {
            assert!(
                inside(s.bounds, card),
                "{cfg:?}: {} leaves the card",
                s.text
            );
        }
        let at = |t: &str| {
            over.iter()
                .find(|s| s.text == t)
                .unwrap_or_else(|| panic!("{cfg:?}: no {t}"))
                .bounds
        };
        let rows = [
            at("Local branches"),
            at("old"),
            at("Remote branches"),
            at("origin/feature/login"),
            at("origin/old"),
        ];
        assert!(row_order(&rows), "{cfg:?}: sections and rows top-down");
        let (tab_a, tab_b) = (at("Branches"), at("Stashes (0)"));
        assert!(
            disjoint(tab_a, tab_b) && tab_a.x < tab_b.x,
            "{cfg:?}: the two tabs"
        );
        let edge = over
            .iter()
            .map(|s| s.bounds.x + s.bounds.width)
            .fold(0.0, f32::max);
        let dots = ph(Ui::DotsThree);
        let more: Vec<&Seen> = over.iter().filter(|s| s.text == dots).collect();
        assert_eq!(more.len(), 3, "{cfg:?}: a menu button per row");
        for m in more {
            assert!(
                (m.bounds.x + m.bounds.width - edge).abs() < 8.0,
                "{cfg:?}: buttons share the right edge"
            );
        }
    }
}

#[test]
fn the_stashes_tab_and_escape_work_in_the_branches_scene() {
    use repo_model::PopTab;
    let (mut app, _rt, id) = loaded_on(WorkspaceTab::Sessions);
    let _ = app.update(Message::Run(Action::Branches));
    let msgs = clicked(&app, "Stashes (0)");
    apply(&mut app, msgs);
    assert_eq!(
        project(&mut app, id)
            .model
            .branch_state
            .popover()
            .unwrap()
            .tab,
        PopTab::Stashes
    );
    chord(&mut app, Chord::plain(Key::Escape));
    assert!(project(&mut app, id).model.branch_state.popover().is_none());
}

fn finding() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = with_open(RUST.0, rust_text(), RUST.1)();
    let group = project(&mut app, id).model.tabs.focus_group();
    let m = &mut project(&mut app, id).model;
    m.update(repo_model::Msg::Bar {
        group,
        act: repo_model::BarAct::Open(repo_model::BarKind::Find),
    });
    let fx = m.update(repo_model::Msg::Bar {
        group,
        act: repo_model::BarAct::Query("Bus".into()),
    });
    for e in fx {
        if let repo_model::Effect::Find(group, rel, job) = e {
            let found = Arc::new(job.run());
            m.update(repo_model::Msg::Found { group, rel, found });
        }
    }
    (app, rt, id)
}

#[test]
fn the_find_scene_keeps_the_bar_in_one_row_under_the_crumbs() {
    each_cfg(finding, |app, id, cfg| {
        let f = scene(app, cfg, "find");
        let bar = rects(&f, &["Aa", "W", "2 matches", "↑", "↓"]);
        assert!(first_overlap(&bar).is_none(), "{cfg:?}");
        assert!(
            bar.windows(2)
                .all(|w| w[0].x < w[1].x && (w[0].y - w[1].y).abs() < 2.0),
            "{cfg:?}: one row, left to right"
        );
        let crumb = f.get_in("core", f.main).bounds;
        assert!(row_order(&[crumb, bar[0]]), "{cfg:?}: crumbs, then the bar");
        for b in &bar {
            assert!(inside(*b, f.main), "{cfg:?}: {b:?}");
        }
        let group = project(app, id).model.tabs.focus_group();
        assert!(
            project(app, id).model.editors.bars.contains_key(&group),
            "{cfg:?}"
        );
    });
}

#[test]
fn escape_closes_the_find_bar() {
    let (mut app, _rt, id) = finding();
    let group = project(&mut app, id).model.tabs.focus_group();
    chord(&mut app, Chord::plain(Key::Escape));
    assert!(
        !project(&mut app, id)
            .model
            .editors
            .bars
            .contains_key(&group)
    );
    assert!(!found(&app, "2 matches"));
}

fn tabs_scene() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = explorer();
    open_text(&mut app, id, RUST.0, &rust_text(), RUST.1);
    type_at_end(&mut app, id, RUST.0, "edited, not saved");
    let v = project(&mut app, id);
    for (rel, pin) in [(README, true), ("a.txt", false)] {
        let _ = v.apply(if pin {
            repo_model::Msg::PinFile(rel.into())
        } else {
            repo_model::Msg::OpenFile(rel.into())
        });
        let doc = Arc::new(crate::testing::editor_model(rel, "text\n"));
        let _ = v.apply(repo_model::Msg::DocLoaded(rel.into(), Ok(doc)));
    }
    (app, rt, id)
}

fn project_menu() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, ids) = with_projects(&["acme"]);
    open_menu(&mut app, ids[0]);
    let items = app.rail.model.menu_items();
    let sub = items
        .iter()
        .position(|i| matches!(i, menu::Item::Sub { label, .. } if label == "Move to group"))
        .expect("the group submenu");
    let _ = app.update(rail_msg(projects::model::Msg::Menu(menu::Msg::Open(vec![
        sub,
    ]))));
    (app, rt, ids[0])
}

fn span(texts: &[Seen]) -> f32 {
    let left = texts.iter().map(|s| s.bounds.x).fold(f32::MAX, f32::min);
    let right = texts
        .iter()
        .map(|s| s.bounds.x + s.bounds.width)
        .fold(0.0, f32::max);
    right - left
}

fn one_line_each(over: &[Seen], labels: &[&str], ui: f32, what: &str) {
    let mut rows = Vec::new();
    for l in labels {
        let s = over
            .iter()
            .find(|s| s.text == *l)
            .unwrap_or_else(|| panic!("{what}: no {l:?}"));
        assert!(s.height < ui * 1.9, "{what}: {l:?} wrapped, {:?}", s.bounds);
        rows.push(s.bounds);
    }
    assert!(row_order(&rows), "{what}: rows top-down");
}

#[test]
fn the_project_menu_grows_with_the_font_and_never_wraps_a_label() {
    let labels = [
        "Choose logo…",
        "Choose background image…",
        "Move to group",
        "Pin project",
        "Open containing folder",
        "Open in editor",
        "Mute notifications",
        "Notification settings",
        "Archive",
        "Delete…",
    ];
    let mut widths = Vec::new();
    for cfg in [CFGS[0], CFGS[1]] {
        let (mut app, _rt, ids) = with_projects(&["acme"]);
        configure(&mut app, cfg);
        let over = overlay_of(&mut app, |a| open_menu(a, ids[0]));
        in_window(&over, "project menu");
        one_line_each(&over, &labels, cfg.ui, &format!("{cfg:?}"));
        widths.push(span(&over));
    }
    assert!(
        widths[1] > widths[0],
        "the panel follows the font: {widths:?}"
    );
}

#[test]
fn the_group_submenu_opens_beside_its_parent_and_escape_steps_back() {
    for cfg in [CFGS[0], CFGS[1]] {
        let (mut app, _rt, _id) = project_menu();
        configure(&mut app, cfg);
        let f = frame(&app);
        let (parent, sub) = (f.get("Move to group").bounds, f.get("No group").bounds);
        assert!(
            sub.x >= parent.x + parent.width - 1.0,
            "{cfg:?}: the submenu sits right of its row"
        );
        assert!(
            inside(sub, rect(0.0, 0.0, WINDOW.width, WINDOW.height)),
            "{cfg:?}"
        );
        let menu = app.rail.model.menu().expect("the menu is open");
        assert_eq!(menu.nav.path().len(), 2, "{cfg:?}");
    }
    let (mut app, _rt, _id) = project_menu();
    let _ = app.update(key(Key::Escape));
    let depth = app.rail.model.menu().map_or(0, |m| m.nav.path().len());
    assert!(depth < 2, "one Esc leaves the submenu");
}

#[test]
fn the_explorer_menu_scene_stacks_its_rows_and_aligns_the_hints() {
    for cfg in [CFGS[0], CFGS[1]] {
        let (mut app, _rt, id) = tabs_scene();
        configure(&mut app, cfg);
        let over = overlay_of(&mut app, |a| {
            let _ = project(a, id).apply(repo_model::Msg::ExplorerMenu {
                path: Some("a.txt".into()),
                at: (260.0, 200.0),
            });
        });
        assert!(
            project(&mut app, id).model.explorer.menu.is_some(),
            "{cfg:?}"
        );
        in_window(&over, "explorer menu");
        let labels = [
            "New File",
            "New Folder",
            "Reveal in File Manager",
            "Cut",
            "Copy",
            "Paste",
            "Rename",
            "Trash",
        ];
        one_line_each(&over, &labels, cfg.ui, &format!("{cfg:?}"));
        let right = over
            .iter()
            .map(|s| s.bounds.x + s.bounds.width)
            .fold(0.0, f32::max);
        for hint in [
            crate::keymap::keys("Ctrl+N").as_str(),
            "F2",
            crate::keymap::keys("Ctrl+Delete").as_str(),
        ] {
            let h = over.iter().find(|s| s.text == hint).unwrap().bounds;
            assert!(
                (h.x + h.width - right).abs() < 1.0,
                "{cfg:?}: {hint} sits on the right edge"
            );
        }
        chord(&mut app, Chord::plain(Key::Escape));
        assert!(
            project(&mut app, id).model.explorer.menu.is_none(),
            "{cfg:?}: Esc closes it"
        );
    }
}

#[test]
fn the_tabs_scene_keeps_titles_in_order_marks_the_unsaved_one_and_the_preview() {
    each_cfg(tabs_scene, |app, id, cfg| {
        let f = scene(app, cfg, "tabs");
        let strip: Vec<Rectangle> = ["events.rs", "README.md", "a.txt"]
            .iter()
            .map(|t| f.get_in(t, f.main).bounds)
            .collect();
        assert!(
            strip.iter().all(|b| b.y < f.main.y + 40.0),
            "{cfg:?}: the three titles are in the strip"
        );
        assert!(
            strip.windows(2).all(|w| w[0].x + w[0].width < w[1].x),
            "{cfg:?}: left to right"
        );
        let dot = bounds_of(app, crate::app::strip::dot_id()).expect("the unsaved dot");
        assert!(
            dot.x > strip[0].x + strip[0].width && dot.x < strip[1].x,
            "{cfg:?}: the dot closes the unsaved tab"
        );
        assert_eq!(
            f.seen
                .iter()
                .filter(|s| s.text == ph(Ui::X) && s.bounds.y >= f.main.y)
                .count(),
            1,
            "{cfg:?}: a cross on the active tab only"
        );
        let m = &project(app, id).model;
        assert!(m.tabs.is_preview(&Tab::File("a.txt".into())), "{cfg:?}");
        assert!(!m.tabs.is_preview(&Tab::File(README.into())), "{cfg:?}");
        assert!(m.editors.model(RUST.0).unwrap().is_dirty(), "{cfg:?}");
    });
}

fn black_general() -> mono_core::settings::GeneralSettings {
    use mono_core::settings::{GeneralSettings, Settings, Theme};
    let settings = Settings::new(mono_core::store::Store::open_in_memory().unwrap());
    GeneralSettings {
        theme: Theme::Black,
        ..GeneralSettings::load(&settings).unwrap()
    }
}

#[test]
fn the_black_scene_changes_colours_and_no_geometry() {
    for cfg in CFGS {
        let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
        configure(&mut app, cfg);
        let grey = scene(&app, cfg, "one");
        assert!(!(app.look.theme == mono_core::settings::Theme::Black));
        let _ = app.update(Message::Settings(views::settings::Msg::General(
            black_general(),
        )));
        assert!(
            (app.look.theme == mono_core::settings::Theme::Black),
            "{cfg:?}: the General section reached the look"
        );
        assert!(
            (app.look.ui - 13.0).abs() < f32::EPSILON,
            "{cfg:?}: the stored font size came with it"
        );
        configure(&mut app, cfg);
        let black = scene(&app, cfg, "black");
        assert_eq!(
            app.look.iced_theme().palette().background,
            color(theme::BG_BLACK)
        );
        assert_eq!(grey.seen.len(), black.seen.len(), "{cfg:?}");
        for (a, b) in grey.seen.iter().zip(&black.seen) {
            assert_eq!(a.text, b.text, "{cfg:?}");
            assert!(
                (a.bounds.x - b.bounds.x).abs() < 0.5 && (a.bounds.y - b.bounds.y).abs() < 0.5,
                "{cfg:?}: {:?} moved from {:?} to {:?}",
                a.text,
                a.bounds,
                b.bounds
            );
        }
    }
}

#[test]
fn the_grey_section_puts_the_grey_look_back() {
    let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
    let _ = app.update(Message::Settings(views::settings::Msg::General(
        black_general(),
    )));
    assert_eq!(app.look.theme, mono_core::settings::Theme::Black);
    let mut grey = black_general();
    grey.theme = mono_core::settings::Theme::Stone;
    let _ = app.update(Message::Settings(views::settings::Msg::General(grey)));
    assert!(!(app.look.theme == mono_core::settings::Theme::Black));
}

fn board_scene() -> (App, tokio::runtime::Runtime, RepoId) {
    board_scene_with(0)
}

fn board_scene_with(extra: usize) -> (App, tokio::runtime::Runtime, RepoId) {
    use crate::views::board::model::{Msg as B, build, layout};
    use mono_core::domain::{Stage, Task, TaskId, TaskSource};
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Sessions);
    let task = |title: &str, parent: Option<TaskId>, stage| Task {
        id: TaskId::new(),
        parent,
        source: TaskSource::Local,
        title: title.into(),
        purpose: String::new(),
        stage,
        tags: vec![],
        blocked_by: vec![],
    };
    let mut root = task("Board view", None, Stage::Doing);
    root.source = TaskSource::Linear {
        identifier: "ENG-1".into(),
        url: "https://example.com/ENG-1".into(),
    };
    root.purpose = "The task tree across repositories.".into();
    let kid = task("Dependency edges", Some(root.id), Stage::Review);
    let mut late = task("Sprint calendar", None, Stage::Todo);
    late.blocked_by = vec![root.id];
    let repo = mono_core::domain::Repo {
        id,
        path: "/nonexistent/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    let _ = app.update(Message::Run(Action::OpenPage(Page::Board)));
    let mut tasks = vec![root.clone(), kid, late];
    for n in 0..extra {
        let mut t = task(&format!("Task {n}"), None, Stage::Todo);
        t.blocked_by = vec![root.id];
        tasks.push(t);
    }
    let doc = build(tasks, vec![], vec![repo]);
    let expanded: crate::widgets::tree::Expanded<TaskId> = [root.id].into_iter().collect();
    let laid = layout(&doc, &expanded);
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        B::Loaded {
            generation: 1,
            seq: 0,
            result: Ok((Arc::new(doc), Arc::new(laid))),
        },
    ))));
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        B::Select(root.id),
    ))));
    (app, rt, id)
}

fn natural_width(look: Look, text: &str, size: f32) -> f32 {
    let mut ui: iced_test::Simulator<'_, Message> =
        crate::testing::simulator(look.text(text.to_owned()).size(size));
    ui.find(text).unwrap().bounds().width
}

fn board_row(f: &Frame, name: &str, stacked: bool) -> Rectangle {
    let key = |s: &&Seen| if stacked { s.bounds.y } else { s.bounds.x };
    f.seen
        .iter()
        .filter(|s| s.text == name && inside(s.bounds, f.main))
        .min_by(|a, b| key(a).total_cmp(&key(b)))
        .unwrap_or_else(|| panic!("no tree row {name:?}"))
        .bounds
}

fn widget_bounds(app: &App, id: &'static str) -> Rectangle {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    ui.find(iced::widget::Id::new(id)).unwrap().bounds()
}

#[test]
fn the_board_scene_stacks_its_tree_and_detail_and_keeps_the_stage_ladder_whole() {
    each_cfg(board_scene, |app, _, cfg| {
        let f = scene(app, cfg, "board");
        let look = app.look;
        let gap = crate::kit::block::GAP;
        let inset = crate::kit::block::inset(look);
        let page = rect(
            f.main.x + gap,
            f.main.y + gap,
            f.main.width - 2.0 * gap,
            f.main.height - 2.0 * gap,
        );
        let stacked = board::stacked(look, page.width);
        let count = f.seen.iter().find(|s| s.text.ends_with(" tasks")).unwrap();
        let mid = count.bounds.y + count.bounds.height / 2.0;
        let bar = mid + look.ctrl() / 2.0;
        let pad = crate::kit::row::PAD;
        assert!(
            (count.bounds.x - page.x - inset - pad).abs() < 0.5,
            "{cfg:?}"
        );
        let names = ["Board view", "Dependency edges", "Sprint calendar"];
        let rows: Vec<Rectangle> = names.iter().map(|n| board_row(&f, n, stacked)).collect();
        assert!(rows[0].y >= bar, "{cfg:?}: rows under the toolbar");
        for w in rows.windows(2) {
            let pitch = w[1].y - w[0].y;
            assert!((pitch - look.row_h()).abs() < 0.5, "{cfg:?}: pitch {pitch}");
        }
        let laid = app.pages.board.model.layout.get().unwrap();
        let gutter = page.x + inset + crate::widgets::virtual_list::px(laid.lanes(), look.lane());
        assert!(laid.lanes() > 0, "the scene has an edge");
        for (n, r) in names.iter().zip(&rows) {
            assert!(r.x >= gutter, "{cfg:?}: {n:?} over the gutter");
            let natural = natural_width(look, n, look.ui);
            assert!(r.width >= natural - 0.5, "{cfg:?}: {n:?} cut");
        }
        let detail = if stacked {
            let top = bar + inset + gap;
            let body = page.y + page.height - top;
            let half = (body - gap) / 2.0;
            let y = top + half + gap;
            rect(page.x, y - 1.0, page.width, page.y + page.height - y + 1.0)
        } else {
            let w = board::detail_w(look);
            rect(page.x + page.width - w, page.y, w, page.height)
        };
        let column = [
            "Stage",
            "Purpose",
            "Tags",
            "Notes",
            "Blocked by",
            "Workstreams",
        ];
        let heads: Vec<(&str, Rectangle)> = column
            .iter()
            .filter_map(|t| {
                let s = f
                    .seen
                    .iter()
                    .find(|s| s.text == *t && inside(s.bounds, detail))?;
                Some((*t, s.bounds))
            })
            .collect();
        assert!(heads.len() >= 2, "{cfg:?}: Stage and Purpose drawn");
        assert_eq!(heads[1].0, "Purpose", "{cfg:?}");
        let rects: Vec<Rectangle> = heads.iter().map(|h| h.1).collect();
        assert!(row_order(&rects), "{cfg:?}: detail sections top-down");
        if !stacked {
            assert_eq!(heads.len(), column.len(), "{cfg:?}: all drawn");
        }
        let ladder = widget_bounds(app, board::LADDER_ID);
        assert!(inside(ladder, detail), "{cfg:?}: {ladder:?} in {detail:?}");
        let gap = crate::kit::section::GAP;
        let lines = ((ladder.height + gap) / (look.chip() + gap)).round();
        let fits = lines * look.chip() + (lines - 1.0) * gap;
        assert!((ladder.height - fits).abs() < 0.5, "{cfg:?}: {ladder:?}");
        let mut chips = Vec::new();
        for word in ["todo", "doing", "review", "merged", "deployed", "verified"] {
            let chip = f
                .seen
                .iter()
                .find(|s| s.text == word && inside(s.bounds, ladder))
                .unwrap_or_else(|| panic!("{cfg:?}: no ladder chip {word:?}"));
            let natural = natural_width(look, word, look.meta());
            assert!(
                chip.bounds.width >= natural - 0.5,
                "{cfg:?}: {word:?} is squeezed to {} of {natural}",
                chip.bounds.width
            );
            chips.push(chip.bounds);
        }
        assert!(first_overlap(&chips).is_none(), "{cfg:?}: chips overlap");
        for c in &chips {
            let line = ((c.y - ladder.y) / (look.chip() + gap)).floor();
            let mid = ladder.y + line * (look.chip() + gap) + look.chip() / 2.0;
            let centre = c.y + c.height / 2.0;
            assert!((centre - mid).abs() < 1.0, "{cfg:?}: {c:?} off its line");
        }
        if !stacked && cfg.ui <= 13.0 {
            assert!(lines >= 2.0, "{cfg:?}: the ladder wraps in the side pane");
        }
    });
}

#[test]
fn a_row_press_selects_the_task_on_the_board_scene() {
    let (mut app, _rt, _id) = board_scene();
    let before = frame(&app);
    let stacked = board::stacked(app.look, before.main.width);
    let row = board_row(&before, "Sprint calendar", stacked);
    let msgs = clicked(&app, "Sprint calendar");
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Page(pages::Msg::Board(board::Msg::Model(
                crate::views::board::model::Msg::Select(_)
            )))]
        ),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    let picked = app.pages.board.model.selected_doc().unwrap();
    assert_eq!(picked.task.title, "Sprint calendar");
    let after = frame(&app);
    let moved = board_row(&after, "Sprint calendar", stacked);
    assert!((moved.y - row.y).abs() < 0.5, "the row stays put");
    let titles = after.seen.iter().filter(|s| s.text == "Sprint calendar");
    assert_eq!(titles.count(), 2, "the row and the detail's title");
}

#[test]
fn the_gutter_cells_keep_the_row_pitch_at_sixteen_pixels_and_after_a_scroll() {
    let cfg = Cfg {
        ui: 16.0,
        narrow: false,
    };
    let (mut app, _rt, _id) = board_scene_with(60);
    configure(&mut app, cfg);
    let look = app.look;
    let cells = |app: &App| {
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
        (0..64)
            .filter_map(|ix| Some((ix, ui.find(board::gutter_id(ix)).ok()?.bounds())))
            .collect::<Vec<_>>()
    };
    let check = |cells: &[(usize, Rectangle)], what: &str| {
        assert!(cells.len() > 2, "{what}: {cells:?}");
        for (ix, b) in cells {
            assert!(
                (b.height - look.row_h()).abs() < 0.5,
                "{what}: cell {ix} {b:?}"
            );
        }
        for w in cells.windows(2) {
            let pitch = w[1].1.y - w[0].1.y;
            assert!((pitch - look.row_h()).abs() < 0.5, "{what}: pitch {pitch}");
        }
    };
    let before = cells(&app);
    check(&before, "at rest");
    assert_eq!(before[0].0, 0, "the first row first");
    let row = board_row(&frame(&app), "Sprint calendar", false);
    let msgs = {
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
        ui.point_at(iced::Point::new(row.x, row.y + row.height / 2.0));
        let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
            delta: iced::mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
        })]);
        ui.into_messages().collect::<Vec<_>>()
    };
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Message::Page(pages::Msg::Board(board::Msg::Scrolled(_))))),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    let after = cells(&app);
    check(&after, "after a scroll");
    assert!(after[0].0 > 0, "scrolled: {after:?}");
}

fn calendar_scene() -> (App, tokio::runtime::Runtime, RepoId) {
    use crate::views::calendar::model::Msg as C;
    use mono_agents::linear::sprint::Which;
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Sessions);
    let _ = app.update(Message::Run(Action::OpenPage(Page::Calendar)));
    let mut doc =
        crate::views::calendar::captured::doc(&mono_core::zone::LocalZone::utc()).unwrap();
    let first = doc.issues.iter().find(|i| i.child_count == 0).unwrap();
    let problem = mono_core::rules::hygiene::Problem {
        code: mono_core::rules::hygiene::Code::NoDue,
        label: "no due date".into(),
        hint: "Set a due date.".into(),
    };
    let mut patched = (*doc).clone();
    patched.problems.insert(first.id.clone(), vec![problem]);
    doc = Arc::new(patched);
    let leaf = doc.issues.iter().find(|i| i.child_count == 0).unwrap();
    let day = time::macros::date!(2026 - 10 - 13);
    let spent = crate::views::calendar::model::tests::entry_for(&leaf.id, day, 47.0);
    let hours = crate::views::calendar::model::hours::HoursDoc {
        entries: vec![spent],
        ..Default::default()
    }
    .with_figures(&doc);
    let _ = app.update(Message::Page(pages::Msg::Calendar(calendar::Msg::Model(
        C::Loaded {
            generation: 1,
            which: Which::Active,
            result: Ok(doc),
        },
    ))));
    let _ = app.update(Message::Page(pages::Msg::Calendar(calendar::Msg::Model(
        C::HoursLoaded {
            ask: 1,
            result: Ok(Arc::new(hours)),
        },
    ))));
    (app, rt, id)
}

fn boxes(app: &App) -> Vec<Rectangle> {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    let mut out = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Container { bounds, .. } = c {
            out.push(bounds);
        }
        None::<Target>
    });
    out
}

fn box_of(boxes: &[Rectangle], text: Rectangle) -> Rectangle {
    boxes
        .iter()
        .filter(|b| inside(text, **b) && b.x < text.x - 0.5)
        .filter(|b| b.x + b.width > text.x + text.width + 0.5)
        .min_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
        .copied()
        .unwrap_or_else(|| panic!("no box around {text:?}"))
}

fn chip_box(look: Look, boxes: &[Rectangle], what: &str, text: Rectangle) {
    let b = box_of(boxes, text);
    assert!((b.height - look.chip()).abs() < 0.5, "{what}: box {b:?}");
    let pad = crate::kit::section::PAD;
    assert!(b.width >= text.width + 2.0 * pad - 0.5, "{what}: {b:?}");
    assert!(
        (b.center_y() - text.center_y()).abs() < 1.0,
        "{what}: centred"
    );
}

#[test]
fn the_calendar_scene_keeps_the_header_in_one_row_and_each_card_in_its_day() {
    use crate::icons::ui::Ui;
    each_cfg(calendar_scene, |app, _, cfg| {
        let f = scene(app, cfg, "calendar");
        let look = app.look;
        let ph = |i| crate::testing::ph(i);
        let fix = app.pages.calendar.model.doc.get().unwrap().problems.len();
        assert!(fix > 0, "the captured cycle has problems");
        let fix = format!("{fix} to fix");
        let parts = [
            "Cycle #76",
            "12.10–16.10",
            "45h / 40h",
            "plan 45h ·",
            "spent 47h",
            "+2h over",
            fix.as_str(),
        ];
        let boxes = boxes(app);
        let tools: Vec<String> = [
            Ui::CaretLeft,
            Ui::CalendarDot,
            Ui::CaretRight,
            Ui::ArrowsClockwise,
            Ui::CalendarPlus,
        ]
        .into_iter()
        .map(ph)
        .collect();
        let band = widget_bounds(app, crate::views::calendar::HEADER_ID);
        assert!((band.height - look.row2()).abs() < 0.5, "{cfg:?}: {band:?}");
        assert!(inside(band, f.main), "{cfg:?}: {band:?}");
        let shown = parts.iter().take_while(|p| f.has(p)).count();
        assert!(parts[shown..].iter().all(|p| !f.has(p)), "{cfg:?}");
        if !cfg.narrow && cfg.ui <= 13.0 {
            assert_eq!(shown, parts.len(), "{cfg:?}: all fit at the default width");
        }
        let mut labels: Vec<&str> = parts[..shown].to_vec();
        labels.extend(tools.iter().map(String::as_str));
        let head = rects(&f, &labels);
        assert!(first_overlap(&head).is_none(), "{cfg:?}: header");
        assert!(
            head.windows(2).all(|w| w[0].x + w[0].width <= w[1].x + 0.5),
            "{cfg:?}: header left to right"
        );
        let mid = band.center_y();
        for (t, b) in labels.iter().zip(&head) {
            assert!(inside(*b, band), "{cfg:?}: {t:?} {b:?} leaves the header");
            assert!(
                (b.center_y() - mid).abs() < 1.0,
                "{cfg:?}: {t:?} off the row"
            );
        }
        for tag in ["+2h over", fix.as_str()] {
            if f.has(tag) {
                chip_box(look, &boxes, tag, f.get(tag).bounds);
            }
        }
        for t in &parts[1..shown] {
            let natural = natural_width(look, t, look.meta());
            let w = f.get(t).bounds.width;
            assert!(w >= natural - 0.5, "{cfg:?}: {t:?} cut to {w} of {natural}");
        }
        let days = ["Mon", "Tue", "Wed", "Thu", "Fri"];
        let heads = rects(&f, &days);
        assert!(
            heads
                .windows(2)
                .all(|w| (w[0].y - w[1].y).abs() < 1.0 && w[0].x < w[1].x),
            "{cfg:?}: one row of days"
        );
        for (day, badge) in heads.iter().zip(["8/8", "8/8", "12/8", "11/8", "6/8"]) {
            let b = f
                .seen
                .iter()
                .find(|s| s.text == badge && s.bounds.x > day.x)
                .unwrap_or_else(|| panic!("{cfg:?}: no badge {badge}"));
            assert!(
                (b.bounds.center_y() - day.center_y()).abs() < 1.0,
                "{cfg:?}"
            );
            chip_box(look, &boxes, badge, b.bounds);
        }
        let epics = f.get("Epics in this cycle").bounds;
        assert!(
            row_order(&[head[0], epics, heads[0]]),
            "{cfg:?}: header, epics, days"
        );
        let edges: Vec<f32> = heads
            .iter()
            .map(|h| h.x - 4.0)
            .chain([f.main.x + f.main.width])
            .collect();
        for s in f.seen.iter().filter(|s| {
            s.bounds.y > heads[0].y + heads[0].height
                && s.bounds.y < f.status.y
                && s.bounds.x >= edges[0]
        }) {
            let col = edges
                .windows(2)
                .position(|w| s.bounds.x >= w[0] && s.bounds.x < w[1])
                .unwrap();
            assert!(
                s.bounds.x + s.bounds.width <= edges[col + 1] + 0.5,
                "{cfg:?}: {:?} runs out of its day into the next",
                s.text
            );
        }
        let thu = (heads[3].x - 4.0, edges[4]);
        let in_thu = |t: &str| {
            f.seen
                .iter()
                .find(|s| s.text == t && s.bounds.x >= thu.0 && s.bounds.x < thu.1)
                .map_or_else(|| panic!("{cfg:?}: {t:?} not on Thursday"), |s| s.bounds)
        };
        let tags = ["Done", "Label 1", "Label 2"].map(in_thu);
        assert!(first_overlap(&tags).is_none(), "{cfg:?}: tags overlap");
        for (t, b) in ["Done", "Label 1", "Label 2"].iter().zip(&tags) {
            let natural = natural_width(look, t, look.meta());
            assert!(b.width >= natural - 0.5, "{cfg:?}: {t:?} squeezed");
            chip_box(look, &boxes, t, *b);
            let pitch = look.chip() + crate::kit::section::GAP;
            let off = ((b.center_y() - tags[0].center_y()) / pitch).round() * pitch;
            assert!(
                (b.center_y() - tags[0].center_y() - off).abs() < 1.0,
                "{cfg:?}: {t:?} off its chip line"
            );
        }
        let cards = f
            .seen
            .iter()
            .filter(|s| s.text == ph(Ui::Copy) && s.bounds.y > heads[0].y)
            .count();
        assert!(cards >= 9, "{cfg:?}: the cycle's cards are drawn, {cards}");
    });
}

#[test]
fn the_calendar_header_presses_reach_the_calendar() {
    use crate::icons::ui::Ui;
    let (app, _rt, _id) = calendar_scene();
    for icon in [
        Ui::ArrowsClockwise,
        Ui::CalendarPlus,
        Ui::CaretLeft,
        Ui::CaretRight,
    ] {
        let label = crate::testing::ph(icon);
        let msgs = clicked(&app, &label);
        assert!(
            matches!(msgs.as_slice(), [Message::Page(pages::Msg::Calendar(_))]),
            "{icon:?}: {msgs:?}"
        );
    }
    let now = crate::testing::ph(Ui::CalendarDot);
    assert!(clicked(&app, &now).is_empty(), "the shown cycle is current");
    assert!(
        matches!(
            clicked(&app, "45h / 40h").as_slice(),
            [Message::Page(pages::Msg::Calendar(_))]
        ),
        "the target tag opens its box"
    );
}

const LONG_TITLE: &str = "A very long session title that cannot fit the title column of a row";

fn search_scene() -> (App, tokio::runtime::Runtime, RepoId) {
    use crate::views::search::model::{FileHit, FilesOut, Msg as S};
    use mono_core::domain::SessionId;
    use mono_core::store::sessions::{Excerpt, Found, SessionHit};
    let (mut app, rt, ids) = with_projects(&["acme", LONG_NAME]);
    project(&mut app, ids[0]).model = loaded();
    let _ = app.update(Message::Run(Action::OpenPage(Page::Search)));
    let send = |app: &mut App, m: S| {
        let _ = app.update(Message::Page(pages::Msg::Search(search::Msg::Model(m))));
    };
    send(&mut app, S::Query("a".into()));
    let gens = [1, 0];
    for (id, generation) in ids.iter().zip(gens) {
        let files = Arc::new(vec![std::path::PathBuf::from("src/lib.rs")]);
        let result = Ok(files);
        send(
            &mut app,
            S::Listed {
                repo: *id,
                generation,
                result,
            },
        );
    }
    let names = ["acme", LONG_NAME];
    let hits = ids
        .iter()
        .zip(gens)
        .zip(names)
        .map(|((id, generation), project)| FileHit {
            repo: *id,
            project: project.into(),
            path: "src/lib.rs".into(),
            matched: vec![4, 5],
            generation,
        })
        .collect();
    let used = ids.iter().copied().zip(gens).collect();
    let seq = app.pages.search.model.files_seq();
    let out = Box::new(FilesOut {
        hits,
        capped: false,
        used,
    });
    send(&mut app, S::Files { seq, out });
    let hit = |title: &str, repo: Option<RepoId>, name: &str| SessionHit {
        id: SessionId::new(),
        title: title.into(),
        repo,
        repo_name: Some(name.into()),
        harness: "harness-a".into(),
        started_at: 0,
        excerpt: Some(Excerpt {
            text: "…we shipped a deploy twice…".into(),
            start: 14,
            len: 6,
        }),
    };
    let found = Found {
        hits: vec![
            hit(LONG_TITLE, Some(ids[0]), "acme"),
            hit("Fix the login", Some(ids[1]), LONG_NAME),
        ],
        capped: false,
        ..Found::default()
    };
    let seq = app.pages.search.model.sessions_seq();
    let result = Ok(found);
    send(&mut app, S::Sessions { seq, result });
    (app, rt, ids[0])
}

fn on_line(a: Rectangle, b: Rectangle) -> bool {
    (a.y + a.height / 2.0 - (b.y + b.height / 2.0)).abs() < 1.0
}

fn in_main<'a>(f: &'a Frame, text: &str) -> Vec<&'a Seen> {
    let mut found: Vec<&Seen> = f
        .seen
        .iter()
        .filter(|s| s.text == text && s.bounds.x >= f.main.x)
        .collect();
    found.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
    found
}

#[test]
fn the_search_scene_groups_the_kinds_top_down_and_cuts_long_texts_in_their_columns() {
    each_cfg(search_scene, |app, _, cfg| {
        let f = scene(app, cfg, "search");
        let l = app.look;
        let pad = crate::kit::row::PAD;
        let room = main_room(l, f.main);
        let input = bounds_of(app, iced::widget::Id::new(search::QUERY_ID)).unwrap();
        assert!((input.height - l.ctrl()).abs() < 0.5, "{cfg:?}: {input:?}");
        assert!((input.x - room.x - pad).abs() < 0.5, "{cfg:?}: {input:?}");
        let modes = bounds_of(app, iced::widget::Id::new(search::MODES_ID)).unwrap();
        assert!((modes.height - l.chip()).abs() < 0.5, "{cfg:?}: {modes:?}");
        assert!(modes.y >= input.y + input.height, "{cfg:?}: under the box");
        let chips: Vec<Rectangle> = ["All", "Sessions", "Files", "Projects"]
            .iter()
            .map(|c| f.get_in(c, f.main).bounds)
            .collect();
        assert!(first_overlap(&chips).is_none(), "{cfg:?}: chips apart");
        assert!(
            chips
                .windows(2)
                .all(|w| on_line(w[0], w[1]) && w[0].x < w[1].x),
            "{cfg:?}: one row of chips, left to right"
        );
        for c in &chips {
            assert!(inside(*c, modes), "{cfg:?}: {c:?} in {modes:?}");
        }
        let heads = rects(&f, &["Projects · 2", "Files · 2", "Sessions · 2"]);
        assert!(row_order(&heads), "{cfg:?}: groups top-down");
        assert!(modes.y + modes.height <= heads[0].y, "{cfg:?}: chips above");
        for h in &heads {
            assert!(h.height < l.ui * 1.4, "{cfg:?}: a 12 px label: {h:?}");
            assert!((h.x - room.x - 2.0 * pad).abs() < 1.0, "{cfg:?}: {h:?}");
        }
        let folders = in_main(&f, &crate::testing::ph(Ui::Folder));
        assert_eq!(folders.len(), 2, "{cfg:?}");
        assert!(
            (folders[1].bounds.y - folders[0].bounds.y - l.row_h()).abs() < 0.5,
            "{cfg:?}: project rows a row apart"
        );
        assert!((folders[0].height - l.icon()).abs() < 0.5, "{cfg:?}");
        let sparks = in_main(&f, &crate::testing::ph(Ui::Sparkle));
        assert_eq!(sparks.len(), 2, "{cfg:?}");
        assert!(
            (sparks[1].bounds.y - sparks[0].bounds.y - l.row2()).abs() < 0.5,
            "{cfg:?}: session rows ROW2 apart"
        );
        assert!((sparks[0].height - l.icon()).abs() < 0.5, "{cfg:?}");
        let login = f.get_in("Fix the login", f.main).bounds;
        assert!(
            on_line(login, sparks[1].bounds),
            "{cfg:?}: icon on line one"
        );
        let under = f
            .starting("an-")
            .into_iter()
            .find(|s| s.bounds.y > login.y && s.bounds.y < login.y + l.row2())
            .expect("the meta line");
        assert!(
            (under.bounds.x - login.x).abs() < 0.5,
            "{cfg:?}: under the name"
        );
        assert!(under.height < login.height, "{cfg:?}: meta is smaller");
        let files = rects(&f, &["Files · 2", "Sessions · 2"]);
        let file_meta: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| s.bounds.y > files[0].y && s.bounds.y < files[1].y)
            .filter(|s| s.bounds.x >= room.x)
            .filter(|s| s.text == "acme" || s.text.starts_with("an-"))
            .collect();
        assert_eq!(file_meta.len(), 2, "{cfg:?}: one project line each");
        assert!(
            (file_meta[1].bounds.y - file_meta[0].bounds.y - l.row2()).abs() < 0.5,
            "{cfg:?}: file rows ROW2 apart"
        );
        let long: Vec<&Seen> = f
            .starting("an-")
            .into_iter()
            .filter(|s| s.bounds.x >= room.x)
            .collect();
        assert_eq!(long.len(), 3, "{cfg:?}: project row, file row, session row");
        for s in long.iter().chain(&f.starting("A very long")) {
            let whole = s.text.starts_with(LONG_NAME) || s.text == LONG_TITLE;
            assert!(whole || s.text.ends_with('…'), "{cfg:?}: {}", s.text);
            assert!(inside(s.bounds, f.main), "{cfg:?}: {:?}", s.bounds);
            assert!(
                (s.shown.width - s.bounds.width).abs() < 0.5,
                "{cfg:?}: {} is clipped",
                s.text
            );
            assert!(
                s.bounds.x + s.bounds.width <= room.x + room.width - 2.0 * pad + 0.5,
                "{cfg:?}: {} reaches the row's padding",
                s.text
            );
        }
        for s in &f.seen {
            if s.bounds.y > heads[0].y && s.bounds.y < f.status.y {
                assert!(
                    s.bounds.x + s.bounds.width <= room.x + room.width + 0.5,
                    "{cfg:?}: {:?} runs out of the pane",
                    s.text
                );
            }
        }
    });
}

#[test]
fn the_empty_search_scene_lists_the_modes_with_their_keys_in_order() {
    let empty = || {
        let (mut app, rt, ids) = with_projects(&["acme"]);
        let _ = app.update(Message::Run(Action::OpenPage(Page::Search)));
        (app, rt, ids[0])
    };
    each_cfg(empty, |app, _, cfg| {
        let f = scene(app, cfg, "search empty");
        let l = app.look;
        let keys = rects(
            &f,
            &[
                crate::keymap::keys("Alt+1").as_str(),
                crate::keymap::keys("Alt+2").as_str(),
                crate::keymap::keys("Alt+3").as_str(),
                crate::keymap::keys("Alt+4").as_str(),
            ],
        );
        assert!(row_order(&keys), "{cfg:?}: keys top-down");
        for w in keys.windows(2) {
            assert!(
                (w[1].y - w[0].y - l.row_h()).abs() < 0.5,
                "{cfg:?}: one list row apart"
            );
            assert!((w[1].x - w[0].x).abs() < 0.5, "{cfg:?}: one column");
        }
        let modes = bounds_of(app, iced::widget::Id::new(search::MODES_ID)).unwrap();
        let labels: Vec<Rectangle> = ["All", "Sessions", "Files", "Projects"]
            .iter()
            .zip(&keys)
            .map(|(t, key)| {
                in_main(&f, t)
                    .into_iter()
                    .find(|s| s.bounds.y > modes.y + modes.height)
                    .map(|s| s.bounds)
                    .filter(|b| on_line(*b, *key))
                    .unwrap_or_else(|| panic!("{cfg:?}: {t} beside its key"))
            })
            .collect();
        for (label, key) in labels.iter().zip(&keys) {
            assert!(label.x + label.width < key.x, "{cfg:?}: label, then key");
            assert!((label.x - labels[0].x).abs() < 0.5, "{cfg:?}: one column");
        }
        let title = f.get("Search projects, files and sessions").bounds;
        assert!(
            row_order(&[title, keys[0]]),
            "{cfg:?}: title above the keys"
        );
        let hint = f
            .get(crate::keymap::keys("Ctrl+Shift+F searches text inside one project").as_str())
            .bounds;
        assert!(row_order(&[keys[3], hint]), "{cfg:?}: the hint under them");
        all_inside(
            &f,
            &[
                "Search projects, files and sessions",
                crate::keymap::keys("Alt+1").as_str(),
                crate::keymap::keys("Alt+4").as_str(),
                crate::keymap::keys("Ctrl+Shift+F searches text inside one project").as_str(),
            ],
            f.main,
            "empty search",
        );
    });
}

#[test]
fn a_press_on_a_search_row_and_on_a_mode_chip_reach_the_page() {
    use crate::views::search::model::{Mode, Msg as S};
    each_cfg(search_scene, |app, _, cfg| {
        let f = scene(app, cfg, "search presses");
        for t in ["Fix the login", "Files", "Projects · 2"] {
            assert!(inside(f.get_in(t, f.main).bounds, f.main), "{cfg:?}: {t}");
        }
        let msgs = clicked(app, "Fix the login");
        assert!(
            matches!(
                msgs.as_slice(),
                [Message::Page(pages::Msg::Search(search::Msg::Model(
                    S::Press(_)
                )))]
            ),
            "{cfg:?}: {msgs:?}"
        );
        let msgs = clicked(app, "Files");
        assert!(
            matches!(
                msgs.as_slice(),
                [Message::Page(pages::Msg::Search(search::Msg::Model(
                    S::Mode(Mode::Files)
                )))]
            ),
            "{cfg:?}: {msgs:?}"
        );
        let msgs = clicked(app, "Projects · 2");
        assert!(msgs.is_empty(), "{cfg:?}: a heading does not press");
    });
}

fn problems() -> (App, tokio::runtime::Runtime, RepoId) {
    use mono_core::diagnostics::{Diagnostic, Severity, Tool};
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Changes);
    let found = |path: &str, line: u32, severity, tool, message: &str| Diagnostic {
        path: path.into(),
        line,
        col: None,
        severity,
        tool,
        code: "rule".into(),
        message: message.into(),
        url: (line == 9).then(|| "https://docs.example.com/rule".into()),
    };
    let long = "a finding whose message runs far past the edge of any workspace pane we draw";
    let list = vec![
        found("a.txt", 2, Severity::Warning, Tool::Tflint, "short one"),
        found("b.tf", 9, Severity::Error, Tool::Tflint, long),
        found(
            "src/c.go",
            4,
            Severity::Warning,
            Tool::GolangciLint,
            "short two",
        ),
    ];
    let lints: Lints = [(id, (6, Arc::new(list)))].into_iter().collect();
    let _ = app.update(Message::Diagnostics(lints));
    let end = repo_model::LintEnd {
        ticket: 6,
        seq: 0,
        files: None,
        asked: Tool::ALL.to_vec(),
        enabled: Tool::ALL.to_vec(),
        statuses: vec![
            (Tool::Tflint, repo_model::ToolStatus::Ran),
            (Tool::AnsibleLint, repo_model::ToolStatus::Skipped),
            (Tool::GolangciLint, repo_model::ToolStatus::Ran),
        ],
    };
    let _ = project(&mut app, id).apply(repo_model::Msg::LintDone(Some(Box::new(end))));
    (app, rt, id)
}

fn problems_shown() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = problems();
    let _ = app.update(Message::Project(id, repo::Msg::ShowProblems));
    (app, rt, id)
}

#[test]
fn the_changes_column_has_no_problems_and_the_counts_stay_in_the_status_bar() {
    each_cfg(problems, |app, _, cfg| {
        let f = scene(app, cfg, "problems in changes");
        let ws = f.workspace.unwrap();
        let sections = ["CHANGES", "Orphan branches (2)"];
        assert!(row_order(&rects(&f, &sections)), "{cfg:?}");
        all_inside(&f, &sections, ws, "changes sections");
        assert!(!f.has("Problems"), "{cfg:?}: no section in the column");
        assert!(f.starting("b.tf:9").is_empty(), "{cfg:?}");
        let in_bar = f
            .seen
            .iter()
            .any(|s| s.text == ph(Ui::XCircle) && inside(s.bounds, f.status));
        assert!(in_bar, "{cfg:?}: the error item in the bar");
    });
}

#[test]
fn the_problems_tab_shows_each_finding_whole_in_the_bottom_panel() {
    let long = "a finding whose message runs far past the edge of any workspace pane we draw";
    each_cfg(problems_shown, |app, _, cfg| {
        let f = scene(app, cfg, "problems panel");
        let tab = f.get_in("Problems", f.main);
        let first = f.get("tflint · 2 problems");
        assert!(
            first.bounds.y > tab.bounds.y,
            "{cfg:?}: the list under its tab"
        );
        assert!(inside(first.bounds, f.main), "{cfg:?}");
        let place = f.get("b.tf:9");
        let message = f.get(long);
        assert!(
            inside(message.bounds, f.main),
            "{cfg:?}: {:?}",
            message.bounds
        );
        assert!(
            place.bounds.x + place.bounds.width < message.bounds.x,
            "{cfg:?}"
        );
        assert!(
            (place.bounds.y - message.bounds.y).abs() < 1.0,
            "{cfg:?}: the message starts on the place's line"
        );
        assert!(f.has("short one") && f.has("a.txt:2"), "{cfg:?}");
        assert!(
            f.has("docs"),
            "{cfg:?}: the rule link of the finding that has one"
        );
        let skipped = f.starting("ansible-lint");
        assert!(
            skipped
                .iter()
                .all(|s| s.text.starts_with("ansible-lint · skipped")),
            "{cfg:?}: {skipped:?}"
        );
        let mut order = vec![first.bounds];
        if let Some(go) = f
            .seen
            .iter()
            .find(|s| s.text == "golangci-lint · 1 problem")
        {
            order.push(go.bounds);
        }
        assert!(row_order(&order), "{cfg:?}: tools in scan order: {order:?}");
    });
}

#[test]
fn a_press_on_a_problem_opens_its_file() {
    let (mut app, _rt, id) = problems_shown();
    let msgs = clicked(&app, "a.txt:2");
    apply(&mut app, msgs);
    let tab = project(&mut app, id).model.tabs.active().cloned();
    assert!(
        matches!(tab, Some(Tab::File(ref rel)) if rel == "a.txt"),
        "{tab:?}"
    );
}

fn header_texts() -> Vec<String> {
    vec!["working…".to_owned(), ph(Ui::Stop)]
}

fn composer_card(app: &App) -> Rectangle {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    ui.find(iced::widget::Id::new(session::COMPOSER_ID))
        .expect("the composer card is drawn")
        .bounds()
}

fn under_strip<'a>(f: &'a Frame, text: &str, pane: Rectangle, below: f32) -> &'a Seen {
    f.seen
        .iter()
        .find(|s| s.text == text && s.bounds.x >= pane.x && s.bounds.y > below)
        .unwrap_or_else(|| panic!("{text:?} is not drawn in {pane:?} under {below}"))
}

#[test]
fn the_session_scene_draws_agent_markdown_without_its_markers() {
    each_cfg(agent_page, |app, _, cfg| {
        let f = scene(app, cfg, "session markdown");
        assert!(
            !f.seen
                .iter()
                .any(|s| s.text.contains("**") || s.text.contains('`')),
            "{cfg:?}: a marker is drawn"
        );
        let head = f.get_in("Plan", f.main);
        let bullet = f.get_in("• ", f.main);
        let all = f.get_in("all", f.main);
        let fmt = f.get_in("cargo fmt", f.main);
        assert!(
            bullet.bounds.y > head.bounds.y,
            "{cfg:?}: {head:?} {bullet:?}"
        );
        let run = f.get_in("run ", f.main);
        for s in [run, all] {
            assert!((s.bounds.y - bullet.bounds.y).abs() < 1.0, "{cfg:?}: {s:?}");
        }
        assert!(bullet.bounds.x < run.bounds.x && run.bounds.x < all.bounds.x);
        assert!(fmt.bounds.y > all.bounds.y, "{cfg:?}: {fmt:?}");
    });
}

#[test]
fn the_session_scene_keeps_its_strip_and_its_notice_in_the_main_pane() {
    each_cfg(agent_page, |app, id, cfg| {
        let f = scene(app, cfg, "session");
        let main = f.main;
        let shell = f.get_in("acme — shell", main);
        let agent = f
            .starting("acme — ")
            .into_iter()
            .find(|s| s.text != "acme — shell" && inside(s.bounds, main))
            .unwrap_or_else(|| panic!("{cfg:?}: the agent's tab"));
        assert!(
            inside(shell.bounds, main) && inside(agent.bounds, main),
            "{cfg:?}"
        );
        let strip_bottom = agent.bounds.y + agent.bounds.height;
        let row: Vec<&Seen> = header_texts()
            .iter()
            .map(|t| under_strip(&f, t, main, strip_bottom))
            .collect();
        let rects: Vec<Rectangle> = row.iter().map(|s| s.bounds).collect();
        for r in &row {
            assert!(
                inside(r.bounds, main),
                "{cfg:?}: {:?} leaves the main pane",
                r.text
            );
        }
        assert!(
            rects
                .windows(2)
                .all(|w| w[0].x + w[0].width <= w[1].x + 0.5),
            "{cfg:?}: the header left to right: {rects:?}"
        );
        let mid = rects[1].center_y();
        assert!(
            rects.iter().all(|r| (r.center_y() - mid).abs() < 1.5),
            "{cfg:?}: one line: {rects:?}"
        );
        let next_block = crate::kit::block::GAP + 2.0 * crate::kit::block::inset(app.look);
        assert!(
            mid - strip_bottom > next_block && mid - strip_bottom < app.look.header() + next_block,
            "{cfg:?}: the header is the next block under the strip"
        );
        let said = f.get_in("Read the widget.", main);
        let card = composer_card(app);
        assert!(
            said.bounds.y > mid && said.bounds.y < card.y,
            "{cfg:?}: {said:?} {card:?}"
        );
        let model = f
            .seen
            .iter()
            .find(|s| s.text == "model-x" && inside(s.bounds, card))
            .unwrap_or_else(|| panic!("{cfg:?}: the model chip in the card"));
        let send = f.get_in(&ph(Ui::PaperPlaneRight), main);
        for r in [model.bounds, send.bounds] {
            assert!(inside(r, card), "{cfg:?}: {r:?} in the card {card:?}");
        }
        assert!(model.bounds.x < send.bounds.x, "{cfg:?}");
        let room = main_room(app.look, main);
        let bottom = room.y + room.height;
        assert!(
            (card.y + card.height - (bottom - theme::MAX_PAD)).abs() < 1.0,
            "{cfg:?}: the card at the bottom, 8 px in: {card:?} {main:?}"
        );
        let msgs = clicked(app, "acme — shell");
        apply(app, msgs);
        let f = scene(app, cfg, "session shell");
        all_inside(
            &f,
            &["SHELL is not set", "acme — shell"],
            f.main,
            "session page",
        );
        assert!(
            project(app, id).session_page.model.active.is_some(),
            "{cfg:?}"
        );
    });
}

#[test]
fn the_composer_card_stays_inside_the_main_pane_and_the_header_is_never_cut_at_the_default_width() {
    each_cfg(agent_page, |app, _, cfg| {
        let f = scene(app, cfg, "session card");
        let main = f.main;
        let room = main_room(app.look, main);
        let card = composer_card(app);
        assert!(inside(card, room), "{cfg:?}: {card:?} in {room:?}");
        assert!(
            (card.x - room.x - theme::MAX_PAD).abs() < 1.0
                && (room.x + room.width - card.x - card.width - theme::MAX_PAD).abs() < 1.0,
            "{cfg:?}: 8 px from each side of its block: {card:?} {room:?}"
        );
        if cfg.narrow {
            return;
        }
        let strip_bottom = f.get_in("acme — shell", main).bounds.y + 1.0;
        for t in header_texts() {
            let s = under_strip(&f, &t, main, strip_bottom);
            assert!(
                s.shown.width >= s.bounds.width - 0.5 && s.shown.height >= s.height - 0.5,
                "{cfg:?}: {t:?} clipped: {s:?}"
            );
        }
    });
}

#[test]
fn the_zoomed_session_scene_takes_the_whole_window() {
    each_cfg(agent_page, |app, id, cfg| {
        chord(app, Chord::ctrl_shift(Key::Enter));
        assert!(project(app, id).session_zoomed(), "{cfg:?}");
        let seen = texts(app, WINDOW);
        overlay_sane(&seen, &format!("zoomed {cfg:?}"));
        assert!(
            !seen.iter().any(|s| s.text == AGENT_TASK),
            "{cfg:?}: the task is not drawn"
        );
        let tasks: Vec<&Seen> = seen.iter().filter(|s| s.text == "working…").collect();
        assert_eq!(tasks.len(), 1, "{cfg:?}: the header's state");
        let top = super::super::titlebar::height(app.look);
        for gone in ["Search", "Explorer", "Changes"] {
            assert!(
                !seen.iter().any(|s| s.text == gone),
                "{cfg:?}: {gone:?} is hidden"
            );
        }
        let shell = seen
            .iter()
            .find(|s| s.text == "acme — shell")
            .unwrap_or_else(|| panic!("{cfg:?}: the strip"));
        assert!(
            shell.bounds.y >= top && shell.bounds.x < layout::RAIL_MIN,
            "{cfg:?}: the strip starts under the title bar at the left: {shell:?}"
        );
        let task = tasks[0].bounds;
        assert!(
            task.x < WINDOW.width / 2.0,
            "{cfg:?}: the header starts on the left half: {task:?}"
        );
        let card = composer_card(app);
        let room = main_room(app.look, rect(0.0, top, WINDOW.width, WINDOW.height - top));
        assert!(
            (card.x - room.x - theme::MAX_PAD).abs() < 1.0
                && (room.x + room.width - card.x - card.width - theme::MAX_PAD).abs() < 1.0,
            "{cfg:?}: {card:?} {room:?}"
        );
        assert!(
            (room.y + room.height - card.y - card.height - theme::MAX_PAD).abs() < 1.0,
            "{cfg:?}: at the bottom of the window's block: {card:?} {room:?}"
        );
    });
}

#[test]
fn no_action_label_is_drawn_twice_in_any_scene() {
    each_cfg(
        || loaded_on(WorkspaceTab::Changes),
        |app, _, cfg| {
            let f = frame(app);
            f.one_control_per_action(&format!("{cfg:?}"));
            let ws = f.workspace.unwrap();
            for g in CHANGES_TOOLS {
                let glyph = ph(g);
                let drawn: Vec<&Seen> = f
                    .seen
                    .iter()
                    .filter(|s| s.text == glyph && inside(s.bounds, ws))
                    .collect();
                assert_eq!(drawn.len(), 1, "{cfg:?}: {g:?} drawn {} times", drawn.len());
                assert!(
                    inside(drawn[0].bounds, ws),
                    "{cfg:?}: {g:?} in the Changes tab"
                );
            }
            for g in [
                crate::icons::ui::Ui::SidebarSimple,
                crate::icons::ui::Ui::GitBranch,
                crate::icons::ui::Ui::Bell,
                crate::icons::ui::Ui::Gear,
            ] {
                let glyph = crate::testing::ph(g);
                let drawn: Vec<&Seen> = f.seen.iter().filter(|s| s.text == glyph).collect();
                let (title, rest): (Vec<&Seen>, Vec<&Seen>) =
                    drawn.iter().partition(|s| inside(s.bounds, f.title));
                assert_eq!(title.len(), 1, "{cfg:?}: {g:?} drawn once in the title bar");
                let branch = g == crate::icons::ui::Ui::GitBranch;
                assert_eq!(
                    rest.len(),
                    2 * usize::from(branch),
                    "{cfg:?}: {g:?} elsewhere"
                );
                assert!(
                    rest.iter()
                        .all(|s| inside(s.bounds, f.status) || inside(s.bounds, ws)),
                    "{cfg:?}: {g:?} beside the title bar in the status bar and Changes"
                );
            }
            assert!(!f.has("Settings"), "{cfg:?}: Settings is the gear only");
        },
    );
}

fn same_rect(a: Rectangle, b: Rectangle) -> bool {
    (a.x - b.x).abs() < 0.5
        && (a.y - b.y).abs() < 0.5
        && (a.width - b.width).abs() < 0.5
        && (a.height - b.height).abs() < 0.5
}

#[test]
fn the_frame_lays_its_panes_as_blocks_a_gap_apart_over_a_status_bar_tall() {
    use super::super::frame::Part;
    each_cfg(
        || loaded_on(WorkspaceTab::Changes),
        |app, _, cfg| {
            for detail in [false, true] {
                if app.sides.panes.is_open(Pane::Detail) != detail {
                    let _ = app.update(Message::Run(Action::TogglePane(Pane::Detail)));
                }
                let f = frame(app);
                let drawn = |p: Part| bounds_of(app, p.id()).expect("the part is drawn");
                for (part, want) in [
                    (Part::Rail, f.rail.unwrap()),
                    (Part::Workspace, f.workspace.unwrap()),
                    (Part::Main, f.main),
                    (Part::Status, f.status),
                ] {
                    let got = drawn(part);
                    assert!(
                        same_rect(got, want),
                        "{cfg:?} {part:?}: {got:?} != {want:?}"
                    );
                }
                if (cfg.ui - 13.0).abs() < f32::EPSILON {
                    assert!((f.status.height - 24.0).abs() < 0.5, "{cfg:?}");
                }
                let gap = crate::kit::block::GAP;
                let rail = f.rail.unwrap();
                let ws = f.workspace.unwrap();
                assert!(
                    (rail.width - (app.sides.rail_splitter.width() + gap)).abs() < 0.5,
                    "{cfg:?}: the rail block and its gap"
                );
                assert!(
                    (ws.x - (rail.x + rail.width)).abs() < 0.5,
                    "{cfg:?}: no line between rail and workspace"
                );
                assert!(
                    (f.main.x - (ws.x + ws.width)).abs() < 0.5,
                    "{cfg:?}: no line between workspace and main"
                );
                if detail {
                    let d = drawn(Part::Detail);
                    assert!(
                        (d.width - (layout::DETAIL_W + gap)).abs() < 0.5,
                        "{cfg:?}: {d:?}"
                    );
                    assert!(
                        (d.x - (f.main.x + f.main.width)).abs() < 0.5,
                        "{cfg:?}: no line before the detail pane"
                    );
                    assert!((d.x + d.width - WINDOW.width).abs() < 0.5, "{cfg:?}");
                } else {
                    assert!(bounds_of(app, Part::Detail.id()).is_none(), "{cfg:?}");
                }
            }
        },
    );
}

#[test]
fn a_press_in_the_middle_of_a_gap_grips_it_and_a_drag_resizes_the_pane() {
    let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
    let f = frame(&app);
    let rail = f.rail.unwrap();
    let ws = f.workspace.unwrap();
    let y = f.main.y + f.main.height / 2.0;
    let press_at = |app: &App, x: f32| -> Vec<Message> {
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
        ui.point_at(iced::Point::new(x, y));
        let _ = ui.simulate(iced_test::simulator::click());
        ui.into_messages().collect()
    };
    let mid = (crate::kit::block::GAP - crate::kit::line::HAIRLINE) / 2.0;
    let line = rail.x + rail.width + mid;
    for x in [line - 1.5, line + 0.5, line + 2.5] {
        let sent = press_at(&app, x);
        assert!(
            sent.iter()
                .any(|m| matches!(m, Message::RailSplitterPressed)),
            "x {x}: {sent:?}"
        );
    }
    let line = ws.x + ws.width + mid;
    let sent = press_at(&app, line + 2.5);
    assert!(
        sent.iter().any(|m| matches!(m, Message::SplitterPressed)),
        "{sent:?}"
    );
    let sent = press_at(&app, line - 4.0);
    assert!(
        !sent.iter().any(|m| matches!(m, Message::SplitterPressed)),
        "off the grip: {sent:?}"
    );
    let before = app.sides.splitter.width();
    let _ = app.update(Message::SplitterPressed);
    let _ = app.update(Message::SplitterMoved(line));
    let _ = app.update(Message::SplitterMoved(line + 10.0));
    let _ = app.update(Message::SplitterReleased);
    assert!((app.sides.splitter.width() - (before + 10.0).min(layout::WORKSPACE_MAX)).abs() < 0.5);
}

fn bounds_of(app: &App, id: iced::widget::Id) -> Option<Rectangle> {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    ui.find(id).ok().map(|t| t.bounds())
}

fn rust_in_a_function() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = with_open(RUST.0, rust_text(), RUST.1)();
    let m = &mut project(&mut app, id).model;
    if let Some(repo_model::Doc::Open(d)) = m.editors.docs.get_mut(RUST.0) {
        d.job_lost();
        if let Some(job) = d.parse_job(0..60) {
            d.parsed(job.run());
        }
    }
    (app, rt, id)
}

#[test]
fn the_strip_is_a_tab_tall_with_the_accent_line_inside_its_top() {
    each_cfg(rust_in_a_function, |app, _, cfg| {
        let strip = bounds_of(app, crate::app::strip::bar_id()).expect("the strip");
        let inset = crate::kit::block::inset(app.look);
        let want = crate::tabs::tab_height(app.look) + 2.0 * inset;
        assert!((strip.height - want).abs() < 0.5, "{cfg:?}: {strip:?}");
        if (cfg.ui - 13.0).abs() < f32::EPSILON {
            assert!((strip.height - 40.0).abs() < 0.5, "{cfg:?}: 40 px at 13 px");
        }
        let line = bounds_of(app, crate::app::strip::accent_id()).expect("the accent");
        assert!(
            line.height > 2.0,
            "{cfg:?}: the rounded tab carries it: {line:?}"
        );
        assert!(inside(line, strip), "{cfg:?}: {line:?} in {strip:?}");
        assert!(
            (line.y - strip.y - inset).abs() < 0.5
                && (line.height - (strip.height - 2.0 * inset)).abs() < 0.5,
            "{cfg:?}: the tab fills the bar block's room: {line:?} {strip:?}"
        );
    });
}

#[test]
fn the_breadcrumb_is_a_row_under_the_strip_with_parts_left_to_right() {
    each_cfg(rust_in_a_function, |app, _, cfg| {
        let f = scene(app, cfg, "crumbs");
        let strip = bounds_of(app, crate::app::strip::bar_id()).unwrap();
        let bar = bounds_of(app, crate::views::repo::chrome::crumbs_id()).expect("crumbs");
        assert!(
            (bar.height - app.look.row_h()).abs() < 0.5,
            "{cfg:?}: {bar:?}"
        );
        if (cfg.ui - 13.0).abs() < f32::EPSILON {
            assert!((bar.height - 24.0).abs() < 0.5, "{cfg:?}: 24 px at 13 px");
        }
        let below = bar.y - (strip.y + strip.height);
        let next_block = crate::kit::block::GAP + crate::kit::block::inset(app.look);
        assert!(
            (below - next_block).abs() < 0.5,
            "{cfg:?}: {below} under the strip"
        );
        let caret = ph(Ui::CaretRight);
        let parts: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| {
                let across = s.bounds.x >= bar.x && s.bounds.x < bar.x + bar.width;
                across && s.bounds.y >= bar.y - 0.5 && s.bounds.y < bar.y + bar.height
            })
            .collect();
        assert!(parts.iter().any(|p| p.text == caret), "{cfg:?}: separators");
        assert!(
            parts.windows(2).all(|w| w[0].bounds.x < w[1].bounds.x),
            "{cfg:?}: left to right"
        );
        for p in &parts {
            assert!(inside(p.shown, bar), "{cfg:?}: {:?} leaves {bar:?}", p.text);
        }
    });
}

#[test]
fn the_symbol_path_follows_a_cursor_inside_a_function() {
    each_cfg(rust_in_a_function, |app, _, cfg| {
        let f = scene(app, cfg, "symbols");
        let bar = bounds_of(app, crate::views::repo::chrome::crumbs_id()).unwrap();
        let fun = f.get_in("emit_3", f.main);
        assert!(
            inside(fun.shown, bar),
            "{cfg:?}: the function in the crumbs"
        );
        if !cfg.narrow {
            let imp = f.get_in("impl Bus", f.main);
            let left_of = imp.bounds.x + imp.bounds.width <= fun.bounds.x;
            assert!(left_of, "{cfg:?}: the outer part first");
        }
    });
}

#[test]
fn the_minimap_is_a_hundred_pixels_at_the_editors_right_and_goes_when_off() {
    each_cfg(rust_in_a_function, |app, id, cfg| {
        let map = bounds_of(app, crate::widgets::minimap::id()).expect("the minimap");
        assert!((map.width - 100.0).abs() < 0.5, "{cfg:?}: {map:?}");
        let m = &mut project(app, id).model;
        let group = m.tabs.focus_group();
        let doc = m.editors.model(RUST.0).unwrap();
        let total = doc.doc().text().len_lines();
        for top in [0, total / 2, total - 1] {
            let view = repo_model::EditorView {
                top,
                ..m.editors.view(group, RUST.0)
            };
            let span = view.shown(doc).len();
            let v = crate::widgets::minimap::viewport(total, top, span, map.size());
            let inside_map = v.y >= 0.0 && v.y + v.height <= map.height + 0.01;
            assert!(inside_map && v.height > 0.0, "{cfg:?}, line {top}: {v:?}");
        }
        let strip = bounds_of(app, crate::app::strip::bar_id()).unwrap();
        let right = strip.x + strip.width - crate::kit::block::inset(app.look);
        assert!(
            (map.x + map.width - right).abs() < 1.0,
            "{cfg:?}: {map:?} vs {right}"
        );
        assert!(map.height > 100.0, "{cfg:?}: as tall as the editor");
        let off = Look {
            minimap: false,
            ..app.look
        };
        app.set_look(off);
        assert!(
            bounds_of(app, crate::widgets::minimap::id()).is_none(),
            "{cfg:?}"
        );
    });
}

#[test]
fn the_minimap_setting_switched_off_live_brings_the_thumb_back() {
    use mono_core::settings::{GeneralSettings, Settings};
    let (mut app, _rt, _id) = rust_in_a_function();
    assert!(bounds_of(&app, crate::widgets::minimap::id()).is_some());
    let settings = Settings::new(mono_core::store::Store::open_in_memory().unwrap());
    let general = GeneralSettings {
        minimap: false,
        ..GeneralSettings::load(&settings).unwrap()
    };
    let _ = app.update(Message::Settings(views::settings::Msg::General(general)));
    assert!(!app.look.minimap);
    assert!(bounds_of(&app, crate::widgets::minimap::id()).is_none());
    let strip = bounds_of(&app, crate::app::strip::bar_id()).unwrap();
    let edge = super::super::titlebar::EDGE;
    let at = iced::Point::new(strip.x + strip.width - edge - 0.5, WINDOW.height - 120.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    ui.point_at(at);
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Left,
    ))]);
    let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        msgs.iter().any(|m| m.contains("Scroll {")),
        "the thumb scrolls: {msgs:?}"
    );
}

#[test]
fn the_changes_header_holds_history_in_its_more_menu_that_opens_the_page() {
    let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
    let f = scene(&app, CFGS[0], "changes history");
    let ws = f.workspace.unwrap();
    let more = bounds_of(&app, crate::views::repo::more_button_id()).unwrap();
    let l = app.look;
    assert!((more.height - l.chip()).abs() < 0.5 && (more.width - l.chip()).abs() < 0.5);
    assert!(inside(more, ws) && more.x + more.width > ws.x + ws.width - 8.0);
    let msgs = clicked(&app, &ph(Ui::DotsThree));
    apply(&mut app, msgs);
    let menu = texts(&app, WINDOW);
    for word in ["Fetch", "Pull", "Push", "Create MR", "History"] {
        assert!(menu.iter().any(|s| s.text == word), "{word} in the menu");
    }
    let msgs = clicked(&app, "History");
    apply(&mut app, msgs);
    assert_eq!(app.active_tab(), Some(&Tab::History));
}

fn changes_with_orphans(n: usize, clean: bool) -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Changes);
    let mut doc = (*repo_model::fixtures::branch_doc(true)).clone();
    doc.orphans = (0..n)
        .map(|i| repo_model::fixtures::orphan(&format!("orph{i:02}"), true))
        .collect();
    let m = &mut project(&mut app, id).model;
    m.update(repo_model::Msg::Branches(1, Ok(Arc::new(doc))));
    if clean {
        let mut s = (*repo_model::fixtures::at(1)).clone();
        (s.staged, s.unstaged, s.untracked) = (vec![], vec![], vec![]);
        let none = repo_model::tree_doc(
            &s,
            &std::collections::HashSet::new(),
            repo_model::Layout::Tree,
        );
        m.update(repo_model::Msg::Tree(1, Arc::new(none)));
    }
    (app, rt, id)
}

fn orphan_rows(f: &Frame) -> (f32, usize) {
    let ws = f.workspace.unwrap();
    let names: Vec<&Seen> = f
        .seen
        .iter()
        .filter(|s| s.text.starts_with("orph") && s.text.len() == 6)
        .collect();
    let first = names.iter().map(|s| s.shown.y).fold(f32::MAX, f32::min);
    let bottom = f
        .seen
        .iter()
        .filter(|s| s.shown.y >= first && s.shown.x >= ws.x && s.shown.x < ws.x + ws.width)
        .map(|s| s.shown.y + s.shown.height)
        .fold(0.0, f32::max);
    (bottom, names.len())
}

#[test]
fn the_orphan_list_takes_the_height_the_changes_tab_has_left() {
    for clean in [false, true] {
        let (mut app, _rt, _id) = changes_with_orphans(20, clean);
        configure(&mut app, CFGS[0]);
        let f = scene(&app, CFGS[0], "changes 12 orphans");
        let ws = f.workspace.unwrap();
        let one = 2.0 * app.look.row_h();
        let (bottom, shown) = orphan_rows(&f);
        let gap = ws.y + ws.height - bottom;
        assert!(gap <= one, "clean {clean}: {gap} px empty below the list");
        assert!(shown > 3, "clean {clean}: {shown} rows, not a short box");
    }
}

#[test]
fn a_short_orphan_list_leaves_no_band_below_it_and_shows_every_row() {
    let (mut app, _rt, _id) = changes_with_orphans(2, false);
    configure(&mut app, CFGS[0]);
    let f = scene(&app, CFGS[0], "changes 2 orphans");
    let ws = f.workspace.unwrap();
    let one = 2.0 * app.look.row_h();
    let (bottom, shown) = orphan_rows(&f);
    assert_eq!(shown, 2);
    let gap = ws.y + ws.height - bottom;
    assert!(gap <= one, "{gap} px band below the list in {ws:?}");
}

#[test]
fn the_rail_toggle_lives_in_the_title_bar_and_survives_a_collapsed_rail() {
    use crate::icons::ui::Ui;
    let glyph = crate::testing::ph(Ui::SidebarSimple);
    let (mut app, _rt, _id) = loaded_on(WorkspaceTab::Changes);
    let f = frame(&app);
    let drawn: Vec<&Seen> = f.seen.iter().filter(|s| s.text == glyph).collect();
    assert_eq!(drawn.len(), 1, "one toggle drawn");
    assert!(inside(drawn[0].bounds, f.title), "in the title bar");
    let hit = bounds_of(&app, crate::app::titlebar::rail_toggle_id()).unwrap();
    let side = app.look.ctrl();
    assert!((hit.width - side).abs() < 0.5 && (hit.height - side).abs() < 0.5);
    assert!(
        !f.has("◧"),
        "the rail's search row has no toggle of its own"
    );
    let msgs = clicked(&app, &glyph);
    apply(&mut app, msgs);
    assert!(!app.sides.panes.is_open(Pane::Rail));
    let f = frame(&app);
    let drawn: Vec<&Seen> = f.seen.iter().filter(|s| s.text == glyph).collect();
    assert_eq!(drawn.len(), 1, "still there with the rail collapsed");
    assert!(inside(drawn[0].bounds, f.title));
    let msgs = clicked(&app, &glyph);
    apply(&mut app, msgs);
    assert!(
        app.sides.panes.is_open(Pane::Rail),
        "a press shows the rail again"
    );
}

fn long_explorer() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Explorer);
    let files = (0..40)
        .map(|i| entry(&format!("file{i:02}.txt"), false, false))
        .collect();
    list(&mut app, id, "", files);
    (app, rt, id)
}

#[test]
fn the_explorer_shows_its_first_row_when_the_window_grows_after_a_scroll_to_the_end() {
    let (mut app, _rt, _id) = long_explorer();
    let f = frame(&app);
    let ws = f.workspace.unwrap();
    let top = f.get("file00.txt").bounds;
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    ui.point_at(iced::Point::new(
        ws.x + ws.width / 2.0,
        ws.y + ws.height / 2.0,
    ));
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
        delta: iced::mouse::ScrollDelta::Lines { x: 0.0, y: -200.0 },
    })]);
    let msgs: Vec<Message> = ui.into_messages().collect();
    apply(&mut app, msgs);
    let tall = Size::new(WINDOW.width, 1400.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), tall, app.view());
    let at = std::time::Instant::now();
    let _ = ui.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
        at,
    ))]);
    let msgs: Vec<Message> = ui.into_messages().collect();
    assert!(!msgs.is_empty(), "the stale frame says so");
    apply(&mut app, msgs);
    let seen = texts(&app, tall);
    let first = seen
        .iter()
        .find(|s| s.text == "file00.txt")
        .expect("the first row is drawn at the new height");
    assert!(
        (first.bounds.y - top.y).abs() <= app.look.row_h(),
        "rows start at {} not at {}",
        first.bounds.y,
        top.y
    );
    let last = seen.iter().find(|s| s.text == "file39.txt").unwrap();
    let rows = seen.iter().filter(|s| s.text.starts_with("file")).count();
    assert_eq!(rows, 40, "every row, none twice");
    assert!(last.bounds.y > first.bounds.y);
}

fn default_branch_with_settings() -> (App, tokio::runtime::Runtime, RepoId) {
    use mono_core::domain::{Repo, RepoMeta};
    use mono_core::settings::Settings;
    use mono_core::store::{Store, repos};
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Changes);
    let mut snap = (*repo_model::fixtures::at(1)).clone();
    snap.generation = 2;
    snap.head = HeadState::OnBranch {
        name: "main".into(),
    };
    let m = &mut project(&mut app, id).model;
    m.update(repo_model::Msg::Opened {
        snapshot: Arc::new(snap),
        policy: None,
        watch_error: None,
    });
    m.update(repo_model::Msg::Branches(
        2,
        Ok(repo_model::fixtures::branch_doc(true)),
    ));
    let store = Store::open_in_memory().unwrap();
    for (rid, name) in [(RepoId::new(), "aaa-first"), (id, "acme")] {
        let repo = Repo {
            id: rid,
            path: format!("/srv/{name}").into(),
            name: name.into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
    }
    let _ = app.update(Message::Run(Action::OpenSettings));
    let settings = Settings::new(store);
    let overview = settings.overview().unwrap();
    let _ = app.update(Message::Settings(views::settings::Msg::Fetched {
        job: 1,
        result: Ok((
            views::settings::SettingsRef(std::sync::Arc::new(settings)),
            overview,
        )),
    }));
    let _ = app.update(Message::Run(Action::CloseOverlay));
    (app, rt, id)
}

#[test]
fn the_repo_setting_link_opens_repositories_with_this_repository_selected() {
    let (mut app, _rt, id) = default_branch_with_settings();
    assert!(found(&app, "repo setting"), "the link keeps its label");
    let msgs = clicked(&app, "repo setting");
    apply(&mut app, msgs);
    assert_eq!(app.overlay, Some(Overlay::Settings));
    let model = &app.settings.model;
    assert_eq!(
        model.selected_repo(),
        Some(id),
        "this repository, not the first"
    );
    let shown: Vec<&str> = model.sections().iter().map(|s| s.section.title()).collect();
    assert_eq!(shown.first().copied(), Some("Repositories"), "{shown:?}");
}

mod audit;

const KIND_WORDS: [&str; 15] = [
    "file", "diff", "commit", "history", "search", "preview", "session", "board", "infra", "vault",
    "skills", "audit", "calendar", "monos", "page",
];

fn strip_titles_and_icons(app: &App) -> (Vec<String>, usize) {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    let bar = ui.find(strip::bar_id()).unwrap().bounds();
    let icon = strip::icon_id();
    let (mut titles, mut icons) = (Vec::new(), 0);
    let _ = ui.find(|c: Candidate<'_>| {
        match c {
            Candidate::Container {
                id: Some(id),
                bounds,
                ..
            } if *id == icon && bar.contains(bounds.center()) => icons += 1,
            Candidate::Text {
                content, bounds, ..
            } if bar.contains(bounds.center()) && content.chars().any(char::is_alphanumeric) => {
                titles.push(content.to_owned());
            }
            _ => {}
        }
        None::<Target>
    });
    (titles, icons)
}

#[test]
fn a_tab_shows_an_icon_and_its_title_never_its_kind_word() {
    let make = || {
        let (mut app, rt, id) = history();
        let v = project(&mut app, id);
        let head = v.model.history.selected.clone().unwrap();
        v.model.tabs.open(Tab::Diff(diff::DiffKey::Commit(head)));
        let _ = v.new_terminal();
        let _ = app.update(Message::Run(Action::OpenPage(Page::Calendar)));
        (app, rt, id)
    };
    each_cfg(make, |app, _, cfg| {
        let (titles, icons) = strip_titles_and_icons(app);
        assert!(titles.len() >= 3, "{cfg:?}: {titles:?}");
        for t in &titles {
            let first = t.split_whitespace().next().unwrap_or_default();
            assert!(
                !KIND_WORDS.contains(&first),
                "{cfg:?}: tab text {t:?} starts with its kind"
            );
        }
        assert_eq!(icons, titles.len(), "{cfg:?}: one icon per tab {titles:?}");
    });
}

fn first_row_under_the_strip(app: &App) -> Vec<String> {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    let bar = ui.find(strip::bar_id()).unwrap().bounds();
    let under: Vec<Seen> = texts(app, WINDOW)
        .into_iter()
        .filter(|s| s.bounds.y >= bar.y + bar.height && s.bounds.x >= bar.x)
        .collect();
    let Some(top) = under.iter().map(|s| s.bounds.y).reduce(f32::min) else {
        return Vec::new();
    };
    let row = app.look.row_h();
    under
        .into_iter()
        .filter(|s| s.bounds.y < top + row)
        .map(|s| s.text)
        .collect()
}

#[test]
fn a_page_starts_with_its_working_header_not_its_name() {
    for cfg in [CFGS[0], CFGS[1]] {
        for p in Page::ALL {
            let (mut app, _rt, _ids) = with_projects(&["acme"]);
            configure(&mut app, cfg);
            let _ = app.update(Message::Run(Action::OpenPage(p)));
            assert_eq!(app.active_tab(), Some(&Tab::Page(p)));
            let first = first_row_under_the_strip(&app);
            assert!(!first.is_empty(), "{cfg:?} {p:?}: nothing under the strip");
            assert!(
                !first.iter().any(|t| t == p.name()),
                "{cfg:?} {p:?}: the first row repeats the title: {first:?}"
            );
            if p == Page::Calendar {
                let plan = crate::testing::ph(crate::icons::ui::Ui::CalendarPlus);
                assert!(
                    first.contains(&plan),
                    "{cfg:?}: Plan week is in the cycle header: {first:?}"
                );
            }
        }
    }
}

fn box_left_of(app: &App, x: f32, band: (f32, f32)) -> Rectangle {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
    let mut best: Option<Rectangle> = None;
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Container { bounds: b, .. } = c {
            let mid = b.y + b.height / 2.0;
            let end = b.x + b.width;
            let fits = mid > band.0 && mid < band.1 && end <= x + 0.5 && b.width >= 4.0;
            let nearer = best.is_none_or(|o| {
                let o_end = o.x + o.width;
                end > o_end + 0.5 || ((end - o_end).abs() <= 0.5 && b.width < o.width)
            });
            if fits && nearer {
                best = Some(b);
            }
        }
        None::<Target>
    });
    best.unwrap_or_else(|| panic!("no box left of {x} in {band:?}"))
}

#[test]
fn file_icons_are_the_icon_token_wide_in_the_explorer_and_the_search_page() {
    each_cfg(explorer, |app, _, cfg| {
        let f = scene(app, cfg, "explorer icons");
        let ws = f.workspace.unwrap();
        let name = f.get_in("a.txt", ws).bounds;
        let band = (name.y, name.y + name.height);
        let icon = box_left_of(app, name.x, band);
        assert!(
            (icon.width - app.look.icon()).abs() < 0.5,
            "{cfg:?}: {icon:?} beside {name:?}"
        );
    });
    each_cfg(search_scene, |app, _, cfg| {
        let f = scene(app, cfg, "search icons");
        let l = app.look;
        let heads = rects(&f, &["Files · 2", "Sessions · 2"]);
        let meta = f
            .seen
            .iter()
            .filter(|s| s.text == "acme" && s.bounds.x >= f.main.x)
            .find(|s| s.bounds.y > heads[0].y && s.bounds.y < heads[1].y)
            .expect("the first file row's meta")
            .bounds;
        let band = (meta.y - l.row2() / 2.0, meta.y);
        let icon = box_left_of(app, meta.x, band);
        assert!(
            (icon.width - l.icon()).abs() < 0.5,
            "{cfg:?}: {icon:?} beside {meta:?}"
        );
        let line = (l.ui * 1.3).round();
        assert!(icon.height <= line + 0.5, "{cfg:?}: {icon:?} over {line}");
    });
}

const MAIN_YML: &str = "roles/cleanup/defaults/main.yml";

fn owner_changes() -> (App, tokio::runtime::Runtime, RepoId) {
    use mono_git::state::{Change, ChangeKind};
    let (mut app, rt, id) = loaded_on(WorkspaceTab::Changes);
    let m = &mut project(&mut app, id).model;
    let mut s = (*repo_model::fixtures::at(2)).clone();
    s.staged.clear();
    s.untracked = vec!["credentials/stats".into()];
    s.unstaged = vec![Change {
        path: MAIN_YML.into(),
        kind: ChangeKind::Modified,
        from: None,
    }];
    let s = Arc::new(s);
    m.update(repo_model::Msg::Changed(s.clone()));
    let none = std::collections::HashSet::new();
    let tree = repo_model::tree_doc(&s, &none, repo_model::Layout::Tree);
    m.update(repo_model::Msg::Tree(2, Arc::new(tree)));
    (app, rt, id)
}

fn near(a: u32, b: u32) -> bool {
    let [_, r, g, bl] = a.to_be_bytes();
    let [_, r2, g2, b2] = b.to_be_bytes();
    u32::from(r.abs_diff(r2)) + u32::from(g.abs_diff(g2)) + u32::from(bl.abs_diff(b2)) < 24
}

fn text_on_line(f: &Frame, text: &str, pane: Rectangle, y: f32) -> Rectangle {
    f.seen
        .iter()
        .find(|s| s.text == text && inside(s.bounds, pane) && (mid_y(s.bounds) - y).abs() < 2.0)
        .unwrap_or_else(|| panic!("no {text:?} on the line at {y}"))
        .bounds
}

fn painted_in(frame: &(Vec<u8>, usize), b: Rectangle, tone: u32) -> bool {
    let mut y = b.y;
    while y < b.y + b.height {
        let mut x = b.x;
        while x < b.x + b.width {
            if near(pixel_at(frame, x, y), tone) {
                return true;
            }
            x += 0.5;
        }
        y += 0.5;
    }
    false
}

#[test]
fn folders_carry_a_dot_of_their_loudest_change_in_the_letter_column() {
    each_cfg(owner_changes, |app, _, cfg| {
        let f = scene(app, cfg, "changes dots");
        let ws = f.workspace.unwrap();
        let what = format!("{cfg:?}");
        let frame = frame_pixels(app, WINDOW);
        let rows = [
            "CHANGES",
            "credentials",
            "stats",
            "roles",
            "cleanup",
            "defaults",
            "main.yml",
        ];
        let at: Vec<Rectangle> = rows.iter().map(|t| f.get_in(t, ws).bounds).collect();
        assert!(row_order(&at), "{what}: {at:?}");
        let u = text_on_line(&f, "U", ws, mid_y(at[2]));
        let m = text_on_line(&f, "M", ws, mid_y(at[6]));
        assert!(
            (mid_x(u) - mid_x(m)).abs() < 0.5,
            "{what}: one letter column"
        );
        for (row, tone) in [
            (at[1], theme::UNTRACKED),
            (at[3], theme::MODIFIED),
            (at[4], theme::MODIFIED),
            (at[5], theme::MODIFIED),
        ] {
            let got = pixel_at(&frame, mid_x(u), mid_y(row));
            assert!(
                near(got, tone),
                "{what}: dot {got:06x} vs {tone:06x} at {row:?}"
            );
            let off = pixel_at(&frame, mid_x(u) - 4.0, mid_y(row));
            assert!(!near(off, tone), "{what}: the dot is small at {row:?}");
            assert!(row.x + row.width < mid_x(u) - 4.0, "{what}: after the name");
        }
        for (b, tone) in [(u, theme::UNTRACKED), (m, theme::MODIFIED)] {
            let fill = pixel_at(&frame, ws.x + 2.0, mid_y(b));
            assert!(
                ink_span(&frame, b, fill).is_some(),
                "{what}: {b:?} is painted"
            );
            assert!(painted_in(&frame, b, tone), "{what}: {b:?} in {tone:06x}");
        }
    });
}

#[test]
fn a_hovered_changes_row_paints_discard_and_stage_before_its_letter() {
    each_cfg(owner_changes, |app, id, cfg| {
        let hover = crate::views::repo::Msg::ChangesHover(
            repo_model::Section::Unstaged,
            MAIN_YML.into(),
            true,
        );
        let _ = project(app, id).update(hover);
        let f = scene(app, cfg, "changes hover");
        let ws = f.workspace.unwrap();
        let what = format!("{cfg:?}");
        let name = f.get_in("main.yml", ws);
        let y = mid_y(name.bounds);
        let discard = text_on_line(&f, &ph(Ui::ArrowCounterClockwise), ws, y);
        let stage = text_on_line(&f, &ph(Ui::Plus), ws, y);
        let letter = text_on_line(&f, "M", ws, y);
        let shown = name.shown;
        assert!(
            shown.x + shown.width <= discard.x,
            "{what}: the name gives way"
        );
        assert!(
            discard.x + discard.width <= stage.x,
            "{what}: Discard, then Stage"
        );
        assert!(
            stage.x + stage.width <= letter.x,
            "{what}: before the letter"
        );
        let frame = frame_pixels(app, WINDOW);
        let fill = pixel_at(&frame, ws.x + 2.0, y);
        for (g, n) in [(discard, "Discard"), (stage, "Stage")] {
            let around = rect(g.x - 2.0, g.y, g.width + 4.0, g.height);
            let (lo, hi) = ink_span(&frame, around, fill)
                .unwrap_or_else(|| panic!("{what}: {n} paints nothing"));
            assert!(
                lo >= g.x - 1.0 && hi <= g.x + g.width + 1.0,
                "{what}: {n} in its box"
            );
            assert!(hi - lo > g.width / 2.0, "{what}: {n} is a whole glyph");
        }
        let back = ph(Ui::ArrowCounterClockwise);
        let drawn = f
            .seen
            .iter()
            .filter(|s| s.text == back && inside(s.bounds, ws))
            .count();
        assert_eq!(drawn, 2, "{what}: the label's and the hovered row's");
    });
}

fn owner_all_changes() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = owner_changes();
    let m = &mut project(&mut app, id).model;
    m.update(repo_model::Msg::Select(diff::DiffKey::Changes));
    let raw = include_bytes!("../../../../../tests/fixtures/git/diff/diff-changes-tab.txt");
    let files = mono_git::parse::diff::parse_diff(raw).unwrap();
    let ops = [diff::HunkOp::None, diff::HunkOp::Stage];
    let doc = diff::build_review(
        diff::DiffKey::Changes,
        files.into_iter().zip(ops).collect(),
        diff::LONG_LINE,
    );
    let key = diff::DiffKey::Changes;
    m.update(repo_model::Msg::Diff(2, key, Ok(Arc::new(doc))));
    (app, rt, id)
}

#[test]
fn the_all_changes_tab_heads_each_card_as_the_reference() {
    each_cfg(owner_all_changes, |app, _, cfg| {
        let f = scene(app, cfg, "all changes");
        let main = f.main;
        let what = format!("{cfg:?}");
        let l = app.look;
        let all = Tab::Diff(diff::DiffKey::Changes);
        assert_eq!(app.active_tab(), Some(&all));
        let heads = ["2 files", "1/2", "+3", "Old", "New"];
        let ranges = ["@@ -9,4 +9,5 @@", "@@ -0,0 +1,1 @@"];
        for t in heads.iter().chain(&ranges) {
            let _ = f.get_in(t, main);
        }
        let frame = frame_pixels(app, WINDOW);
        let cards = [
            ("stats", "credentials", "+1"),
            ("main.yml", "roles/cleanup/defaults", "+2"),
        ];
        for (name, dir, plus) in cards {
            let n = f.get_in(name, main);
            let y = mid_y(n.bounds);
            let d = text_on_line(&f, dir, main, y);
            let count = text_on_line(&f, plus, main, y);
            let discard = text_on_line(&f, &ph(Ui::ArrowCounterClockwise), main, y);
            let stage = text_on_line(&f, &ph(Ui::Check), main, y);
            let order = [n.bounds, d, count, discard, stage];
            for w in order.windows(2) {
                assert!(
                    w[0].x + w[0].width <= w[1].x,
                    "{what}: {name} head in order {order:?}"
                );
            }
            assert!(inside(stage, main), "{what}: {name} head inside the pane");
            painted_whole(&frame, n, l.meta(), main, &what);
            painted_whole(&frame, f.get_in(dir, main), l.meta(), main, &what);
            let head = f
                .seen
                .iter()
                .filter(|s| s.text.starts_with("@@") && inside(s.bounds, main) && s.bounds.y > y)
                .map(|s| s.bounds.y)
                .fold(f32::MAX, f32::min);
            assert!(
                head - y < 2.0 * l.row_h(),
                "{what}: {name}'s @@ right under its head"
            );
        }
    });
}

#[test]
fn an_empty_editor_group_draws_no_tab_strip() {
    let (app, _rt, _ids) = with_projects(&["acme"]);
    assert!(bounds_of(&app, crate::app::strip::bar_id()).is_none());
    let (app, _rt, _id) = rust_in_a_function();
    assert!(bounds_of(&app, crate::app::strip::bar_id()).is_some());
}
