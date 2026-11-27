use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, mouse_area, row, space, svg};
use iced::window::Direction;
use iced::{Element, Length, mouse};

use super::Message;
use crate::icons::ui::{self, Ui};
use crate::keymap::Action;
use crate::kit::button::icon_button;
use crate::kit::chip::chip;
use crate::layout::Pane;
use crate::theme::{self, Look, color};

const APP_ICON: &[u8] = include_bytes!("../../assets/app/monochrome.svg");

const BUTTON_W: f32 = 44.0;

pub(super) const EDGE: f32 = 5.0;

pub(super) fn height(l: Look) -> f32 {
    l.header()
}

fn window_button<'a>(l: Look, icon: Ui, msg: Message, danger: bool) -> Element<'a, Message> {
    let h = height(l);
    button(
        container(ui::view(icon, ui::size(l) - 2.0))
            .center_x(BUTTON_W)
            .center_y(h),
    )
    .padding(0)
    .on_press(msg)
    .style(move |_, status| {
        let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = match (hot, danger) {
            (true, true) => Some(color(theme::REMOVED).into()),
            (true, false) => Some(color(l.raised()).into()),
            (false, _) => None,
        };
        button::Style {
            background: fill,
            ..button::Style::default()
        }
    })
    .into()
}

pub(super) fn rail_toggle_id() -> iced::widget::Id {
    iced::widget::Id::new("rail-toggle")
}

#[cfg(test)]
pub(super) fn chip_id() -> iced::widget::Id {
    iced::widget::Id::new(CHIP_ID)
}

const CHIP_ID: &str = "branch-chip";

const UNDER_CHIP: f32 = 4.0;

fn strong() -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Semibold,
        ..theme::ui_font()
    }
}

pub(super) fn chip_anchor(l: Look, project: &str) -> iced::Point {
    let gap = theme::MAX_PAD;
    let name = crate::views::repo::chrome::width_in(project, l.ui, strong());
    let x = l.row_h() / 2.0 + ui::size(l) + 2.0 + gap + l.ctrl() + gap / 2.0 + name + gap;
    iced::Point::new(x, f32::midpoint(height(l), l.chip()) + UNDER_CHIP)
}

pub(super) struct Bar {
    pub(super) title: String,
    pub(super) project: Option<String>,
    pub(super) branch: Option<String>,
    pub(super) rail_open: bool,
    pub(super) bell: (usize, bool),
}

pub(super) fn view<'a>(l: Look, bar: Bar) -> Element<'a, Message> {
    let h = height(l);
    let gap = theme::MAX_PAD;
    let label = l
        .text(bar.title)
        .size(l.meta())
        .wrapping(Wrapping::None)
        .color(color(theme::TEXT_FAINT));
    let drag = mouse_area(container(label).center_x(Length::Fill).center_y(h))
        .on_press(Message::WindowDrag)
        .on_double_click(Message::WindowMaximize);
    let icon = svg(svg::Handle::from_memory(APP_ICON))
        .width(ui::size(l) + 2.0)
        .height(ui::size(l) + 2.0);
    let toggle = container(icon_button(
        l,
        Ui::SidebarSimple,
        bar.rail_open,
        Message::Run(Action::TogglePane(Pane::Rail)),
    ))
    .id(rail_toggle_id());
    let mut line = row![
        space().width(l.row_h() / 2.0),
        icon,
        space().width(gap),
        toggle,
    ]
    .align_y(Vertical::Center)
    .height(h);
    if let Some(name) = bar.project {
        line = line.push(space().width(gap / 2.0)).push(
            l.text(name)
                .font(strong())
                .wrapping(Wrapping::None)
                .color(color(theme::TEXT_STRONG)),
        );
    }
    if let Some(branch) = bar.branch {
        line = line.push(space().width(gap)).push(
            container(chip(
                l,
                Some(Ui::GitBranch),
                branch,
                true,
                Message::Run(Action::Branches),
            ))
            .id(CHIP_ID),
        );
    }
    let line = line.push(drag).extend([
        bell(l, bar.bell),
        icon_button(l, Ui::Gear, false, Message::Run(Action::OpenSettings)),
        space().width(gap).into(),
        window_button(l, Ui::Minus, Message::WindowMinimize, false),
        window_button(l, Ui::Square, Message::WindowMaximize, false),
        window_button(l, Ui::X, Message::CloseRequested, true),
    ]);
    container(line)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(crate::glass::fill(l, l.surface(), crate::glass::PANE).into()),
            ..Default::default()
        })
        .into()
}

