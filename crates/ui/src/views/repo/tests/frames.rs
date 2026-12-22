#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "pixels of a window under two thousand wide"
)]

use std::collections::VecDeque;

use iced::advanced::renderer::Headless;
use iced::advanced::widget::{Id, Operation, operation::Outcome};
use iced::futures::StreamExt;
use iced::widget::{container, mouse_area, row, space, stack};
use iced::{Event, Length, Point, Rectangle, Size, mouse};
use iced_test::runtime::user_interface::{Cache, State, UserInterface};
use iced_test::runtime::{Action, task};
use mono_git::read::DirEntry;

use super::*;

const WINDOW: Size = Size::new(1000.0, 600.0);
const PANE: f32 = 300.0;
const REDRAWS: usize = 3;

fn window(v: &RepoView, pane: f32) -> Element<'_, Msg> {
    let l = Look::DEFAULT;
    let panes = row![
        container(v.workspace(l)).width(pane).height(Length::Fill),
        crate::kit::line::vline(l),
        container(main(v)).width(Length::Fill).height(Length::Fill),
    ];
    let grip = mouse_area(space().width(5.0).height(Length::Fill))
        .interaction(mouse::Interaction::ResizingHorizontally);
    let grips = row![space().width(pane - 2.0), grip].height(Length::Fill);
    stack![panes, grips].into()
}

type Text = (String, Rectangle);

#[derive(Default)]
struct Texts(Vec<Text>);

impl Operation for Texts {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn text(&mut self, _id: Option<&Id>, bounds: Rectangle, text: &str) {
        self.0.push((text.to_owned(), bounds));
    }
}

fn renderer() -> iced::Renderer {
    crate::testing::load_fonts();
    iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::theme::ui_font(),
        iced::Pixels(16.0),
        None,
    ))
    .expect("a headless renderer")
}

fn redraw() -> Event {
    Event::Window(iced::window::Event::RedrawRequested(
        std::time::Instant::now(),
    ))
}

fn build<'a>(
    v: &'a RepoView,
    pane: f32,
    r: &mut iced::Renderer,
    cache: Cache,
    ops: Vec<Box<dyn Operation>>,
) -> UserInterface<'a, Msg, iced::Theme, iced::Renderer> {
    let mut ui = UserInterface::build(window(v, pane), WINDOW, cache, r);
    for op in ops {
        let mut next = Some(op);
        while let Some(mut op) = next.take() {
            ui.operate(r, op.as_mut());
            if let Outcome::Chain(o) = op.finish() {
                next = Some(o);
            }
        }
    }
    ui
}

type Running = iced::futures::stream::BoxStream<'static, Action<Msg>>;

#[derive(Default)]
struct Left {
    ops: Vec<Box<dyn Operation>>,
    running: Vec<Running>,
}

fn drive(mut stream: Running, r: &mut iced::Renderer, queue: &mut VecDeque<Msg>, left: &mut Left) {
    use iced::advanced::Renderer as _;
    while let Some(a) = iced::futures::executor::block_on(stream.next()) {
        match a {
            Action::Output(m) => queue.push_back(m),
            Action::Widget(op) => left.ops.push(op),
            Action::Image(iced_test::runtime::image::Action::Allocate(handle, sender)) => {
                r.allocate_image(&handle, move |a| {
                    let _ = sender.send(a);
                });
                left.running.push(stream);
                return;
            }
            _ => {}
        }
    }
}

fn apply(v: &mut RepoView, r: &mut iced::Renderer, left: &mut Left, m: Msg) {
    let mut queue = VecDeque::from([m]);
    let mut n = 0;
    while let Some(m) = queue.pop_front() {
        n += 1;
        assert!(n < 500, "no quiet point: {m:?}");
        if let Some(stream) = task::into_stream(v.update(m)) {
            drive(stream, r, &mut queue, left);
        }
    }
}

