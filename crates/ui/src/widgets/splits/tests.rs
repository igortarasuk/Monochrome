use super::*;
use iced::widget::text;
use iced_test::Simulator;
use mono_core::layout::splits::Splits as Tree2;

#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Resize(u32, f32, f32),
    Drop(Option<(u32, Edge)>),
}

fn shape(nested: bool) -> Shape {
    let leaf = |id| Box::new(Shape::Leaf(id));
    let second = if nested {
        Box::new(Shape::Split {
            id: 9,
            axis: Axis::Column,
            ratio: 0.5,
            first: leaf(1),
            second: leaf(2),
        })
    } else {
        leaf(1)
    };
    Shape::Split {
        id: 7,
        axis: Axis::Row,
        ratio: 0.5,
        first: leaf(0),
        second,
    }
}

fn view<'a>(nested: bool, dragging: bool) -> Element<'a, Msg> {
    let names: &[&str] = if nested {
        &["A", "B", "C"]
    } else {
        &["A", "B"]
    };
    let children = names.iter().map(|n| text(*n).into()).collect();
    let s = Splits::new(shape(nested), children, Msg::Resize);
    if dragging {
        s.on_drop(Msg::Drop).into()
    } else {
        s.into()
    }
}

fn sim(el: Element<'_, Msg>) -> Simulator<'_, Msg> {
    Simulator::with_size(crate::testing::settings(), Size::new(600.0, 300.0), el)
}

const PRESS: Event = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
const RELEASE: Event = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

fn moved(x: f32, y: f32) -> Event {
    Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(x, y),
    })
}

#[test]
fn leaves_and_dividers_follow_the_ratios() {
    let area = Rectangle::new(Point::ORIGIN, Size::new(605.0, 305.0));
    let (leaves, dividers) = arrange(&shape(true), area, None);
    assert_eq!(leaves.len(), 3);
    assert_eq!(
        leaves[0],
        (0, Rectangle::new(Point::ORIGIN, Size::new(300.0, 305.0)))
    );
    assert_eq!(
        dividers[0].rect,
        Rectangle::new(Point::new(300.0, 0.0), Size::new(5.0, 305.0))
    );
    assert_eq!(
        leaves[1].1,
        Rectangle::new(Point::new(305.0, 0.0), Size::new(300.0, 150.0))
    );
    assert_eq!(
        leaves[2].1,
        Rectangle::new(Point::new(305.0, 155.0), Size::new(300.0, 150.0))
    );
    assert_eq!((dividers[1].split, dividers[1].axis), (9, Axis::Column));
    let (leaves, _) = arrange(&shape(false), area, Some((7, 0.2)));
    assert!((leaves[0].1.width - 120.0).abs() < f32::EPSILON);
    let (tiny, _) = arrange(
        &shape(false),
        Rectangle::new(Point::ORIGIN, Size::new(3.0, 3.0)),
        None,
    );
    assert!(tiny.iter().all(|(_, r)| r.width >= 0.0));
}

#[test]
fn the_shape_of_a_tree_keeps_its_ids_and_ratios() {
    let mut t: Tree2<&str> = Tree2::default();
    t.open("a");
    t.split(Axis::Column);
    let Shape::Split {
        axis,
        ratio,
        first,
        second,
        ..
    } = Shape::of(t.root())
    else {
        panic!("a split")
    };
    assert_eq!((axis, ratio), (Axis::Column, 0.5));
    assert_eq!((*first, *second), (Shape::Leaf(0), Shape::Leaf(1)));
}

