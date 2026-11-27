use super::*;
use crate::testing::simulator;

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
fn one_running_session_shows_no_section() {
    let list = VirtualList::token("w", Look::ctrl);
    assert!(section(Look::DEFAULT, &rows(SHOWN_FROM - 1), &list).is_none());
    assert!(section(Look::DEFAULT, &rows(SHOWN_FROM), &list).is_some());
}

#[test]
fn the_section_counts_its_sessions_and_a_press_opens_one() {
    let all = rows(3);
    let list = VirtualList::token("w", Look::ctrl);
    let el = section(Look::DEFAULT, &all, &list).unwrap();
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