fn ready(r: &mut iced::Renderer, left: &mut Left) -> Vec<Msg> {
    use iced::futures::FutureExt as _;
    let mut queue = VecDeque::new();
    for mut stream in std::mem::take(&mut left.running) {
        match stream.next().now_or_never() {
            None => left.running.push(stream),
            Some(None) => {}
            Some(Some(a)) => {
                let once = iced::futures::stream::once(async { a });
                drive(once.chain(stream).boxed(), r, &mut queue, left);
            }
        }
    }
    queue.into()
}

fn relaid(state: &State) -> bool {
    match state {
        State::Updated {
            has_layout_changed, ..
        } => *has_layout_changed,
        State::Outdated => true,
    }
}

struct Loop {
    v: RepoView,
    r: iced::Renderer,
    cache: Option<Cache>,
    left: Left,
    pane: f32,
    shoot: bool,
    probe: fn(&RepoView) -> String,
    _rt: tokio::runtime::Runtime,
}

struct Step {
    sent: Vec<Msg>,
    redraws: usize,
    settled: bool,
    texts: Vec<Text>,
    pixels: Vec<u8>,
    note: String,
}

#[derive(Default)]
struct Input {
    events: Vec<Event>,
    at: Point,
    msgs: Vec<Msg>,
    pane: Option<f32>,
}

fn moved(at: Point) -> Input {
    let events = vec![Event::Mouse(mouse::Event::CursorMoved { position: at })];
    Input {
        events,
        at,
        ..Input::default()
    }
}

fn stay(at: Point) -> Input {
    Input {
        at,
        ..Input::default()
    }
}

fn wheel(at: Point, y: f32) -> Input {
    let delta = mouse::ScrollDelta::Lines { x: 0.0, y };
    let events = vec![Event::Mouse(mouse::Event::WheelScrolled { delta })];
    Input {
        events,
        at,
        ..Input::default()
    }
}

fn message(at: Point, m: Msg) -> Input {
    Input {
        at,
        msgs: vec![m],
        ..Input::default()
    }
}

fn resized(at: Point, w: f32) -> Input {
    Input {
        at,
        pane: Some(w),
        ..Input::default()
    }
}

impl Loop {
    fn new(m: RepoModel) -> Self {
        let (v, rt) = view_with(m);
        Self::of(v, rt)
    }

    fn of(v: RepoView, rt: tokio::runtime::Runtime) -> Self {
        Self {
            v,
            r: renderer(),
            cache: Some(Cache::default()),
            left: Left::default(),
            pane: PANE,
            shoot: false,
            probe: |_| String::new(),
            _rt: rt,
        }
    }

    fn run(&mut self, inputs: impl IntoIterator<Item = Input>) -> Vec<Step> {
        let mut inputs = inputs.into_iter();
        let mut steps = Vec::new();
        self.run_by(|last| {
            steps.extend(last);
            inputs.next()
        });
        steps
    }

