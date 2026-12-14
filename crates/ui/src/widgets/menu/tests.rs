use super::*;

type It = Item<&'static str, &'static str>;

const L: Look = Look::DEFAULT;

fn items() -> Vec<It> {
    vec![
        Item::act("Pin", "pin"),
        Item::Sep,
        Item::sub(
            "Move to",
            vec![
                Item::act("Zabbix", "zabbix").checked(true),
                Item::act("Nothing", "nothing").disabled("none"),
                Item::act("Teleport", "teleport"),
            ],
        ),
        Item::keyed("swatches", 30.0, vec!["red", "green", "blue"]),
        Item::act("Delete", "delete").danger(),
    ]
}

fn run(nav: &mut Nav, keys: &[Key]) -> Vec<Outcome<&'static str>> {
    let rows = items();
    keys.iter().map(|k| nav.key(*k, &rows)).collect()
}

#[test]
fn down_and_up_skip_separators_disabled_rows_and_plain_custom_rows_and_wrap() {
    let mut rows = items();
    rows.insert(4, Item::custom("field", 20.0));
    let mut nav = Nav::default();
    let walk = |keys: &[Key], nav: &mut Nav| {
        for k in keys {
            nav.key(*k, &rows);
        }
        nav.path().to_vec()
    };
    assert_eq!(walk(&[Key::Down], &mut nav), [0]);
    assert_eq!(
        walk(&[Key::Down], &mut nav),
        [2],
        "the separator is skipped"
    );
    assert_eq!(walk(&[Key::Down], &mut nav), [3], "a keyed row is a stop");
    assert_eq!(walk(&[Key::Down], &mut nav), [5], "a field row is not");
    assert_eq!(walk(&[Key::Down], &mut nav), [0], "wraps to the top");
    assert_eq!(walk(&[Key::Up], &mut nav), [5], "and to the bottom");
    let mut fresh = Nav::default();
    assert_eq!(
        walk(&[Key::Up], &mut fresh),
        [5],
        "Up from nothing starts at the end"
    );
}

#[test]
fn left_and_right_move_between_the_cells_of_a_keyed_row_and_enter_presses_one() {
    let rows = items();
    let mut nav = Nav::default();
    run(&mut nav, &[Key::Down, Key::Down, Key::Down]);
    assert_eq!(nav.path(), [3]);
    assert_eq!(nav.focus(&[3]), Some(0));
    assert_eq!(nav.focus(&[2]), None);
    assert_eq!(nav.key(Key::Enter, &rows), Outcome::Act("red"));
    nav.key(Key::Right, &rows);
    nav.key(Key::Right, &rows);
    assert_eq!(nav.focus(&[3]), Some(2));
    nav.key(Key::Right, &rows);
    assert_eq!(nav.focus(&[3]), Some(2), "stops at the last cell");
    assert_eq!(nav.key(Key::Enter, &rows), Outcome::Act("blue"));
    nav.key(Key::Left, &rows);
    assert_eq!(nav.key(Key::Enter, &rows), Outcome::Act("green"));
    nav.key(Key::Left, &rows);
    nav.key(Key::Left, &rows);
    assert_eq!(
        nav.path(),
        [3],
        "Left at the first cell of the first level stays"
    );
    nav.key(Key::Right, &rows);
    nav.key(Key::Down, &rows);
    nav.key(Key::Up, &rows);
    assert_eq!(nav.focus(&[3]), Some(0));
    nav.key(Key::Right, &rows);
    nav.hover(&[3]);
    assert_eq!(
        nav.focus(&[3]),
        Some(1),
        "hovering the same row keeps the cell"
    );
    nav.hover(&[0]);
    nav.hover(&[3]);
    assert_eq!(nav.focus(&[3]), Some(0));
}

#[test]
fn left_leaves_a_submenu_from_a_keyed_row_at_its_first_cell() {
    let rows: Vec<It> = vec![Item::sub(
        "S",
        vec![
            Item::keyed("cells", 20.0, vec!["a", "b"]),
            Item::act("x", "x"),
        ],
    )];
    let mut nav = Nav::default();
    nav.key(Key::Down, &rows);
    nav.key(Key::Right, &rows);
    assert_eq!(nav.path(), [0, 0]);
    nav.key(Key::Right, &rows);
    assert_eq!(nav.key(Key::Enter, &rows), Outcome::Act("b"));
    nav.key(Key::Left, &rows);
    assert_eq!(nav.path(), [0, 0], "Left moved the cell first");
    nav.key(Key::Left, &rows);
    assert_eq!(nav.path(), [0], "then closed the level");
}

