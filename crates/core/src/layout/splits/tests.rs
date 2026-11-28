use super::*;

fn one(tabs: &[&'static str]) -> Splits<&'static str> {
    let mut s = Splits::default();
    for t in tabs {
        s.open(*t);
    }
    s
}

fn shape(s: &Splits<&'static str>) -> Vec<Vec<&'static str>> {
    s.groups().iter().map(|g| g.tabs.clone()).collect()
}

#[test]
fn open_adds_to_the_focused_group_or_focuses_where_it_is() {
    let mut s = one(&["a", "b"]);
    assert_eq!(s.focused().active_tab(), Some(&"b"));
    assert!(!s.open("a"), "already open");
    assert_eq!(s.focused().active_tab(), Some(&"a"));
    s.split(Axis::Row);
    assert_eq!(shape(&s), [vec!["a", "b"], vec!["a"]]);
    let right = s.focus();
    assert!(!s.open("b"));
    assert_ne!(s.focus(), right);
    assert!(s.open("c"));
    assert_eq!(shape(&s), [vec!["a", "b", "c"], vec!["a"]]);
    assert_eq!(s.find(&"zzz"), None);
}

#[test]
fn split_duplicates_the_active_tab_into_a_focused_new_group() {
    let mut s = one(&["a"]);
    let first = s.focus();
    let new = s.split(Axis::Row);
    assert_ne!(new, first);
    assert_eq!(s.focus(), new);
    let Node::Split { axis, ratio, .. } = s.root() else {
        panic!("a split");
    };
    assert_eq!((*axis, *ratio), (Axis::Row, 0.5));
    let down = s.split(Axis::Column);
    assert_eq!(shape(&s), [vec!["a"], vec!["a"], vec!["a"]]);
    assert_eq!(s.focus(), down);
    let mut e: Splits<&str> = Splits::default();
    e.split(Axis::Row);
    assert_eq!(e.groups().len(), 2);
    assert!(e.focused().tabs.is_empty());
}

#[test]
fn closing_the_last_tab_closes_the_group_but_never_the_last_group() {
    let mut s = one(&["a"]);
    let right = s.split(Axis::Row);
    assert_eq!(s.close_tab(right, 0), Some("a"));
    assert_eq!(shape(&s), [vec!["a"]], "the group went with its last tab");
    assert!(matches!(s.root(), Node::Leaf(_)));
    let only = s.focus();
    assert_eq!(s.close_tab(only, 0), Some("a"));
    assert_eq!(
        shape(&s),
        [Vec::<&str>::new()],
        "the last group stays, empty"
    );
    assert_eq!(s.close_tab(only, 0), None);
    assert_eq!(s.close_tab(99, 0), None);
}

#[test]
fn closing_a_tab_activates_its_right_then_left_neighbour() {
    let mut s = one(&["a", "b", "c"]);
    let id = s.focus();
    s.activate(id, 1);
    s.close_tab(id, 1);
    assert_eq!(s.focused().active_tab(), Some(&"c"));
    s.close_tab(id, 1);
    assert_eq!(s.focused().active_tab(), Some(&"a"));
    let mut t = one(&["a", "b", "c"]);
    t.activate(id, 2);
    t.close_tab(id, 0);
    assert_eq!(t.focused().active_tab(), Some(&"c"), "the active tab stays");
    assert!(!t.activate(id, 9));
    assert!(!t.activate(99, 0));
}

#[test]
fn close_group_hands_back_its_tabs_and_moves_the_focus() {
    let mut s = one(&["a"]);
    let first = s.focus();
    let right = s.split(Axis::Row);
    s.open("b");
    let below = s.split(Axis::Column);
    assert_eq!(s.close_group(right), vec!["a", "b"]);
    assert_eq!(shape(&s), [vec!["a"], vec!["b"]]);
    assert_eq!(s.focus(), below, "focus stays on a group that is left");
    assert_eq!(s.close_group(below), vec!["b"]);
    assert_eq!(s.focus(), first);
    assert_eq!(s.close_group(first), vec!["a"], "the last group is emptied");
    assert_eq!(s.groups().len(), 1);
    assert!(s.close_group(12345).is_empty());
    let mut t = one(&["a"]);
    t.split(Axis::Row);
    assert!(
        t.close_group(12345).is_empty(),
        "no such group in a split tree"
    );
}

#[test]
fn focus_moves_to_geometric_neighbours_and_not_past_the_edge() {
    let mut s = one(&["a"]);
    let a = s.focus();
    let b = s.split(Axis::Row);
    let c = s.split(Axis::Column);
    assert!(s.focus_neighbour(Dir::Up));
    assert_eq!(s.focus(), b);
    assert!(s.focus_neighbour(Dir::Left));
    assert_eq!(s.focus(), a);
    assert!(!s.focus_neighbour(Dir::Left), "nothing left of a");
    assert!(!s.focus_neighbour(Dir::Up));
    assert!(s.focus_neighbour(Dir::Right));
    assert_eq!(s.focus(), b, "the right neighbour sharing the most edge");
    assert!(s.focus_neighbour(Dir::Down));
    assert_eq!(s.focus(), c);
    assert!(!s.focus_neighbour(Dir::Down));
    assert!(!s.focus_neighbour(Dir::Right));
    let mut alone = one(&["x"]);
    for d in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
        assert!(!alone.focus_neighbour(d));
    }
    assert!(s.set_focus(a));
    assert!(!s.set_focus(999));
}

#[test]
fn move_tab_goes_to_the_neighbour_and_closes_an_emptied_group() {
    let mut s = one(&["a", "b"]);
    let left = s.focus();
    let right = s.split(Axis::Row);
    assert_eq!(shape(&s), [vec!["a", "b"], vec!["b"]]);
    s.set_focus(left);
    s.activate(left, 0);
    assert!(s.move_tab(Dir::Right));
    assert_eq!(shape(&s), [vec!["b"], vec!["b", "a"]]);
    assert_eq!(s.focus(), right);
    assert!(
        !s.move_tab(Dir::Right),
        "a missing neighbour: nothing moves"
    );
    assert!(!s.move_tab(Dir::Up));
    s.set_focus(left);
    assert!(s.move_tab(Dir::Right));
    assert_eq!(shape(&s), [vec!["b", "a"]], "left emptied and closed");
    assert!(!s.move_to(right, 0, right));
    assert!(!s.move_to(right, 0, 77));
    let mut e: Splits<&str> = Splits::default();
    e.split(Axis::Row);
    e.focus_neighbour(Dir::Left);
    assert!(!e.move_tab(Dir::Right), "no tab to move");
}

#[test]
fn dropping_a_tab_on_an_edge_splits_there() {
    let mut s = one(&["a", "b"]);
    let g = s.focus();
    assert!(s.drop_on_edge(g, 1, g, Edge::Bottom));
    assert_eq!(shape(&s), [vec!["a"], vec!["b"]]);
    let Node::Split { axis, .. } = s.root() else {
        panic!()
    };
    assert_eq!(*axis, Axis::Column);
    let b = s.focus();
    assert!(!s.drop_on_edge(b, 0, b, Edge::Left));
    assert!(s.drop_on_edge(b, 0, g, Edge::Left));
    assert_eq!(shape(&s), [vec!["b"], vec!["a"]]);
    assert!(!s.drop_on_edge(g, 0, 404, Edge::Top));
    assert!(!s.drop_on_edge(g, 9, g, Edge::Right), "no such tab");
    let top = s.focus();
    assert!(s.drop_on_edge(g, 0, top, Edge::Top));
    assert!(s.drop_on_edge(s.focus(), 0, top, Edge::Right));
}

#[test]
fn resize_keeps_both_sides_at_their_minimum() {
    let mut s = one(&["a"]);
    s.split(Axis::Row);
    let Node::Split { id, .. } = s.root() else {
        panic!()
    };
    let id = *id;
    let ratio = |s: &Splits<&str>| match s.root() {
        Node::Split { ratio, .. } => *ratio,
        Node::Leaf(_) => panic!(),
    };
    assert!(s.resize(id, 300.0, 1000.0, 100.0));
    assert!((ratio(&s) - 0.3).abs() < 1e-6);
    s.resize(id, 1.0, 1000.0, 100.0);
    assert!(
        (ratio(&s) - 0.1).abs() < 1e-6,
        "a 1-px pane is held at the minimum"
    );
    s.resize(id, 999.0, 1000.0, 100.0);
    assert!((ratio(&s) - 0.9).abs() < 1e-6);
    s.resize(id, 50.0, 150.0, 100.0);
    assert!(
        (ratio(&s) - 0.5).abs() < 1e-6,
        "too small for two minimums: even"
    );
    s.resize(id, f32::NAN, 1000.0, 100.0);
    assert!((ratio(&s) - 0.5).abs() < 1e-6);
    assert!(!s.resize(id + 100, 10.0, 100.0, 1.0));
    assert!((ratio_at(1.0, 0.0, 0.0) - 0.5).abs() < 1e-6);
}

#[test]
fn deep_nesting_keeps_every_operation_working() {
    let mut s = one(&["t"]);
    for i in 0..40 {
        s.split(if i % 2 == 0 { Axis::Row } else { Axis::Column });
    }
    assert_eq!(s.groups().len(), 41);
    assert!(s.focus_neighbour(Dir::Up) || s.focus_neighbour(Dir::Left));
    while s.groups().len() > 1 {
        let id = s.focus();
        s.close_group(id);
        assert!(s.group(s.focus()).is_some(), "the focus is always a group");
    }
    assert!(s.valid());
}

#[test]
fn retain_drops_tabs_and_their_emptied_groups() {
    let mut s = one(&["a", "b"]);
    s.split(Axis::Row);
    s.open("c");
    s.retain(|t| *t != "b");
    assert_eq!(shape(&s), [vec!["a"], vec!["c"]]);
    s.retain(|t| *t == "a");
    assert_eq!(shape(&s), [vec!["a"]]);
}

#[test]
fn a_layout_round_trips_through_the_settings_and_a_bad_one_is_dropped() {
    let store = crate::store::Store::open_in_memory().unwrap();
    let conn = store.conn();
    let mut s: Splits<String> = Splits::default();
    s.open("src/main.rs".into());
    s.split(Axis::Row);
    s.open("README.md".into());
    save(&store, "repo-1", &s).unwrap();
    assert_eq!(load::<String>(&store, "repo-1"), Some(s.clone()));
    assert_eq!(load::<String>(&store, "repo-2"), None, "per project");
    let bad = [
        "not json",
        r#"{"root":{"Leaf":{"id":0,"tabs":[],"active":0}},"focus":5,"next_id":1}"#,
        r#"{"root":{"Leaf":{"id":3,"tabs":[],"active":0}},"focus":3,"next_id":1}"#,
        r#"{"root":{"Split":{"id":1,"axis":"Row","ratio":1.5,"first":{"Leaf":{"id":0,"tabs":[],"active":0}},"second":{"Leaf":{"id":2,"tabs":[],"active":0}}}},"focus":0,"next_id":3}"#,
        r#"{"root":{"Split":{"id":0,"axis":"Row","ratio":0.5,"first":{"Leaf":{"id":0,"tabs":[],"active":0}},"second":{"Leaf":{"id":2,"tabs":[],"active":0}}}},"focus":0,"next_id":3}"#,
    ];
    crate::settings::State::Splits
        .write(
            conn,
            "repo-4",
            r#"{"root":{"Leaf":{"id":0,"tabs":["a","b"],"active":7}},"focus":0,"next_id":1}"#,
        )
        .unwrap();
    let clamped = load::<String>(&store, "repo-4").unwrap();
    assert_eq!(
        clamped.focused().active_tab().map(String::as_str),
        Some("b")
    );
    for text in bad {
        crate::settings::State::Splits
            .write(conn, "repo-3", text)
            .unwrap();
        assert_eq!(load::<String>(&store, "repo-3"), None, "{text}");
    }
}

#[test]
fn map_tabs_renames_in_place_in_every_group() {
    let mut s = one(&["a", "b", "c"]);
    s.activate(0, 1);
    s.split(Axis::Row);
    let before = s.focus();
    s.map_tabs(|t| (*t == "b").then_some("z"));
    assert_eq!(shape(&s), [vec!["a", "z", "c"], vec!["z"]]);
    assert_eq!(s.focus(), before);
    assert_eq!(s.group(0).unwrap().active_tab(), Some(&"z"), "still active");
}

#[test]
fn replace_in_swaps_one_group_only_and_keeps_the_slot() {
    let mut s = one(&["a", "b", "c"]);
    s.activate(0, 1);
    s.split(Axis::Row);
    let focus = s.focus();
    assert!(s.replace_in(0, &"b", "z"));
    assert_eq!(shape(&s), [vec!["a", "z", "c"], vec!["b"]]);
    assert_eq!(s.group(0).unwrap().active_tab(), Some(&"z"));
    assert_eq!(s.focus(), focus);
    assert!(!s.replace_in(0, &"b", "y"), "not in that group");
    assert!(!s.replace_in(9, &"a", "y"), "no such group");
    assert_eq!(shape(&s), [vec!["a", "z", "c"], vec!["b"]]);
}

#[test]
fn replace_in_refuses_a_tab_the_group_already_has() {
    let mut s = one(&["a", "b", "c"]);
    assert!(!s.replace_in(0, &"a", "c"));
    assert_eq!(shape(&s), [vec!["a", "b", "c"]]);
}
