use super::*;
use crate::views::repo::diff::DiffKey;
use crate::views::repo::diff_view::WRAP_ID;
use repo_model::Section;

fn wrap_button() -> iced::widget::Id {
    iced::widget::Id::new(WRAP_ID)
}

fn open_diff(f: &mut Flow, id: RepoId) {
    let key = DiffKey::Path {
        section: Section::Unstaged,
        path: "a.txt".into(),
    };
    f.press(Message::Project(id, repo_model::Msg::Select(key).into()));
}

fn wraps(f: &Flow, id: RepoId) -> bool {
    f.app.projects[&id].model.diff_state.wraps()
}

#[test]
fn flow_the_toolbar_wrap_button_stores_the_setting_and_every_project_follows() {
    let long = format!("{}\n", "acme ".repeat(200));
    let mut f = Flow::start(|fx| fx.write("a.txt", &long));
    let first = f.id;
    open_diff(&mut f, first);
    assert!(f.model().diff_shown(), "the diff is on screen");
    assert!(wraps(&f, first), "wraps by default");
    let other = crate::testing::temp_repo();
    let path = other.path().join("repo");
    crate::testing::put(path.join("a.txt"), &long);
    f.press(Message::Rail(
        projects::model::Msg::Picked(Some(path)).into(),
    ));
    f.until("the second project is open", |f| {
        f.app.projects.len() == 2 && f.app.selected().is_some_and(|v| v.model.latest() >= 1)
    });
    let second = f.app.rail.model.selected().unwrap();
    assert_ne!(second, first);
    open_diff(&mut f, second);
    assert!(f.sees(wrap_button()), "the toolbar has the button");
    f.click(wrap_button());
    let settings = mono_core::settings::Settings::open_at(&f.fx.db()).unwrap();
    let g = mono_core::settings::GeneralSettings::load(&settings).unwrap();
    assert!(!g.diff_wrap, "the database holds it");
    assert!(!f.app.code_prefs.diff_wrap, "the app follows it");
    assert!(!wraps(&f, second), "the pressed project scrolls sideways");
    assert!(!wraps(&f, first), "the other open project follows");
    f.click(wrap_button());
    let g = mono_core::settings::GeneralSettings::load(&settings).unwrap();
    assert!(g.diff_wrap);
    assert!(wraps(&f, second) && wraps(&f, first));
}

#[test]
fn flow_the_settings_page_has_no_wrap_row() {
    let mut f = Flow::start(|_| {});
    f.press(Message::Run(Action::OpenSettings));
    f.press(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::Query("wrap".into()),
    )));
    assert!(!f.sees("Wrap diff lines"), "the toolbar is the one control");
}
