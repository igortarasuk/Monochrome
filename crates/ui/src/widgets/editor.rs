use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self as adv_text, Paragraph as _};
use iced::advanced::widget::{self, Operation, Tree, operation, tree};
use iced::advanced::{
    Clipboard, InputMethod, Shell, Widget, clipboard, input_method, mouse, renderer,
};
use iced::keyboard::{self, key::Named};
use iced::{Border, Color, Element, Event, Length, Pixels, Point, Rectangle, Size, Vector};
use mono_core::editor::document::Motion;
use mono_core::editor::hunks::Hunk;
use mono_core::editor::hunks::HunkKind;
use mono_core::editor::layout::{
    active_guide, char_at_col, display_col, display_line_at, guide_levels, row_piece, visible_piece,
};
use mono_core::editor::wrap::{Row, RowCache, Wrap};
use mono_core::editor::{Command, EditorModel};

use crate::highlight;
use crate::icons;
use crate::theme::{self, Look, color};
use crate::views::repo::model::{
    BarKind, BlameCard, EditorInput, FoldAct, InlineBlame, Input, LineMark, severity_icon,
    severity_tone, worst_in,
};
use crate::widgets::scrollbar;
use mono_core::diagnostics::Severity;

type Renderer = iced::Renderer;
type Paragraph = <Renderer as adv_text::Renderer>::Paragraph;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Metrics {
    pub line_h: f32,
    pub char_w: f32,
    pub gutter: f32,
}

const PAD: f32 = theme::MAX_PAD;
const BAR_W: f32 = 2.0;
const GAP: f32 = 6.0;
const CURSOR_W: f32 = 2.0;
const CHEVRON_W: f32 = 12.0;
const CHIP_PAD: f32 = 4.0;
const BLAME_GAP: usize = 3;
const WHEEL_LINES: f32 = 3.0;
const SHAPE_SLACK: usize = 16;

struct LintTip {
    anchor: Rectangle,
    key: u64,
    text: Paragraph,
}

const LINT_ICON: f32 = 14.0;
const WAVE_H: f32 = 2.0;
const WAVE_PERIOD: usize = 4;

pub(crate) fn squiggle_chars(line: &str, col: Option<usize>) -> std::ops::Range<usize> {
    let chars: Vec<char> = line.trim_end_matches(['\n', '\r']).chars().collect();
    let n = chars.len();
    let (a, b) = match col {
        None => {
            let a = chars.iter().position(|c| !c.is_whitespace()).unwrap_or(0);
            let b = chars
                .iter()
                .rposition(|c| !c.is_whitespace())
                .map_or(n, |i| i + 1);
            if a < b { (a, b) } else { (0, n) }
        }
        Some(c) => {
            let a = c.min(n);
            let b = (a..n).find(|i| chars[*i].is_whitespace()).unwrap_or(n);
            (a, b)
        }
    };
    a..b.max(a + 1)
}

pub(crate) fn wave(x0: f32, x1: f32, bottom: f32) -> Vec<Rectangle> {
    const RISE: [f32; WAVE_PERIOD] = [0.0, 1.0, 2.0, 1.0];
    let (x0, x1, bottom) = (x0.round(), x1.round(), bottom.floor());
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pixels on screen"
    )]
    let n = (x1 - x0).max(0.0) as usize;
    (0..n)
        .map(|i| {
            #[allow(clippy::cast_precision_loss, reason = "pixels on screen")]
            let x = x0 + i as f32;
            let y = bottom - 1.0 - RISE[i % WAVE_PERIOD].min(WAVE_H);
            Rectangle::new(Point::new(x, y), Size::new(1.0, 1.0))
        })
        .collect()
}

fn lint_tip_room(width: f32, char_w: f32) -> f32 {
    (CARD_W.1 - 2.0 * CARD_PAD)
        .min(width - 2.0 * CARD_GAP)
        .max(char_w)
}

fn lint_cell_w(char_w: f32) -> f32 {
    (char_w * 2.0).ceil().max(LINT_ICON + 2.0)
}

pub(crate) fn line_height(mono: f32) -> f32 {
    (mono * 1.5).round().max(1.0)
}

pub(crate) fn number_digits(lines: usize) -> usize {
    lines.max(1).to_string().len().max(4)
}

impl Metrics {
    pub(crate) fn new(mono: f32, char_w: f32, lines: usize) -> Self {
        #[allow(clippy::cast_precision_loss, reason = "at most a handful of digits")]
        let digits = number_digits(lines) as f32;
        Self {
            line_h: line_height(mono),
            char_w: char_w.max(1.0),
            gutter: PAD + digits * char_w + GAP + lint_cell_w(char_w) + CHEVRON_W + BAR_W + GAP,
        }
    }

    pub(crate) fn lint_w(self) -> f32 {
        lint_cell_w(self.char_w)
    }

    pub(crate) fn lint_x(self) -> f32 {
        self.chevron_x() - self.lint_w()
    }

    pub(crate) fn lint_cell(self, y: f32) -> Rectangle {
        Rectangle::new(
            Point::new(self.lint_x(), y),
            Size::new(self.lint_w(), self.line_h),
        )
    }

    pub(crate) fn lint_row_at(self, p: Point) -> Option<usize> {
        let on = (self.lint_x()..self.lint_x() + self.lint_w()).contains(&p.x);
        on.then(|| self.hit(p, 0, 0).0)
    }

    pub(crate) fn chevron_x(self) -> f32 {
        self.gutter - GAP - BAR_W - CHEVRON_W
    }

    pub(crate) fn on_chevron(self, x: f32) -> bool {
        (self.chevron_x()..self.chevron_x() + CHEVRON_W).contains(&x)
    }

    pub(crate) fn chip(self, cols: usize, left: usize, y: f32, label_w: f32) -> Rectangle {
        let x = self.x_of(cols + 1, left);
        Rectangle::new(
            Point::new(x, y + 2.0),
            Size::new(label_w + 2.0 * CHIP_PAD, (self.line_h - 4.0).max(1.0)),
        )
    }

    pub(crate) fn fit(self, size: Size) -> (usize, usize) {
        use crate::widgets::virtual_list::rows_in;
        (
            rows_in(size.height, self.line_h, f32::floor),
            rows_in(size.width - self.gutter, self.char_w, f32::floor),
        )
    }

    pub(crate) fn hit(self, p: Point, top: usize, left: usize) -> (usize, usize) {
        use crate::widgets::virtual_list::rows_in;
        let line = top + rows_in(p.y, self.line_h, f32::floor);
        let col = if p.x <= self.gutter {
            0
        } else {
            left + rows_in(p.x - self.gutter, self.char_w, f32::round)
        };
        (line, col)
    }

    #[allow(clippy::cast_precision_loss, reason = "columns stay far below 2^24")]
    pub(crate) fn x_of(self, col: usize, left: usize) -> f32 {
        self.gutter + (col as f32 - left as f32) * self.char_w
    }
}

pub(crate) fn pos_at(model: &EditorModel, line: usize, col: usize) -> usize {
    let text = model.doc().text();
    let line = line.min(text.len_lines().saturating_sub(1));
    text.line_to_char(line) + char_at_col(text.line(line), col)
}

pub(crate) fn bars(hunks: &[Hunk], rows: std::ops::Range<usize>) -> Vec<(usize, HunkKind)> {
    let end = |h: &Hunk| match h.kind {
        HunkKind::Deleted => h.lines.start + 1,
        HunkKind::Added | HunkKind::Modified => h.lines.end,
    };
    let first = hunks.partition_point(|h| end(h) <= rows.start);
    let mut out = Vec::new();
    for h in hunks[first..]
        .iter()
        .take_while(|h| h.lines.start < rows.end)
    {
        let lines = h.lines.start.max(rows.start)..end(h).min(rows.end);
        out.extend(lines.map(|l| (l, h.kind)));
    }
    out
}