    fn run_by(&mut self, mut next: impl FnMut(Option<Step>) -> Option<Input>) {
        let null = &mut iced::advanced::clipboard::Null;
        let theme = Look::DEFAULT.iced_theme();
        let style = iced::advanced::renderer::Style {
            text_color: color(theme::TEXT),
        };
        let size = Size::new(WINDOW.width as u32, WINDOW.height as u32);
        let cache = self.cache.take().unwrap_or_default();
        let ops = std::mem::take(&mut self.left.ops);
        let mut ui = build(&self.v, self.pane, &mut self.r, cache, ops);
        let mut last = None;
        while let Some(mut input) = next(last.take()) {
            let cursor = mouse::Cursor::Available(input.at);
            let mut sent = Vec::new();
            let mut arrived = ready(&mut self.r, &mut self.left);
            arrived.append(&mut input.msgs);
            if !arrived.is_empty() || input.pane.is_some() {
                let c = ui.into_cache();
                self.pane = input.pane.unwrap_or(self.pane);
                for m in arrived {
                    sent.push(m.clone());
                    apply(&mut self.v, &mut self.r, &mut self.left, m);
                }
                let ops = std::mem::take(&mut self.left.ops);
                ui = build(&self.v, self.pane, &mut self.r, c, ops);
            }
            if !input.events.is_empty() {
                let mut out = Vec::new();
                let _ = ui.update(&input.events, cursor, &mut self.r, null, &mut out);
                if !out.is_empty() {
                    let c = ui.into_cache();
                    for m in out {
                        sent.push(m.clone());
                        apply(&mut self.v, &mut self.r, &mut self.left, m);
                    }
                    let ops = std::mem::take(&mut self.left.ops);
                    ui = build(&self.v, self.pane, &mut self.r, c, ops);
                }
            }
            let mut redraws = 0;
            let mut late = Vec::new();
            let settled = loop {
                redraws += 1;
                let mut out = Vec::new();
                let (state, _) = ui.update(&[redraw()], cursor, &mut self.r, null, &mut out);
                if out.is_empty() && !relaid(&state) {
                    break true;
                }
                if redraws >= REDRAWS {
                    late = out;
                    break false;
                }
                if !out.is_empty() {
                    let c = ui.into_cache();
                    for m in out {
                        sent.push(m.clone());
                        apply(&mut self.v, &mut self.r, &mut self.left, m);
                    }
                    let ops = std::mem::take(&mut self.left.ops);
                    ui = build(&self.v, self.pane, &mut self.r, c, ops);
                }
            };
            let mut texts = Texts::default();
            ui.operate(&self.r, &mut texts);
            ui.draw(&mut self.r, &theme, &style, cursor);
            let pixels = if self.shoot {
                Headless::screenshot(&mut self.r, size, 1.0, color(theme::BG))
            } else {
                Vec::new()
            };
            if !late.is_empty() {
                let c = ui.into_cache();
                for m in late {
                    sent.push(m.clone());
                    apply(&mut self.v, &mut self.r, &mut self.left, m);
                }
                let ops = std::mem::take(&mut self.left.ops);
                ui = build(&self.v, self.pane, &mut self.r, c, ops);
            }
            last = Some(Step {
                sent,
                redraws,
                settled,
                texts: texts.0,
                pixels,
                note: (self.probe)(&self.v),
            });
        }
        self.cache = Some(ui.into_cache());
    }

    fn one(&mut self, input: Input) -> Step {
        self.run([input]).pop().unwrap()
    }

    fn point(&mut self, at: Point) -> Step {
        self.one(moved(at))
    }

    fn still(&mut self, at: Point) -> Step {
        self.one(stay(at))
    }

    fn settle(&mut self, at: Point) -> Step {
        let mut s = self.still(at);
        for _ in 0..WAIT {
            if s.sent.is_empty() && self.left.running.is_empty() {
                return s;
            }
            s = self.still(at);
        }
        panic!(
            "no quiet frame in {WAIT}: {} allocations pending",
            self.left.running.len()
        );
    }

    fn settled(&mut self, inputs: Vec<Input>) -> Vec<Step> {
        let script = inputs.into_iter().flat_map(|i| {
            let at = i.at;
            [i, stay(at)]
        });
        let steps = self.run(script);
        let mut out = Vec::new();
        let mut log = Vec::new();
        let mut it = steps.into_iter();
        while let (Some(s), Some(still)) = (it.next(), it.next()) {
            log.push(sent_of(&s));
            assert!(s.settled, "unsettled frame presented: {log:#?}");
            assert!(still.sent.is_empty() && still.redraws == 1, "{log:#?}");
            assert_eq!(still.texts, s.texts, "{log:#?}");
            out.push(s);
        }
        out
    }
}

fn find(texts: &[Text], label: &str) -> Rectangle {
    texts
        .iter()
        .find_map(|(t, b)| (t == label).then_some(*b))
        .unwrap_or_else(|| panic!("{label} is drawn: {texts:?}"))
}

fn sent_of(s: &Step) -> String {
    let names: Vec<String> = s
        .sent
        .iter()
        .map(|m| format!("{m:?}").chars().take(70).collect())
        .collect();
    format!("{} redraws {names:?} {}", s.redraws, s.note)
}

