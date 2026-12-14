use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{Alignment, LineHeight, Shaping, Text, Wrapping};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Color, Element, Event, Length, Pixels, Point, Rectangle, Size};

use super::Msg;
use super::clip_menu::{ClipOn, Pick};
use super::grid::{
    Cells, GridSnap, Pos, Press, fit, key_bytes, mouse_bytes, selected_text, within,
};
use super::model::{Focus, Scrolled, TabId};
use crate::theme::{self, Look, color};
use crate::widgets::clip::Surface;
use crate::widgets::scrollbar;

type Renderer = iced::Renderer;

const PROBE: usize = 32;

fn measure(mono: f32) -> (f32, f32) {
    use iced::advanced::text::Paragraph as _;
    type Paragraph = <Renderer as iced::advanced::text::Renderer>::Paragraph;
    let shaped = |content: &str| {
        Paragraph::with_text(Text {
            content,
            bounds: Size::INFINITE,
            size: Pixels(mono),
            line_height: LineHeight::default(),
            font: theme::mono_font(),
            align_x: Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: Shaping::Basic,
            wrapping: Wrapping::None,
        })
    };
    let row = shaped(&"0".repeat(PROBE));
    #[allow(clippy::cast_precision_loss, reason = "a small constant")]
    let w = row.min_width() / PROBE as f32;
    (w.max(1.0), row.min_bounds().height.max(1.0))
}

pub(super) fn cell(l: Look) -> (f32, f32) {
    thread_local! {
        static SEEN: std::cell::Cell<Option<(u32, (f32, f32))>> =
            const { std::cell::Cell::new(None) };
    }
    let key = l.mono.to_bits();
    if let Some((k, c)) = SEEN.get()
        && k == key
    {
        return c;
    }
    let c = measure(l.mono);
    SEEN.set(Some((key, c)));
    c
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to the grid"
)]
fn cell_at(p: Point, cell: (f32, f32), snap: &GridSnap) -> Pos {
    let pick = |v: f32, each: f32, n: u16| {
        let i = (v / each.max(1.0)).floor().max(0.0);
        (i as u16).min(n.saturating_sub(1))
    };
    (pick(p.y, cell.1, snap.rows), pick(p.x, cell.0, snap.cols))
}

fn app_keeps(key: &Key, mods: Modifiers) -> bool {
    let ctrl_only = mods.command() && !mods.alt();
    match key {
        Key::Character(_) if ctrl_only && !mods.shift() => matches!(letter(key), Some('w' | 'j')),
        Key::Named(Named::Enter) => ctrl_only && mods.shift(),
        _ => false,
    }
}

fn latin(key: &Key, physical: keyboard::key::Physical, mods: Modifiers) -> Key {
    match key {
        Key::Character(c) if (mods.control() || mods.command()) && !c.is_ascii() => key
            .to_latin(physical)
            .map_or_else(|| key.clone(), |l| Key::Character(l.to_string().into())),
        _ => key.clone(),
    }
}

