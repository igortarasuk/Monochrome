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
        tooltip(face, tip(l, seg.tip), tooltip::Position::Bottom).into()
    }))
    .spacing(kit::tabs::GAP);
    opaque(container(line))
}

fn tip<'a, M: 'a>(l: Look, text: &str) -> Element<'a, M> {
    kit::button::tip_box(l, text.to_owned())
}

#[cfg(test)]
mod tests;
