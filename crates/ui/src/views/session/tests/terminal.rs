use std::sync::mpsc::Receiver;

use super::*;
use crate::views::session::term::{Note, TermHandle};
use crate::views::session::{RefusedAct, view};

fn shell_page() -> (SessionView, TabId, Receiver<Note>) {
    let mut v = page(Some("/bin/sh"));
    let _ = v.model.new_shell();
    let id = v.model.active.unwrap();
    let (h, rx) = TermHandle::probe();
    assert!(v.model.shell_ready(id, Arc::new(h)));
    (v, id, rx)
}

fn frame(bracketed: bool) -> Msg {
    let snap = GridSnap {
        bracketed,
        ..GridSnap::default()
    };
    Msg::Frame(1, Arc::new(snap))
}

fn typed(rx: &Receiver<Note>) -> Vec<Vec<u8>> {
    rx.try_iter()
        .filter_map(|n| match n {
            Note::Input(b) => Some(b),
            _ => None,
        })
        .collect()
}

#[test]
fn a_paste_goes_to_the_shell_bracketed_as_it_asked_and_focuses_it() {
    let mut empty = page(Some("/bin/sh"));
    assert!(!empty.paste_into_shell("ls"));
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, id, rx) = shell_page();
    assert_eq!(id, 1);
    let _ = drain(v.update(frame(true), &c));
    v.model.set_focus(model::Focus::None);
    assert!(v.paste_into_shell("make test\n"));
    assert_eq!(typed(&rx), [b"\x1b[200~make test\x1b[201~".to_vec()]);
    assert_eq!(v.model.focus, model::Focus::Terminal(id));
    let _ = drain(v.update(Msg::SendText("ls".into()), &c));
    assert_eq!(typed(&rx), [b"\x1b[200~ls\x1b[201~".to_vec()]);
}

#[test]
fn a_queued_paste_waits_for_a_bracketed_prompt_and_goes_once() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, _, rx) = shell_page();
    let _ = v.paste_when_ready("cd acme\nls".into(), &pool);
    let _ = drain(v.update(frame(false), &c));
    assert!(typed(&rx).is_empty(), "two lines wait for bracketed paste");
    let _ = drain(v.update(frame(true), &c));
    let _ = drain(v.update(frame(true), &c));
    assert_eq!(typed(&rx), [b"\x1b[200~cd acme\rls\x1b[201~".to_vec()]);
}

#[test]
fn a_queued_line_goes_with_the_first_frame() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, _, rx) = shell_page();
    let _ = v.paste_when_ready("ls".into(), &pool);
    let _ = drain(v.update(frame(false), &c));
    assert_eq!(typed(&rx), [b"ls".to_vec()]);
}

#[test]
fn a_queued_line_with_a_bare_cr_waits_too() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, _, rx) = shell_page();
    let _ = v.paste_when_ready("ls\rrm -rf x".into(), &pool);
    let _ = drain(v.update(frame(false), &c));
    assert!(typed(&rx).is_empty());
    let _ = drain(v.update(Msg::PasteTimeout(1), &c));
    assert!(typed(&rx).is_empty(), "the timeout never sends it");
    assert_eq!(v.refused.as_ref().map(|r| r.lines), Some(2));
}

