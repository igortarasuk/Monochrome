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
use iced::{Event, Point, Rectangle, Size, mouse};
use iced_test::runtime::user_interface::{Cache, State, UserInterface};
use iced_test::runtime::{Action, task};

use super::*;

mod strip;

const WINDOW: Size = Size::new(1200.0, 700.0);
const REDRAWS: usize = 3;

#[derive(Default)]
struct Laid(Vec<(String, Rectangle)>);

impl Operation for Laid {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if let Some(id) = id {
            self.0.push((format!("#{id:?}"), bounds));
        }
    }

    fn text(&mut self, _id: Option<&Id>, bounds: Rectangle, text: &str) {
        self.0.push((text.to_owned(), bounds));
    }
}

struct Step {
    sent: Vec<Message>,
    redraws: usize,
    settled: bool,
    laid: Vec<(String, Rectangle)>,
    pixels: Vec<u8>,
}

fn relaid(state: &State) -> bool {
    match state {
        State::Updated {
            has_layout_changed, ..
        } => *has_layout_changed,
        State::Outdated => true,
    }
}

fn redraw() -> Event {
    Event::Window(iced::window::Event::RedrawRequested(
        std::time::Instant::now(),
    ))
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

type Running = iced::futures::stream::BoxStream<'static, Action<Message>>;

#[derive(Default)]
struct Left {
    ops: Vec<Box<dyn Operation>>,
    running: Vec<Running>,
}

fn drive(
    mut stream: Running,
    r: &mut iced::Renderer,
    queue: &mut VecDeque<Message>,
    left: &mut Left,
) {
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

fn apply(app: &mut App, r: &mut iced::Renderer, left: &mut Left, m: Message) {
    let mut queue = VecDeque::from([m]);
    let mut n = 0;
    while let Some(m) = queue.pop_front() {
        n += 1;
        assert!(n < 500, "no quiet point: {m:?}");
        if let Some(stream) = task::into_stream(app.update(m)) {
            drive(stream, r, &mut queue, left);
        }
    }
}

fn ready(r: &mut iced::Renderer, left: &mut Left) -> Vec<Message> {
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

fn build<'a>(
    app: &'a App,
    r: &mut iced::Renderer,
    cache: Cache,
    ops: Vec<Box<dyn Operation>>,
) -> UserInterface<'a, Message, iced::Theme, iced::Renderer> {
    build_in(app, r, cache, ops, WINDOW)
}

fn build_in<'a>(
    app: &'a App,
    r: &mut iced::Renderer,
    cache: Cache,
    ops: Vec<Box<dyn Operation>>,
    window: Size,
) -> UserInterface<'a, Message, iced::Theme, iced::Renderer> {
    let mut ui = UserInterface::build(app.view(), window, cache, r);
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

fn run(app: &mut App, r: &mut iced::Renderer, places: &[Point]) -> Vec<Step> {
    let mut left = Left::default();
    run_with(app, r, &mut left, places)
}