fn bell<'a>(l: Look, (unread, open): (usize, bool)) -> Element<'a, Message> {
    let press = Message::Alert(super::alerts::AlertMsg::Bell);
    let button = icon_button(l, Ui::Bell, open, press);
    if unread == 0 {
        return button;
    }
    row![
        button,
        l.text(unread.to_string())
            .size(l.meta())
            .color(color(theme::ACCENT))
            .wrapping(Wrapping::None),
    ]
    .spacing(2)
    .align_y(Vertical::Center)
    .into()
}

fn grip<'a>(d: Direction, w: Length, h: Length) -> Element<'a, Message> {
    let cursor = match d {
        Direction::North | Direction::South => mouse::Interaction::ResizingVertically,
        Direction::East | Direction::West => mouse::Interaction::ResizingHorizontally,
        Direction::NorthWest | Direction::SouthEast => mouse::Interaction::ResizingDiagonallyDown,
        Direction::NorthEast | Direction::SouthWest => mouse::Interaction::ResizingDiagonallyUp,
    };
    mouse_area(space().width(w).height(h))
        .on_press(Message::WindowResize(d))
        .interaction(cursor)
        .into()
}

pub(super) fn edges<'a>() -> Element<'a, Message> {
    let (f, e) = (Length::Fill, Length::Fixed(EDGE));
    column![
        row![
            grip(Direction::NorthWest, e, e),
            grip(Direction::North, f, e),
            grip(Direction::NorthEast, e, e)
        ],
        row![
            grip(Direction::West, e, f),
            space().width(f).height(f),
            grip(Direction::East, e, f)
        ]
        .height(f),
        row![
            grip(Direction::SouthWest, e, e),
            grip(Direction::South, f, e),
            grip(Direction::SouthEast, e, e)
        ],
    ]
    .into()
}

#[cfg(test)]
mod tests {
    use iced::{Point, Size};
    use iced_test::Simulator;

    use super::*;
    use crate::testing::{ph, settings};

