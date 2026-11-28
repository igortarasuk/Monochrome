use super::*;
use crate::views::session::clip_menu::{ClipOn, Pick, act_msg};
use crate::widgets::clip::{Act, Surface};
use crate::widgets::menu;

#[test]
fn each_row_sends_what_its_keys_would() {
    let shell = |text: Option<&str>| Pick::new(ClipOn::Shell(4), text.map(str::to_owned));
    let shape = |m: Option<Msg>| m.map(|m| format!("{m:?}"));
    assert_eq!(
        shape(act_msg(shell(Some("ab")), Act::Copy)),
        Some("Copy(\"ab\")".into())
    );
    assert_eq!(shape(act_msg(shell(None), Act::Copy)), None);
    assert_eq!(
        shape(act_msg(shell(None), Act::Paste)),
        Some("ShellPaste(4)".into())
    );
    assert_eq!(
        shape(act_msg(shell(None), Act::SelectAll)),
        Some("SelectAll(Shell(4))".into())
    );
    let text = Pick::new(ClipOn::Transcript(4), None);
    assert_eq!(shape(act_msg(text, Act::Paste)), None);
}

#[test]
fn copy_from_the_transcript_menu_copies_and_esc_closes() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = std::path::PathBuf::from("/tmp");
    let c = ctx(&pool, &root);
    let mut v = transcript_page();
    let id = v.model.active.unwrap();
    let pick = Pick::new(ClipOn::Transcript(id), Some("picked".into()));
    let at = iced::Point::new(10.0, 10.0);
    settle(
        &mut v,
        &c,
        vec![Msg::ClipOpen(pick.clone().open(Surface::Text, at))],
    );
    let mut ui = crate::testing::simulator(v.clip_view(Look::DEFAULT).unwrap());
    let _ = ui.click("Copy");
    let pressed: Vec<Msg> = ui.into_messages().collect();
    settle(&mut v, &c, pressed);
    assert!(v.clip_view(Look::DEFAULT).is_none(), "a press closes it");
    assert_eq!(v.copied.as_ref().map(|c| c.2.as_str()), Some("picked"));
    settle(
        &mut v,
        &c,
        vec![Msg::ClipOpen(pick.open(Surface::Text, at))],
    );
    assert!(v.close_clip() && !v.close_clip());
}

#[test]
fn select_all_counts_for_its_own_tab_only() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = std::path::PathBuf::from("/tmp");
    let c = ctx(&pool, &root);
    let mut v = transcript_page();
    let id = v.model.active.unwrap();
    assert_eq!(v.all_of(id), 0);
    settle(&mut v, &c, vec![Msg::SelectAll(ClipOn::Transcript(id))]);
    settle(&mut v, &c, vec![Msg::SelectAll(ClipOn::Transcript(id))]);
    assert_eq!((v.all_of(id), v.all_of(id + 1)), (2, 0));
    let hover = Msg::Clip(menu::Msg::Hover(vec![1]));
    let open = Pick::new(ClipOn::Transcript(id), None).open(Surface::Text, iced::Point::ORIGIN);
    settle(&mut v, &c, vec![Msg::ClipOpen(open), hover]);
    assert!(v.clip_view(Look::DEFAULT).is_some());
    settle(&mut v, &c, vec![Msg::Clip(menu::Msg::Act(Act::SelectAll))]);
    assert_eq!(v.all_of(id), 3);
}

#[test]
fn a_menu_of_a_hidden_tab_is_not_drawn() {
    let mut v = transcript_page();
    let pick = Pick::new(ClipOn::Shell(999), None);
    v.clip = Some(pick.open(Surface::Terminal { plain: true }, iced::Point::ORIGIN));
    assert!(v.clip_view(Look::DEFAULT).is_none());
}
