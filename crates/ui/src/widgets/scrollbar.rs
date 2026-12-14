use iced::advanced::renderer;
use iced::{Border, Color, Point, Rectangle, Size, border};

use crate::theme::{Look, color};

pub(crate) const WIDTH: f32 = 6.0;

pub(crate) fn track(size: Size) -> Rectangle {
    let w = WIDTH.min(size.width.max(0.0));
    Rectangle::new(Point::new(size.width - w, 0.0), Size::new(w, size.height))
}

#[allow(
    clippy::cast_precision_loss,
    reason = "line counts stay far below 2^24"
)]
fn thumb_height(rail_h: f32, total: usize, visible: usize, min_h: f32) -> f32 {
    let content = (total + visible.saturating_sub(1)).max(1) as f32;
    (rail_h * visible as f32 / content).clamp(min_h.min(rail_h), rail_h)
}

#[allow(
    clippy::cast_precision_loss,
    reason = "line counts stay far below 2^24"
)]
pub(crate) fn thumb(
    rail: Rectangle,
    total: usize,
    visible: usize,
    first: usize,
    min_h: f32,
) -> Option<Rectangle> {
    if visible == 0 || total <= visible || rail.height <= 0.0 {
        return None;
    }
    let h = thumb_height(rail.height, total, visible, min_h);
    let max_top = (total - 1) as f32;
    let share = (first as f32 / max_top).clamp(0.0, 1.0);
    let y = rail.y + (rail.height - h) * share;
    Some(Rectangle::new(
        Point::new(rail.x, y),
        Size::new(rail.width, h),
    ))
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "line counts stay far below 2^24; the share is clamped to 0..=1"
)]
pub(crate) fn top_for(
    rail: Rectangle,
    total: usize,
    visible: usize,
    (y, grab): (f32, f32),
    min_h: f32,
) -> usize {
    let travel = rail.height - thumb_height(rail.height, total, visible, min_h);
    if travel <= 0.0 || total == 0 {
        return 0;
    }
    let share = ((y - rail.y - grab) / travel).clamp(0.0, 1.0);
    (share * (total - 1) as f32).round() as usize
}

pub(crate) fn colors(l: Look, theme: &iced::Theme, hot: bool) -> (Color, Color) {
    let p = theme.extended_palette();
    let thumb = if hot {
        color(l.ink_muted())
    } else {
        p.background.strongest.color
    };
    (p.background.weak.color, thumb)
}

pub(crate) fn draw(
    l: Look,
    r: &mut iced::Renderer,
    theme: &iced::Theme,
    (rail, thumb): (Rectangle, Rectangle),
    hot: bool,
) {
    use iced::advanced::Renderer as _;
    let (rail_c, thumb_c) = colors(l, theme, hot);
    let quad = |bounds: Rectangle| renderer::Quad {
        bounds,
        border: Border {
            radius: border::radius(bounds.width.min(bounds.height) / 2.0),
            ..Border::default()
        },
        ..renderer::Quad::default()
    };
    r.fill_quad(quad(rail), rail_c);
    r.fill_quad(quad(thumb), thumb_c);
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAIL: Rectangle = Rectangle {
        x: 590.0,
        y: 0.0,
        width: WIDTH,
        height: 300.0,
    };

    #[test]
    fn the_rail_hugs_the_right_edge() {
        let t = track(Size::new(600.0, 300.0));
        assert_eq!((t.x, t.y, t.width, t.height), (594.0, 0.0, 6.0, 300.0));
        let thin = track(Size::new(4.0, 300.0));
        assert_eq!(
            (thin.x, thin.width),
            (0.0, 4.0),
            "never wider than the widget"
        );
    }

    #[test]
    fn the_thumb_is_the_visible_share_and_moves_with_the_first_line() {
        let top = thumb(RAIL, 100, 20, 0, 10.0).unwrap();
        assert_eq!((top.x, top.y, top.width), (590.0, 0.0, WIDTH));
        assert!((top.height - 300.0 * 20.0 / 119.0).abs() < 0.01);
        let end = thumb(RAIL, 100, 20, 99, 10.0).unwrap();
        assert!(
            (end.y + end.height - 300.0).abs() < 0.01,
            "the last line ends the rail"
        );
        let mid = thumb(RAIL, 100, 20, 50, 10.0).unwrap();
        assert!(top.y < mid.y && mid.y < end.y);
        let past = thumb(RAIL, 100, 20, 5000, 10.0).unwrap();
        assert_eq!(past, end, "clamped to the document");
    }

    #[test]
    fn a_short_document_or_no_room_has_no_thumb() {
        assert_eq!(thumb(RAIL, 20, 20, 0, 10.0), None);
        assert_eq!(thumb(RAIL, 5, 20, 0, 10.0), None);
        assert_eq!(thumb(RAIL, 100, 0, 0, 10.0), None);
        let flat = Rectangle {
            height: 0.0,
            ..RAIL
        };
        assert_eq!(thumb(flat, 100, 20, 0, 10.0), None);
    }

    #[test]
    fn a_long_document_keeps_a_thumb_as_tall_as_the_minimum() {
        let t = thumb(RAIL, 1_000_000, 20, 0, 18.0).unwrap();
        assert!((t.height - 18.0).abs() < f32::EPSILON);
        let tiny = Rectangle {
            height: 8.0,
            ..RAIL
        };
        assert!((thumb(tiny, 1_000, 20, 0, 18.0).unwrap().height - 8.0).abs() < f32::EPSILON);
    }

    #[test]
    fn dragging_to_a_thumb_position_gives_back_its_line() {
        for first in [0, 1, 37, 50, 99] {
            let t = thumb(RAIL, 100, 20, first, 10.0).unwrap();
            let grab = t.height / 2.0;
            assert_eq!(
                top_for(RAIL, 100, 20, (t.y + grab, grab), 10.0),
                first,
                "line {first}"
            );
        }
        assert_eq!(
            top_for(RAIL, 100, 20, (-50.0, 0.0), 10.0),
            0,
            "above the rail"
        );
        assert_eq!(
            top_for(RAIL, 100, 20, (900.0, 0.0), 10.0),
            99,
            "below the rail"
        );
        assert_eq!(top_for(RAIL, 0, 20, (10.0, 0.0), 10.0), 0);
        let flat = Rectangle {
            height: 0.0,
            ..RAIL
        };
        assert_eq!(top_for(flat, 100, 20, (10.0, 0.0), 10.0), 0);
    }

    #[test]
    fn the_thumb_is_brighter_while_hot_and_the_rail_is_the_same() {
        let theme = crate::theme::Look::DEFAULT.iced_theme();
        let (rail, idle) = colors(Look::DEFAULT, &theme, false);
        let (rail_hot, hot) = colors(Look::DEFAULT, &theme, true);
        assert_eq!(rail, rail_hot);
        assert_ne!(idle, hot);
        let accent = color(crate::theme::ACCENT);
        assert!(idle != accent && hot != accent, "neither is the accent");
    }
}