pub(crate) fn change_tone(kind: HunkKind) -> u32 {
    match kind {
        HunkKind::Added => theme::ADDED,
        HunkKind::Modified => theme::MODIFIED,
        HunkKind::Deleted => theme::REMOVED,
    }
}

pub(crate) fn change_mark(kind: HunkKind, x: f32, y: f32, line_h: f32) -> Rectangle {
    match kind {
        HunkKind::Added | HunkKind::Modified => {
            Rectangle::new(Point::new(x, y), Size::new(BAR_W, line_h))
        }
        HunkKind::Deleted => Rectangle::new(
            Point::new(x - BAR_W, y - BAR_W / 2.0),
            Size::new(BAR_W * 3.0, BAR_W),
        ),
    }
}

const COMMITTED_ALPHA: f32 = 0.75;
const DASH: f32 = 3.0;

pub(crate) fn dashed(bar: Rectangle) -> Vec<Rectangle> {
    if bar.width >= bar.height {
        return vec![bar];
    }
    let mut out = Vec::new();
    let mut y = bar.y;
    while y < bar.y + bar.height {
        let h = DASH.min(bar.y + bar.height - y);
        out.push(Rectangle::new(
            Point::new(bar.x, y),
            Size::new(bar.width, h),
        ));
        y += DASH * 2.0;
    }
    out
}

fn rank(k: HunkKind) -> u8 {
    match k {
        HunkKind::Added => 0,
        HunkKind::Deleted => 1,
        HunkKind::Modified => 2,
    }
}

pub(crate) fn row_marks(
    hunks: &[Hunk],
    rows: &[usize],
    folded_end: impl Fn(usize) -> Option<usize>,
) -> Vec<Option<HunkKind>> {
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Vec::new();
    };
    let all = bars(hunks, *first..folded_end(*last).unwrap_or(*last) + 1);
    rows.iter()
        .map(|&line| {
            let to = folded_end(line).unwrap_or(line);
            let from = all.partition_point(|(l, _)| *l < line);
            all[from..]
                .iter()
                .take_while(|(l, _)| *l <= to)
                .map(|(_, k)| *k)
                .max_by_key(|k| rank(*k))
        })
        .collect()
}

pub(crate) fn chip_label(hidden: usize) -> String {
    let s = if hidden == 1 { "" } else { "s" };
    format!("⋯ {hidden} line{s}")
}

pub(crate) fn tip_rect(anchor: Rectangle, size: Size, area: Size) -> Rectangle {
    let below = anchor.y + anchor.height;
    let y = if below + size.height <= area.height {
        below
    } else {
        (anchor.y - size.height).max(0.0)
    };
    let x = anchor.x.min(area.width - size.width).max(0.0);
    Rectangle::new(Point::new(x, y), size)
}

pub(crate) fn button_tip(button: Rectangle, card: Rectangle, w: f32, area: Size) -> Rectangle {
    let h = button.height;
    let below = card.y + card.height + TIP_GAP;
    let y = if below + h <= area.height {
        below
    } else {
        card.y - h - TIP_GAP
    };
    let x = (button.x + button.width - w).max(card.x);
    Rectangle::new(Point::new(x, y), Size::new(w, h))
}

