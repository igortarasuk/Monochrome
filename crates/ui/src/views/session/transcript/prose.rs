use super::{Row, Seg};
use crate::theme::{self, Look};
use crate::views::repo::chrome::width_in;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fit {
    pub(crate) cell: f32,
    pub(crate) small: f32,
    pub(crate) chip: f32,
    pub(crate) ui: f32,
    pub(crate) mono: f32,
}

impl Fit {
    pub(crate) fn of(l: Look) -> Self {
        Self {
            cell: crate::views::session::term_view::cell(l).0,
            small: crate::views::repo::chrome::mono_width("0", work_size(l)),
            chip: chip_pad(l),
            ui: l.ui,
            mono: l.mono,
        }
    }

    pub(crate) fn seg(&self, s: &Seg, text: &str) -> f32 {
        if s.code || s.pill.is_some() {
            return width_in(text, self.mono - WORK_SHRINK, theme::mono_font()) + 2.0 * self.chip;
        }
        if s.mono {
            return width_in(text, self.mono, theme::mono_font());
        }
        let font = iced::Font {
            weight: if s.bold {
                iced::font::Weight::Semibold
            } else {
                iced::font::Weight::Normal
            },
            style: if s.italic {
                iced::font::Style::Italic
            } else {
                iced::font::Style::Normal
            },
            ..theme::ui_font()
        };
        width_in(text, self.ui, font)
    }

    pub(crate) fn width(&self, segs: &[Seg], chars: &[(char, usize)]) -> f32 {
        let mut total = 0.0;
        let mut at = 0;
        while at < chars.len() {
            let ix = chars[at].1;
            let end = chars[at..]
                .iter()
                .position(|(_, i)| *i != ix)
                .map_or(chars.len(), |p| at + p);
            let text: String = chars[at..end].iter().map(|(c, _)| *c).collect();
            total += self.seg(&segs[ix], &text);
            at = end;
        }
        total
    }

    #[allow(clippy::cast_precision_loss, reason = "a row's few columns")]
    pub(crate) fn px(&self, cols: usize) -> f32 {
        cols as f32 * self.cell
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "floored and clamped at zero"
    )]
    pub(crate) fn small_cols(&self, cols: usize) -> usize {
        (self.px(cols) / self.small.max(1.0)).floor().max(0.0) as usize
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded up and clamped at zero"
    )]
    pub(crate) fn cols(&self, px: f32) -> usize {
        (px / self.cell.max(1.0)).ceil().max(0.0) as usize
    }
}

pub(crate) fn work_size(l: Look) -> f32 {
    l.mono - WORK_SHRINK
}

const WORK_SHRINK: f32 = 2.0;
const CHIP_PAD: f32 = 4.0;

pub(crate) fn chip_pad(l: Look) -> f32 {
    CHIP_PAD * super::scale(l)
}

pub(crate) fn prose(row: &Row) -> bool {
    matches!(row, Row::Md { code: false, segs, .. } if !segs.iter().any(|s| s.mono))
}

pub(crate) fn cut(fit: &Fit, segs: &[Seg], chars: &[(char, usize)], room: f32) -> usize {
    if fit.width(segs, chars) <= room {
        return chars.len();
    }
    let (mut lo, mut hi) = (1, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fit.width(segs, &chars[..mid]) <= room {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let end = lo.max(1);
    chars[..end]
        .iter()
        .rposition(|(c, _)| *c == ' ')
        .map_or(end, |p| p + 1)
}

pub(crate) fn caret(fit: &Fit, segs: &[Seg], x: f32) -> usize {
    let chars: Vec<(char, usize)> = segs
        .iter()
        .enumerate()
        .flat_map(|(ix, s)| s.text.chars().map(move |c| (c, ix)))
        .collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fit.width(segs, &chars[..mid]) <= x {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let below = fit.width(segs, &chars[..lo]);
    if lo == chars.len() {
        return lo;
    }
    let above = fit.width(segs, &chars[..=lo]);
    if (above - x).abs() < (below - x).abs() {
        lo + 1
    } else {
        lo
    }
}

pub(crate) fn x_of(fit: &Fit, segs: &[Seg], col: usize) -> f32 {
    let chars: Vec<(char, usize)> = segs
        .iter()
        .enumerate()
        .flat_map(|(ix, s)| s.text.chars().map(move |c| (c, ix)))
        .take(col)
        .collect();
    fit.width(segs, &chars)
}

#[cfg(test)]
mod tests;
