use std::collections::BTreeMap;

use super::*;

fn remote(state: &str) -> RemoteSession {
    RemoteSession {
        tenant: "personal:dev".into(),
        session: "7c1e4a2b-0000-4000-8000-000000000001".into(),
        origin: Some("dev · desktop-19c2".into()),
        state: state.into(),
        at: "2026-11-14T14:02:00Z".into(),
    }
}

#[test]
fn a_remote_row_names_its_device_and_why_continue_is_off() {
    let ended = remote("ended");
    assert_eq!(device_of(&ended), "desktop-19c2");
    assert_eq!(meta(&ended, None), "desktop-19c2 · ended 14:02");
    let mut p = Picks::default();
    assert_eq!(
        off_reason(&ended, &p),
        None,
        "an ended session continues here"
    );
    let on = remote("live");
    assert_eq!(meta(&on, None), "desktop-19c2 · live");
    assert_eq!(
        off_reason(&on, &p).as_deref(),
        Some("live on desktop-19c2"),
        "AS1"
    );
    p.busy = Some(ended.session.clone());
    assert_eq!(off_reason(&ended, &p).as_deref(), Some(RESTORING));
    p.busy = None;
    p.refused
        .insert(ended.session.clone(), "the session log is locked".into());
    assert_eq!(
        off_reason(&ended, &p).as_deref(),
        Some("the session log is locked")
    );
    assert_eq!(
        device_of(&RemoteSession { origin: None, ..on }),
        "another device"
    );
}

fn other(state: &str) -> RemoteSession {
    RemoteSession {
        session: "4f7e3a90-0000-4000-8000-000000000002".into(),
        ..remote(state)
    }
}

fn face() -> crate::kit::avatar::Face {
    crate::kit::avatar::Face {
        animal: crate::kit::avatar::Animal::Cat,
        plate: None,
    }
}

fn place(project: &str, title: &str) -> RemotePlace {
    RemotePlace {
        project: Some(project.into()),
        title: Some(title.into()),
        branch: Some("mc/ci-flake".into()),
    }
}

#[test]
fn a_placed_row_wears_its_title_and_branch_and_only_this_projects_rows_show() {
    let rows = [remote("ended"), other("live")];
    let places: BTreeMap<String, RemotePlace> = [
        (
            rows[0].session.clone(),
            place("github.com/acme/widget", "Release notes draft"),
        ),
        (
            rows[1].session.clone(),
            place("github.com/acme/other", "CI flake"),
        ),
    ]
    .into();
    let here = Placed::Here {
        places,
        mine: vec!["github.com/acme/widget".into()],
    };
    let s = shown(&rows, &here);
    assert_eq!(s.rows.len(), 1, "the other project's row is filtered out");
    let (r, p) = s.rows[0];
    assert_eq!(title(r, p), "Release notes draft");
    assert_eq!(meta(r, p), "desktop-19c2 · ended 14:02 · mc/ci-flake");
    assert_eq!(s.note, None);
    let unplaced = Placed::Here {
        places: BTreeMap::new(),
        mine: vec!["github.com/acme/widget".into()],
    };
    assert!(shown(&rows, &unplaced).rows.is_empty(), "no place, no row");
    let locked = Placed::Shut("the session log is locked: no key".into());
    let s = shown(&rows, &locked);
    assert_eq!(s.rows.len(), 2);
    assert_eq!(
        title(s.rows[0].0, s.rows[0].1),
        "session 7c1e4a2b",
        "no name"
    );
    let l = Look::DEFAULT;
    let p = Picks::default();
    let el = iced::widget::container(view(l, &s, (&p, face()), |a| a).unwrap()).id("rows");
    let mut ui = crate::testing::simulator(el);
    assert!(
        ui.find("the session log is locked: no key").is_ok(),
        "the reason"
    );
    let b = ui.find(iced::widget::Id::new("rows")).unwrap().bounds();
    assert!((b.height - height(l, &s, &p)).abs() < 0.5, "{b:?}");
}

#[test]
fn continue_shows_on_the_picked_row_and_on_a_live_row_switched_off_with_its_reason() {
    let l = Look::DEFAULT;
    let mut p = Picks::default();
    let empty = Shown {
        rows: Vec::new(),
        note: None,
    };
    assert!(
        view::<Act>(l, &empty, (&p, face()), |a| a).is_none(),
        "no section without rows"
    );
    let rows = [remote("ended"), other("live")];
    let s = shown(&rows, &Placed::Unread);
    {
        let mut ui = crate::testing::simulator(view(l, &s, (&p, face()), |a| a).unwrap());
        assert!(ui.find(HEAD).is_ok() && ui.find("session 7c1e4a2b").is_ok());
        assert!(
            ui.find("live on desktop-19c2").is_ok(),
            "AS1 on the live row"
        );
        assert!(ui.find(CARRY).is_err(), "AX1 only on the picked row");
        let _ = ui.click(CONTINUE);
        let sent: Vec<Act> = ui.into_messages().collect();
        assert!(
            sent.iter().all(|a| matches!(a, Act::Pick(_))),
            "the live row's is off: {sent:?}"
        );
    }
    {
        let mut ui = crate::testing::simulator(view(l, &s, (&p, face()), |a| a).unwrap());
        ui.click("session 7c1e4a2b").unwrap();
        let sent: Vec<Act> = ui.into_messages().collect();
        assert_eq!(sent, [Act::Pick(rows[0].session.clone())]);
    }
    p.pick = Some(rows[0].session.clone());
    let el = iced::widget::container(view(l, &s, (&p, face()), |a| a).unwrap()).id("rows");
    let mut ui = crate::testing::simulator(el);
    let b = ui.find(iced::widget::Id::new("rows")).unwrap().bounds();
    assert!((b.height - height(l, &s, &p)).abs() < 0.5, "{b:?}");
    assert!(ui.find(CARRY).is_ok());
    let press = ui.find(CONTINUE).unwrap().bounds();
    let carry = ui.find(CARRY).unwrap().bounds();
    assert!(press.y < carry.y, "the button, then the cache line");
    ui.click(CONTINUE).unwrap();
    let sent: Vec<Act> = ui.into_messages().collect();
    assert_eq!(sent, [Act::Continue(rows[0].session.clone())], "{sent:?}");
}