fn letter(key: &Key) -> Option<char> {
    let Key::Character(c) = key else {
        return None;
    };
    let mut chars = c.chars();
    let one = chars.next()?.to_ascii_lowercase();
    chars.next().is_none().then_some(one)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clip {
    Copy,
    Paste,
}

fn clip_act(key: &Key, mods: Modifiers, selected: bool, plain: bool) -> Option<Clip> {
    if matches!(key, Key::Named(Named::Insert)) && mods == Modifiers::SHIFT {
        return Some(Clip::Paste);
    }
    let c = letter(key)?;
    if cfg!(target_os = "macos") {
        if !mods.logo() || mods.alt() || mods.control() {
            return None;
        }
        return match c {
            'v' => Some(Clip::Paste),
            'c' => selected.then_some(Clip::Copy),
            _ => None,
        };
    }
    if !mods.control() || mods.alt() {
        return None;
    }
    if c == 'v' {
        return (mods.shift() || plain).then_some(Clip::Paste);
    }
    let copy = mods.shift() || (selected && plain);
    (c == 'c' && copy).then_some(Clip::Copy)
}

const WHEEL_LINES: f32 = 3.0;
const MIN_THUMB: f32 = 16.0;

#[allow(clippy::cast_possible_truncation, reason = "a few lines per event")]
fn wheel_lines(delta: mouse::ScrollDelta, line_h: f32) -> i32 {
    let lines = match delta {
        mouse::ScrollDelta::Lines { y, .. } => y * WHEEL_LINES,
        mouse::ScrollDelta::Pixels { y, .. } => y / line_h.max(1.0),
    };
    lines.round() as i32
}

#[allow(clippy::cast_precision_loss, reason = "line counts stay small")]
fn bar(rail: Rectangle, rows: u16, history: usize, offset: usize) -> Option<Rectangle> {
    if history == 0 || rows == 0 || rail.height <= 0.0 {
        return None;
    }
    let content = (history + usize::from(rows)) as f32;
    let h =
        (rail.height * f32::from(rows) / content).clamp(MIN_THUMB.min(rail.height), rail.height);
    let back = offset.min(history) as f32 / history as f32;
    let y = rail.y + (rail.height - h) * (1.0 - back);
    Some(Rectangle::new(
        Point::new(rail.x, y),
        Size::new(rail.width, h),
    ))
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the share is clamped to 0..=1"
)]
fn offset_for(rail: Rectangle, rows: u16, history: usize, (y, grab): (f32, f32)) -> usize {
    let Some(thumb) = bar(rail, rows, history, 0) else {
        return 0;
    };
    let travel = rail.height - thumb.height;
    if travel <= 0.0 {
        return 0;
    }
    let share = ((y - rail.y - grab) / travel).clamp(0.0, 1.0);
    ((1.0 - share) * history as f32).round() as usize
}

#[derive(Debug, Default)]
struct State {
    tab: TabId,
    anchor: Option<Pos>,
    head: Option<Pos>,
    dragging: bool,
    asked: Option<Cells>,
    all: u64,
    grab: Option<f32>,
    reported: Option<Pos>,
    mods: Modifiers,
}

pub(super) struct TermGrid<'a> {
    id: TabId,
    snap: &'a GridSnap,
    focused: bool,
    look: Look,
    all: u64,
    capture: bool,
}

impl<'a> TermGrid<'a> {
    pub(super) fn new(id: TabId, snap: &'a GridSnap, focused: bool, look: Look) -> Self {
        Self {
            id,
            snap,
            focused,
            look,
            all: 0,
            capture: true,
        }
    }

    pub(super) fn select_all(mut self, seq: u64) -> Self {
        self.all = seq;
        self
    }

    pub(super) fn capture(mut self, on: bool) -> Self {
        self.capture = on;
        self
    }

    fn reports(&self, mods: Modifiers) -> Option<super::grid::MouseMode> {
        self.snap
            .mouse
            .filter(|_| self.capture && self.focused && self.snap.offset == 0 && !mods.shift())
    }

    fn state<'s>(&self, tree: &'s mut Tree) -> &'s mut State {
        let s = tree.state.downcast_mut::<State>();
        if s.tab != self.id {
            *s = State {
                tab: self.id,
                all: s.all,
                ..State::default()
            };
        }
        s
    }
}