fn minus<'t>(a: &'t [Text], b: &[Text]) -> Vec<&'t Text> {
    a.iter().filter(|t| !b.contains(t)).collect()
}

fn glyph(t: &str) -> bool {
    t.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c))
}

fn only_hovered_rows_change(before: &[Text], after: &[Text], ys: [f32; 2], log: &[String]) {
    let half = Look::DEFAULT.row_h() / 2.0;
    for t in minus(before, after).into_iter().chain(minus(after, before)) {
        let near = ys.iter().any(|y| (t.1.center_y() - y).abs() <= half);
        assert!(glyph(&t.0) && near, "{t:?} changed: {log:#?}");
    }
}

fn relist(m: &mut RepoModel, names: &[String]) {
    let entries: Vec<DirEntry> = names
        .iter()
        .map(|n| DirEntry {
            name: n.clone(),
            dir: !n.contains('.'),
            ignored: n == "target",
            lossy: false,
        })
        .collect();
    let fx = m.update(model::Msg::Listed(
        1,
        0,
        String::new(),
        Ok(Some(Arc::new(entries))),
    ));
    for e in fx {
        if let Effect::LayoutExplorer(input) = e {
            let doc = model::layout(&input);
            m.update(model::Msg::ExplorerLaid(1, Arc::new(doc)));
        }
    }
}

fn explorer_of(names: &[String]) -> RepoModel {
    let mut explorer = loaded();
    explorer.workspace = model::WorkspaceTab::Explorer;
    relist(&mut explorer, names);
    explorer.update(model::Msg::OpenAt("c.txt".into(), 1));
    explorer.update(model::Msg::DocLoaded(
        "c.txt".into(),
        Ok(Arc::new(crate::testing::editor_model(
            "c.txt",
            &"some text\n".repeat(80),
        ))),
    ));
    explorer
}

fn four() -> [String; 4] {
    ["src", "target", "c.txt", "letters.txt"].map(String::from)
}

fn changes() -> RepoModel {
    let mut m = loaded();
    m.workspace = model::WorkspaceTab::Changes;
    m
}

const AWAY: Point = Point::new(PANE + 300.0, WINDOW.height - 10.0);

const PLACE_REDRAWS: usize = 1;
const WHEEL_REDRAWS: usize = 2;

#[test]
fn crossing_the_splitter_and_the_rows_settles_and_moves_only_the_hovered_row() {
    for (tab, m, label) in [
        ("changes", changes(), "a.rs"),
        ("explorer", explorer_of(&four()), "c.txt"),
    ] {
        let mut lp = Loop::new(m);
        let first = lp.point(AWAY);
        let y = find(&first.texts, label).center_y();
        let right = (0..120u16).map(|i| Point::new(PANE - 80.0 + f32::from(i), y));
        let left = (0..120u16).map(|i| Point::new(PANE + 40.0 - f32::from(i), y));
        let down = (0..200u16).map(|i| Point::new(PANE - 100.0, 60.0 + f32::from(i)));
        let up = (0..200u16).map(|i| Point::new(PANE - 100.0, 260.0 - f32::from(i)));
        let across: Vec<Point> = right.chain(left).collect();
        let places: Vec<Point> = across.iter().copied().chain(down).chain(up).collect();
        let steps = lp.settled(places.iter().map(|p| moved(*p)).collect());
        let mut log = vec![tab.to_owned()];
        let mut before = (AWAY, first.texts);
        let mut crossings = Vec::new();
        for (i, (at, s)) in places.iter().zip(steps).enumerate() {
            log.push(format!("{at:?}: {}", sent_of(&s)));
            assert!(s.redraws <= PLACE_REDRAWS, "{log:#?}");
            only_hovered_rows_change(&before.1, &s.texts, [before.0.y, at.y], &log);
            if i < across.len() {
                crossings.extend(s.sent.iter().filter_map(|m| match m {
                    Msg::InChanges(on) | Msg::InExplorer(on) => Some(*on),
                    _ => None,
                }));
            }
            before = (*at, s.texts);
        }
        let want = [true, false, true];
        assert_eq!(crossings, want, "in from away, out, back in: {log:#?}");
    }
}

