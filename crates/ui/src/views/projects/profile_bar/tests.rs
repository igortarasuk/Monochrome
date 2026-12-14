use super::*;
use crate::kit::avatar::Animal;

fn names() -> Vec<String> {
    vec!["Work".into(), "Personal".into()]
}

fn face(animal: Animal) -> Face {
    Face {
        animal,
        plate: None,
    }
}

#[test]
fn each_profile_counts_its_live_sessions_and_keeps_the_most_urgent_face() {
    let live = vec![
        (Some("Work".to_owned()), State::Working, face(Animal::Cat)),
        (Some("Work".to_owned()), State::Working, face(Animal::Cat)),
        (
            Some("Personal".to_owned()),
            State::Working,
            face(Animal::Fox),
        ),
        (
            Some("Personal".to_owned()),
            State::Question,
            face(Animal::Owl),
        ),
        (
            Some("Personal".to_owned()),
            State::Waiting,
            face(Animal::Rat),
        ),
        (None, State::Question, face(Animal::Dog)),
    ];
    let l = loads(&names(), &live);
    assert_eq!((l[0].live, l[0].waiting), (2, 0));
    assert_eq!(
        l[0].word(Look::DEFAULT),
        Some(("2 live".into(), theme::TEXT_MUTED))
    );
    assert_eq!(
        l[1].word(Look::DEFAULT),
        Some(("1 question".into(), theme::QUESTION)),
        "a session without a profile counts nowhere"
    );
    assert_eq!(l[1].face, Some((face(Animal::Owl), State::Question)));
    let bar = Bar {
        window: "Work".into(),
        loads: l,
        open: false,
    };
    assert_eq!(bar.other().map(|o| o.name.as_str()), Some("Personal"));
}

#[test]
fn the_switcher_names_the_window_profile_whole_and_opens_to_every_profile() {
    let live = vec![(
        Some("Personal".to_owned()),
        State::Waiting,
        face(Animal::Fox),
    )];
    let mut bar = Bar {
        window: "Work".into(),
        loads: loads(&names(), &live),
        open: false,
    };
    let l = Look::DEFAULT;
    let mut ui = crate::testing::simulator(view(l, &bar));
    assert!(ui.find("Work").is_ok());
    assert!(
        ui.find("Personal · 1").is_err(),
        "the other profile shows as its avatar"
    );
    assert!(ui.find(SETTINGS_LINE).is_err(), "shut");
    ui.click("Work").unwrap();
    assert!(matches!(ui.into_messages().next(), Some(Msg::ProfileMenu)));
    bar.open = true;
    let mut ui = crate::testing::simulator(menu(l, &bar, 400.0));
    assert!(ui.find("1 needs approval").is_ok() && ui.find(SETTINGS_LINE).is_ok());
    ui.click("Personal").unwrap();
    let picked: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(picked.as_slice(), [Msg::PickProfile(p)] if p == "Personal"),
        "{picked:?}"
    );
}

#[test]
fn a_narrow_rail_cuts_menu_names_and_keeps_the_state() {
    let live = vec![(
        Some("Personal".to_owned()),
        State::Question,
        face(Animal::Owl),
    )];
    let bar = Bar {
        window: "Work".into(),
        loads: loads(&names(), &live),
        open: true,
    };
    let l = Look::DEFAULT;
    let personal = &bar.loads[1];
    assert_eq!(menu_name(l, personal, 400.0), "Personal");
    let cut = menu_name(l, personal, 120.0);
    assert!(
        cut.ends_with('…') && cut.len() < "Personal".len() + 3,
        "{cut}"
    );
    let mut ui = crate::testing::simulator(menu(l, &bar, crate::layout::RAIL_MIN));
    assert!(ui.find("1 question").is_ok());
}
