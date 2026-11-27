use iced::Rectangle;

const EPS: f32 = 0.5;

pub(crate) fn inside(inner: Rectangle, outer: Rectangle) -> bool {
    inner.x >= outer.x - EPS
        && inner.y >= outer.y - EPS
        && inner.x + inner.width <= outer.x + outer.width + EPS
        && inner.y + inner.height <= outer.y + outer.height + EPS
}

pub(crate) fn disjoint(a: Rectangle, b: Rectangle) -> bool {
    let w = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let h = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    w <= EPS || h <= EPS
}

pub(crate) fn row_order(rows: &[Rectangle]) -> bool {
    rows.windows(2)
        .all(|w| w[0].y + w[0].height <= w[1].y + EPS)
}

pub(crate) fn first_overlap(rects: &[Rectangle]) -> Option<(usize, usize)> {
    (0..rects.len())
        .flat_map(|a| (a + 1..rects.len()).map(move |b| (a, b)))
        .find(|&(a, b)| !disjoint(rects[a], rects[b]))
}

pub(crate) fn uncut(b: Rectangle, natural: f32) -> bool {
    b.width + EPS >= natural
}

pub(crate) fn uncut_ui(l: crate::theme::Look, text: &str, b: Rectangle) -> bool {
    crate::testing::load_fonts();
    uncut(b, crate::views::repo::chrome::ui_width(text, l.ui))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rectangle {
        Rectangle::new(iced::Point::new(x, y), iced::Size::new(w, h))
    }

    #[test]
    fn a_rectangle_is_inside_its_pane_with_rounding_slack() {
        let pane = r(0.0, 0.0, 100.0, 50.0);
        assert!(inside(r(0.0, 0.0, 100.0, 50.0), pane));
        assert!(inside(r(10.0, 10.0, 20.0, 20.0), pane));
        assert!(inside(r(0.0, 0.0, 100.3, 50.0), pane), "rounding");
        assert!(!inside(r(90.0, 0.0, 20.0, 10.0), pane), "past the right");
        assert!(!inside(r(-2.0, 0.0, 10.0, 10.0), pane), "past the left");
        assert!(!inside(r(0.0, 45.0, 10.0, 10.0), pane), "past the bottom");
        assert!(!inside(r(0.0, -1.0, 10.0, 10.0), pane), "past the top");
    }

    #[test]
    fn touching_rectangles_are_disjoint_and_overlapping_ones_are_not() {
        let a = r(0.0, 0.0, 10.0, 10.0);
        assert!(disjoint(a, r(10.0, 0.0, 10.0, 10.0)), "side by side");
        assert!(disjoint(a, r(0.0, 10.0, 10.0, 10.0)), "one under");
        assert!(disjoint(a, r(30.0, 30.0, 5.0, 5.0)), "apart");
        assert!(!disjoint(a, r(5.0, 5.0, 10.0, 10.0)), "corner");
        assert!(!disjoint(a, r(2.0, 2.0, 3.0, 3.0)), "contained");
        assert!(!disjoint(r(2.0, 2.0, 3.0, 3.0), a), "symmetric");
    }

    #[test]
    fn a_box_narrower_than_its_text_is_cut() {
        assert!(uncut(r(0.0, 0.0, 40.0, 10.0), 40.3), "rounding");
        assert!(!uncut(r(0.0, 0.0, 30.0, 10.0), 40.0));
        crate::testing::load_fonts();
        let l = crate::theme::Look::DEFAULT;
        let w = crate::views::repo::chrome::ui_width("acceptEdits", l.ui);
        assert!(uncut_ui(l, "acceptEdits", r(0.0, 0.0, w, 10.0)));
        assert!(!uncut_ui(l, "acceptEdits", r(0.0, 0.0, w / 2.0, 10.0)));
    }

    #[test]
    fn rows_are_in_order_only_when_each_ends_above_the_next() {
        let rows = [r(0.0, 0.0, 50.0, 20.0), r(0.0, 20.0, 50.0, 20.0)];
        assert!(row_order(&rows));
        assert!(row_order(&rows[..1]), "one row");
        assert!(row_order(&[]), "no rows");
        let wrapped = [r(0.0, 0.0, 50.0, 30.0), r(0.0, 20.0, 50.0, 20.0)];
        assert!(!row_order(&wrapped), "the first spills over the second");
        let swapped = [rows[1], rows[0]];
        assert!(!row_order(&swapped), "wrong order");
    }

    #[test]
    fn the_first_overlap_names_the_pair() {
        let rects = [
            r(0.0, 0.0, 10.0, 10.0),
            r(20.0, 0.0, 10.0, 10.0),
            r(25.0, 5.0, 10.0, 10.0),
        ];
        assert_eq!(first_overlap(&rects), Some((1, 2)));
        assert_eq!(first_overlap(&rects[..2]), None);
    }
}