#[test]
fn wheeling_the_explorer_down_and_up_presents_settled_frames() {
    let mut names: Vec<String> = (0..300).map(|i| format!("f{i:03}.txt")).collect();
    names.push("c.txt".into());
    let mut lp = Loop::new(explorer_of(&names));
    let at = Point::new(PANE - 100.0, 300.0);
    let _ = lp.point(at);
    let turns = [-1.0, 1.0]
        .into_iter()
        .flat_map(|y| (0..20).map(move |_| wheel(at, y)));
    let steps = lp.settled(turns.collect());
    let log: Vec<String> = steps.iter().map(sent_of).collect();
    assert!(steps.iter().all(|s| s.redraws <= WHEEL_REDRAWS), "{log:#?}");
}

#[test]
fn a_hovered_changes_row_keeps_its_name_and_mark_where_unhovered() {
    let mut lp = Loop::new(changes());
    let rest = lp.point(AWAY);
    let name = find(&rest.texts, "a.rs");
    let _ =
        lp.v.update(Msg::ChangesHover(Section::Staged, "src/a.rs".into(), true));
    let hovered = lp.still(AWAY);
    assert_eq!(
        find(&hovered.texts, "a.rs"),
        name,
        "the name keeps its bounds"
    );
    let came = minus(&hovered.texts, &rest.texts);
    assert_eq!(came.len(), 2, "the two buttons: {came:?}");
    assert!(
        minus(&rest.texts, &hovered.texts).is_empty(),
        "nothing moved"
    );
    let log = vec!["hovered by message".to_owned()];
    only_hovered_rows_change(&rest.texts, &hovered.texts, [name.center_y(); 2], &log);
}

#[test]
fn the_explorer_row_under_the_pointer_stays_hovered_moving_down_or_up() {
    let names = four();
    let mut lp = Loop::new(explorer_of(&names));
    lp.probe = |v| format!("{:?}", v.pointer.explorer_hover);
    let texts = lp.point(AWAY).texts;
    let ys: Vec<f32> = names.iter().map(|n| find(&texts, n).center_y()).collect();
    let x = PANE - 100.0;
    let down = names.iter().zip(&ys);
    let up = names.iter().zip(&ys).rev();
    let path: Vec<(&str, &String, f32)> = down
        .map(|(n, y)| ("down", n, *y))
        .chain(up.map(|(n, y)| ("up", n, *y)))
        .collect();
    let mut inputs: Vec<Input> = path
        .iter()
        .map(|(_, _, y)| moved(Point::new(x, *y)))
        .collect();
    inputs.push(moved(Point::new(PANE + 300.0, ys[0])));
    let steps = lp.run(inputs);
    for ((way, name, _), s) in path.iter().zip(&steps) {
        assert_eq!(s.note, format!("{:?}", Some(name.as_str())), "{way}");
    }
    assert_eq!(steps.last().unwrap().note, "None", "left the pane");
}

#[test]
fn rows_shifted_under_a_still_pointer_leave_no_hover_once_it_leaves() {
    let mut names = four().to_vec();
    names.push("z.txt".into());
    let mut lp = Loop::new(explorer_of(&names));
    let y = find(&lp.point(AWAY).texts, "c.txt").center_y();
    let at = Point::new(PANE - 100.0, y);
    let _ = lp.point(at);
    assert_eq!(lp.v.pointer.explorer_hover.as_deref(), Some("c.txt"));
    names.pop();
    names.insert(2, "b.txt".into());
    relist(&mut lp.v.model, &names);
    let s = lp.still(at);
    assert!(s.sent.is_empty(), "the slot keeps its state: {:?}", s.sent);
    assert!((find(&s.texts, "b.txt").center_y() - y).abs() < 1.0);
    assert_eq!(
        lp.v.pointer.explorer_hover.as_deref(),
        Some("c.txt"),
        "stale"
    );
    let out = lp.point(Point::new(PANE + 100.0, y));
    assert_eq!(
        lp.v.pointer.explorer_hover, None,
        "the pane was left: {:?}",
        out.sent
    );
}