#[test]
fn right_and_enter_open_a_submenu_left_and_esc_close_a_level() {
    let mut nav = Nav::default();
    run(&mut nav, &[Key::Down, Key::Down]);
    assert_eq!(run(&mut nav, &[Key::Right]), [Outcome::Stay]);
    assert_eq!(nav.path(), [2, 0]);
    run(&mut nav, &[Key::Down]);
    assert_eq!(nav.path(), [2, 2], "the disabled row is skipped");
    assert_eq!(run(&mut nav, &[Key::Left]), [Outcome::Stay]);
    assert_eq!(nav.path(), [2]);
    assert_eq!(run(&mut nav, &[Key::Enter]), [Outcome::Stay]);
    assert_eq!(nav.path(), [2, 0], "Enter opens it too");
    assert_eq!(run(&mut nav, &[Key::Esc]), [Outcome::Stay]);
    assert_eq!(nav.path(), [2], "Esc closes the level");
    assert_eq!(run(&mut nav, &[Key::Left]), [Outcome::Stay]);
    assert_eq!(nav.path(), [2], "Left at the first level does nothing");
    assert_eq!(run(&mut nav, &[Key::Esc]), [Outcome::Close]);
}

#[test]
fn enter_activates_an_enabled_row_and_nothing_else() {
    let mut nav = Nav::default();
    assert_eq!(
        run(&mut nav, &[Key::Enter, Key::Right]),
        [Outcome::Stay, Outcome::Stay]
    );
    run(&mut nav, &[Key::Down]);
    assert_eq!(run(&mut nav, &[Key::Right]), [Outcome::Stay]);
    assert_eq!(nav.path(), [0], "Right on a plain row stays");
    assert_eq!(run(&mut nav, &[Key::Enter]), [Outcome::Act("pin")]);
    let rows: Vec<It> = vec![Item::sub("S", vec![Item::act("x", "x").disabled("no")])];
    let mut nav = Nav::default();
    nav.key(Key::Down, &rows);
    nav.key(Key::Right, &rows);
    assert_eq!(nav.path(), [0]);
    assert_eq!(Nav::default().key(Key::Esc, &rows), Outcome::Close);
}

#[test]
fn hover_and_open_set_the_cursor() {
    let rows = items();
    let mut nav = Nav::default();
    nav.hover(&[2]);
    assert_eq!(nav.path(), [2]);
    nav.open(&[2], &rows);
    assert_eq!(nav.path(), [2, 0]);
    nav.hover(&[0]);
    assert_eq!(nav.path(), [0], "another row closes the submenu");
    let mut empty = Nav::default();
    empty.open(&[0], &rows);
    assert_eq!(empty.path(), [0], "a plain row has nothing to open");
}

#[test]
fn levels_stay_inside_the_window_and_submenus_flip_left_when_cramped() {
    let rows = items();
    let window = Size::new(800.0, 600.0);
    let h = 22.0;
    let inner = h + SEP_H + h + 30.0 + h + 2.0 * PAD;
    let p = panels(
        &rows,
        &[],
        Placement::At(Point::new(100.0, 50.0)),
        window,
        h,
        width(13.0),
    );
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].origin, Point::new(100.0, 50.0));
    assert!(
        (p[0].size.height - inner).abs() < 0.01
            && (p[0].size.width - width(13.0)).abs() < f32::EPSILON
    );
    let p = panels(
        &rows,
        &[],
        Placement::At(Point::new(790.0, 595.0)),
        window,
        h,
        width(13.0),
    );
    assert_eq!(p[0].origin, Point::new(800.0 - width(13.0), 600.0 - inner));
    let p = panels(
        &rows,
        &[],
        Placement::At(Point::new(-5.0, -5.0)),
        window,
        h,
        width(13.0),
    );
    assert_eq!(p[0].origin, Point::new(0.0, 0.0));
    let p = panels(
        &rows,
        &[2, 0],
        Placement::At(Point::new(100.0, 50.0)),
        window,
        h,
        width(13.0),
    );
    assert_eq!(p.len(), 2);
    assert_eq!(p[1].prefix, [2]);
    assert_eq!(
        p[1].origin,
        Point::new(100.0 + width(13.0), 50.0 + PAD + h + SEP_H),
        "top edges line up"
    );
    let p = panels(
        &rows,
        &[2, 0],
        Placement::At(Point::new(600.0, 50.0)),
        window,
        h,
        width(13.0),
    );
    assert!(
        (p[1].origin.x - (800.0 - width(13.0) - width(13.0))).abs() < f32::EPSILON,
        "the parent was moved in first"
    );
    let p = panels(
        &rows,
        &[2, 0],
        Placement::At(Point::new(9.0, 9.0)),
        Size::new(100.0, 100.0),
        h,
        width(13.0),
    );
    assert!(p.iter().all(|q| q.origin.x >= 0.0 && q.origin.y >= 0.0));
    assert_eq!(
        panels(
            &rows,
            &[0, 0],
            Placement::At(Point::ORIGIN),
            window,
            h,
            width(13.0)
        )
        .len(),
        1
    );
    assert_eq!(
        panels(
            &rows,
            &[9, 0],
            Placement::At(Point::ORIGIN),
            window,
            h,
            width(13.0)
        )
        .len(),
        1
    );
}