#[test]
fn edges_are_the_outer_quarter_nearest_the_cursor() {
    let r = Rectangle::new(Point::new(100.0, 100.0), Size::new(200.0, 100.0));
    let cases = [
        (Point::new(110.0, 150.0), Some(Edge::Left)),
        (Point::new(290.0, 150.0), Some(Edge::Right)),
        (Point::new(200.0, 105.0), Some(Edge::Top)),
        (Point::new(200.0, 195.0), Some(Edge::Bottom)),
        (Point::new(105.0, 102.0), Some(Edge::Top)),
        (Point::new(200.0, 150.0), None),
        (Point::new(10.0, 10.0), None),
    ];
    for (p, want) in cases {
        assert_eq!(edge_at(r, p), want, "{p:?}");
    }
    assert!((edge_rect(r, Edge::Left).width - 100.0).abs() < f32::EPSILON);
    assert!((edge_rect(r, Edge::Right).x - 200.0).abs() < f32::EPSILON);
    assert!((edge_rect(r, Edge::Top).height - 50.0).abs() < f32::EPSILON);
    assert!((edge_rect(r, Edge::Bottom).y - 150.0).abs() < f32::EPSILON);
}

#[test]
fn a_divider_drag_reports_once_on_release() {
    let mut ui = sim(view(false, false));
    ui.point_at(Point::new(299.0, 100.0));
    ui.simulate([PRESS]);
    ui.simulate([moved(350.0, 100.0), moved(400.0, 100.0)]);
    ui.point_at(Point::new(400.0, 100.0));
    ui.simulate([RELEASE]);
    ui.point_at(Point::new(50.0, 50.0));
    ui.simulate([PRESS, RELEASE]);
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert_eq!(msgs.len(), 1, "{msgs:?}");
    let Msg::Resize(id, first, total) = msgs[0] else {
        panic!("{msgs:?}")
    };
    assert_eq!(id, 7);
    assert!((total - 595.0).abs() < 0.5);
    assert!((first - 400.0).abs() < 0.5, "{first}");
}

#[test]
fn a_divider_cannot_squeeze_a_pane_below_its_minimum() {
    let mut ui = sim(view(false, false));
    ui.point_at(Point::new(299.0, 100.0));
    ui.simulate([PRESS, moved(1.0, 100.0), RELEASE]);
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(msgs[..], [Msg::Resize(7, first, _)] if (first - MIN_PANE).abs() < 0.5),
        "{msgs:?}"
    );
}

#[test]
fn a_dragged_tab_drops_on_the_edge_under_the_cursor() {
    let mut ui = sim(view(true, true));
    ui.point_at(Point::new(50.0, 10.0));
    ui.simulate([PRESS]);
    ui.simulate([moved(590.0, 220.0)]);
    ui.point_at(Point::new(590.0, 220.0));
    ui.simulate([RELEASE]);
    ui.point_at(Point::new(50.0, 10.0));
    ui.simulate([PRESS, moved(52.0, 10.0), RELEASE]);
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert_eq!(msgs, [Msg::Drop(Some((2, Edge::Right))), Msg::Drop(None)]);
}

#[test]
fn a_rebuilt_view_keeps_its_children_state() {
    let first = view(true, false);
    let mut tree = iced::advanced::widget::Tree::new(&first);
    assert_eq!(tree.children.len(), 3);
    let fewer = view(false, false);
    tree.diff(&fewer);
    assert_eq!(tree.children.len(), 2, "one child per leaf after the diff");
}

#[test]
fn the_view_draws_and_names_its_cursor() {
    let mut ui = sim(view(true, true));
    ui.point_at(Point::new(50.0, 10.0));
    ui.simulate([PRESS, moved(10.0, 150.0)]);
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok(), "with a drop zone");
    assert!(ui.find("B").is_ok(), "children are found through the view");
    let mut drag = sim(view(false, false));
    drag.point_at(Point::new(299.0, 100.0));
    drag.simulate([PRESS, moved(320.0, 100.0)]);
    assert!(
        drag.snapshot(&iced::Theme::Dark).is_ok(),
        "while a divider is dragged"
    );
}

#[test]
fn the_dividers_take_the_looks_hairline() {
    let s: Splits<'_, Msg> = Splits::new(Shape::Leaf(0), vec![text("a").into()], Msg::Resize);
    assert_eq!(s.line, crate::theme::BORDER, "the default");
    let black = Look {
        theme: mono_core::settings::Theme::Black,
        ..Look::DEFAULT
    };
    assert_eq!(s.look(black).line, crate::theme::BORDER_BLACK);
}