const TIP_GAP: f32 = 4.0;
const CARD_PAD: f32 = 10.0;
const CARD_W: (f32, f32) = (280.0, 480.0);
const CARD_LINES: f32 = 12.0;
const CARD_GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardSizes {
    pub line_h: f32,
    pub header_w: f32,
    pub message: Size,
    pub date_w: f32,
    pub short_w: f32,
    pub copy_w: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardLayout {
    pub rect: Rectangle,
    pub avatar: Rectangle,
    pub message: Rectangle,
    pub footer_y: f32,
    pub short: Rectangle,
    pub copy: Rectangle,
}

pub(crate) fn card_layout(anchor: Rectangle, s: CardSizes, area: Size) -> CardLayout {
    let (p, g, h) = (CARD_PAD, CARD_GAP, s.line_h);
    let footer_w = s.date_w + 2.0 * g + s.short_w + 2.0 * g + s.copy_w + 2.0 * g;
    let inner = s
        .header_w
        .max(s.message.width)
        .max(footer_w)
        .clamp(CARD_W.0 - 2.0 * p, CARD_W.1 - 2.0 * p);
    let message_h = s.message.height.min(CARD_LINES * h).max(h);
    let size = Size::new(inner + 2.0 * p, p + h + g + message_h + g + h + p);
    let rect = tip_rect(anchor, size, area);
    let footer_y = rect.y + size.height - p - h;
    let copy_w = s.copy_w + 2.0 * g;
    let copy = Rectangle::new(
        Point::new(rect.x + size.width - p - copy_w, footer_y),
        Size::new(copy_w, h),
    );
    let short_w = s.short_w + 2.0 * g;
    let short = Rectangle::new(
        Point::new(copy.x - g - short_w, footer_y),
        Size::new(short_w, h),
    );
    CardLayout {
        rect,
        avatar: Rectangle::new(Point::new(rect.x + p, rect.y + p), Size::new(h, h)),
        message: Rectangle::new(
            Point::new(rect.x + p, rect.y + p + h + g),
            Size::new(inner, message_h),
        ),
        footer_y,
        short,
        copy,
    }
}

fn runs(rows: &[usize]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for &l in rows {
        match out.last_mut() {
            Some(r) if r.end == l => r.end = l + 1,
            _ => out.push(l..l + 1),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum KeyAction {
    Command(Command),
    Copy,
    Cut,
    Paste,
    Save,
    Bar(BarKind),
    Fold(FoldAct),
    ToggleWrap,
}

pub(crate) fn key_action(
    key: &keyboard::Key,
    physical: keyboard::key::Physical,
    m: keyboard::Modifiers,
    text: Option<&str>,
    rows: usize,
) -> Option<KeyAction> {
    use KeyAction as K;
    let cmd = |c| Some(K::Command(c));
    let mv = |motion| cmd(Command::Move(motion, m.shift()));
    let arrow = matches!(
        key,
        keyboard::Key::Named(
            Named::ArrowLeft | Named::ArrowRight | Named::ArrowUp | Named::ArrowDown
        )
    );
    if arrow && m.command() && (m.shift() || m.alt()) {
        return None;
    }
    if let (true, true, keyboard::key::Physical::Code(code)) = (m.command(), m.shift(), physical) {
        use keyboard::key::Code;
        let act = match (code, m.alt()) {
            (Code::BracketLeft, false) => Some(FoldAct::Fold),
            (Code::BracketRight, false) => Some(FoldAct::Unfold),
            (Code::BracketLeft, true) => Some(FoldAct::FoldAll),
            (Code::BracketRight, true) => Some(FoldAct::UnfoldAll),
            _ => None,
        };
        if let Some(a) = act {
            return Some(K::Fold(a));
        }
    }
    match key {
        keyboard::Key::Named(named) => match named {
            // A modified Enter is an app chord (Zoom, Open file).
            Named::Enter if !m.command() && !m.alt() => cmd(Command::Newline),
            Named::Tab if m.shift() => cmd(Command::Outdent),
            Named::Tab => cmd(Command::Indent),
            Named::Backspace => cmd(Command::Backspace),
            Named::Delete => cmd(Command::Delete),
            Named::ArrowLeft if m.control() => mv(Motion::WordLeft),
            Named::ArrowRight if m.control() => mv(Motion::WordRight),
            Named::ArrowLeft => mv(Motion::Left),
            Named::ArrowRight => mv(Motion::Right),
            Named::ArrowUp => mv(Motion::Up),
            Named::ArrowDown => mv(Motion::Down),
            Named::Home if m.control() => mv(Motion::DocStart),
            Named::End if m.control() => mv(Motion::DocEnd),
            Named::Home => mv(Motion::Home),
            Named::End => mv(Motion::End),
            Named::PageUp => mv(Motion::PageUp(rows.max(1))),
            Named::PageDown => mv(Motion::PageDown(rows.max(1))),
            Named::Space if !m.control() && !m.command() => cmd(Command::Type(" ".into())),
            _ => None,
        },
        keyboard::Key::Character(_)
            if m.command()
                && !m.shift()
                && physical == keyboard::key::Physical::Code(keyboard::key::Code::Slash) =>
        {
            cmd(Command::ToggleComment)
        }
        keyboard::Key::Character(_) if m.command() => {
            let c = key.to_latin(physical)?.to_ascii_lowercase();
            let mac = cfg!(target_os = "macos");
            // Alt turns a chord into the app's: Ctrl+Alt+G is Branches and
            // Ctrl+Alt+F is Fetch, not Go to line and Find. The one chord the
            // editor keeps is Replace on macOS, which `editor_takes` lists.
            if m.alt() && !(mac && c == 'f' && !m.shift()) {
                return None;
            }
            match (c, m.shift()) {
                ('f', false) if mac && m.alt() => Some(K::Bar(BarKind::Replace)),
                ('f', false) => Some(K::Bar(BarKind::Find)),
                ('h', false) if !mac => Some(K::Bar(BarKind::Replace)),
                ('g', false) => Some(K::Bar(BarKind::GoTo)),
                ('d', false) => cmd(Command::SelectNext),
                ('a', false) => cmd(Command::SelectAll),
                ('c', false) => Some(K::Copy),
                ('x', false) => Some(K::Cut),
                ('v', false) => Some(K::Paste),
                ('s', false) => Some(K::Save),
                ('z', false) => cmd(Command::Undo),
                ('z', true) | ('y', false) => cmd(Command::Redo),
                _ => None,
            }
        }
        keyboard::Key::Character(_)
            if m.alt() && !m.shift() && key.to_latin(physical) == Some('z') =>
        {
            Some(K::ToggleWrap)
        }
        keyboard::Key::Character(c) => {
            let typed = text.unwrap_or(c.as_str());
            let printable = !typed.is_empty() && typed.chars().all(|c| !c.is_control());
            printable.then(|| K::Command(Command::Type(typed.to_owned())))
        }
        keyboard::Key::Unidentified => None,
    }
}

pub(crate) fn scrolled(
    top: usize,
    left: usize,
    lines: usize,
    d_rows: i64,
    d_cols: i64,
) -> (usize, usize) {
    let clamp = |v: usize, d: i64, max: usize| {
        let v = i64::try_from(v)
            .unwrap_or(i64::MAX)
            .saturating_add(d)
            .max(0);
        usize::try_from(v).unwrap_or(0).min(max)
    };
    (
        clamp(top, d_rows, lines.saturating_sub(1)),
        clamp(left, d_cols, usize::MAX / 2),
    )
}

struct Shaped {
    key: u64,
    paragraph: Paragraph,
    col0: usize,
}

struct Card {
    initial: Paragraph,
    author: Paragraph,
    email: Paragraph,
    message: Paragraph,
    date: Paragraph,
    short: Paragraph,
    copy: Paragraph,
    hint: Paragraph,
}

impl Card {
    fn sizes(&self, line_h: f32) -> CardSizes {
        let header_w =
            line_h + CARD_GAP + self.author.min_width() + CARD_GAP + self.email.min_width();
        CardSizes {
            line_h,
            header_w,
            message: self.message.min_bounds(),
            date_w: self.date.min_width(),
            short_w: self.short.min_width(),
            copy_w: self.copy.min_width(),
        }
    }
}

#[derive(Default)]
struct State {
    focused: bool,
    dragging: bool,
    last_click: Option<mouse::Click>,
    modifiers: keyboard::Modifiers,
    wheel: Vector,
    bar_drag: Option<f32>,
    char_w: Option<(f32, f32)>,
    rows: Vec<Row>,
    row_cache: RowCache,
    lines: Vec<Shaped>,
    numbers: Vec<Option<Shaped>>,
    chips: Vec<Option<Shaped>>,
    chevrons: Option<(f32, Paragraph, Paragraph)>,
    lint_glyphs: Option<(f32, [Paragraph; 3])>,
    lint_tip: Option<LintTip>,
    blame: Option<(u64, Paragraph)>,
    card: Option<(u64, Card)>,
    card_open: bool,
    hover: Option<Point>,
    guides: Vec<usize>,
    active: Option<(usize, std::ops::Range<usize>)>,
    active_for: Option<(u64, usize, usize)>,
    preedit: Option<input_method::Preedit>,
    source: u64,
}

impl operation::Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
    }

    fn unfocus(&mut self) {
        self.focused = false;
        self.dragging = false;
        self.preedit = None;
    }
}

pub(crate) struct Editor<'a, M> {
    id: widget::Id,
    model: &'a EditorModel,
    top: usize,
    left: usize,
    sub: usize,
    wrap: bool,
    look: Look,
    active: bool,
    source: u64,
    matches: &'a [std::ops::Range<usize>],
    blame: Option<InlineBlame>,
    lint: &'a [LineMark],
    scrollbar: bool,
    on_input: Box<dyn Fn(EditorInput) -> M + 'a>,
}

impl<'a, M> Editor<'a, M> {
    pub(crate) fn new(
        id: widget::Id,
        model: &'a EditorModel,
        (top, left): (usize, usize),
        look: Look,
        source: u64,
        on_input: impl Fn(EditorInput) -> M + 'a,
    ) -> Self {
        Self {
            id,
            model,
            top,
            left,
            sub: 0,
            wrap: false,
            look,
            active: true,
            source,
            matches: &[],
            blame: None,
            lint: &[],
            scrollbar: true,
            on_input: Box::new(on_input),
        }
    }

    pub(crate) fn scrollbar(mut self, on: bool) -> Self {
        self.scrollbar = on;
        self
    }

    pub(crate) fn wrap(mut self, wrap: bool, sub: usize) -> Self {
        self.wrap = wrap;
        self.sub = sub;
        self
    }

    fn wrapping(&self, cols: usize) -> Wrap {
        if self.wrap {
            Wrap::Cols(cols.max(1))
        } else {
            Wrap::None
        }
    }

    fn left_of(&self, row: &Row) -> usize {
        if self.wrap { row.left() } else { self.left }
    }

    pub(crate) fn blame(mut self, blame: Option<InlineBlame>) -> Self {
        self.blame = blame;
        self
    }

    pub(crate) fn lint(mut self, lint: &'a [LineMark]) -> Self {
        self.lint = lint;
        self
    }

    fn lint_of(&self, line: usize) -> Option<&'a LineMark> {
        let to = self.model.folded_at(line).map_or(line, |r| r.end_line);
        worst_in(self.lint, line, to)
    }

    fn mark_on(&self, line: usize) -> Option<&'a LineMark> {
        let at = self.lint.binary_search_by_key(&line, |m| m.line).ok()?;
        self.lint.get(at)
    }

    fn squiggles(&self, state: &State, m: Metrics, row: usize) -> Vec<(f32, f32, Severity)> {
        let Some(vis) = state.rows.get(row) else {
            return Vec::new();
        };
        let Some(mark) = self.mark_on(vis.line) else {
            return Vec::new();
        };
        let slice = self.model.doc().text().line(vis.line);
        let line: String = slice.chars().collect();
        let len = line.trim_end_matches(['\n', '\r']).chars().count();
        let col = |ch: usize| display_col(slice, ch.min(len)) + ch.saturating_sub(len);
        let left = self.left_of(vis);
        mark.ranges
            .iter()
            .filter_map(|r| {
                let span = squiggle_chars(&line, r.col);
                let a = span.start.max(vis.start);
                let b = if vis.last {
                    span.end
                } else {
                    span.end.min(vis.end)
                };
                (a < b).then(|| (m.x_of(col(a), left), m.x_of(col(b), left), r.severity))
            })
            .collect()
    }

    pub(crate) fn matches(mut self, matches: &'a [std::ops::Range<usize>]) -> Self {
        self.matches = matches;
        self
    }

    pub(crate) fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    fn shape(&self, spans: &[adv_text::Span<'_, (), iced::Font>], m: Metrics) -> Paragraph {
        Paragraph::with_spans(adv_text::Text {
            content: spans,
            bounds: Size::new(f32::INFINITY, m.line_h),
            size: Pixels(self.look.mono),
            line_height: adv_text::LineHeight::Absolute(Pixels(m.line_h)),
            font: theme::mono_font(),
            align_x: adv_text::Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: adv_text::Shaping::Advanced,
            wrapping: adv_text::Wrapping::None,
        })
    }

    fn shape_ui(&self, text: &str, m: Metrics, width: f32) -> Paragraph {
        Paragraph::with_text(adv_text::Text {
            content: text,
            bounds: Size::new(width, f32::INFINITY),
            size: Pixels(self.look.ui),
            line_height: adv_text::LineHeight::Absolute(Pixels(m.line_h)),
            font: theme::ui_font(),
            align_x: adv_text::Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: adv_text::Shaping::Advanced,
            wrapping: adv_text::Wrapping::Word,
        })
    }

    fn char_width(&self, state: &mut State) -> f32 {
        const PROBE: usize = 32;
        if let Some((size, w)) = state.char_w
            && (size - self.look.mono).abs() < f32::EPSILON
        {
            return w;
        }
        let p = Paragraph::with_text(adv_text::Text {
            content: &"0".repeat(PROBE),
            bounds: Size::INFINITE,
            size: Pixels(self.look.mono),
            line_height: adv_text::LineHeight::default(),
            font: theme::mono_font(),
            align_x: adv_text::Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: adv_text::Shaping::Basic,
            wrapping: adv_text::Wrapping::None,
        });
        #[allow(clippy::cast_precision_loss, reason = "a small constant")]
        let w = (p.min_width() / PROBE as f32).max(1.0);
        state.char_w = Some((self.look.mono, w));
        w
    }

    fn metrics(&self, state: &mut State) -> Metrics {
        let w = self.char_width(state);
        Metrics::new(self.look.mono, w, self.model.doc().text().len_lines())
    }

    fn prepare(&self, state: &mut State, size: Size) {
        if state.source != self.source {
            state.source = self.source;
            state.dragging = false;
            state.bar_drag = None;
            state.last_click = None;
            state.wheel = Vector::ZERO;
            state.row_cache = RowCache::default();
        }
        let m = self.metrics(state);
        let (rows, cols) = m.fit(size);
        let text = self.model.doc().text();
        let wrap = self.wrapping(cols);
        let at = (self.top, self.sub);
        state.rows = self
            .model
            .rows_cached(&mut state.row_cache, at, rows + 1, wrap);
        let mut old: HashMap<u64, Vec<Paragraph>> = HashMap::new();
        let chips = state.chips.drain(..).flatten();
        let numbers = state.numbers.drain(..).flatten();
        for s in state.lines.drain(..).chain(numbers).chain(chips) {
            old.entry(s.key).or_default().push(s.paragraph);
        }
        let mut reuse = |key: u64| old.get_mut(&key).and_then(Vec::pop);
        let keyed = |parts: &dyn Fn(&mut DefaultHasher)| {
            let mut h = DefaultHasher::new();
            parts(&mut h);
            h.finish()
        };
        for row in &state.rows {
            let line = row.line;
            let (start_col, piece, spans) = if self.wrap {
                let (piece, spans) =
                    row_piece(text.line(line), self.model.spans(line), row.start, row.end);
                (row.start_col, piece, spans)
            } else {
                let (_, start_col, piece, spans) = visible_piece(
                    text.line(line),
                    self.model.spans(line),
                    self.left,
                    cols + SHAPE_SLACK,
                );
                (start_col, piece, spans)
            };
            let (shown, spans) = display_line_at(&piece, &spans, start_col);
            let segs = highlight::segments(shown.len(), &spans);
            let shown = shown.as_str();
            let key = keyed(&|h| (shown, &segs, start_col, self.look.mono.to_bits()).hash(h));
            let paragraph = reuse(key).unwrap_or_else(|| {
                let spans: Vec<adv_text::Span<'_, (), iced::Font>> = segs
                    .iter()
                    .map(|(r, c)| adv_text::Span::new(&shown[r.clone()]).color(color(*c)))
                    .collect();
                self.shape(&spans, m)
            });
            state.lines.push(Shaped {
                key,
                paragraph,
                col0: start_col,
            });
            let number = (row.sub == 0).then(|| {
                let number = (line + 1).to_string();
                let key = keyed(&|h| ("#", &number, self.look.mono.to_bits()).hash(h));
                let paragraph = reuse(key)
                    .unwrap_or_else(|| self.shape(&[adv_text::Span::new(number.as_str())], m));
                Shaped {
                    key,
                    paragraph,
                    col0: 0,
                }
            });
            state.numbers.push(number);
            let folded = self.model.folded_at(line).filter(|_| row.last);
            let chip = folded.map(|r| {
                let label = chip_label(r.hidden());
                let key = keyed(&|h| ("⋯", &label, self.look.mono.to_bits()).hash(h));
                let paragraph = reuse(key)
                    .unwrap_or_else(|| self.shape(&[adv_text::Span::new(label.as_str())], m));
                Shaped {
                    key,
                    paragraph,
                    col0: 0,
                }
            });
            state.chips.push(chip);
        }
        if state
            .chevrons
            .as_ref()
            .is_none_or(|(size, ..)| (size - self.look.mono).abs() > f32::EPSILON)
        {
            let open = self.shape(&[adv_text::Span::new("▾")], m);
            let closed = self.shape(&[adv_text::Span::new("▸")], m);
            state.chevrons = Some((self.look.mono, open, closed));
        }
        if state
            .lint_glyphs
            .as_ref()
            .is_none_or(|(h, _)| (h - m.line_h).abs() > f32::EPSILON)
        {
            let glyph = |s: Severity| {
                Paragraph::with_text(adv_text::Text {
                    content: &severity_icon(s).glyph().to_string(),
                    bounds: Size::new(f32::INFINITY, m.line_h),
                    size: Pixels(LINT_ICON),
                    line_height: adv_text::LineHeight::Absolute(Pixels(m.line_h)),
                    font: icons::ui::font(),
                    align_x: adv_text::Alignment::Left,
                    align_y: iced::alignment::Vertical::Top,
                    shaping: adv_text::Shaping::Basic,
                    wrapping: adv_text::Wrapping::None,
                })
            };
            let all = [Severity::Error, Severity::Warning, Severity::Info].map(glyph);
            state.lint_glyphs = Some((m.line_h, all));
        }
        state.blame = self.blame.as_ref().map(|b| {
            let key = keyed(&|h| (&b.text, self.look.mono.to_bits()).hash(h));
            match state.blame.take() {
                Some(kept) if kept.0 == key => kept,
                _ => (key, self.shape(&[adv_text::Span::new(b.text.as_str())], m)),
            }
        });
        let card = self.blame.as_ref().and_then(|b| b.card.as_ref());
        state.card = card.map(|c| {
            let key = keyed(&|h| (c, self.look.ui.to_bits(), m.line_h.to_bits()).hash(h));
            match state.card.take() {
                Some(kept) if kept.0 == key => kept,
                _ => (key, self.shape_card(c, m)),
            }
        });
        if state.card.is_none() {
            state.card_open = false;
        }
        let unit = self.model.indent().columns();
        let mut lines: Vec<usize> = state.rows.iter().map(|r| r.line).collect();
        lines.dedup();
        let levels: Vec<usize> = runs(&lines)
            .into_iter()
            .flat_map(|r| guide_levels(text, r, unit))
            .collect();
        let mut at = 0;
        state.guides = state
            .rows
            .iter()
            .map(|r| {
                while lines.get(at).is_some_and(|l| *l < r.line) {
                    at += 1;
                }
                levels.get(at).copied().unwrap_or(0)
            })
            .collect();
        let cursor_line = self
            .model
            .doc()
            .line_col(self.model.doc().selection().head)
            .0;
        let key = (self.model.version(), cursor_line, unit);
        if state.active_for != Some(key) {
            state.active_for = Some(key);
            state.active = active_guide(text, cursor_line, unit);
        }
    }

    fn text_end_x(&self, state: &State, m: Metrics, row: usize) -> f32 {
        let Some(r) = state.rows.get(row) else {
            return m.gutter;
        };
        let slice = self.model.doc().text().line(r.line);
        let chars = slice.len_chars() - usize::from(slice.chars().last() == Some('\n'));
        let cols = display_col(slice, chars);
        let left = self.left_of(r);
        match state.chips.get(row).and_then(Option::as_ref) {
            Some(chip) => {
                let rect = m.chip(cols, left, 0.0, chip.paragraph.min_width());
                rect.x + rect.width
            }
            None => m.x_of(cols, left),
        }
    }

    fn shape_card(&self, c: &BlameCard, m: Metrics) -> Card {
        let wide = f32::INFINITY;
        let initial = c
            .author
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        Card {
            initial: self.shape_ui(&initial, m, wide),
            author: self.shape_ui(&c.author, m, wide),
            email: self.shape_ui(&format!("<{}>", c.email), m, wide),
            message: self.shape_ui(&c.message, m, CARD_W.1 - 2.0 * CARD_PAD),
            date: self.shape_ui(&c.date, m, wide),
            short: self.shape_ui(&format!("⎇ {}", c.short()), m, wide),
            copy: self.shape_ui("Copy SHA", m, wide),
            hint: self.shape_ui("Copy the full commit id", m, wide),
        }
    }

    fn card_at(&self, state: &State, m: Metrics, area: Size) -> Option<CardLayout> {
        let (_, card) = state.card.as_ref()?;
        let anchor = self.blame_rect(state, m)?;
        Some(card_layout(anchor, card.sizes(m.line_h), area))
    }

    fn blame_rect(&self, state: &State, m: Metrics) -> Option<Rectangle> {
        let b = self.blame.as_ref()?;
        let (_, text) = state.blame.as_ref()?;
        let row = state.rows.iter().position(|r| r.line == b.line && r.last)?;
        #[allow(clippy::cast_precision_loss, reason = "rows on screen")]
        let (y, gap) = (row as f32 * m.line_h, BLAME_GAP as f32 * m.char_w);
        let x = self.text_end_x(state, m, row) + gap;
        Some(Rectangle::new(
            Point::new(x, y),
            Size::new(text.min_width(), m.line_h),
        ))
    }

    fn fold_press(&self, state: &State, m: Metrics, p: Point, row: usize) -> Option<usize> {
        let r = state.rows.get(row)?;
        let line = r.line;
        if m.on_chevron(p.x) {
            let first = r.sub == 0;
            return self
                .model
                .fold_range_at(line)
                .filter(|_| first)
                .map(|_| line);
        }
        let chip = state.chips.get(row)?.as_ref()?;
        let slice = self.model.doc().text().line(line);
        let chars = slice.len_chars() - usize::from(slice.chars().last() == Some('\n'));
        #[allow(clippy::cast_precision_loss, reason = "rows on screen")]
        let y = row as f32 * m.line_h;
        let rect = m.chip(
            display_col(slice, chars),
            self.left_of(r),
            y,
            chip.paragraph.min_width(),
        );
        rect.contains(p).then_some(line)
    }

    pub(crate) fn scrollbar_thumb(&self, size: Size, m: Metrics) -> Option<Rectangle> {
        if !self.scrollbar {
            return None;
        }
        let lines = self.model.doc().text().len_lines();
        let min_h = m.line_h;
        scrollbar::thumb(
            scrollbar::track(size),
            lines,
            m.fit(size).0,
            self.top,
            min_h,
        )
    }

    fn bar_scroll(&self, shell: &mut Shell<'_, M>, (y, grab): (f32, f32), size: Size, m: Metrics) {
        let lines = self.model.doc().text().len_lines();
        let top = scrollbar::top_for(
            scrollbar::track(size),
            lines,
            m.fit(size).0,
            (y, grab),
            m.line_h,
        );
        if self.wrap {
            if (top, self.sub) != (self.top, 0) {
                self.emit(shell, Input::ScrollRows { top, sub: 0 }, size, m);
            }
        } else if top != self.top {
            self.emit(
                shell,
                Input::Scroll {
                    top,
                    left: self.left,
                },
                size,
                m,
            );
        }
    }

    fn emit(&self, shell: &mut Shell<'_, M>, input: Input, size: Size, m: Metrics) {
        let (rows, cols) = m.fit(size);
        shell.publish((self.on_input)(EditorInput { input, rows, cols }));
    }

    fn pos_under(&self, state: &State, p: Point, bounds: Rectangle, m: Metrics) -> usize {
        let rel = Point::new(p.x - bounds.x, (p.y - bounds.y).max(0.0));
        let (row, col) = m.hit(rel, 0, self.left);
        let Some(r) = state.rows.get(row).filter(|_| self.wrap) else {
            let line = state.rows.get(row).map_or(usize::MAX, |r| r.line);
            return pos_at(self.model, line, col);
        };
        let text = self.model.doc().text();
        let col = r.left() + col.saturating_sub(self.left);
        let ch = char_at_col(text.line(r.line), col.max(r.start_col));
        text.line_to_char(r.line) + ch.clamp(r.start, r.cursor_end())
    }

    fn cursor_rect(&self, state: &State, bounds: Rectangle, m: Metrics) -> Rectangle {
        let doc = self.model.doc();
        let (line, col) = doc.line_col(doc.selection().head);
        let dcol = display_col(doc.text().line(line), col);
        let row = state
            .rows
            .iter()
            .position(|r| r.line == line && r.holds(col))
            .unwrap_or(0);
        let left = state.rows.get(row).map_or(self.left, |r| self.left_of(r));
        #[allow(clippy::cast_precision_loss, reason = "rows on screen")]
        let y = bounds.y + row as f32 * m.line_h;
        Rectangle::new(
            Point::new(bounds.x + m.x_of(dcol, left), y),
            Size::new(CURSOR_W, m.line_h),
        )
    }
}

