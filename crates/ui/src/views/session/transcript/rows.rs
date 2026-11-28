use super::draw;
use super::layout::head_line;
use super::{Card, CardState, Seg};

use crate::icons::ui::Ui;
use crate::views::repo::diff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Muted,
    Thinking,
    Error,
    Warn,
    Good,
    Bad,
    User,
    Ask,
    Answered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Line {
        text: String,
        tone: Tone,
        indent: bool,
        cont: bool,
    },
    Md {
        segs: Vec<Seg>,
        tone: Tone,
        code: bool,
        cont: Option<usize>,
    },
    Fold {
        entry: usize,
        label: String,
        open: bool,
        tone: Tone,
    },
    Run {
        first: usize,
        label: String,
        open: bool,
        tone: Tone,
    },
    Tool {
        entry: usize,
        name: String,
        summary: String,
        took: String,
        started: Option<i64>,
        mark: &'static str,
        open: bool,
    },
    Diff(diff::Row),
    Gap,
    Card(Box<CardRow>),
    Pass {
        entry: usize,
        label: String,
        open: bool,
        undone: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CardRow {
    pub(crate) entry: usize,
    pub(crate) icon: Ui,
    pub(crate) title: String,
    pub(crate) model: Option<String>,
    pub(crate) steps: Option<String>,
    pub(crate) failed: Option<String>,
    pub(crate) state: CardState,
    pub(crate) background: Option<String>,
    pub(crate) open: bool,
    pub(crate) acts: bool,
}

pub(crate) const SLOT_COLS: usize = 2;

const ACT_COLS: usize = 16;

const TITLE_MIN: usize = 8;

const MODEL_MAX: usize = 24;

impl CardState {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

impl CardRow {
    pub(crate) fn parts(&self) -> Vec<&str> {
        let mut out = vec![self.title.as_str()];
        out.extend(self.model.as_deref());
        out.extend(self.steps.as_deref());
        out.extend(self.failed.as_deref());
        out.push(self.state.word());
        out.extend(self.background.as_deref());
        out
    }
}

pub(crate) fn card_icon(kind: &str) -> Ui {
    match kind {
        "Explore" => Ui::MagnifyingGlass,
        "Plan" => Ui::TreeStructure,
        _ => Ui::Robot,
    }
}

pub(super) fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let keep: String = s.chars().take(n.saturating_sub(1)).collect();
    format!("{keep}…")
}

pub(crate) fn card_row(entry: usize, c: &Card, open: bool, cols: usize) -> CardRow {
    let n = c.step_count();
    let mut row = CardRow {
        entry,
        icon: if c.command.is_some() {
            Ui::Terminal
        } else {
            card_icon(&c.kind)
        },
        title: head_line(&c.description),
        model: c.model.as_ref().map(|m| format!(" {} ", cut(m, MODEL_MAX))),
        steps: (n > 0).then(|| format!("{n} step{}", if n == 1 { "" } else { "s" })),
        failed: (c.failed > 0).then(|| format!("{} failed", c.failed)),
        state: c.state,
        background: c.background.then(|| " background ".to_owned()),
        open,
        acts: c.stoppable(),
    };
    let acts = if row.acts { ACT_COLS } else { 0 };
    let room = |r: &CardRow| {
        let parts = r.parts();
        let others: usize = parts[1..].iter().map(|p| p.chars().count() + 1).sum();
        cols.saturating_sub(2 * SLOT_COLS + 4 + others + acts)
    };
    let want = row.title.chars().count().min(TITLE_MIN);
    for drop in [0, 1, 2] {
        if room(&row) >= want {
            break;
        }
        match drop {
            0 => row.background = None,
            1 => row.model = None,
            _ => row.steps = None,
        }
    }
    row.title = cut(&row.title, room(&row).max(1));
    row
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Laid {
    pub(crate) rows: Vec<Row>,
    pub(crate) diff_lines: Vec<String>,
    pub(crate) diff_paths: Vec<String>,
    pub(crate) starts: Vec<usize>,
    pub(crate) depth: Vec<usize>,
    pub(crate) blocks: Vec<(usize, String)>,
    pub(crate) bubbles: Vec<Bubble>,
    pub(crate) extra: Vec<(usize, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Mine,
    Model,
    Note(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bubble {
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) side: Side,
    pub(crate) at: usize,
    pub(crate) width: usize,
}

pub(crate) const BUBBLE_PAD: usize = 1;

const BUBBLE_SHARE: usize = 72;

pub(crate) fn bubble_cols(side: Side, cols: usize) -> usize {
    let room = match side {
        Side::Mine | Side::Model => ((cols + 2 * draw::GUTTER_COLS) * BUBBLE_SHARE / 100).min(cols),
        Side::Note(_) => cols,
    };
    room.saturating_sub(2 * BUBBLE_PAD).max(8)
}

pub(crate) const LINE_PX: u16 = 20;

const ROW_PX: u16 = 24;

pub(crate) const EDGE_PX: u16 = 7;

const GAP_PX: u16 = 8;

const GAP_MSGS_PX: u16 = 12;

pub(crate) const THOUGHT_LEAD: usize = 2;

pub(crate) const BODY_LINE_PX: u16 = 18;

pub(crate) const BODY_EDGE_PX: u16 = 9;

pub(crate) const BODY_PAD_PX: u16 = 10;

pub(crate) fn is_body(row: &Row) -> bool {
    matches!(row, Row::Line { indent: true, tone, .. } if *tone != Tone::Thinking)
}

pub(crate) fn body_edges(laid: &Laid, ix: usize) -> Option<(bool, bool)> {
    if !laid.rows.get(ix).is_some_and(is_body) {
        return None;
    }
    let first = ix == 0 || !laid.rows.get(ix - 1).is_some_and(is_body);
    let last = !laid.rows.get(ix + 1).is_some_and(is_body);
    Some((first, last))
}

pub(super) fn extra(laid: &Laid) -> Vec<(usize, u16)> {
    let mut out = Vec::new();
    for (ix, row) in laid.rows.iter().enumerate() {
        if let Some((first, last)) = body_edges(laid, ix) {
            let h = BODY_LINE_PX + BODY_EDGE_PX * (u16::from(first) + u16::from(last));
            out.push((ix, h));
            continue;
        }
        let mut h = match row {
            Row::Fold { .. }
            | Row::Run { .. }
            | Row::Tool { .. }
            | Row::Pass { .. }
            | Row::Card(_) => ROW_PX,
            Row::Gap if ix > 0 => {
                let msgs = laid.bubble_of(ix - 1).is_some() && laid.bubble_of(ix + 1).is_some();
                if msgs { GAP_MSGS_PX } else { GAP_PX }
            }
            _ => LINE_PX,
        };
        if let Some(b) = laid.bubble_of(ix) {
            h += EDGE_PX * (u16::from(b.first == ix) + u16::from(b.last == ix));
        }
        if h != LINE_PX {
            out.push((ix, h));
        }
    }
    out
}

pub(crate) fn small(row: &Row) -> bool {
    matches!(
        row,
        Row::Fold { .. } | Row::Run { .. } | Row::Tool { .. } | Row::Pass { .. } | Row::Line { .. }
    )
}

pub(crate) fn pitch(l: crate::theme::Look) -> f32 {
    (l.row_h() * f32::from(LINE_PX) / f32::from(ROW_PX)).round()
}

pub(crate) fn scale(l: crate::theme::Look) -> f32 {
    pitch(l) / f32::from(LINE_PX)
}

pub(crate) fn extra_at(l: crate::theme::Look, laid: &Laid) -> Vec<(usize, f32)> {
    let k = scale(l);
    laid.extra
        .iter()
        .map(|(ix, h)| (*ix, f32::from(*h) * k))
        .collect()
}

pub(crate) fn height_of(l: crate::theme::Look, laid: &Laid, ix: usize) -> f32 {
    let base = laid
        .extra
        .binary_search_by_key(&ix, |e| e.0)
        .map_or(LINE_PX, |at| laid.extra[at].1);
    f32::from(base) * scale(l)
}

impl Laid {
    pub(crate) fn bubble_of(&self, ix: usize) -> Option<&Bubble> {
        let at = self.bubbles.partition_point(|b| b.last < ix);
        self.bubbles.get(at).filter(|b| b.first <= ix)
    }
}

impl Laid {
    pub(crate) fn depth_of(&self, ix: usize) -> usize {
        self.depth.get(ix).copied().unwrap_or(0)
    }

    pub(crate) fn anchor(&self, row: usize) -> Option<(usize, usize)> {
        self.starts
            .iter()
            .enumerate()
            .filter(|(_, s)| **s <= row)
            .max_by_key(|(e, s)| (**s, std::cmp::Reverse(*e)))
            .map(|(e, s)| (e, row - s))
    }

    pub(crate) fn row_of(&self, (entry, into): (usize, usize)) -> Option<usize> {
        let start = *self.starts.get(entry)?;
        let end = self
            .starts
            .iter()
            .filter(|s| **s > start)
            .min()
            .copied()
            .unwrap_or(self.rows.len());
        Some((start + into).min(end.saturating_sub(1)).max(start))
    }
}
