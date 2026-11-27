use iced::widget::scrollable::{self, Direction, Rail, Scrollable, Scrollbar, Scroller, Status};
use iced::{Border, Element};

use crate::theme;

pub(crate) const BAR: f32 = 6.0;
pub(crate) const GAP: f32 = 4.0;
#[cfg(test)]
pub(crate) const ROOM: f32 = BAR + GAP;
pub(crate) const STRIP: f32 = 2.0;

fn rail(hot: bool) -> Rail {
    let round = Border {
        radius: (BAR / 2.0).into(),
        ..Border::default()
    };
    Rail {
        background: None,
        border: Border::default(),
        scroller: Scroller {
            background: theme::scroller(hot).into(),
            border: round,
        },
    }
}

fn style(theme: &iced::Theme, status: Status) -> scrollable::Style {
    let (v, h) = match status {
        Status::Hovered {
            is_vertical_scrollbar_hovered: v,
            is_horizontal_scrollbar_hovered: h,
            ..
        }
        | Status::Dragged {
            is_vertical_scrollbar_dragged: v,
            is_horizontal_scrollbar_dragged: h,
            ..
        } => (v, h),
        Status::Active { .. } => (false, false),
    };
    scrollable::Style {
        vertical_rail: rail(v),
        horizontal_rail: rail(h),
        gap: None,
        ..scrollable::default(theme, status)
    }
}

fn bar(width: f32) -> Scrollbar {
    Scrollbar::new().width(width).scroller_width(width)
}

pub(crate) fn vertical<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Scrollable<'a, M> {
    Scrollable::new(content)
        .direction(Direction::Vertical(bar(BAR).spacing(GAP)))
        .style(style)
}

pub(crate) fn horizontal<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    width: f32,
    spacing: Option<f32>,
) -> Scrollable<'a, M> {
    let mut b = bar(width);
    if let Some(s) = spacing {
        b = b.spacing(s);
    }
    Scrollable::new(content)
        .direction(Direction::Horizontal(b))
        .style(style)
}

pub(crate) fn thin<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Scrollable<'a, M> {
    Scrollable::new(content)
        .direction(Direction::Vertical(bar(STRIP)))
        .style(style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{column, container};
    use iced::{Length, Size};

    fn rows<'a>(n: usize) -> Element<'a, u8> {
        let mut c = column![];
        for i in 0..n {
            c = c.push(
                container(iced::widget::text(format!("r{i}")))
                    .id(iced::widget::Id::from(format!("r{i}")))
                    .width(Length::Fill)
                    .height(30),
            );
        }
        c.into()
    }

    #[test]
    fn a_vertical_list_keeps_its_rows_clear_of_the_bar() {
        let page: Element<'_, u8> = container(vertical(rows(20)).width(300).height(200))
            .id("list")
            .into();
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            Size::new(300.0, 200.0),
            page,
        );
        let list = ui.find(iced::widget::Id::new("list")).unwrap().bounds();
        let row = ui
            .find(iced::widget::Id::from("r0".to_owned()))
            .unwrap()
            .bounds();
        assert!(
            (list.x + list.width - (row.x + row.width) - ROOM).abs() < 0.5,
            "row {row:?} in {list:?}"
        );
    }

    #[test]
    fn the_rail_is_clear_and_the_scroller_lights_under_the_pointer() {
        let t = iced::Theme::Dark;
        let idle = style(
            &t,
            Status::Active {
                is_horizontal_scrollbar_disabled: true,
                is_vertical_scrollbar_disabled: false,
            },
        );
        assert_eq!(idle.vertical_rail.background, None);
        assert_eq!(
            idle.vertical_rail.scroller.background,
            theme::scroller(false).into()
        );
        let hot = style(
            &t,
            Status::Hovered {
                is_horizontal_scrollbar_hovered: false,
                is_vertical_scrollbar_hovered: true,
                is_horizontal_scrollbar_disabled: true,
                is_vertical_scrollbar_disabled: false,
            },
        );
        assert_eq!(
            hot.vertical_rail.scroller.background,
            theme::scroller(true).into()
        );
    }
}
