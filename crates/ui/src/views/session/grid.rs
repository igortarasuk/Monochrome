use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use iced::keyboard::{Key, Modifiers, key::Named};

use crate::theme;

const MIN_COLS: u16 = 2;
const MIN_ROWS: u16 = 1;
pub(crate) const SPACER: char = '\0';

const ANSI: [u32; 16] = [
    theme::BG_BLACK,
    theme::REMOVED,
    theme::ADDED,
    theme::MODIFIED,
    theme::ACCENT,
    theme::SYN_KEYWORD,
    theme::UNTRACKED,
    theme::TEXT,
    theme::TEXT_MUTED,
    theme::SYN_PROPERTY,
    theme::SYN_STRING,
    theme::SYN_TYPE,
    theme::SYN_FUNCTION,
    theme::TAG,
    theme::SYN_PUNCT,
    theme::TEXT_STRONG,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cells {
    pub(crate) cols: u16,
    pub(crate) rows: u16,
}

impl Dimensions for Cells {
    fn total_lines(&self) -> usize {
        usize::from(self.rows)
    }
    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }
    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a small positive count"
)]
pub(crate) fn fit(width: f32, height: f32, cell: (f32, f32)) -> Cells {
    let count = |px: f32, each: f32, min: u16| {
        let n = (px / each.max(1.0)).floor();
        if n.is_finite() {
            (n.clamp(0.0, 999.0) as u16).max(min)
        } else {
            min
        }
    };
    Cells {
        cols: count(width, cell.0, MIN_COLS),
        rows: count(height, cell.1, MIN_ROWS),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) col: u16,
    pub(crate) cols: u16,
    pub(crate) text: String,
    pub(crate) fg: u32,
    pub(crate) bg: Option<u32>,
    pub(crate) bold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Exit(pub(crate) Option<i32>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MouseMode {
    pub(crate) drag: bool,
    pub(crate) sgr: bool,
}

impl MouseMode {
    fn of(mode: TermMode) -> Option<Self> {
        mode.intersects(TermMode::MOUSE_MODE).then(|| Self {
            drag: mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
            sgr: mode.contains(TermMode::SGR_MOUSE),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    Down(u8),
    Up(u8),
    Drag(u8),
    Wheel { up: bool },
}

const WHEEL_UP: u8 = 64;
const DRAGGED: u8 = 32;
const X10_RELEASE: u8 = 3;
const X10_BASE: u8 = 32;

pub(crate) fn mouse_bytes(
    press: Press,
    (row, col): Pos,
    mods: Modifiers,
    sgr: bool,
) -> Option<Vec<u8>> {
    let held = (if mods.shift() { 4 } else { 0 })
        | (if mods.alt() { 8 } else { 0 })
        | (if mods.control() { 16 } else { 0 });
    let (code, down) = match press {
        Press::Down(b) => (b, true),
        Press::Up(b) => (b, false),
        Press::Drag(b) => (b + DRAGGED, true),
        Press::Wheel { up } => (WHEEL_UP + u8::from(!up), true),
    };
    let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);
    if sgr {
        let end = if down { 'M' } else { 'm' };
        return Some(format!("\x1b[<{};{x};{y}{end}", code | held).into_bytes());
    }
    let code = if down { code } else { X10_RELEASE };
    let at = |v: u32| u8::try_from(v + u32::from(X10_BASE)).ok();
    let mut out = b"\x1b[M".to_vec();
    out.extend([X10_BASE + (code | held), at(x)?, at(y)?]);
    Some(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GridSnap {
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    pub(crate) runs: Vec<Vec<Run>>,
    pub(crate) cells: Vec<Vec<char>>,
    pub(crate) cursor: Option<(u16, u16)>,
    pub(crate) app_cursor: bool,
    pub(crate) mouse: Option<MouseMode>,
    pub(crate) bracketed: bool,
    pub(crate) exited: Option<Exit>,
    pub(crate) offset: usize,
    pub(crate) history: usize,
}

fn rgb(c: Rgb) -> u32 {
    (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)
}

pub(crate) fn xterm(i: u8) -> u32 {
    let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * u32::from(v) };
    match i {
        0..=15 => ANSI[usize::from(i)],
        16..=231 => {
            let i = i - 16;
            (level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6)
        }
        232..=255 => {
            let v = 8 + 10 * (u32::from(i) - 232);
            (v << 16) | (v << 8) | v
        }
    }
}

pub(crate) fn nearest(hex: u32) -> u32 {
    let parts = |c: u32| {
        let [_, r, g, b] = c.to_be_bytes();
        [i32::from(r), i32::from(g), i32::from(b)]
    };
    let want = parts(hex);
    let dist = |c: u32| {
        let p = parts(c);
        (0..3).map(|k| (p[k] - want[k]).pow(2)).sum::<i32>()
    };
    let greys = [theme::TEXT_FAINT, theme::SURFACE_HI, theme::BORDER_STRONG];
    ANSI.iter()
        .chain(greys.iter())
        .copied()
        .min_by_key(|c| dist(*c))
        .unwrap_or(theme::TEXT)
}

pub(crate) fn resolve(color: Color, colors: &Colors) -> Option<u32> {
    match color {
        Color::Spec(c) => Some(nearest(rgb(c))),
        Color::Indexed(i) => Some(match colors[usize::from(i)] {
            Some(c) => nearest(rgb(c)),
            None if i < 16 => ANSI[usize::from(i)],
            None => nearest(xterm(i)),
        }),
        Color::Named(n) => named(n, colors),
    }
}

fn named(n: NamedColor, colors: &Colors) -> Option<u32> {
    let ix = n as usize;
    if let Some(c) = colors[ix] {
        return Some(nearest(rgb(c)));
    }
    let dim = NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize;
    match n {
        NamedColor::Background => None,
        NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => {
            Some(theme::TEXT)
        }
        NamedColor::DimForeground => Some(theme::TEXT_MUTED),
        _ if ix < 16 => Some(ANSI[ix]),
        _ if dim.contains(&ix) => Some(ANSI[ix - NamedColor::DimBlack as usize]),
        _ => Some(theme::TEXT),
    }
}

pub(crate) fn snapshot<T: alacritty_terminal::event::EventListener>(
    term: &Term<T>,
    exited: Option<Exit>,
) -> GridSnap {
    let cols = u16::try_from(term.columns()).unwrap_or(u16::MAX);
    let rows = u16::try_from(term.screen_lines()).unwrap_or(u16::MAX);
    let content = term.renderable_content();
    let offset = content.display_offset;
    let colors = content.colors;
    let mut runs: Vec<Vec<Run>> = vec![Vec::new(); usize::from(rows)];
    let mut cells: Vec<Vec<char>> = vec![vec![' '; usize::from(cols)]; usize::from(rows)];
    for item in content.display_iter {
        let line = item.point.line.0 + i32::try_from(offset).unwrap_or(0);
        let (Ok(line), col) = (usize::try_from(line), item.point.column.0) else {
            continue;
        };
        if line >= runs.len() || col >= usize::from(cols) {
            continue;
        }
        let cell = item.cell;
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            cells[line][col] = SPACER;
            continue;
        }
        if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let ch = if cell.flags.contains(Flags::HIDDEN) {
            ' '
        } else {
            cell.c
        };
        cells[line][col] = ch;
        let mut fg = resolve(cell.fg, colors).unwrap_or(theme::TEXT);
        let mut bg = resolve(cell.bg, colors);
        if cell.flags.contains(Flags::INVERSE) {
            let back = bg.unwrap_or(theme::BG);
            bg = Some(fg);
            fg = back;
        }
        let wide = cell.flags.contains(Flags::WIDE_CHAR);
        let bold = cell.flags.contains(Flags::BOLD);
        push_cell(&mut runs[line], col, ch, (fg, bg, bold), wide);
    }
    for row in &mut runs {
        trim_blanks(row);
    }
    let cursor = term.mode().contains(TermMode::SHOW_CURSOR).then(|| {
        let p = content.cursor.point;
        let line = p.line.0 + i32::try_from(offset).unwrap_or(0);
        let row = u16::try_from(line).unwrap_or(u16::MAX);
        let col = u16::try_from(p.column.0).unwrap_or(0);
        (row, col)
    });
    GridSnap {
        cols,
        rows,
        runs,
        cells,
        cursor: cursor.filter(|(r, c)| *r < rows && *c < cols),
        app_cursor: term.mode().contains(TermMode::APP_CURSOR),
        mouse: MouseMode::of(*term.mode()),
        bracketed: term.mode().contains(TermMode::BRACKETED_PASTE),
        exited,
        offset,
        history: term.grid().history_size(),
    }
}

#[allow(clippy::cast_possible_truncation, reason = "a column below u16::MAX")]
fn push_cell(
    row: &mut Vec<Run>,
    col: usize,
    ch: char,
    style: (u32, Option<u32>, bool),
    wide: bool,
) {
    let (fg, bg, bold) = style;
    let width: u16 = if wide { 2 } else { 1 };
    let col = col as u16;
    if let Some(last) = row.last_mut()
        && !wide
        && last.fg == fg
        && last.bg == bg
        && last.bold == bold
        && last.col + last.cols == col
        && last.text.chars().count() == usize::from(last.cols)
    {
        last.text.push(ch);
        last.cols += 1;
        return;
    }
    row.push(Run {
        col,
        cols: width,
        text: ch.to_string(),
        fg,
        bg,
        bold,
    });
}

fn trim_blanks(row: &mut Vec<Run>) {
    while let Some(last) = row.last_mut() {
        if last.bg.is_some() {
            return;
        }
        let kept = last.text.trim_end_matches(' ').chars().count();
        if kept > 0 {
            let cut = last.text.chars().count() - kept;
            last.text.truncate(last.text.trim_end_matches(' ').len());
            last.cols -= u16::try_from(cut).unwrap_or(0);
            return;
        }
        row.pop();
    }
}

pub(crate) type Pos = (u16, u16);

pub(crate) fn selected_text(cells: &[Vec<char>], a: Pos, b: Pos) -> String {
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    let mut lines = Vec::new();
    for r in start.0..=end.0 {
        let Some(row) = cells.get(usize::from(r)) else {
            break;
        };
        let from = if r == start.0 {
            usize::from(start.1)
        } else {
            0
        };
        let to = if r == end.0 {
            (usize::from(end.1) + 1).min(row.len())
        } else {
            row.len()
        };
        let text: String = row
            .get(from..to.max(from))
            .unwrap_or_default()
            .iter()
            .filter(|c| **c != SPACER)
            .collect();
        lines.push(text.trim_end().to_owned());
    }
    lines.join("\n")
}

pub(crate) fn within(p: Pos, a: Pos, b: Pos) -> bool {
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    p >= start && p <= end
}

pub(crate) fn key_bytes(
    key: &Key,
    text: Option<&str>,
    mods: Modifiers,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    if cfg!(target_os = "macos") && mods.logo() {
        return None;
    }
    let esc = |s: &str| format!("\x1b{s}").into_bytes();
    let cursor = |c: char| esc(&format!("{}{c}", if app_cursor { 'O' } else { '[' }));
    let bytes = match key {
        Key::Named(n) => match n {
            Named::ArrowUp => cursor('A'),
            Named::ArrowDown => cursor('B'),
            Named::ArrowRight => cursor('C'),
            Named::ArrowLeft => cursor('D'),
            Named::Home => cursor('H'),
            Named::End => cursor('F'),
            Named::Enter => b"\r".to_vec(),
            Named::Tab if mods.shift() => esc("[Z"),
            Named::Tab => b"\t".to_vec(),
            Named::Backspace => b"\x7f".to_vec(),
            Named::Escape => b"\x1b".to_vec(),
            Named::Space if mods.control() => vec![0],
            Named::Space => b" ".to_vec(),
            Named::PageUp => esc("[5~"),
            Named::PageDown => esc("[6~"),
            Named::Insert => esc("[2~"),
            Named::Delete => esc("[3~"),
            other => esc(function_key(*other)?),
        },
        Key::Character(c) if mods.control() => control_byte(c)?,
        Key::Character(c) => text.unwrap_or(c.as_str()).as_bytes().to_vec(),
        Key::Unidentified => return None,
    };
    if mods.alt() && !mods.control() {
        let mut prefixed = vec![0x1b];
        prefixed.extend(bytes);
        return Some(prefixed);
    }
    Some(bytes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Paste {
    Send(Vec<u8>),
    Refuse(usize),
}

fn paste_lines(text: &str) -> Vec<String> {
    let kept: String = text
        .chars()
        .filter(|c| *c == '\t' || *c == '\n' || *c == '\r' || !c.is_control())
        .collect();
    let unix = kept.replace("\r\n", "\n").replace('\r', "\n");
    unix.trim_end_matches('\n')
        .split('\n')
        .map(str::to_owned)
        .collect()
}

pub(crate) fn paste(text: &str, bracketed: bool) -> Paste {
    let lines = paste_lines(text);
    if bracketed {
        let body = lines.join("\r");
        return Paste::Send(format!("\x1b[200~{body}\x1b[201~").into_bytes());
    }
    match lines.as_slice() {
        [one] => Paste::Send(one.clone().into_bytes()),
        many => Paste::Refuse(many.len()),
    }
}

pub(crate) fn first_line_bytes(text: &str) -> Vec<u8> {
    paste_lines(text).swap_remove(0).into_bytes()
}

pub(crate) fn run_bytes(text: &str) -> Vec<u8> {
    let mut out = String::new();
    for line in paste_lines(text) {
        out.push_str(&line);
        out.push('\r');
    }
    out.into_bytes()
}

fn function_key(n: Named) -> Option<&'static str> {
    Some(match n {
        Named::F1 => "OP",
        Named::F2 => "OQ",
        Named::F3 => "OR",
        Named::F4 => "OS",
        Named::F5 => "[15~",
        Named::F6 => "[17~",
        Named::F7 => "[18~",
        Named::F8 => "[19~",
        Named::F9 => "[20~",
        Named::F10 => "[21~",
        Named::F11 => "[23~",
        Named::F12 => "[24~",
        _ => return None,
    })
}

fn control_byte(c: &str) -> Option<Vec<u8>> {
    let mut chars = c.chars();
    let ch = chars.next()?.to_ascii_lowercase();
    if chars.next().is_some() {
        return None;
    }
    match ch {
        'a'..='z' | '@' | '[' | '\\' | ']' | '^' | '_' => Some(vec![ch as u8 & 0x1f]),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