#[test]
fn leaving_a_pane_clears_its_row_hover() {
    let (mut v, _rt) = view_with(loaded());
    let _ = v.update(Msg::Hover("c.txt".into(), true));
    let _ = v.update(Msg::InExplorer(false));
    assert_eq!(v.pointer.explorer_hover, None);
    let _ = v.update(Msg::ChangesHover(Section::Staged, "a.rs".into(), true));
    let _ = v.update(Msg::InChanges(false));
    assert_eq!(v.pointer.changes_hover, None);
}

fn pixel(pixels: &[u8], p: Point) -> [u8; 4] {
    let (x, y) = (p.x.round() as usize, p.y.round() as usize);
    let at = (y * WINDOW.width as usize + x) * 4;
    pixels[at..at + 4].try_into().unwrap()
}

fn paper(px: [u8; 4]) -> bool {
    px[..3].iter().all(|c| *c > 200)
}

const WAIT: usize = 2_000;

fn pdf_loop() -> (Loop, Vec<Text>, tempfile::TempDir) {
    let dir = crate::testing::temp_repo();
    let pdf = include_bytes!("../../../../../../tests/fixtures/pdf/shapes.pdf");
    crate::testing::put(dir.path().join("repo/report.pdf"), pdf);
    let (v, rt) = super::real_view(dir.path());
    let mut lp = Loop::of(v, rt);
    lp.shoot = true;
    let open = Msg::Model(model::Msg::OpenAt("report.pdf".into(), 1));
    apply(&mut lp.v, &mut lp.r, &mut lp.left, open);
    let _: &iced_test::renderer::wgpu::Renderer = &lp.r;
    lp.v.model.workspace = model::WorkspaceTab::Changes;
    for _ in 0..4 {
        lp.still(AWAY);
    }
    let s = lp.settle(AWAY);
    (lp, s.texts, dir)
}

fn page_centre(texts: &[Text]) -> Point {
    let page = find(texts, "Page 1 of 2");
    Point::new(PANE + (WINDOW.width - PANE) / 2.0, page.y + 300.0)
}

#[test]
fn a_drawn_pdf_page_stays_drawn_when_the_view_is_rebuilt() {
    let (mut lp, texts, _dir) = pdf_loop();
    let centre = page_centre(&texts);
    let row = find(&texts, "a.txt");
    assert!(row.x < PANE, "a Changes row: {row:?}");
    let (mut stays, mut quiet, mut shown, mut enter) = (0, true, false, None);
    lp.run_by(|last| {
        let Some(s) = last else {
            return Some(stay(AWAY));
        };
        if shown {
            enter = Some(s);
            return None;
        }
        quiet &= s.sent.is_empty();
        shown = paper(pixel(&s.pixels, centre));
        stays += 1;
        match (shown, stays < WAIT) {
            (true, _) => Some(moved(Point::new(row.center_x(), row.center_y()))),
            (false, true) => Some(stay(AWAY)),
            (false, false) => None,
        }
    });
    assert!(
        shown,
        "the page is not drawn in {WAIT} redraws at {centre:?}"
    );
    assert!(quiet, "no rebuild before");
    let enter = enter.expect("the step entering the row");
    assert!(!enter.sent.is_empty(), "the row sends its hover");
    let px = pixel(&enter.pixels, centre);
    assert!(paper(px), "the page blanked on a rebuild: {px:?}");
}

