use super::*;
use crate::views::repo::tests::{pump, real_view};
use crate::widgets::clip::NOTHING;

fn opened(dir: &std::path::Path) -> (RepoView, tokio::runtime::Runtime) {
    let (mut v, rt) = real_view(dir);
    pump(&mut v, |v| v.apply(model::Msg::OpenAt("a.txt".into(), 1)));
    (v, rt)
}

fn on() -> EditorAt {
    EditorAt {
        group: 0,
        rel: "a.txt".into(),
    }
}

fn right_press(v: &mut RepoView) {
    let at = Point::new(30.0, 40.0);
    let press = Msg::Model(edit_in(&on(), (20, 80), Command::SelectAll));
    let Msg::Model(model::Msg::Edit {
        group,
        rel,
        mut input,
    }) = press
    else {
        unreachable!()
    };
    input.input = Input::Menu(at);
    pump(v, |v| {
        v.update(Msg::Model(model::Msg::Edit { group, rel, input }))
    });
}

fn text(v: &RepoView) -> String {
    v.model
        .editors
        .model("a.txt")
        .unwrap()
        .doc()
        .text()
        .to_string()
}

fn press(v: &mut RepoView, act: Act) {
    pump(v, |v| v.update(Msg::EditorClip(menu::Msg::Act(act))));
}

#[test]
fn a_right_press_opens_the_editor_menu_copy_grey_without_a_selection() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = opened(dir.path());
    right_press(&mut v);
    let o = v.clip.as_ref().expect("open");
    assert_eq!((o.target.clone(), o.selected), (on(), false));
    let mut ui = crate::testing::simulator(v.clip_menu_view(Look::DEFAULT).unwrap());
    assert!(ui.find(NOTHING).is_ok());
    let _ = ui.click("Select all");
    assert!(ui.into_messages().count() > 0);
    assert!(v.close_clip() && v.clip_menu_view(Look::DEFAULT).is_none());
}

#[test]
fn select_all_then_copy_keeps_the_file_and_esc_closes_the_menu() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = opened(dir.path());
    let before = text(&v);
    right_press(&mut v);
    press(&mut v, Act::SelectAll);
    assert!(v.clip.is_none(), "a press closes the menu");
    let doc = v.model.editors.model("a.txt").unwrap().doc();
    assert_eq!(doc.selected_text(), before);
    right_press(&mut v);
    assert!(v.clip.as_ref().is_some_and(|o| o.selected));
    press(&mut v, Act::Copy);
    assert_eq!(text(&v), before, "copy leaves the text");
    let _ = pump(&mut v, |v| {
        v.update(Msg::Model(edit_in(
            &on(),
            (20, 80),
            Command::Move(mono_core::editor::document::Motion::DocStart, false),
        )))
    });
    right_press(&mut v);
    assert!(v.clip.as_ref().is_some_and(|o| !o.selected));
    press(&mut v, Act::Copy);
    right_press(&mut v);
    let _ = v.apply(model::Msg::Escape);
    assert!(v.clip.is_none());
}

#[test]
fn a_pasted_text_lands_in_the_editor_it_was_asked_for() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = opened(dir.path());
    right_press(&mut v);
    let _ = v.editor_clip(menu::Msg::Act(Act::Paste));
    assert!(v.clip.is_none());
    let paste = edit_in(&on(), size_of(&v.model, &on()), Command::Paste("Z".into()));
    pump(&mut v, |v| v.update(Msg::Model(paste)));
    assert!(text(&v).contains('Z'));
}

#[test]
fn a_closed_file_does_nothing_and_a_dismiss_closes() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = opened(dir.path());
    v.clip = Some(Open::new(
        EditorAt {
            group: 0,
            rel: "gone.txt".into(),
        },
        Surface::Editor,
        Point::ORIGIN,
        false,
    ));
    let _ = v.editor_clip(menu::Msg::Act(Act::SelectAll));
    let _ = v.editor_clip(menu::Msg::Dismiss);
    assert!(v.clip.is_none());
}