    fn bar_of(project: Option<&str>, branch: Option<&str>) -> Simulator<'static, Message> {
        let bar = Bar {
            title: "acme — Monochrome".into(),
            project: project.map(str::to_owned),
            branch: branch.map(str::to_owned),
            rail_open: true,
            bell: (0, false),
        };
        Simulator::with_size(settings(), Size::new(800.0, 60.0), view(Look::DEFAULT, bar))
    }

    fn bar() -> Simulator<'static, Message> {
        bar_of(Some("acme"), Some("feat/x"))
    }

    fn press(text: &str) -> Vec<String> {
        let mut ui = bar();
        let _ = ui.click(text).unwrap();
        ui.into_messages().map(|m| format!("{m:?}")).collect()
    }

    #[test]
    fn the_popover_anchor_is_four_pixels_under_the_chip_at_its_left_edge() {
        for (look, name) in [
            (Look::DEFAULT, "acme"),
            (
                Look {
                    ui: 16.0,
                    mono: 17.0,
                    ..Look::DEFAULT
                },
                "a-much-longer-project",
            ),
        ] {
            let bar = Bar {
                title: String::new(),
                project: Some(name.to_owned()),
                branch: Some("main".into()),
                rail_open: false,
                bell: (0, false),
            };
            let mut ui = Simulator::with_size(settings(), Size::new(1200.0, 60.0), view(look, bar));
            let chip = ui.find(chip_id()).unwrap().bounds();
            let at = chip_anchor(look, name);
            assert!((at.x - chip.x).abs() < 1.0, "{name}: {at:?} {chip:?}");
            let under = chip.y + chip.height + UNDER_CHIP;
            assert!((at.y - under).abs() < 0.5, "{name}: {at:?} {chip:?}");
        }
    }

    #[test]
    fn the_bar_orders_toggle_project_chip_title_bell_and_gear_in_one_line() {
        let mut ui = bar();
        let order = [
            ph(Ui::SidebarSimple),
            "acme".to_owned(),
            ph(Ui::GitBranch),
            "feat/x".to_owned(),
            ph(Ui::CaretDown),
            "acme — Monochrome".to_owned(),
            ph(Ui::Bell),
            ph(Ui::Gear),
            ph(Ui::Minus),
        ];
        let boxes: Vec<_> = order
            .iter()
            .map(|t| ui.find(t.as_str()).unwrap().bounds())
            .collect();
        let h = height(Look::DEFAULT);
        for (pair, names) in boxes.windows(2).zip(order.windows(2)) {
            assert!(
                pair[0].x + pair[0].width <= pair[1].x,
                "{names:?}: {pair:?}"
            );
        }
        for (b, t) in boxes.iter().zip(&order) {
            let mid = b.y + b.height / 2.0;
            assert!((mid - h / 2.0).abs() < 1.5, "{t:?} centred: {b:?}");
        }
        let title = boxes[5];
        assert!(title.height < 17.0, "the title is meta size: {title:?}");
    }

    #[test]
    fn the_toggle_chip_and_gear_run_their_actions_and_the_bell_waits() {
        assert_eq!(press(&ph(Ui::SidebarSimple)), ["Run(TogglePane(Rail))"]);
        assert_eq!(press("feat/x"), ["Run(Branches)"]);
        assert_eq!(press(&ph(Ui::GitBranch)), ["Run(Branches)"]);
        assert_eq!(press(&ph(Ui::Gear)), ["Run(OpenSettings)"]);
        assert_eq!(
            press(&ph(Ui::Bell)),
            ["Alert(Bell)"],
            "the bell opens its list"
        );
        assert!(press("acme").is_empty(), "the name is a label");
    }

    #[test]
    fn the_bell_counts_unread_notifications_beside_it() {
        let shown = |bell| {
            let bar = Bar {
                title: String::new(),
                project: None,
                branch: None,
                rail_open: false,
                bell,
            };
            let mut ui =
                Simulator::with_size(settings(), Size::new(800.0, 60.0), view(Look::DEFAULT, bar));
            ui.find("3").is_ok()
        };
        assert!(shown((3, false)));
        assert!(!shown((0, false)), "no count at zero");
    }

    #[test]
    fn without_a_project_the_bar_has_no_name_and_no_chip() {
        let mut ui = bar_of(None, None);
        assert!(ui.find("acme").is_err());
        assert!(ui.find(ph(Ui::GitBranch).as_str()).is_err());
        for g in [Ui::SidebarSimple, Ui::Bell, Ui::Gear] {
            assert!(ui.find(ph(g).as_str()).is_ok(), "{g:?} stays");
        }
        let mut opening = bar_of(Some("acme"), None);
        assert!(opening.find("acme").is_ok() && opening.find(ph(Ui::GitBranch).as_str()).is_err());
    }

    #[test]
    fn the_bar_drags_and_its_buttons_send_their_messages() {
        assert!((height(Look::DEFAULT) - 36.0).abs() < f32::EPSILON);
        let mut ui = bar();
        let _ = ui.click("acme — Monochrome").unwrap();
        for g in [Ui::Minus, Ui::Square, Ui::X] {
            let _ = ui.click(ph(g).as_str()).unwrap();
        }
        let got: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        let want = [
            "WindowDrag",
            "WindowMinimize",
            "WindowMaximize",
            "CloseRequested",
        ];
        for w in want {
            assert!(got.iter().any(|g| g == w), "{w} in {got:?}");
        }
    }

    #[test]
    fn edges_resize_and_the_middle_lets_presses_through() {
        let size = Size::new(400.0, 300.0);
        let press = |at: Point| {
            let mut ui = Simulator::with_size(settings(), size, edges());
            ui.point_at(at);
            let _ = ui.simulate(iced_test::simulator::click());
            ui.into_messages()
                .map(|m| format!("{m:?}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(press(Point::new(1.0, 150.0)), ["WindowResize(West)"]);
        assert_eq!(press(Point::new(399.0, 299.0)), ["WindowResize(SouthEast)"]);
        assert_eq!(press(Point::new(200.0, 1.0)), ["WindowResize(North)"]);
        assert_eq!(press(Point::new(399.0, 0.0)), ["WindowResize(NorthEast)"]);
        assert!(press(Point::new(200.0, 150.0)).is_empty());
    }
}