#[test]
fn a_bottom_right_placement_hugs_the_corner() {
    let rows: Vec<It> = vec![Item::act("A", "a"), Item::act("B", "b")];
    let window = Size::new(900.0, 400.0);
    let p = panels(
        &rows,
        &[],
        Placement::BottomRight {
            right: 8.0,
            bottom: 24.0,
        },
        window,
        22.0,
        width(13.0),
    );
    assert_eq!(
        p[0].origin,
        Point::new(900.0 - 8.0 - width(13.0), 400.0 - 24.0 - 52.0)
    );
}

#[test]
fn item_builders_change_only_the_rows_they_mean() {
    let sep: It = Item::Sep;
    assert_eq!(sep.clone().danger().disabled("x").checked(true), sep);
    let a = Item::<&str, ()>::act("A", "a").checked(true).danger();
    assert!(matches!(
        a,
        Item::Act {
            checked: true,
            danger: true,
            enabled: true,
            ..
        }
    ));
    let d = Item::<&str, ()>::act("A", "a").disabled("why");
    assert!(matches!(&d, Item::Act { enabled: false, hint: Some(h), .. } if h == "why"));
    assert!(!d.selectable() && !Item::<&str, ()>::Sep.selectable());
}

#[test]
fn a_row_with_a_glyph_draws_it_before_its_label() {
    let sep: It = Item::Sep;
    assert_eq!(sep.clone().icon(Ui::Cpu), sep, "only an action row has one");
    let a = Item::<&str, &str>::act("Opus", "opus").icon(Ui::Cpu);
    assert!(matches!(
        &a,
        Item::Act {
            icon: Some(Ui::Cpu),
            ..
        }
    ));
    assert!(matches!(
        Item::<&str, ()>::act("A", "a"),
        Item::Act { icon: None, .. }
    ));
    let rows = vec![a, Item::act("Plain", "plain")];
    let mut ui = sim(drawn(&rows, &Nav::default()));
    let glyph = crate::testing::ph(Ui::Cpu);
    let g = ui.find(glyph.as_str()).unwrap().bounds();
    let label = ui.find("Opus").unwrap().bounds();
    let plain = ui.find("Plain").unwrap().bounds();
    assert!(g.x + g.width <= label.x, "the glyph leads the label");
    assert!((g.center_y() - label.center_y()).abs() < 1.0, "on its line");
    assert!(
        plain.x < label.x,
        "a row without one keeps its label in place"
    );
    ui.click("Opus").unwrap();
    assert!(ui.into_messages().any(|m| matches!(m, Msg::Act("opus"))));
}

#[test]
#[allow(clippy::float_cmp, reason = "no glyph is an exact zero")]
fn a_glyph_takes_its_room_from_the_hint() {
    let why = "the project does not allow it: Settings, Agents, Allow Bypass";
    assert_eq!(icon_lead(L, None), 0.0);
    let glyph_w = icon_lead(L, Some(Ui::Cpu));
    assert!(glyph_w > 0.0);
    let plain = fit_hint_after(L, "Bypass", why, 0.0);
    let cut = fit_hint_after(L, "Bypass", why, glyph_w);
    assert_eq!(plain, fit_hint(L, "Bypass", why));
    assert!(mono_w(L, &cut) <= hint_room(L, "Bypass") - glyph_w, "{cut}");
    assert!(
        cut.chars().count() < plain.chars().count(),
        "{cut} / {plain}"
    );
}

fn drawn<'a>(rows: &[It], nav: &Nav) -> Element<'a, Msg<&'static str>> {
    view(
        L,
        rows.to_vec(),
        nav.clone(),
        Placement::At(Point::new(20.0, 20.0)),
        |slot, focus| iced::widget::text(format!("{slot} {focus:?}")).into(),
    )
}