fn run_with(app: &mut App, r: &mut iced::Renderer, left: &mut Left, places: &[Point]) -> Vec<Step> {
    let null = &mut iced::advanced::clipboard::Null;
    let theme = app.look.iced_theme();
    let style = iced::advanced::renderer::Style {
        text_color: crate::theme::color(crate::theme::TEXT),
    };
    let size = Size::new(WINDOW.width as u32, WINDOW.height as u32);
    let bg = crate::theme::color(crate::theme::BG);
    let ops = std::mem::take(&mut left.ops);
    let mut ui = build(app, r, Cache::default(), ops);
    let mut steps = Vec::new();
    for at in places {
        let cursor = mouse::Cursor::Available(*at);
        let mut sent = Vec::new();
        let arrived = ready(r, left);
        if !arrived.is_empty() {
            let c = ui.into_cache();
            for m in arrived {
                sent.push(m.clone());
                apply(app, r, left, m);
            }
            let ops = std::mem::take(&mut left.ops);
            ui = build(app, r, c, ops);
        }
        let mut out = Vec::new();
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: *at });
        let _ = ui.update(&[moved], cursor, r, null, &mut out);
        if !out.is_empty() {
            let c = ui.into_cache();
            for m in out {
                sent.push(m.clone());
                apply(app, r, left, m);
            }
            let ops = std::mem::take(&mut left.ops);
            ui = build(app, r, c, ops);
        }
        let mut redraws = 0;
        let mut late = Vec::new();
        let settled = loop {
            redraws += 1;
            let mut out = Vec::new();
            let (state, _) = ui.update(&[redraw()], cursor, r, null, &mut out);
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
                    apply(app, r, left, m);
                }
                let ops = std::mem::take(&mut left.ops);
                ui = build(app, r, c, ops);
            }
        };
        let mut laid = Laid::default();
        ui.operate(r, &mut laid);
        ui.draw(r, &theme, &style, cursor);
        let pixels = Headless::screenshot(r, size, 1.0, bg);
        if !late.is_empty() {
            let c = ui.into_cache();
            for m in late {
                sent.push(m.clone());
                apply(app, r, left, m);
            }
            let ops = std::mem::take(&mut left.ops);
            ui = build(app, r, c, ops);
        }
        steps.push(Step {
            sent,
            redraws,
            settled,
            laid: laid.0,
            pixels,
        });
    }
    steps
}

fn changed_rows(a: &[u8], b: &[u8]) -> Vec<usize> {
    let w = WINDOW.width as usize * 4;
    (0..a.len() / w)
        .filter(|y| a[y * w..(y + 1) * w] != b[y * w..(y + 1) * w])
        .collect()
}

fn find(laid: &[(String, Rectangle)], label: &str) -> Rectangle {
    laid.iter()
        .find_map(|(t, b)| (t == label).then_some(*b))
        .unwrap_or_else(|| panic!("{label} is laid out: {laid:?}"))
}

fn spans(rows: &[usize]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &y in rows {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == y => *end = y,
            _ => out.push((y, y)),
        }
    }
    out
}

#[test]
fn crossing_the_workspace_splitter_settles_and_repaints_only_the_hovered_row() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    project(&mut app, id).model.workspace = WorkspaceTab::Changes;
    let mut r = renderer();
    let away = Point::new(WINDOW.width - 20.0, WINDOW.height / 2.0);
    let first = run(&mut app, &mut r, &[away]).pop().unwrap();
    let pane = find(&first.laid, &format!("#{:?}", frame::Part::Workspace.id()));
    let y = find(&first.laid, "a.rs").center_y();
    let edge = pane.x + pane.width;
    let mut places = vec![away];
    places.extend((0..160u16).map(|i| Point::new(edge - 100.0 + f32::from(i), y)));
    let steps = run(&mut app, &mut r, &places);
    let row = app.look.row_h();
    let mut log = Vec::new();
    let mut crossings = Vec::new();
    for (pair, at) in steps.windows(2).zip(&places[1..]) {
        let (before, s) = (&pair[0], &pair[1]);
        let names: Vec<String> = s.sent.iter().map(|m| format!("{m:?}")).collect();
        let changed = spans(&changed_rows(&before.pixels, &s.pixels));
        log.push(format!(
            "x {}: {} redraws {names:?} rows {changed:?}",
            at.x, s.redraws
        ));
        assert!(s.settled && s.redraws == 1, "{log:#?}");
        let near = |(a, b): &(usize, usize)| *a as f32 >= y - row && (*b as f32) <= y + 2.0 * row;
        assert!(changed.iter().all(near), "{log:#?}");
        crossings.extend(s.sent.iter().filter_map(|m| match m {
            Message::Project(_, repo::Msg::InChanges(on)) => Some(*on),
            _ => None,
        }));
    }
    assert_eq!(
        crossings,
        [true, false],
        "in from the main pane, out: {log:#?}"
    );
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