#[test]
fn a_drawn_pdf_page_stays_drawn_through_a_zoom_step_and_a_resize() {
    let (mut lp, texts, _dir) = pdf_loop();
    let centre = page_centre(&texts);
    lp.probe = |v| match v.model.editors.pdfs.get("report.pdf") {
        Some(model::PdfDoc::Open(o)) => format!("{:?}", o.drawn.get(&0).map(|s| s.w)),
        _ => "none".into(),
    };
    let zoom = Msg::Model(model::Msg::PdfZoom("report.pdf".into(), 1));
    let (mut phase, mut waited, mut since) = (0, 0, String::new());
    let (mut first, mut blanked, mut redrawn) = (None, Vec::new(), [false; 2]);
    let mut n = 0;
    lp.run_by(|last| {
        let Some(s) = last else {
            return Some(stay(AWAY));
        };
        n += 1;
        let drawn = paper(pixel(&s.pixels, centre));
        if first.is_some() && !drawn {
            blanked.push((n, s.note.clone()));
        }
        waited += 1;
        let step = match phase {
            0 if drawn => {
                first = Some(n);
                since.clone_from(&s.note);
                Some(message(AWAY, zoom.clone()))
            }
            1 | 2 if s.note != since => {
                redrawn[phase - 1] = true;
                since.clone_from(&s.note);
                Some(if phase == 1 {
                    resized(AWAY, PANE + 3.0)
                } else {
                    stay(AWAY)
                })
            }
            3 if waited > 5 => return None,
            _ if waited < WAIT => return Some(stay(AWAY)),
            _ => return None,
        };
        phase += 1;
        waited = 0;
        step
    });
    assert!(first.is_some(), "the page is not drawn in {WAIT} redraws");
    assert_eq!(
        redrawn, [true; 2],
        "the zoom and the 3 px each drew the page again"
    );
    assert!(
        blanked.is_empty(),
        "steps that blanked the page: {blanked:?}"
    );
}

fn history_long() -> RepoModel {
    let mut m = changes();
    m.update(model::Msg::Changed(super::super::model::fixtures::at(2)));
    let long = super::super::model::fixtures::long_log(40);
    m.update(model::Msg::Log(2, Ok(long)));
    m.update(model::Msg::History(model::HistoryMsg::Open { head: false }));
    m
}

#[test]
fn moving_and_wheeling_over_the_commits_settles_and_moves_only_the_hovered_row() {
    let mut lp = Loop::new(history_long());
    lp.shoot = true;
    assert_eq!(lp.v.model.tabs.active(), Some(&Tab::History));
    let first = lp.point(AWAY);
    let x = PANE + 250.0;
    let down = (0..400u16).map(|i| Point::new(x, 60.0 + f32::from(i)));
    let up = (0..400u16).map(|i| Point::new(x, 460.0 - f32::from(i)));
    let places: Vec<Point> = down.chain(up).collect();
    let steps = lp.settled(places.iter().map(|p| moved(*p)).collect());
    let mut log = vec!["history".to_owned()];
    let mut before = (AWAY, first.texts, first.pixels);
    for (at, s) in places.iter().zip(steps) {
        log.push(format!("{at:?}: {}", sent_of(&s)));
        assert!(s.redraws <= PLACE_REDRAWS, "{log:#?}");
        only_hovered_rows_change(&before.1, &s.texts, [before.0.y, at.y], &log);
        let hovers = s.sent.iter().filter(|m| matches!(m, Msg::HistoryHover(..)));
        assert!(hovers.count() <= 2, "one leave, one enter: {log:#?}");
        let near = |y: &usize| {
            [before.0.y, at.y]
                .iter()
                .any(|p| (*y as f32 - p).abs() <= Look::DEFAULT.row_h())
        };
        let rows = changed_rows(&before.2, &s.pixels);
        let outside: Vec<usize> = rows.into_iter().filter(|y| !near(y)).collect();
        assert!(outside.is_empty(), "{at:?} pixels changed at {outside:?}");
        before = (*at, s.texts, s.pixels);
    }
    let at = Point::new(x, 300.0);
    let turns = [-1.0, 1.0]
        .into_iter()
        .flat_map(|y| (0..20).map(move |_| wheel(at, y)));
    let steps = lp.settled(turns.collect());
    let log: Vec<String> = steps.iter().map(sent_of).collect();
    assert!(steps.iter().all(|s| s.redraws <= WHEEL_REDRAWS), "{log:#?}");
}