fn sim<'a>(el: Element<'a, Msg<&'static str>>) -> iced_test::Simulator<'a, Msg<&'static str>> {
    iced_test::Simulator::with_size(crate::testing::settings(), Size::new(800.0, 600.0), el)
}

#[test]
fn rows_send_their_action_and_a_disabled_row_sends_nothing() {
    let rows = items();
    let nav = Nav::default();
    for (label, want) in [("Pin", "pin"), ("Delete", "delete")] {
        let mut ui = sim(drawn(&rows, &nav));
        ui.click(label).unwrap();
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Msg::Act(a), ..] if *a == want),
            "{label}: {msgs:?}"
        );
    }
    let mut ui = sim(drawn(&rows, &nav));
    assert!(ui.find("swatches None").is_ok(), "the custom row is drawn");
    ui.click("Move to").unwrap();
    let msgs: Vec<_> = ui.into_messages().collect();
    assert!(
        msgs.iter().any(|m| matches!(m, Msg::Open(p) if p == &[2])),
        "{msgs:?}"
    );
}

#[test]
fn an_open_submenu_shows_its_rows_with_the_current_one_marked() {
    let rows = items();
    let mut nav = Nav::default();
    nav.open(&[2], &rows);
    let mut ui = sim(drawn(&rows, &nav));
    for label in ["Zabbix", "Teleport", "Nothing", "none"] {
        assert!(ui.find(label).is_ok(), "{label}");
    }
    ui.click("Nothing").unwrap();
    assert!(
        !ui.into_messages().any(|m| matches!(m, Msg::Act(_))),
        "a disabled row is not pressable"
    );
    let mut ui = sim(drawn(&rows, &nav));
    ui.click("Teleport").unwrap();
    assert!(
        ui.into_messages()
            .any(|m| matches!(m, Msg::Act("teleport")))
    );
}

#[test]
fn a_press_outside_every_level_dismisses_and_hover_reports_the_path() {
    let rows = items();
    let nav = Nav::default();
    let mut ui = sim(drawn(&rows, &nav));
    ui.point_at(Point::new(700.0, 500.0));
    ui.simulate(iced_test::simulator::click());
    assert!(ui.into_messages().any(|m| matches!(m, Msg::Dismiss)));
    let mut ui = sim(drawn(&rows, &nav));
    ui.point_at(Point::new(20.0 + 40.0, 20.0 + PAD + 5.0));
    ui.simulate([iced::Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(60.0, 29.0),
    })]);
    assert!(
        ui.into_messages()
            .any(|m| matches!(m, Msg::Hover(p) if p == [0]))
    );
    let mut ui = sim(drawn(&rows, &nav));
    ui.point_at(Point::new(30.0, 20.0 + 2.0));
    ui.simulate(iced_test::simulator::click());
    assert_eq!(ui.into_messages().count(), 0);
}

#[derive(Clone, Debug, PartialEq)]
enum Pressed {
    Right(Point),
    Left(Point),
    Inner,
}

#[test]
fn a_trigger_reports_where_it_was_pressed_unless_the_content_took_it() {
    fn at(t: Trigger<'_, Pressed>) -> iced_test::Simulator<'_, Pressed> {
        iced_test::Simulator::with_size(
            crate::testing::settings(),
            Size::new(300.0, 100.0),
            Element::from(t),
        )
    }
    let body = || container(iced::widget::text("row")).width(300).height(40);
    let mut ui = at(Trigger::new(body(), Pressed::Right));
    ui.point_at(Point::new(120.0, 10.0));
    ui.simulate([iced::Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Right,
    ))]);
    assert_eq!(
        ui.into_messages().collect::<Vec<_>>(),
        [Pressed::Right(Point::new(120.0, 10.0))]
    );
    let mut ui = at(Trigger::new(body(), Pressed::Right));
    ui.point_at(Point::new(120.0, 10.0));
    ui.simulate(iced_test::simulator::click());
    assert_eq!(ui.into_messages().count(), 0);
    let mut ui = at(Trigger::on_left(body(), Pressed::Left));
    ui.point_at(Point::new(7.0, 9.0));
    ui.simulate(iced_test::simulator::click());
    assert_eq!(
        ui.into_messages().collect::<Vec<_>>(),
        [Pressed::Left(Point::new(7.0, 9.0))]
    );
    let mut ui = at(Trigger::on_left(body(), Pressed::Left));
    ui.point_at(Point::new(7.0, 90.0));
    ui.simulate(iced_test::simulator::click());
    assert_eq!(ui.into_messages().count(), 0);
    let inner = button("go").on_press(Pressed::Inner);
    let mut ui = at(Trigger::on_left(inner, Pressed::Left));
    ui.click("go").unwrap();
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Pressed::Inner]);
}