#[test]
fn a_pdf_page_stays_drawn_while_the_pointer_crosses_the_workspace_splitter() {
    let dir = crate::testing::temp_repo();
    let pdf = include_bytes!("../../../../../tests/fixtures/pdf/shapes.pdf");
    crate::testing::put(dir.path().join("repo/report.pdf"), pdf);
    let (mut app, _rt, id) = with_real_repo(dir.path());
    project(&mut app, id).model.workspace = WorkspaceTab::Changes;
    let mut r = renderer();
    let _: &iced_test::renderer::wgpu::Renderer = &r;
    let mut left = Left::default();
    let open = repo_model::Msg::OpenAt("report.pdf".into(), 1);
    apply(
        &mut app,
        &mut r,
        &mut left,
        Message::Project(id, open.into()),
    );
    let away = Point::new(WINDOW.width - 20.0, 60.0);
    let mut s = run_with(&mut app, &mut r, &mut left, &[away])
        .pop()
        .unwrap();
    let pane = find(&s.laid, &format!("#{:?}", frame::Part::Workspace.id()));
    let edge = pane.x + pane.width;
    let bar = find(&s.laid, "Page 1 of 2");
    let centre = Point::new(f32::midpoint(edge, WINDOW.width), bar.y + 300.0);
    let mut waited = 0;
    while !paper(pixel(&s.pixels, centre)) {
        waited += 1;
        assert!(waited < WAIT, "the page is not drawn at {centre:?}");
        s = run_with(&mut app, &mut r, &mut left, &[away])
            .pop()
            .unwrap();
    }
    let y = centre.y;
    let mut places = vec![away];
    places.extend((0..160u16).map(|i| Point::new(edge - 100.0 + f32::from(i), y)));
    let steps = run_with(&mut app, &mut r, &mut left, &places);
    let mut sent = 0;
    for (s, at) in steps.iter().zip(&places) {
        sent += s.sent.len();
        let px = pixel(&s.pixels, centre);
        assert!(paper(px), "the page blanked at x {}: {px:?}", at.x);
        assert!(s.settled, "x {}: {:?}", at.x, s.sent);
    }
    assert!(
        sent > 0,
        "the crossing sent messages, so frames were rebuilt"
    );
}

struct Transcript(Option<(f32, f32, f32)>, Option<Id>);

impl Operation for Transcript {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        at: iced::Vector,
        _: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        if id.is_some() && id == self.1.as_ref() {
            self.0 = Some((at.y, bounds.height, content.height));
        }
    }
}

type Scroll = (f32, f32, f32);

fn list_id(app: &App) -> Id {
    app.selected().unwrap().session_page.transcript_id()
}

fn settle(
    app: &mut App,
    r: &mut iced::Renderer,
    left: &mut Left,
    cache: Cache,
    first: Vec<Message>,
) -> (Scroll, Cache) {
    let (seen, cache) = settle_any(app, r, left, cache, first);
    (seen.expect("the transcript is laid out"), cache)
}

fn settle_any(
    app: &mut App,
    r: &mut iced::Renderer,
    left: &mut Left,
    cache: Cache,
    first: Vec<Message>,
) -> (Option<Scroll>, Cache) {
    let null = &mut iced::advanced::clipboard::Null;
    let cursor = mouse::Cursor::Unavailable;
    let mut cache = cache;
    let mut pending = first;
    for _ in 0..20 {
        for m in std::mem::take(&mut pending) {
            apply(app, r, left, m);
        }
        let ops = std::mem::take(&mut left.ops);
        let mut ui = build(app, r, cache, ops);
        let mut out = Vec::new();
        let (state, _) = ui.update(&[redraw()], cursor, r, null, &mut out);
        let mut seen = Transcript(None, Some(list_id(app)));
        ui.operate(r, &mut seen);
        cache = ui.into_cache();
        if out.is_empty() && !relaid(&state) && left.ops.is_empty() {
            return (seen.0, cache);
        }
        pending = out;
    }
    panic!("the transcript never settled");
}