fn changed_rows(a: &[u8], b: &[u8]) -> Vec<usize> {
    let w = WINDOW.width as usize * 4;
    (0..a.len() / w)
        .filter(|y| a[y * w..(y + 1) * w] != b[y * w..(y + 1) * w])
        .collect()
}

#[test]
fn a_pdf_shown_again_after_another_tab_draws_its_page_at_once() {
    let (mut lp, texts, dir) = pdf_loop();
    let centre = page_centre(&texts);
    let other = include_bytes!("../../../../../../tests/fixtures/pdf/shapes.pdf");
    crate::testing::put(dir.path().join("repo/other.pdf"), other);
    lp.probe = |v| format!("{:?}", v.model.tabs.active());
    let open = |rel: &str| Msg::Model(model::Msg::OpenAt(rel.into(), 1));
    let other_shown = "Some(File(\"other.pdf\"))";
    let (mut phase, mut waited, mut back) = (0, 0, None);
    lp.run_by(|last| {
        let Some(s) = last else {
            return Some(stay(AWAY));
        };
        let drawn = paper(pixel(&s.pixels, centre));
        waited += 1;
        let step = match phase {
            0 if drawn => Some(message(AWAY, open("other.pdf"))),
            1 if drawn && s.note == other_shown => Some(stay(AWAY)),
            2 if waited > 5 => Some(message(AWAY, open("report.pdf"))),
            3 => {
                back = Some(s);
                return None;
            }
            _ if waited < WAIT => return Some(stay(AWAY)),
            _ => return None,
        };
        phase += 1;
        waited = 0;
        step
    });
    let back = back.expect("the page, then the other PDF, are drawn in time");
    assert_eq!(
        back.note, "Some(File(\"report.pdf\"))",
        "this one is shown again"
    );
    let px = pixel(&back.pixels, centre);
    assert!(paper(px), "shown again, the page was blank: {px:?}");
}

fn inked(pixels: &[u8], b: Rectangle, tone: u32) -> bool {
    let [_, r, g, bl] = tone.to_be_bytes();
    let near = |p: [u8; 4]| {
        [(p[0], r), (p[1], g), (p[2], bl)]
            .iter()
            .all(|(a, b)| a.abs_diff(*b) < 24)
    };
    let (x0, y0) = (b.x.ceil() as usize, b.y.ceil() as usize);
    let (x1, y1) = ((b.x + b.width) as usize, (b.y + b.height) as usize);
    (y0..y1).any(|y| (x0..x1).any(|x| near(pixel(pixels, Point::new(x as f32, y as f32)))))
}

#[test]
fn the_orphan_links_keep_their_colour_while_a_new_snapshot_reads_branches() {
    use super::super::model::fixtures::{at, branch_doc};
    const LINK: &str = "attach to task…";
    let mut lp = Loop::new(changes());
    lp.shoot = true;
    let blue = |s: &Step| {
        let links = [LINK, "delete"].map(|t| find(&s.texts, t));
        links.iter().all(|b| inked(&s.pixels, *b, theme::ACCENT))
    };
    let rest = lp.point(AWAY);
    assert!(blue(&rest), "the link is blue at rest");
    let _ = lp.v.apply(model::Msg::LintDone(None));
    assert!(blue(&lp.still(AWAY)), "after a lint result");
    let _ = lp.v.apply(model::Msg::Changed(at(2)));
    let between = lp.still(AWAY);
    assert!(!lp.v.model.branches_live(), "the case this guards");
    assert!(blue(&between), "while the branches are read again");
    let _ = lp.v.apply(model::Msg::Branches(2, Ok(branch_doc(true))));
    assert!(blue(&lp.still(AWAY)), "with the new branches");
}
