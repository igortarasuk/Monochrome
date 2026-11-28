use iced::Element;
use iced::widget::{container, opaque, row, tooltip};

use crate::kit;
use crate::theme::Look;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Segment<'a> {
    pub label: &'a str,
    pub tip: &'a str,
}

pub(crate) fn segmented<'a, M: Clone + 'a>(
    l: Look,
    segments: &[Segment<'a>],
    active: usize,
    press: impl Fn(usize) -> M,
) -> Element<'a, M> {
    let line = row(segments.iter().enumerate().map(|(ix, seg)| {
        let on = ix == active;
        let face = kit::tabs::pill(l, seg.label, on, (!on).then(|| press(ix)));
        kit::tip::with_tip(l, face, seg.tip.to_owned(), tooltip::Position::Bottom)
    }))
    .spacing(kit::tabs::GAP);
    opaque(container(line))
}

#[cfg(test)]
mod tests;