fn long_transcript() -> (App, tokio::runtime::Runtime, RepoId) {
    use mono_agents::harness::SessionEvent;
    let (mut app, rt, id) = session_page();
    let events = (0..200)
        .map(|i| SessionEvent::Text {
            text: format!("line {i} of the acme answer"),
        })
        .collect();
    let v = project(&mut app, id);
    let _ = v
        .session_page
        .seat_agent(session::model::Header::default(), None, events);
    (app, rt, id)
}

fn landed(app: &mut App, r: &mut iced::Renderer, left: &mut Left, id: RepoId) -> Cache {
    let shown = project(app, id).restore();
    let mut queue = VecDeque::new();
    if let Some(s) = task::into_stream(shown.map(move |m| Message::Project(id, m))) {
        drive(s, r, &mut queue, left);
    }
    let (_, cache) = settle(app, r, left, Cache::default(), queue.into());
    cache
}

fn ctrl_j() -> Message {
    Message::Chord(Chord::ctrl(Key::Char('j')), iced::event::Status::Ignored)
}

#[test]
fn opening_the_terminal_keeps_the_transcript_at_its_end() {
    let (mut app, _rt, id) = long_transcript();
    let mut r = renderer();
    let mut left = Left::default();
    let cache = landed(&mut app, &mut r, &mut left, id);
    let ((at, shown, content), cache) = settle(&mut app, &mut r, &mut left, cache, Vec::new());
    assert!(
        at > 0.0 && at + shown >= content - 1.0,
        "at the end: {at} {shown} {content}"
    );
    let ((at, shown2, content), _) = settle(&mut app, &mut r, &mut left, cache, vec![ctrl_j()]);
    assert!(shown2 < shown, "the pane took height: {shown2} of {shown}");
    assert!(
        at + shown2 >= content - 1.0,
        "still at the end: {at} {shown2} {content}"
    );
}

#[test]
fn opening_the_terminal_keeps_a_place_mid_transcript() {
    use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
    let (mut app, _rt, id) = long_transcript();
    let mut r = renderer();
    let mut left = Left::default();
    let cache = landed(&mut app, &mut r, &mut left, id);
    let mid = AbsoluteOffset {
        x: None,
        y: Some(1000.0),
    };
    left.ops.push(Box::new(scroll_to(list_id(&app), mid)));
    let ((before, ..), cache) = settle(&mut app, &mut r, &mut left, cache, Vec::new());
    assert!((before - 1000.0).abs() < 1.0, "scrolled: {before}");
    let ((after, ..), _) = settle(&mut app, &mut r, &mut left, cache, vec![ctrl_j()]);
    let row = app.look.row_h();
    assert!(
        (after - before).abs() < row,
        "the same first row: {before} → {after}"
    );
}

fn said(app: &mut App, id: RepoId, seq: u64, text: &str) -> Message {
    use mono_agents::harness::SessionEvent;
    let tab = project(app, id).session_page.model.active.unwrap();
    let out = session::agent::Out::Event(SessionEvent::Text { text: text.into() });
    let msg = session::Msg::Agent(tab, 1, seq, std::time::Instant::now(), out);
    Message::Project(id, repo::Msg::Session(msg))
}

fn at_end((at, shown, content): Scroll) -> bool {
    content <= shown || at + shown >= content - 1.0
}