#[test]
fn a_menu_without_rows_of_its_own_draws_through_view_plain_with_the_cursor_row_lit() {
    let rows: Vec<Item<&'static str, ()>> = vec![
        Item::act("One", "1"),
        Item::custom((), 12.0),
        Item::act("Two", "2").danger(),
    ];
    let mut nav = Nav::default();
    nav.key(Key::Down, &rows);
    let el = view_plain(L, rows, nav, Placement::At(Point::new(10.0, 10.0)));
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), Size::new(400.0, 300.0), el);
    assert!(ui.find("One").is_ok() && ui.find("Two").is_ok());
    assert!(ui.snapshot(&L.iced_theme()).is_ok(), "the lit row is drawn");
}

#[test]
fn a_trigger_follows_its_content_when_the_view_is_diffed_again() {
    let first: Element<'_, Pressed> = Trigger::new(button("a"), Pressed::Right).into();
    let mut tree = iced::advanced::widget::Tree::new(&first);
    let second: Element<'_, Pressed> = Trigger::new(button("b"), Pressed::Right).into();
    second.as_widget().diff(&mut tree);
    assert_eq!(tree.children.len(), first.as_widget().children().len());
}

fn scrolled_rows<'a>() -> Element<'a, Pressed> {
    let mut col = iced::widget::column![];
    for i in 0..30 {
        col = col.push(Trigger::new(
            container(iced::widget::text(format!("row {i}")))
                .height(30)
                .width(Length::Fill),
            Pressed::Right,
        ));
    }
    iced::widget::scrollable(col).height(200).into()
}

#[test]
fn a_trigger_in_a_scrolled_list_reports_window_coordinates() {
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        Size::new(300.0, 200.0),
        scrolled_rows(),
    );
    ui.point_at(Point::new(50.0, 100.0));
    ui.simulate([iced::Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -300.0 },
    })]);
    let at = Point::new(50.0, 100.0);
    ui.simulate([
        iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
    ]);
    let got: Vec<Pressed> = ui.into_messages().collect();
    assert_eq!(got, [Pressed::Right(at)]);
}

#[test]
fn a_row_stays_lit_while_its_submenu_holds_the_cursor() {
    let rows = items();
    let mut nav = Nav::default();
    nav.open(&[2], &rows);
    assert_eq!(nav.path(), [2, 0]);
    assert!(nav.lit(&[2]), "the parent row");
    assert!(nav.lit(&[2, 0]), "the row itself");
    assert!(!nav.lit(&[2, 2]) && !nav.lit(&[0]) && !nav.lit(&[4]));
    assert!(!Nav::default().lit(&[0]));
}

#[test]
fn the_width_follows_the_ui_font_so_labels_never_wrap() {
    assert!((width(13.0) - 248.0).abs() < f32::EPSILON);
    assert!(width(16.0) > width(13.0));
    let rows: Vec<It> = vec![Item::act("Choose background image…", "bg")];
    let window = Size::new(800.0, 600.0);
    let at = Placement::At(Point::ORIGIN);
    let small = panels(&rows, &[], at, window, 22.0, width(13.0));
    let big = panels(&rows, &[], at, window, 27.0, width(16.0));
    assert!(
        big[0].size.width > small[0].size.width,
        "wider with the font"
    );
}

#[test]
fn a_long_reason_stays_on_its_row_cut_to_fit_beside_the_label() {
    let why = "Push: the default branch main is read-only here; work on a branch or allow it";
    let shown = fit_hint(L, "Push", why);
    assert!(shown.ends_with('…'), "{shown}");
    assert!(mono_w(L, &shown) <= hint_room(L, "Push"), "{shown}");
    assert_eq!(fit_hint(L, "New File", "Ctrl+N"), "Ctrl+N", "a chord fits");
    let rows: Vec<It> = vec![
        Item::act("Push", "push").disabled(why),
        Item::act("History", "history"),
    ];
    let mut ui = sim(drawn(&rows, &Nav::default()));
    assert!(ui.find("Push").is_ok());
    assert!(ui.find(shown.as_str()).is_ok(), "the cut reason is drawn");
    assert!(
        ui.find(why).is_err(),
        "never the whole reason wrapped on the row"
    );
}

#[test]
fn a_menu_card_is_the_kits_popover_card() {
    let black = Look {
        theme: mono_core::settings::Theme::Black,
        ..Look::DEFAULT
    };
    for l in [L, black] {
        assert_eq!(
            card_style(l)(&l.iced_theme()),
            crate::kit::popover::card_style(l)
        );
    }
}