impl Widget<Msg, iced::Theme, Renderer> for TermGrid<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn diff(&self, tree: &mut Tree) {
        let (all, rows, cols) = (self.all, self.snap.rows, self.snap.cols);
        let state = self.state(tree);
        if all > state.all {
            state.all = all;
            if rows > 0 && cols > 0 {
                state.anchor = Some((0, 0));
                state.head = Some((rows - 1, cols - 1));
            }
        }
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let cell = cell(self.look);
        let (id, focused, snap) = (self.id, self.focused, self.snap);
        let plain = self.look.term_copy;
        let state = self.state(tree);
        if let Event::Keyboard(keyboard::Event::ModifiersChanged(m)) = event {
            state.mods = *m;
        }
        let mods = state.mods;
        let reports = self.reports(mods);
        let send = |press: Press, at: Pos, sgr: bool| {
            mouse_bytes(press, at, mods, sgr).map(|b| Msg::Key(id, b))
        };
        let want = fit(bounds.width, bounds.height, cell);
        if bounds.width > 0.0 && state.asked != Some(want) {
            state.asked = Some(want);
            if want
                != (Cells {
                    cols: snap.cols,
                    rows: snap.rows,
                })
            {
                shell.publish(Msg::Resize(id, want));
            }
        }
        let rel = |p: Point| Point::new(p.x - bounds.x, p.y - bounds.y);
        let rail = scrollbar::track(bounds.size());
        let thumb = bar(rail, snap.rows, snap.history, snap.offset);
        let to = |y: f32, grab: f32| {
            let back = offset_for(rail, snap.rows, snap.history, (y, grab));
            Msg::Scroll(id, Scrolled::To(back))
        };
        let on_bar = thumb
            .zip(cursor.position_over(bounds))
            .map(|(t, p)| (t, rel(p)))
            .filter(|(_, p)| rail.contains(*p));
        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta })
                if reports.is_some() && cursor.is_over(bounds) =>
            {
                let lines = wheel_lines(*delta, cell.1);
                let sgr = reports.is_some_and(|m| m.sgr);
                if let Some(p) = cursor.position_over(bounds) {
                    let at = cell_at(rel(p), cell, snap);
                    let press = Press::Wheel { up: lines > 0 };
                    for _ in 0..lines.unsigned_abs() {
                        if let Some(m) = send(press, at, sgr) {
                            shell.publish(m);
                        }
                    }
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                let lines = wheel_lines(*delta, cell.1);
                if lines != 0 && snap.history > 0 {
                    state.anchor = None;
                    state.head = None;
                    shell.publish(Msg::Scroll(id, Scrolled::Lines(lines)));
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if on_bar.is_some() => {
                let Some((t, p)) = on_bar else { return };
                let grab = if t.contains(p) {
                    p.y - t.y
                } else {
                    t.height / 2.0
                };
                state.grab = Some(grab);
                shell.publish(to(p.y, grab));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.grab.is_some() => {
                let grab = state.grab.unwrap_or_default();
                shell.publish(to(rel(*position).y, grab));
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.grab.is_some() =>
            {
                state.grab = None;
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if reports.is_some() && cursor.is_over(bounds) =>
            {
                let Some(p) = cursor.position_over(bounds) else {
                    return;
                };
                let at = cell_at(rel(p), cell, snap);
                state.anchor = None;
                state.head = None;
                state.reported = Some(at);
                if let Some(m) = send(Press::Down(0), at, reports.is_some_and(|m| m.sgr)) {
                    shell.publish(m);
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.reported.is_some() => {
                let at = cell_at(rel(*position), cell, snap);
                if let Some(mode) = snap.mouse.filter(|m| m.drag)
                    && state.reported != Some(at)
                {
                    state.reported = Some(at);
                    if let Some(m) = send(Press::Drag(0), at, mode.sgr) {
                        shell.publish(m);
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.reported.is_some() =>
            {
                let at = state.reported.take().unwrap_or_default();
                let at = cursor
                    .position_over(bounds)
                    .map_or(at, |p| cell_at(rel(p), cell, snap));
                if let Some(mode) = snap.mouse
                    && let Some(m) = send(Press::Up(0), at, mode.sgr)
                {
                    shell.publish(m);
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                match cursor.position_over(bounds) {
                    Some(p) => {
                        let at = cell_at(rel(p), cell, snap);
                        state.anchor = Some(at);
                        state.head = Some(at);
                        state.dragging = true;
                        if !focused {
                            shell.publish(Msg::Focus(Focus::Terminal(id)));
                        }
                        shell.capture_event();
                    }
                    None if focused => shell.publish(Msg::Blur(id)),
                    None => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let Some(p) = cursor.position_over(bounds) {
                    let picked = match (state.anchor, state.head) {
                        (Some(a), Some(b)) if a != b => Some(selected_text(&snap.cells, a, b)),
                        _ => None,
                    };
                    let surface = Surface::Terminal { plain };
                    let on = Pick::new(ClipOn::Shell(id), picked);
                    shell.publish(Msg::ClipOpen(on.open(surface, p)));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                state.head = Some(cell_at(rel(*position), cell, snap));
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                match (state.anchor, state.head) {
                    (Some(a), Some(b)) if a != b => {
                        shell.publish(Msg::Copy(selected_text(&snap.cells, a, b)));
                    }
                    _ => {
                        state.anchor = None;
                        state.head = None;
                    }
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                text,
                ..
            }) if focused && !app_keeps(&latin(key, *physical_key, *modifiers), *modifiers) => {
                let key = &latin(key, *physical_key, *modifiers);
                let picked = match (state.anchor, state.head) {
                    (Some(a), Some(b)) if a != b => Some(selected_text(&snap.cells, a, b)),
                    _ => None,
                };
                match clip_act(key, *modifiers, picked.is_some(), plain) {
                    Some(Clip::Copy) => {
                        if let Some(text) = picked {
                            shell.publish(Msg::Copy(text));
                        }
                        state.anchor = None;
                        state.head = None;
                        shell.capture_event();
                        return;
                    }
                    Some(Clip::Paste) => {
                        state.anchor = None;
                        state.head = None;
                        shell.publish(Msg::ShellPaste(id));
                        shell.capture_event();
                        return;
                    }
                    None => {}
                }
                if let Some(bytes) = key_bytes(key, text.as_deref(), *modifiers, snap.app_cursor) {
                    state.anchor = None;
                    state.head = None;
                    shell.publish(Msg::Key(id, bytes));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        use iced::advanced::text::Renderer as _;
        let l = self.look;
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let (cw, ch) = cell(self.look);
        let quad = |r: &mut Renderer, rect: Rectangle, c: Color| {
            r.fill_quad(
                renderer::Quad {
                    bounds: rect,
                    ..renderer::Quad::default()
                },
                c,
            );
        };
        let rect = |row: u16, col: u16, cols: u16| {
            Rectangle::new(
                Point::new(
                    bounds.x + f32::from(col) * cw,
                    bounds.y + f32::from(row) * ch,
                ),
                Size::new(f32::from(cols) * cw, ch),
            )
        };
        let selection = match (state.tab == self.id, state.anchor, state.head) {
            (true, Some(a), Some(b)) if a != b => Some((a, b)),
            _ => None,
        };
        renderer.with_layer(bounds, |r| {
            for (row, runs) in self.snap.runs.iter().enumerate() {
                let Ok(row) = u16::try_from(row) else { break };
                for run in runs {
                    if let Some(bg) = run.bg {
                        quad(r, rect(row, run.col, run.cols), color(self.look.themed(bg)));
                    }
                }
                if let Some((a, b)) = selection {
                    for col in 0..self.snap.cols {
                        if within((row, col), a, b) {
                            quad(r, rect(row, col, 1), theme::selection());
                        }
                    }
                }
                for run in runs {
                    let at = rect(row, run.col, run.cols);
                    let font = iced::Font {
                        weight: if run.bold {
                            iced::font::Weight::Bold
                        } else {
                            iced::font::Weight::Normal
                        },
                        ..theme::mono_font()
                    };
                    r.fill_text(
                        Text {
                            content: run.text.clone(),
                            bounds: Size::new(at.width + cw, ch),
                            size: Pixels(self.look.mono),
                            line_height: LineHeight::Absolute(Pixels(ch)),
                            font,
                            align_x: Alignment::Left,
                            align_y: iced::alignment::Vertical::Top,
                            shaping: Shaping::Advanced,
                            wrapping: Wrapping::None,
                        },
                        at.position(),
                        color(self.look.themed(run.fg)),
                        bounds,
                    );
                }
            }
            if let Some((row, col)) = self.snap.cursor {
                let at = rect(row, col, 1);
                if self.focused {
                    quad(r, at, theme::alpha(l.ink(), theme::CURSOR_ALPHA));
                } else {
                    r.fill_quad(
                        renderer::Quad {
                            bounds: at,
                            border: iced::Border {
                                color: color(l.ink_muted()),
                                width: 1.0,
                                radius: 0.0.into(),
                            },
                            ..renderer::Quad::default()
                        },
                        Color::TRANSPARENT,
                    );
                }
            }
        });
        let rail = scrollbar::track(bounds.size());
        if let Some(thumb) = bar(rail, self.snap.rows, self.snap.history, self.snap.offset) {
            let at =
                |r: Rectangle| Rectangle::new(Point::new(r.x + bounds.x, r.y + bounds.y), r.size());
            renderer.with_layer(bounds, |r| {
                scrollbar::draw(l, r, theme, (at(rail), at(thumb)), state.grab.is_some());
            });
        }
    }
}

impl<'a> From<TermGrid<'a>> for Element<'a, Msg> {
    fn from(g: TermGrid<'a>) -> Self {
        Element::new(g)
    }
}

#[cfg(test)]
mod tests;