#[test]
fn a_captured_run_keeps_the_transcript_at_its_end() {
    use mono_agents::harness::claude::parse_line;
    const RUNS: [&str; 6] = [
        include_str!("../../../../../tests/fixtures/claude/two-turns.jsonl"),
        include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl"),
        include_str!("../../../../../tests/fixtures/claude/ask-user-question.jsonl"),
        include_str!("../../../../../tests/fixtures/claude/memory-fix.jsonl"),
        include_str!("../../../../../tests/fixtures/claude/subagents.jsonl"),
        include_str!("../../../../../tests/fixtures/claude/subagents-background.jsonl"),
    ];
    let (mut app, _rt, id) = session_page();
    let _ = project(&mut app, id).session_page.seat_agent(
        session::model::Header::default(),
        None,
        Vec::new(),
    );
    let mut r = renderer();
    let mut left = Left::default();
    let mut cache = landed(&mut app, &mut r, &mut left, id);
    let tab = project(&mut app, id).session_page.model.active.unwrap();
    let events = RUNS.iter().flat_map(|r| r.lines()).filter_map(parse_line);
    for (seq, e) in (1..).zip(events) {
        let out = session::agent::Out::Event(e.clone());
        let msg = session::Msg::Agent(tab, 1, seq, std::time::Instant::now(), out);
        let m = Message::Project(id, repo::Msg::Session(msg));
        let (seen, c) = settle(&mut app, &mut r, &mut left, cache, vec![m]);
        cache = c;
        assert!(at_end(seen), "left the end at {seq} {e:?}: {seen:?}");
    }
}

#[test]
fn switching_tabs_keeps_the_transcript_at_its_end() {
    let (mut app, _rt, id) = long_transcript();
    let mut r = renderer();
    let mut left = Left::default();
    let mut cache = landed(&mut app, &mut r, &mut left, id);
    let page = &project(&mut app, id).session_page;
    let agent = page.model.active.unwrap();
    let shell = page
        .model
        .tabs
        .iter()
        .map(|t| t.id)
        .find(|t| *t != agent)
        .unwrap();
    let pick = |t| Message::Project(id, repo::Msg::Session(session::Msg::Select(t)));
    for round in 0..3 {
        let (_, c) = settle_any(&mut app, &mut r, &mut left, cache, vec![pick(shell)]);
        let m = said(&mut app, id, 300 + round, "while away\nmore");
        let (_, c) = settle_any(&mut app, &mut r, &mut left, c, vec![m]);
        let (seen, c) = settle(&mut app, &mut r, &mut left, c, vec![pick(agent)]);
        assert!(at_end(seen), "back at the end: {seen:?}");
        let m = said(&mut app, id, 400 + round, "after\nreturn");
        let (seen, c) = settle(&mut app, &mut r, &mut left, c, vec![m]);
        cache = c;
        assert!(at_end(seen), "follows after return: {seen:?}");
    }
}

#[test]
fn zoom_and_split_keep_the_transcript_at_its_end() {
    use mono_core::layout::splits::Axis;
    let (mut app, _rt, id) = long_transcript();
    let mut r = renderer();
    let mut left = Left::default();
    let mut cache = landed(&mut app, &mut r, &mut left, id);
    let s = |m| Message::Project(id, repo::Msg::Session(m));
    let steps = [
        ("zoom", session::Msg::Zoom),
        ("unzoom", session::Msg::Zoom),
        ("split", session::Msg::Split(Axis::Row)),
        ("unsplit", session::Msg::Unsplit),
    ];
    for (name, m) in steps {
        let (seen, c) = settle(&mut app, &mut r, &mut left, cache, vec![s(m)]);
        cache = c;
        assert!(at_end(seen), "{name}: {seen:?}");
    }
}

