use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Border, Element, Length};

use super::Msg;
use super::model::{self, Card};

use crate::kit;
use crate::theme::{self, Look, color};

fn label_w(l: Look) -> f32 {
    (l.ui * LABEL_EM).round()
}

pub(super) fn em_w(l: Look, em: f32) -> f32 {
    (l.ui * em).round()
}

pub(super) fn line<'a>(
    l: Look,
    label: impl iced::widget::text::IntoFragment<'a>,
    control: impl Into<Element<'a, Msg>>,
    note: iced::widget::Text<'a>,
) -> Element<'a, Msg> {
    row![
        l.text(label)
            .color(color(theme::TEXT))
            .width(label_w(l))
            .height(l.ctrl())
            .align_y(Vertical::Center),
        column![
            container(row![space().height(l.ctrl()), control.into()].align_y(Vertical::Center))
                .width(Length::Fill)
                .max_width(TEXT_FIELD_EM * l.ui),
            container(note.wrapping(Wrapping::WordOrGlyph)).width(Length::Fill),
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .spacing(theme::MAX_PAD)
    .into()
}

pub(super) fn stacked<'a>(
    l: Look,
    label: &'a str,
    control: impl Into<Element<'a, Msg>>,
    note: iced::widget::Text<'a>,
    wide: f32,
) -> Element<'a, Msg> {
    column![
        l.text(label).color(color(theme::TEXT)),
        container(note.wrapping(Wrapping::WordOrGlyph)).width(Length::Fill),
        container(control)
            .width(Length::Fill)
            .max_width(wide * l.ui),
    ]
    .spacing(ROW_GAP)
    .into()
}

pub(super) fn card_view(l: Look, card: &Card) -> Element<'_, Msg> {
    let mut col = column![l.text(card.title.as_str()).color(color(theme::TEXT_STRONG))].spacing(2);
    for line in &card.lines {
        col = col.push(l.text(line.as_str()).color(color(theme::TEXT)));
    }
    let outline = if card.error {
        theme::ERROR
    } else {
        l.border_strong()
    };
    container(
        row![
            col.width(Length::Fill),
            kit::button::ghost(l, "Dismiss", Some(Msg::Model(model::Msg::DismissCard))),
        ]
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(theme::MAX_PAD)
    .style(move |_| container::Style {
        background: Some(color(l.bg()).into()),
        border: Border {
            color: color(outline),
            width: 1.0,
            radius: l.radius_row().into(),
        },
        ..Default::default()
    })
    .into()
}

pub(super) fn muted<'a>(l: Look, t: impl Into<String>) -> iced::widget::Text<'a> {
    l.text(t.into()).color(color(theme::TEXT_MUTED))
}

pub(super) fn meta<'a>(l: Look, t: impl Into<String>, tone: u32) -> iced::widget::Text<'a> {
    l.text(t.into()).size(l.meta()).color(color(tone))
}

pub(super) fn inset<'a>(el: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(el)
        .width(Length::Fill)
        .padding([0.0, kit::row::PAD])
        .into()
}

pub(super) fn semibold() -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Semibold,
        ..theme::ui_font()
    }
}

pub(super) const LABEL_EM: f32 = 14.6;

pub(super) const TEXT_FIELD_EM: f32 = 36.0;

pub(super) const ROW_GAP: f32 = 4.0;