#[test]
fn a_refused_paste_offers_first_line_run_and_copy() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, id, rx) = shell_page();
    let _ = drain(v.update(frame(false), &c));
    assert!(v.paste_into_shell("rm -rf build\nmake deploy\n"));
    assert!(typed(&rx).is_empty(), "nothing runs");
    v.follow(Look::DEFAULT);
    let words = view::refused_words(2);
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find(words.as_str()).is_ok());
        for label in [view::PASTE_FIRST, view::PASTE_RUN, view::PASTE_COPY] {
            assert!(ui.find(label).is_ok(), "{label}");
        }
    }
    let got: Vec<Msg> = click(&v, view::PASTE_FIRST);
    let first = Msg::Refused(RefusedAct::FirstLine);
    assert!(got.iter().any(|m| format!("{m:?}") == format!("{first:?}")));
    let _ = drain(v.update(Msg::Refused(RefusedAct::FirstLine), &c));
    assert_eq!(typed(&rx), [b"rm -rf build".to_vec()]);
    assert!(v.refused.is_none());
    assert!(v.paste_into_shell("a\nb"));
    let _ = drain(v.update(Msg::Refused(RefusedAct::Run), &c));
    assert_eq!(typed(&rx), [b"a\rb\r".to_vec()], "run only on the press");
    for act in [RefusedAct::Copy, RefusedAct::Dismiss] {
        assert!(v.paste_into_shell("a\nb"));
        let _ = v.update(Msg::Refused(act), &c);
        assert!(v.refused.is_none() && typed(&rx).is_empty(), "{act:?}");
    }
    let _ = v.update(Msg::Refused(RefusedAct::Run), &c);
    assert!(typed(&rx).is_empty(), "nothing held: nothing sent");
    assert!(v.paste_into_shell("a\nb"));
    let _ = v.paste_when_ready("c\nd".into(), &pool);
    let _ = drain(v.update(Msg::Close(id), &c));
    assert!(v.refused.is_none(), "closing the tab drops both");
    let _ = drain(v.update(Msg::PasteTimeout(id), &c));
    assert!(v.refused.is_none());
}

#[test]
fn a_clipboard_paste_goes_through_the_same_check() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, id, rx) = shell_page();
    let _ = drain(v.update(frame(false), &c));
    let _ = v.update(Msg::ShellPaste(id), &c);
    let _ = drain(v.update(Msg::ShellPasted(id, Some("ls\x03".into())), &c));
    assert_eq!(typed(&rx), [b"ls".to_vec()]);
    let _ = drain(v.update(Msg::ShellPasted(id, Some("a\nb".into())), &c));
    assert!(typed(&rx).is_empty());
    assert!(v.refused.is_some());
    let _ = drain(v.update(Msg::ShellPasted(id, None), &c));
    let _ = drain(v.update(Msg::ShellPasted(99, Some("x".into())), &c));
    assert!(typed(&rx).is_empty(), "no text, no shell: nothing");
}

#[test]
fn a_code_block_of_an_answer_has_a_send_button_with_its_text() {
    let answer = SessionEvent::Text {
        text: "Run this:\n\n```sh\necho acme\nls\n```\n\ndone".into(),
    };
    let (v, id) = seated(vec![answer]);
    let laid = v.model.agent(id).unwrap().page.laid.clone();
    assert_eq!(laid.blocks.len(), 1);
    assert_eq!(laid.blocks[0].1, "echo acme\nls");
    let sent: Vec<String> = click(&v, &ph(Ui::Terminal))
        .into_iter()
        .filter_map(|m| match m {
            Msg::SendText(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(sent, ["echo acme\nls"]);
}

#[test]
fn a_code_blocks_send_button_stays_left_of_the_scrollbar() {
    let lines = (0..60).fold(String::new(), |out, i| out + &format!("line {i}\n\n"));
    let answer = SessionEvent::Text {
        text: format!("```sh\necho acme\n```\n\n{lines}"),
    };
    for (ui, w) in SCENES {
        let (mut v, _) = seated(vec![answer.clone()]);
        v.follow(look(ui));
        let size = Size::new(w, 700.0);
        let mut sim =
            iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(look(ui)));
        let list = sim
            .find(iced::widget::Id::new(super::super::TRANSCRIPT_LIST))
            .expect("the transcript")
            .bounds();
        let glyph = sim
            .find(ph(Ui::Terminal).as_str())
            .expect("the button")
            .bounds();
        let bar = list.x + list.width - crate::kit::row::SCROLLBAR;
        assert!(
            glyph.x + glyph.width <= bar,
            "{ui} {w}: button ends at {} past the scrollbar at {bar}",
            glyph.x + glyph.width
        );
    }
}

#[test]
fn the_wheel_and_the_bar_reach_the_shell() {
    use crate::views::session::model::Scrolled;
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, id, rx) = shell_page();
    settle(
        &mut v,
        &c,
        vec![
            Msg::Scroll(id, Scrolled::Lines(3)),
            Msg::Scroll(id, Scrolled::To(0)),
            Msg::Scroll(id + 99, Scrolled::Lines(1)),
        ],
    );
    let notes: Vec<Note> = rx.try_iter().collect();
    assert_eq!(notes, [Note::Scroll(3), Note::ScrollTo(0)]);
}