impl<M> Widget<M, iced::Theme, Renderer> for Editor<'_, M> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let size = limits.max();
        self.prepare(tree.state.downcast_mut::<State>(), size);
        layout::Node::new(size)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(Some(&self.id), layout.bounds(), state);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        let m = self.metrics(state);
        let size = bounds.size();
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(mods)) => state.modifiers = *mods,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) if self.active => {
                if let Some(p) = cursor.position_over(bounds) {
                    state.focused = true;
                    self.emit(shell, Input::Menu(p), size, m);
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(p) = cursor.position_over(bounds) else {
                    state.focused = false;
                    state.dragging = false;
                    state.bar_drag = None;
                    return;
                };
                state.focused = true;
                let rel = Point::new(p.x - bounds.x, p.y - bounds.y);
                if scrollbar::track(size).contains(rel)
                    && let Some(thumb) = self.scrollbar_thumb(size, m)
                {
                    let grab = if thumb.contains(rel) {
                        rel.y - thumb.y
                    } else {
                        thumb.height / 2.0
                    };
                    state.bar_drag = Some(grab);
                    self.bar_scroll(shell, (rel.y, grab), size, m);
                    shell.capture_event();
                    return;
                }
                let card = self.card_at(state, m, size).filter(|_| state.card_open);
                if let Some(card) = card.filter(|c| c.rect.contains(rel)) {
                    let oid = self
                        .blame
                        .as_ref()
                        .and_then(|b| b.card.as_ref())
                        .map(|c| c.oid.clone());
                    let input = match oid {
                        Some(oid) if card.short.contains(rel) => Some(Input::OpenCommit(oid)),
                        Some(oid) if card.copy.contains(rel) => Some(Input::CopySha(oid)),
                        _ => None,
                    };
                    if let Some(input) = input {
                        self.emit(shell, input, size, m);
                    }
                    shell.capture_event();
                    return;
                }
                let (row, _) = m.hit(rel, 0, 0);
                if let Some(line) = self.fold_press(state, m, rel, row) {
                    let fold = Input::Fold(FoldAct::Toggle(line));
                    self.emit(shell, fold, size, m);
                    shell.capture_event();
                    return;
                }
                let pos = self.pos_under(state, p, bounds, m);
                let click = mouse::Click::new(p, mouse::Button::Left, state.last_click);
                state.last_click = Some(click);
                let cmd = match click.kind() {
                    mouse::click::Kind::Single => Command::Click(pos, state.modifiers.shift()),
                    mouse::click::Kind::Double | mouse::click::Kind::Triple => Command::Word(pos),
                };
                state.dragging = click.kind() == mouse::click::Kind::Single;
                self.emit(shell, Input::Command(cmd), size, m);
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.bar_drag.is_some() => {
                let grab = state.bar_drag.unwrap_or_default();
                self.bar_scroll(shell, (position.y - bounds.y, grab), size, m);
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                let p = Point::new(
                    position.x.clamp(bounds.x, bounds.x + bounds.width),
                    position.y.clamp(bounds.y, bounds.y + bounds.height - 1.0),
                );
                let pos = self.pos_under(state, p, bounds, m);
                if pos != self.model.doc().selection().head {
                    self.emit(shell, Input::Command(Command::Click(pos, true)), size, m);
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let hover = cursor
                    .is_over(bounds)
                    .then(|| Point::new(position.x - bounds.x, position.y - bounds.y));
                let card = self.card_at(state, m, size);
                let on = |r: Option<Rectangle>| hover.zip(r).is_some_and(|(p, r)| r.contains(p));
                let open = card.is_some()
                    && (on(self.blame_rect(state, m))
                        || (state.card_open && on(card.map(|c| c.rect))));
                if open
                    && !state.card_open
                    && let Some(c) = self.blame.as_ref().and_then(|b| b.card.as_ref())
                {
                    self.emit(shell, Input::BlameCard(c.oid.clone()), size, m);
                }
                let row = |h: Option<Point>| h.map(|p| m.hit(p, 0, 0).0);
                let copy = |h: Option<Point>| h.zip(card).is_some_and(|(p, c)| c.copy.contains(p));
                let tip = self.lint_tip_for(state, m, hover, bounds.width);
                let tip_row = |t: &Option<LintTip>| t.as_ref().map(|t| t.anchor);
                let on_bar =
                    |h: Option<Point>| h.is_some_and(|p| scrollbar::track(size).contains(p));
                let changed = row(hover) != row(state.hover)
                    || on_bar(hover) != on_bar(state.hover)
                    || open != state.card_open
                    || copy(hover) != copy(state.hover)
                    || tip_row(&tip) != tip_row(&state.lint_tip);
                if changed {
                    shell.request_redraw();
                }
                state.lint_tip = tip;
                state.card_open = open;
                state.hover = hover;
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                state.card_open = false;
                state.lint_tip = None;
                if state.hover.take().is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false;
                if state.bar_drag.take().is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                let (mut dx, mut dy) = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (-x * WHEEL_LINES, -y * WHEEL_LINES),
                    mouse::ScrollDelta::Pixels { x, y } => {
                        state.wheel += Vector::new(-x / m.char_w, -y / m.line_h);
                        let whole = Vector::new(state.wheel.x.trunc(), state.wheel.y.trunc());
                        state.wheel -= whole;
                        (whole.x, whole.y)
                    }
                };
                if state.modifiers.shift() {
                    (dx, dy) = (dy, dx);
                }
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "whole lines and columns, small"
                )]
                let (d_rows, d_cols) = (dy.round() as i64, dx.round() as i64);
                let lines = self.model.doc().text().len_lines();
                if self.wrap {
                    let wrap = self.wrapping(m.fit(size).1);
                    let at = (self.top, self.sub);
                    let cache = &mut state.row_cache;
                    let (top, sub) = self.model.step_cached(cache, at, d_rows, wrap);
                    if (top, sub) != (self.top, self.sub) {
                        self.emit(shell, Input::ScrollRows { top, sub }, size, m);
                    }
                    shell.capture_event();
                    return;
                }
                let (_, left) = scrolled(self.top, self.left, lines, 0, d_cols);
                let top = self.model.step_rows(self.top, d_rows);
                if (top, left) != (self.top, self.left) {
                    self.emit(shell, Input::Scroll { top, left }, size, m);
                }
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                text,
                ..
            }) if state.focused && self.active => {
                let (rows, _) = m.fit(size);
                let Some(action) =
                    key_action(key, *physical_key, *modifiers, text.as_deref(), rows)
                else {
                    return;
                };
                let selected = self.model.doc().selected_text();
                match action {
                    KeyAction::Command(c) => self.emit(shell, Input::Command(c), size, m),
                    KeyAction::Save => self.emit(shell, Input::Save, size, m),
                    KeyAction::Bar(kind) => self.emit(shell, Input::Bar(kind), size, m),
                    KeyAction::Fold(act) => self.emit(shell, Input::Fold(act), size, m),
                    KeyAction::ToggleWrap => self.emit(shell, Input::ToggleWrap, size, m),
                    KeyAction::Copy => {
                        if !selected.is_empty() {
                            clipboard.write(clipboard::Kind::Standard, selected);
                        }
                    }
                    KeyAction::Cut => {
                        if !selected.is_empty() {
                            clipboard.write(clipboard::Kind::Standard, selected);
                            self.emit(shell, Input::Command(Command::Cut), size, m);
                        }
                    }
                    KeyAction::Paste => {
                        if let Some(t) = clipboard.read(clipboard::Kind::Standard) {
                            self.emit(shell, Input::Command(Command::Paste(t)), size, m);
                        }
                    }
                }
                shell.capture_event();
            }
            Event::InputMethod(ime) if state.focused && self.active => match ime {
                input_method::Event::Preedit(content, selection) => {
                    state.preedit = (!content.is_empty()).then(|| input_method::Preedit {
                        content: content.clone(),
                        selection: selection.clone(),
                        text_size: Some(Pixels(self.look.mono)),
                    });
                }
                input_method::Event::Commit(text) => {
                    state.preedit = None;
                    self.emit(shell, Input::Command(Command::Type(text.clone())), size, m);
                    shell.capture_event();
                }
                input_method::Event::Opened | input_method::Event::Closed => {
                    state.preedit = None;
                }
            },
            Event::Window(iced::window::Event::RedrawRequested(_))
                if state.focused && self.active =>
            {
                shell.request_input_method(&InputMethod::Enabled {
                    cursor: self.cursor_rect(state, bounds, m),
                    purpose: input_method::Purpose::Normal,
                    preedit: state.preedit.as_ref().map(input_method::Preedit::as_ref),
                });
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        let Some(p) = cursor.position_over(bounds) else {
            return mouse::Interaction::None;
        };
        let state = tree.state.downcast_ref::<State>();
        let Some((_, char_w)) = state.char_w else {
            return mouse::Interaction::Text;
        };
        let m = Metrics::new(self.look.mono, char_w, self.model.doc().text().len_lines());
        let rel = Point::new(p.x - bounds.x, p.y - bounds.y);
        let (row, _) = m.hit(rel, 0, 0);
        let card = self
            .card_at(state, m, bounds.size())
            .filter(|_| state.card_open);
        let on_button = card.is_some_and(|c| c.short.contains(rel) || c.copy.contains(rel));
        if on_button || self.fold_press(state, m, rel, row).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::Text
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
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let Some((_, char_w)) = state.char_w else {
            return;
        };
        let m = Metrics::new(self.look.mono, char_w, self.model.doc().text().len_lines());
        let doc = self.model.doc();
        let text = doc.text();
        let sel = doc.selection().range();
        let (cursor_line, cursor_col) = doc.line_col(doc.selection().head);
        let quad = |r: &mut Renderer, rect: Rectangle, c: Color| {
            r.fill_quad(
                renderer::Quad {
                    bounds: rect,
                    ..renderer::Quad::default()
                },
                c,
            );
        };
        let text_area = Rectangle {
            x: bounds.x + m.gutter,
            width: (bounds.width - m.gutter).max(0.0),
            ..bounds
        };
        let unit = self.model.indent().columns();
        let folded_end = |l: usize| self.model.folded_at(l).map(|r| r.end_line);
        let row_lines: Vec<usize> = state.rows.iter().map(|r| r.line).collect();
        let marks = row_marks(self.model.hunks(), &row_lines, folded_end);
        let committed = row_marks(self.model.committed_hunks(), &row_lines, folded_end);
        let guide_left = if self.wrap { 0 } else { self.left };
        let brackets = self.model.brackets();
        let hover_row = state.hover.map(|p| m.hit(p, 0, 0).0);
        let at = |rect: Rectangle| rect + Vector::new(bounds.x, bounds.y);
        renderer.with_layer(bounds, |r| {
            for (row, shaped) in state.lines.iter().enumerate() {
                let Some(vis) = state.rows.get(row) else {
                    break;
                };
                let (line, first) = (vis.line, vis.sub == 0);
                let x_of = |col: usize| bounds.x + m.x_of(col, self.left_of(vis));
                #[allow(clippy::cast_precision_loss, reason = "rows on screen")]
                let y = bounds.y + row as f32 * m.line_h;
                let band =
                    Rectangle::new(Point::new(bounds.x, y), Size::new(bounds.width, m.line_h));
                if line == cursor_line {
                    quad(r, band, color(self.look.raised()));
                }
                let current = line == cursor_line;
                if let Some(num) = state.numbers.get(row).and_then(Option::as_ref) {
                    let w = num.paragraph.min_width();
                    let right = bounds.x + m.lint_x() - GAP;
                    r.fill_paragraph(
                        &num.paragraph,
                        Point::new(right - w, y),
                        color(if current {
                            theme::TEXT
                        } else {
                            theme::TEXT_FAINT
                        }),
                        band,
                    );
                }
                if let (Some(mark), Some((_, glyphs))) = (
                    self.lint_of(line).filter(|_| first),
                    state.lint_glyphs.as_ref(),
                ) {
                    let p = &glyphs[mark.severity as usize];
                    let x = bounds.x + m.lint_x() + (m.lint_w() - p.min_width()) / 2.0;
                    let tone = color(severity_tone(mark.severity));
                    r.fill_paragraph(p, Point::new(x, y), tone, band);
                }
                let folded = self.model.folded_at(line).is_some();
                let chevron = match &state.chevrons {
                    _ if !first => None,
                    Some((_, _, closed)) if folded => Some(closed),
                    Some((_, open, _))
                        if hover_row == Some(row) && self.model.fold_range_at(line).is_some() =>
                    {
                        Some(open)
                    }
                    _ => None,
                };
                if let Some(p) = chevron {
                    let x = bounds.x + m.chevron_x() + (CHEVRON_W - p.min_width()) / 2.0;
                    r.fill_paragraph(p, Point::new(x, y), color(theme::TEXT_MUTED), band);
                }
                let bar_x = bounds.x + m.gutter - GAP - BAR_W;
                if let Some(kind) = marks.get(row).copied().flatten().filter(|_| first) {
                    quad(
                        r,
                        change_mark(kind, bar_x, y, m.line_h),
                        color(change_tone(kind)),
                    );
                } else if let Some(kind) = committed.get(row).copied().flatten().filter(|_| first) {
                    let tone = color(change_tone(kind)).scale_alpha(COMMITTED_ALPHA);
                    for piece in dashed(change_mark(kind, bar_x, y, m.line_h)) {
                        quad(r, piece, tone);
                    }
                }
                r.with_layer(text_area, |r| {
                    let line_start = text.line_to_char(line);
                    let slice = text.line(line);
                    let line_len = slice.len_chars();
                    let levels = state.guides.get(row).copied().unwrap_or(0);
                    for level in 0..levels {
                        let active = state
                            .active
                            .as_ref()
                            .is_some_and(|(l, lines)| *l == level + 1 && lines.contains(&line));
                        let gx = (bounds.x + m.x_of(level * unit, guide_left)).floor() + 1.0;
                        let c = if active {
                            theme::TEXT_FAINT
                        } else {
                            self.look.border_strong()
                        };
                        quad(
                            r,
                            Rectangle::new(Point::new(gx, y), Size::new(1.0, m.line_h)),
                            color(c),
                        );
                    }
                    let newline = usize::from(slice.chars().last() == Some('\n'));
                    let content_end = line_start + line_len - newline;
                    let (rs, re) = (line_start + vis.start, line_start + vis.end);
                    let (s0, s1) = (sel.start.max(rs), sel.end.min(re));
                    let takes_newline = vis.last
                        && newline == 1
                        && sel.start <= content_end
                        && sel.end > content_end;
                    if s0 < s1 || takes_newline {
                        let c0 = display_col(slice, s0.min(content_end) - line_start);
                        let c1 = display_col(slice, s1.max(s0).min(content_end) - line_start)
                            + usize::from(takes_newline);
                        let (x0, x1) = (x_of(c0), x_of(c1));
                        quad(
                            r,
                            Rectangle::new(Point::new(x0, y), Size::new(x1 - x0, m.line_h)),
                            theme::selection(),
                        );
                    }
                    let line_end = line_start + line_len;
                    let first = self.matches.partition_point(|r| r.end <= line_start);
                    for hit in self.matches[first..]
                        .iter()
                        .take_while(|h| h.start < line_end.max(line_start + 1))
                    {
                        let before = hit.end <= rs;
                        if (vis.sub > 0 && before) || (!vis.last && hit.start >= re) {
                            continue;
                        }
                        let a = hit.start.max(rs).min(re) - line_start;
                        let b = hit.end.min(re).max(line_start + a) - line_start;
                        let (x0, x1) = (x_of(display_col(slice, a)), x_of(display_col(slice, b)));
                        r.fill_quad(
                            renderer::Quad {
                                bounds: Rectangle::new(
                                    Point::new(x0, y),
                                    Size::new((x1 - x0).max(2.0), m.line_h),
                                ),
                                border: Border {
                                    color: color(self.look.border_strong()),
                                    width: 1.0,
                                    radius: 0.0.into(),
                                },
                                ..renderer::Quad::default()
                            },
                            theme::find_match(),
                        );
                    }
                    for b in brackets.iter().flat_map(|(a, b)| [*a, *b]) {
                        let end = if vis.last { line_start + line_len } else { re };
                        if (rs..end).contains(&b) {
                            let c = display_col(slice, b - line_start);
                            let rect = Rectangle::new(
                                Point::new(x_of(c), y),
                                Size::new(m.char_w, m.line_h),
                            );
                            r.fill_quad(
                                renderer::Quad {
                                    bounds: rect,
                                    border: Border {
                                        color: color(self.look.border_strong()),
                                        width: 1.0,
                                        radius: 0.0.into(),
                                    },
                                    ..renderer::Quad::default()
                                },
                                theme::bracket_pair(),
                            );
                        }
                    }
                    r.fill_paragraph(
                        &shaped.paragraph,
                        Point::new(x_of(shaped.col0), y),
                        color(theme::TEXT),
                        band,
                    );
                    for (x0, x1, severity) in self.squiggles(state, m, row) {
                        let tone = color(severity_tone(severity));
                        let bottom = y + m.line_h;
                        for px in wave(bounds.x + x0, bounds.x + x1, bottom) {
                            quad(r, px, tone);
                        }
                    }
                    if let Some(chip) = state.chips.get(row).and_then(Option::as_ref) {
                        let cols = display_col(slice, content_end - line_start);
                        let w = chip.paragraph.min_width();
                        let rect = at(m.chip(cols, self.left_of(vis), y - bounds.y, w));
                        r.fill_quad(
                            renderer::Quad {
                                bounds: rect,
                                border: Border {
                                    radius: self.look.radius_row().into(),
                                    ..Border::default()
                                },
                                ..renderer::Quad::default()
                            },
                            color(self.look.raised()),
                        );
                        let p = Point::new(rect.x + CHIP_PAD, y);
                        r.fill_paragraph(&chip.paragraph, p, color(theme::TEXT_FAINT), rect);
                    }
                    if let (Some(b), Some((_, text))) = (&self.blame, &state.blame)
                        && b.line == line
                        && vis.last
                        && let Some(rect) = self.blame_rect(state, m)
                    {
                        let rect = at(rect);
                        r.fill_paragraph(text, rect.position(), color(theme::TEXT_FAINT), band);
                    }
                    if line == cursor_line && vis.holds(cursor_col) && state.focused {
                        let c = display_col(slice, cursor_col);
                        quad(
                            r,
                            Rectangle::new(Point::new(x_of(c), y), Size::new(CURSOR_W, m.line_h)),
                            color(theme::TEXT_STRONG),
                        );
                    }
                });
            }
        });
        if let Some(thumb) = self.scrollbar_thumb(bounds.size(), m) {
            let hot = state.bar_drag.is_some() || state.hover.is_some_and(|p| thumb.contains(p));
            let rail = at(scrollbar::track(bounds.size()));
            renderer.with_layer(bounds, |r| {
                scrollbar::draw(r, theme, (rail, at(thumb)), hot);
            });
        }
        if let (true, Some(card), Some((_, parts))) = (
            state.card_open,
            self.card_at(state, m, bounds.size()),
            &state.card,
        ) {
            renderer.with_layer(bounds, |r| {
                self.draw_card(r, at, &card, parts, state.hover, bounds.size());
            });
        }
        if let Some(tip) = &state.lint_tip {
            renderer.with_layer(bounds, |r| {
                self.draw_lint_tip(r, at, tip.anchor, &tip.text, bounds.size());
            });
        }
    }
}