#[test]
#[ignore = "probe for the thinking jump; run by hand"]
fn probe_each_frame_after_a_thinking_block_lands() {
    use mono_agents::harness::SessionEvent;
    let (mut app, _rt, id) = long_transcript();
    let mut r = renderer();
    let mut left = Left::default();
    let mut cache = landed(&mut app, &mut r, &mut left, id);
    let tab = project(&mut app, id).session_page.model.active.unwrap();
    let null = &mut iced::advanced::clipboard::Null;
    let cursor = mouse::Cursor::Unavailable;
    let mut log = Vec::new();
    for seq in 700..703 {
        let out = session::agent::Out::Event(SessionEvent::Thinking {
            text: "One two three four five six seven eight nine ten.\n\nEleven twelve.".into(),
        });
        let msg = session::Msg::Agent(tab, 1, seq, std::time::Instant::now(), out);
        let mut pending = vec![Message::Project(id, repo::Msg::Session(msg))];
        for frame in 0..8 {
            for m in std::mem::take(&mut pending) {
                log.push(format!("    msg {:.60}", format!("{m:?}")));
                apply(&mut app, &mut r, &mut left, m);
            }
            let ops = std::mem::take(&mut left.ops);
            let mut ui = build(&app, &mut r, cache, ops);
            let mut out = Vec::new();
            let _ = ui.update(&[redraw()], cursor, &mut r, null, &mut out);
            let mut seen = Transcript(None, Some(list_id(&app)));
            ui.operate(&r, &mut seen);
            cache = ui.into_cache();
            log.push(format!("{seq} frame {frame}: {:?}", seen.0));
            pending = out;
        }
    }
    println!("{}", log.join("\n"));
}

#[test]
fn narration_mid_turn_leaves_the_live_work_open() {
    use mono_agents::harness::SessionEvent;
    let (mut app, _rt, id) = long_transcript();
    let mut r = renderer();
    let mut left = Left::default();
    let mut cache = landed(&mut app, &mut r, &mut left, id);
    let tab = project(&mut app, id).session_page.model.active.unwrap();
    let ev = |seq: u64, e: SessionEvent| {
        let msg = session::Msg::Agent(
            tab,
            1,
            seq,
            std::time::Instant::now(),
            session::agent::Out::Event(e),
        );
        Message::Project(id, repo::Msg::Session(msg))
    };
    let think = |t: &str| SessionEvent::Thinking { text: t.repeat(6) };
    let call = |i: &str| SessionEvent::ToolCall {
        id: i.into(),
        name: "Bash".into(),
        input: serde_json::json!({ "command": "cargo test" }),
    };
    let done = |i: &str| SessionEvent::ToolResult {
        id: i.into(),
        content: "ok".into(),
        is_error: false,
    };
    let text = |t: &str| SessionEvent::Text { text: t.into() };
    let steps = [
        ("user turn text", text("Starting.")),
        ("thinking 1", think("Looking at the client and the retry. ")),
        ("call a", call("a")),
        ("result a", done("a")),
        ("thinking 2", think("The refresh drops the request. ")),
        ("call b", call("b")),
        ("result b", done("b")),
        ("narration", text("Now I will edit the client.")),
        ("thinking 3", think("Clone before the first send. ")),
        ("call c", call("c")),
    ];
    let mut log = Vec::new();
    let mut last = 0.0f32;
    for (seq, (name, e)) in (800..).zip(steps) {
        let (seen, c) = settle(&mut app, &mut r, &mut left, cache, vec![ev(seq, e)]);
        cache = c;
        log.push(format!("{name}: content {} (Δ {})", seen.2, seen.2 - last));
        assert!(seen.2 >= last, "a live turn shrank: {log:#?}");
        last = seen.2;
    }
}

#[test]
fn a_line_appearing_above_the_transcript_keeps_its_place() {
    use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
    let (mut app, _rt, id) = long_transcript();
    let session = mono_core::domain::SessionId::new();
    let page = &mut project(&mut app, id).session_page;
    let tab = page.model.active.unwrap();
    page.model.set_session(tab, session);
    let mut r = renderer();
    let mut left = Left::default();
    let cache = landed(&mut app, &mut r, &mut left, id);
    let mid = AbsoluteOffset {
        x: None,
        y: Some(1000.0),
    };
    left.ops.push(Box::new(scroll_to(list_id(&app), mid)));
    let ((before, ..), cache) = settle(&mut app, &mut r, &mut left, cache, Vec::new());
    assert!((before - 1000.0).abs() < 1.0, "scrolled: {before}");
    let lost = session::Msg::LeasesLost(vec![(session.0.to_string(), "taken elsewhere".into())]);
    let lost = Message::Project(id, repo::Msg::Session(lost));
    let ((after, ..), _) = settle(&mut app, &mut r, &mut left, cache, vec![lost]);
    let row = app.look.row_h();
    assert!(
        (after - before).abs() < 2.0 * row,
        "the same first row: {before} → {after}"
    );
}

