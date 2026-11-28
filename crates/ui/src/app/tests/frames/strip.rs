use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    offset: f32,
    view: f32,
    content: f32,
    left: f32,
}

struct Seen {
    target: Id,
    shown: Option<Shown>,
    marks: (bool, bool),
}

impl Operation for Seen {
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
        if id == Some(&self.target) {
            self.shown = Some(Shown {
                offset: at.x,
                view: bounds.width,
                content: content.width,
                left: bounds.x,
            });
        }
    }

    fn text(&mut self, _id: Option<&Id>, _bounds: Rectangle, text: &str) {
        if text == ph(Ui::CaretLeft) {
            self.marks.0 = true;
        }
        if text == ph(Ui::CaretRight) {
            self.marks.1 = true;
        }
    }
}

#[derive(Clone, Debug)]
struct Frame {
    shown: Option<Shown>,
    marks: (bool, bool),
    sent: usize,
}

struct Bench {
    app: App,
    _rt: tokio::runtime::Runtime,
    id: RepoId,
    r: iced::Renderer,
    left: Left,
    cache: Option<Cache>,
    window: Size,
}

const QUIET: usize = 3;
const WATCH: usize = 12;

impl Bench {
    fn new(width: f32) -> Self {
        let (app, rt, id) = with_explorer();
        Self {
            app,
            _rt: rt,
            id,
            r: renderer(),
            left: Left::default(),
            cache: Some(Cache::default()),
            window: Size::new(width, WINDOW.height),
        }
    }

    fn group(&mut self) -> u32 {
        project(&mut self.app, self.id).model.tabs.focus_group()
    }

    fn open(&mut self, rel: &str) {
        let _ = project(&mut self.app, self.id).apply(repo_model::Msg::OpenAt(rel.into(), 1));
        apply(
            &mut self.app,
            &mut self.r,
            &mut self.left,
            Message::TabHover(NOWHERE, Tab::History, false),
        );
    }

    fn press(&mut self, ix: usize) {
        let group = self.group();
        let press = repo_model::Msg::Split(SplitAct::Press { group, ix });
        let m = Message::Project(self.id, press.into());
        apply(&mut self.app, &mut self.r, &mut self.left, m);
    }

    fn frame(&mut self, events: &[Event], cursor: mouse::Cursor) -> Frame {
        let null = &mut iced::advanced::clipboard::Null;
        let group = self.group();
        let cache = self.cache.take().unwrap_or_default();
        let ops = std::mem::take(&mut self.left.ops);
        let mut ui = build_in(&self.app, &mut self.r, cache, ops, self.window);
        let mut out = Vec::new();
        let _ = ui.update(events, cursor, &mut self.r, null, &mut out);
        let _ = ui.update(&[redraw()], cursor, &mut self.r, null, &mut out);
        let mut seen = Seen {
            target: crate::app::strip::strip_id(self.id, group),
            shown: None,
            marks: (false, false),
        };
        ui.operate(&self.r, &mut seen);
        self.cache = Some(ui.into_cache());
        let sent = out
            .iter()
            .filter(|m| matches!(m, Message::StripScrolled(..)))
            .count();
        for m in out {
            apply(&mut self.app, &mut self.r, &mut self.left, m);
        }
        Frame {
            shown: seen.shown,
            marks: seen.marks,
            sent,
        }
    }

    fn watch(&mut self, events: &[Event], cursor: mouse::Cursor) -> Vec<Frame> {
        let mut frames = vec![self.frame(events, cursor)];
        for _ in 1..WATCH {
            frames.push(self.frame(&[], cursor));
        }
        frames
    }

    fn wheel(&mut self, x: f32) -> Vec<Frame> {
        let Some(at) = self.frame(&[], mouse::Cursor::Unavailable).shown else {
            return Vec::new();
        };
        let point = Point::new(at.left + at.view / 2.0, 60.0);
        let cursor = mouse::Cursor::Unavailable;
        let over = mouse::Cursor::Available(point);
        let delta = mouse::ScrollDelta::Pixels { x, y: 0.0 };
        let wheel = Event::Mouse(mouse::Event::WheelScrolled { delta });
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: point });
        let _ = self.frame(&[moved], over);
        let mut frames = vec![self.frame(&[wheel], over)];
        frames.extend(self.watch(&[], cursor));
        frames
    }
}

fn quiet_within(frames: &[Frame], n: usize) -> bool {
    let tail = &frames[n.min(frames.len())..];
    tail.iter().all(|f| f.sent == 0)
        && tail
            .windows(2)
            .all(|w| w[0].shown == w[1].shown && w[0].marks == w[1].marks)
}

fn trace(frames: &[Frame]) -> Vec<String> {
    frames
        .iter()
        .map(|f| match f.shown {
            Some(s) => format!(
                "offset {} view {} content {} at {} marks {:?} sent {}",
                s.offset, s.view, s.content, s.left, f.marks, f.sent
            ),
            None => format!("no strip marks {:?} sent {}", f.marks, f.sent),
        })
        .collect()
}

fn names(n: usize, long: bool) -> Vec<String> {
    (0..n)
        .map(|i| {
            if long {
                format!("a_rather_long_module_name_{i}.rs")
            } else {
                format!("f{i}.rs")
            }
        })
        .collect()
}

fn at_edge(frames: &[Frame], right: bool) -> bool {
    let last = frames.last().and_then(|f| f.shown.map(|s| (s, f.marks)));
    last.is_some_and(|(s, marks)| {
        if right {
            (s.offset - (s.content - s.view)).abs() < 0.5 && marks == (true, false)
        } else {
            s.offset == 0.0 && marks == (false, true)
        }
    })
}

fn cycles(width: f32, n: usize, long: bool) -> Vec<String> {
    let mut bench = Bench::new(width);
    let mut bad = Vec::new();
    let mut check = |what: &str, frames: &[Frame], edge: Option<bool>| {
        let parked = edge.is_none_or(|right| at_edge(frames, right));
        if !quiet_within(frames, QUIET) || !parked {
            let what = format!("w {width} n {n} long {long}: {what}");
            bad.push(format!("{what}: {:#?}", trace(frames)));
        }
    };
    let cursor = mouse::Cursor::Unavailable;
    for (i, rel) in names(n, long).iter().enumerate() {
        bench.open(rel);
        check(&format!("opened {i}"), &bench.watch(&[], cursor), None);
    }
    check("wheeled right", &bench.wheel(-100_000.0), Some(true));
    check("wheeled left", &bench.wheel(100_000.0), Some(false));
    for ix in [n / 2, 0, n.saturating_sub(1)] {
        bench.press(ix);
        check(&format!("pressed {ix}"), &bench.watch(&[], cursor), None);
    }
    bad
}

#[test]
fn an_overflowing_strip_comes_to_rest_after_opening_scrolling_and_switching_tabs() {
    let mut bad = Vec::new();
    for width in (0..13u16).map(|i| 880.0 + f32::from(i) * 37.0) {
        for long in [false, true] {
            bad.extend(cycles(width, 16, long));
        }
    }
    assert!(bad.is_empty(), "{} restless: {}", bad.len(), bad.join("\n"));
}