impl<'a, M> Editor<'a, M> {
    fn lint_under(
        &self,
        state: &State,
        m: Metrics,
        p: Point,
    ) -> Option<(usize, &'a LineMark, Rectangle)> {
        #[allow(clippy::cast_precision_loss, reason = "rows on screen")]
        let top = |row: usize| row as f32 * m.line_h;
        if let Some(row) = m.lint_row_at(p) {
            let vis = state.rows.get(row).filter(|r| r.sub == 0)?;
            return Some((row, self.lint_of(vis.line)?, m.lint_cell(top(row))));
        }
        if p.x < m.gutter {
            return None;
        }
        let row = m.hit(p, 0, 0).0;
        let (x0, x1, _) = self
            .squiggles(state, m, row)
            .into_iter()
            .find(|(x0, x1, _)| (*x0..*x1).contains(&p.x))?;
        let mark = self.mark_on(state.rows.get(row)?.line)?;
        let anchor = Rectangle::new(Point::new(x0, top(row)), Size::new(x1 - x0, m.line_h));
        Some((row, mark, anchor))
    }

    fn lint_tip_for(
        &self,
        state: &State,
        m: Metrics,
        hover: Option<Point>,
        width: f32,
    ) -> Option<LintTip> {
        let (_, mark, anchor) = self.lint_under(state, m, hover?)?;
        let room = lint_tip_room(width, m.char_w);
        let mut h = DefaultHasher::new();
        (&mark.text, self.look.ui.to_bits(), room.to_bits()).hash(&mut h);
        let key = h.finish();
        let kept = state.lint_tip.as_ref().filter(|t| t.key == key);
        let text = match kept {
            Some(t) => t.text.clone(),
            None => self.shape_ui(&mark.text, m, room),
        };
        Some(LintTip { anchor, key, text })
    }

