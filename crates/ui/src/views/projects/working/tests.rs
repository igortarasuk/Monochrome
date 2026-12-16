use super::*;
use crate::testing::simulator;

const WIDE: f32 = 600.0;

fn rows(n: usize) -> Vec<Working> {
    (0..n)
        .map(|i| Working {
            repo: RepoId::new(),
            tab: u64::try_from(i).unwrap(),
            title: format!("task {i}"),
            project: "acme".into(),
            avatar: if i == 0 {
                avatar::State::Waiting
            } else {
                avatar::State::Working
            },
            face: Face {
                animal: avatar::Animal::Cat,
                plate: None,
            },
        })
        .collect()
}

#[test]
fn one_running_session_shows_its_section() {
    let list = VirtualList::token("w", Look::ctrl);
    assert!(section(Look::DEFAULT, &rows(0), &list, WIDE).is_none());
    assert!(section(Look::DEFAULT, &rows(1), &list, WIDE).is_some());
}

#[test]
fn a_long_title_ends_in_an_ellipsis_and_leaves_the_project_in_view() {
    let mut one = rows(1);
    one[0].title =
        "can we finish the sync so that tickets are not synced twice by the server".into();
    let list = VirtualList::token("w", Look::ctrl);
    let el = section(Look::DEFAULT, &one, &list, 260.0).unwrap();
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(260.0, 200.0),
        el,
    );
    let mut seen = Vec::new();
    let _ = ui.find(|c: iced_test::selector::Candidate<'_>| {
        if let iced_test::selector::Candidate::Text {
            content,
            bounds,
            visible_bounds: Some(shown),
            ..
        } = c
        {
            seen.push((content.to_owned(), bounds.width - shown.width));
        }
        None::<iced_test::selector::Target>
    });
    let title = seen.iter().find(|(t, _)| t.starts_with("can we finish"));
    assert!(
        title.is_some_and(|(t, cut)| t.ends_with('…') && *cut < 0.5),
        "{seen:?}"
    );
    let project = seen.iter().find(|(t, _)| t == "acme");
    assert!(project.is_some_and(|(_, cut)| *cut < 0.5), "{seen:?}");
}

#[test]
fn the_section_counts_its_sessions_and_a_press_opens_one() {
    let all = rows(3);
    let list = VirtualList::token("w", Look::ctrl);
    let el = section(Look::DEFAULT, &all, &list, WIDE).unwrap();
    let mut ui = simulator(el);
    assert!(ui.find(label(3).as_str()).is_ok());
    assert!(ui.find("task 1").is_ok());
    ui.click("task 2").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(&sent[..], [Msg::OpenSession(r, 2)] if *r == all[2].repo),
        "{sent:?}"
    );
}