#[test]
fn a_notice_appearing_over_the_session_page_keeps_the_transcripts_place() {
    use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
    let (mut app, _rt, id) = long_transcript();
    let mut r = renderer();
    let mut left = Left::default();
    let cache = landed(&mut app, &mut r, &mut left, id);
    let mid = AbsoluteOffset {
        x: None,
        y: Some(1000.0),
    };
    left.ops.push(Box::new(scroll_to(list_id(&app), mid)));
    let ((before, ..), cache) = settle(&mut app, &mut r, &mut left, cache, Vec::new());
    assert!((before - 1000.0).abs() < 1.0, "scrolled: {before}");
    project(&mut app, id)
        .session_page
        .model
        .set_gate_notice_for_test("the gateway is not shown");
    let ((shown, ..), cache) = settle(&mut app, &mut r, &mut left, cache, Vec::new());
    let close = Message::Project(id, repo::Msg::Session(session::Msg::GateNoticeClose));
    let ((closed, ..), _) = settle(&mut app, &mut r, &mut left, cache, vec![close]);
    let row = app.look.row_h();
    assert!(
        (shown - before).abs() < 2.0 * row && (closed - before).abs() < 2.0 * row,
        "the same first row: {before} → {shown} → {closed}"
    );
}

#[test]
fn an_agent_in_another_project_leaves_the_shown_transcript_in_place() {
    use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
    use mono_agents::harness::SessionEvent;
    let port = crate::widgets::virtual_list::Port {
        offset: 0.0,
        height: 400.0,
        width: 700.0,
        content: 400.0,
    };
    for (lines, start) in [(3, None), (60, None), (60, Some(1000.0))] {
        let (mut app, rt, ids) = with_projects(&["acme", "beta"]);
        let (shown, other) = (ids[0], ids[1]);
        for (id, n) in [(shown, 200), (other, lines)] {
            let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
            let pool = Pool::new(rt.handle().clone());
            let wiring = crate::testing::wiring();
            let mut v = RepoView::new(
                id,
                String::new(),
                "/".into(),
                None,
                pool,
                Bus::new(),
                wiring,
            )
            .with_search_path("/nonexistent/bin".into())
            .with_sessions(Arc::new(fake), session::SessionEnv::default());
            v.model = loaded();
            let _ = v.new_terminal();
            let text = |i| SessionEvent::Text {
                text: format!("line {i} of the answer"),
            };
            let events = (0..n).map(text).collect();
            let header = session::model::Header::default();
            let _ = v.session_page.seat_agent(header, None, events);
            app.projects.insert(id, v);
        }
        let mut r = renderer();
        let mut left = Left::default();
        let tab = project(&mut app, other).session_page.model.active.unwrap();
        let seen = repo::Msg::Session(session::Msg::Scrolled(tab, port));
        let seen = Message::Project(other, seen);
        apply(&mut app, &mut r, &mut left, seen);
        left.ops.clear();
        let cache = landed(&mut app, &mut r, &mut left, shown);
        if start.is_some() {
            let to = AbsoluteOffset { x: None, y: start };
            left.ops.push(Box::new(scroll_to(list_id(&app), to)));
        }
        let (before, cache) = settle(&mut app, &mut r, &mut left, cache, Vec::new());
        assert!(before.0 > 0.0, "scrolled: {before:?}");
        let m = said(&mut app, other, 900, "a new line in the other project");
        let (after, _) = settle(&mut app, &mut r, &mut left, cache, vec![m]);
        assert_eq!(before, after, "{lines} lines in the other project");
    }
}