    fn draw_lint_tip(
        &self,
        r: &mut Renderer,
        at: impl Fn(Rectangle) -> Rectangle,
        anchor: Rectangle,
        text: &Paragraph,
        area: Size,
    ) {
        use iced::advanced::Renderer as _;
        use iced::advanced::text::Renderer as _;
        let size = Size::new(
            text.min_width() + 2.0 * CARD_GAP,
            text.min_height() + 2.0 * CARD_GAP,
        );
        let rect = at(tip_rect(anchor, size, area));
        r.fill_quad(
            renderer::Quad {
                bounds: rect,
                border: Border {
                    color: color(self.look.border_strong()),
                    width: 1.0,
                    radius: self.look.radius_row().into(),
                },
                ..renderer::Quad::default()
            },
            color(self.look.raised()),
        );
        let p = Point::new(rect.x + CARD_GAP, rect.y + CARD_GAP);
        r.fill_paragraph(text, p, color(theme::TEXT), rect);
    }
}

impl<M> Editor<'_, M> {
    fn draw_card(
        &self,
        r: &mut Renderer,
        at: impl Fn(Rectangle) -> Rectangle,
        c: &CardLayout,
        parts: &Card,
        hover: Option<Point>,
        area: Size,
    ) {
        use iced::advanced::Renderer as _;
        use iced::advanced::text::Renderer as _;
        let rect = at(c.rect);
        let boxed = |r: &mut Renderer, b: Rectangle, fill: Color, line: u32, radius: f32| {
            r.fill_quad(
                renderer::Quad {
                    bounds: b,
                    border: Border {
                        color: color(line),
                        width: 1.0,
                        radius: radius.into(),
                    },
                    ..renderer::Quad::default()
                },
                fill,
            );
        };
        boxed(
            r,
            rect,
            color(self.look.surface()),
            self.look.border_strong(),
            self.look.radius_popover(),
        );
        let avatar = at(c.avatar);
        let raised = color(self.look.raised());
        boxed(r, avatar, raised, self.look.raised(), avatar.height / 2.0);
        let ix = avatar.x + (avatar.width - parts.initial.min_width()) / 2.0;
        r.fill_paragraph(
            &parts.initial,
            Point::new(ix, avatar.y),
            color(theme::TEXT),
            rect,
        );
        let mut x = avatar.x + avatar.width + CARD_GAP;
        r.fill_paragraph(
            &parts.author,
            Point::new(x, avatar.y),
            color(theme::TEXT_STRONG),
            rect,
        );
        x += parts.author.min_width() + CARD_GAP;
        r.fill_paragraph(
            &parts.email,
            Point::new(x, avatar.y),
            color(theme::TEXT_MUTED),
            rect,
        );
        let msg = at(c.message);
        r.fill_paragraph(&parts.message, msg.position(), color(theme::TEXT), msg);
        let fy = at(c.short).y;
        let date = Point::new(rect.x + CARD_PAD, fy);
        r.fill_paragraph(&parts.date, date, color(theme::TEXT_MUTED), rect);
        let short = at(c.short);
        let sx = short.x + CARD_GAP;
        r.fill_paragraph(&parts.short, Point::new(sx, fy), color(theme::COMMIT), rect);
        let copy = at(c.copy);
        let over = hover.is_some_and(|p| c.copy.contains(p));
        let fill = if over {
            raised
        } else {
            color(self.look.surface())
        };
        boxed(
            r,
            copy,
            fill,
            self.look.border_strong(),
            self.look.radius_row(),
        );
        let cx = copy.x + CARD_GAP;
        r.fill_paragraph(&parts.copy, Point::new(cx, fy), color(theme::TEXT), copy);
        if over {
            let w = parts.hint.min_width() + 2.0 * CARD_GAP;
            let tip = at(button_tip(c.copy, c.rect, w, area));
            boxed(
                r,
                tip,
                color(self.look.raised()),
                self.look.border(),
                self.look.radius_row(),
            );
            let p = Point::new(tip.x + CARD_GAP, tip.y);
            r.fill_paragraph(&parts.hint, p, color(theme::TEXT_MUTED), tip);
        }
    }
}

impl<'a, M: 'a> From<Editor<'a, M>> for Element<'a, M> {
    fn from(e: Editor<'a, M>) -> Self {
        Element::new(e)
    }
}

#[cfg(test)]
mod tests;
