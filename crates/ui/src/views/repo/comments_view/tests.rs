use iced::{Rectangle, Size};
use iced_test::selector::{Candidate, Target as Find};
use mono_core::events::Bus;

use super::*;
use crate::pool::Pool;
use crate::testing::{ph, settings, simulator};
use crate::views::repo::diff::DiffKey;
use crate::views::repo::model::fixtures::{PAIR, comment, reviewing};
use crate::views::repo::model::{DiffMsg, RepoModel, Tab};
use crate::widgets::virtual_list::Port;

fn sized(ui: f32) -> Look {
    Look {
        ui,
        mono: ui + 1.0,
        ..Look::DEFAULT
    }
}

const MAIN_MIN: f32 = 720.0 - crate::layout::RAIL_MIN - crate::layout::WORKSPACE_MIN;

fn view_with(model: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = model;
    (v, rt)
}

fn texts(el: Element<'_, Msg>, size: Size) -> Vec<(String, Rectangle)> {
    let mut ui = iced_test::Simulator::with_size(settings(), size, el);
    let mut seen = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content,
            visible_bounds: Some(shown),
            ..
        } = c
            && !content.trim().is_empty()
        {
            seen.push((content.to_owned(), shown));
        }
        None::<Find>
    });
    seen
}

fn stacked(
    comments: Vec<mono_core::domain::ReviewComment>,
    l: Look,
    width: f32,
) -> (RepoView, tokio::runtime::Runtime) {
    let (m, _) = reviewing(comments);
    let (mut v, rt) = view_with(m);
    let _ = v.apply(model::Msg::DiffView(DiffMsg::Layout {
        mode: Mode::Stacked,
        top: 0,
    }));
    v.follow(l);
    v.lists.diff.scrolled(Port {
        offset: 0.0,
        height: 500.0,
        width,
        content: 0.0,
    });
    v.refresh_cards();
    (v, rt)
}

#[test]
fn scene_a_card_sits_under_its_row_in_the_code_column_and_rows_below_shift() {
    for ui in [13.0, 16.0] {
        let l = sized(ui);
        let width = 600.0;
        let (v, _rt) = stacked(vec![comment(1, CommentSide::New, 3, "C")], l, width);
        let c = v.diff_frame(l).unwrap();
        let seen = texts(v.diff_rows(c), Size::new(width, 500.0));
        let at = |t: &str| {
            seen.iter()
                .find(|(s, _)| s == t)
                .map_or_else(|| panic!("{ui}: {t} not drawn in {seen:?}"), |(_, r)| *r)
        };
        let ys = |t: &str| -> Vec<f32> {
            seen.iter()
                .filter(|(s, _)| s == t)
                .map(|(_, r)| r.y)
                .collect()
        };
        let three = ys("3").into_iter().fold(f32::MIN, f32::max);
        let four = ys("4").into_iter().fold(f32::MAX, f32::min);
        let meta = at("line 3 · new · 1 h ago");
        let body = at("note 1");
        assert!(meta.y > three && body.y > meta.y, "{ui}: under its row");
        assert!(four > body.y, "{ui}: the next row below the card");
        let (left, w) = card_box(Mode::Stacked, CommentSide::New, width, l);
        for r in [meta, body] {
            assert!(
                r.x >= left && r.x + r.width <= left + w,
                "{ui}: {r:?} in the code column"
            );
        }
        let h = v.diff_pane.cards.laid[0].height;
        let shift = four - three - l.row_h();
        assert!(
            (shift - h).abs() < 1.0,
            "{ui}: rows below move by {h}, not {shift}"
        );
    }
}

#[test]
fn scene_a_side_by_side_card_sits_under_its_row_in_its_half() {
    for ui in [13.0, 16.0] {
        let l = sized(ui);
        let width = 600.0;
        let (m, _) = reviewing(vec![comment(1, CommentSide::New, 3, "C")]);
        let (mut v, _rt) = view_with(m);
        let _ = v.apply(model::Msg::DiffView(DiffMsg::Layout {
            mode: Mode::Mirror,
            top: 0,
        }));
        v.follow(l);
        v.lists.diff.scrolled(Port {
            offset: 0.0,
            height: 500.0,
            width,
            content: 0.0,
        });
        v.refresh_cards();
        let c = v.diff_frame(l).unwrap();
        assert_eq!(c.mode, Mode::Mirror);
        let seen = texts(v.diff_rows(c), Size::new(width, 500.0));
        let at = |t: &str| {
            seen.iter()
                .find(|(s, _)| s == t)
                .map_or_else(|| panic!("{ui}: {t} not drawn in {seen:?}"), |(_, r)| *r)
        };
        let ys = |t: &str| -> Vec<f32> {
            seen.iter()
                .filter(|(s, _)| s == t)
                .map(|(_, r)| r.y)
                .collect()
        };
        let three = ys("3");
        assert!(
            three.windows(2).all(|w| (w[0] - w[1]).abs() < 0.5),
            "{ui}: one row"
        );
        let four = ys("4").into_iter().fold(f32::MAX, f32::min);
        let (meta, body) = (at("line 3 · new · 1 h ago"), at("note 1"));
        assert!(
            meta.y > three[0] && body.y > meta.y && four > body.y,
            "{ui}: under"
        );
        let (left, w) = card_box(Mode::Mirror, CommentSide::New, width, l);
        assert!(left > width / 2.0, "{ui}: the new side's half");
        for r in [meta, body] {
            assert!(r.x >= left && r.x + r.width <= left + w, "{ui}: {r:?}");
        }
        let h = v.diff_pane.cards.laid[0].height;
        assert!(
            (four - three[0] - l.row_h() - h).abs() < 1.0,
            "{ui}: shift {h}"
        );
    }
}

#[test]
fn scene_a_narrow_card_cuts_its_meta_from_the_end() {
    for ui in [13.0, 16.0] {
        let l = sized(ui);
        let width = 240.0;
        let (v, _rt) = stacked(vec![comment(1, CommentSide::New, 3, "C")], l, width);
        let c = v.diff_frame(l).unwrap();
        let seen = texts(v.diff_rows(c), Size::new(width, 500.0));
        let meta = seen
            .iter()
            .find(|(s, _)| s.starts_with("line "))
            .unwrap_or_else(|| panic!("{ui}: {seen:?}"));
        assert!(meta.0.ends_with('…'), "{ui}: {}", meta.0);
        assert!(meta.1.x + meta.1.width <= width, "{ui}: {:?}", meta.1);
    }
}

#[test]
fn scene_the_toolbar_keeps_sync_rightmost_with_the_comment_tools() {
    let mut gone = comment(2, CommentSide::New, 1, "zzz");
    gone.path = "gone.txt".into();
    for ui in [13.0, 16.0] {
        let l = sized(ui);
        let (mut v, _rt) =
            view_with(reviewing(vec![comment(1, CommentSide::New, 3, "C"), gone.clone()]).0);
        v.follow(l);
        v.lists.diff.scrolled(Port {
            offset: 0.0,
            height: 400.0,
            width: MAIN_MIN,
            content: 0.0,
        });
        let Some(DiffKey::Session(id)) = v.model.diff_state.selection else {
            unreachable!("the review is shown")
        };
        let seen = texts(v.review_pane(l, id), Size::new(MAIN_MIN, 600.0));
        let at = |t: &str| {
            seen.iter()
                .find(|(s, _)| s == t)
                .map_or_else(|| panic!("{ui}: {t} not drawn in {seen:?}"), |(_, r)| *r)
        };
        let sync = at(crate::views::repo::review_view::SYNC);
        let chat = at(&ph(Ui::ChatCircle));
        let send = at(&ph(Ui::PaperPlaneRight));
        let count = at("2");
        let bar = |r: &Rectangle| (r.center_y() - sync.center_y()).abs() < 2.0;
        let cut = !seen.iter().any(|(t, r)| bar(r) && t.contains(OUTDATED));
        assert!(cut, "{ui}: the outdated part is cut first");
        assert!(
            chat.x < count.x && count.x < send.x && send.x < sync.x,
            "{ui}: order"
        );
        assert!(sync.x + sync.width <= MAIN_MIN, "{ui}: inside {sync:?}");
        assert!(
            (send.center_y() - sync.center_y()).abs() < 2.0,
            "{ui}: one row"
        );
        for (t, r) in &seen {
            assert!(
                r.x >= 0.0 && r.x + r.width <= MAIN_MIN + 0.5,
                "{ui}: {t} {r:?}"
            );
        }
    }
}

#[test]
fn a_wide_toolbar_counts_the_outdated_comments() {
    let mut gone = comment(2, CommentSide::New, 1, "zzz");
    gone.path = "gone.txt".into();
    let l = Look::DEFAULT;
    let (mut v, _rt) = view_with(reviewing(vec![gone]).0);
    let Some(DiffKey::Session(id)) = v.model.diff_state.selection else {
        unreachable!("the review is shown")
    };
    let port = |width| Port {
        offset: 0.0,
        height: 400.0,
        width,
        content: 0.0,
    };
    v.lists.diff.scrolled(port(800.0));
    let seen = texts(v.review_pane(l, id), Size::new(800.0, 400.0));
    assert!(seen.iter().any(|(t, _)| t == "1 · 1 outdated"), "{seen:?}");
}

#[test]
fn a_line_number_press_asks_for_a_card_at_the_pair_it_was_drawn_at() {
    let l = Look::DEFAULT;
    let (v, _rt) = stacked(Vec::new(), l, 600.0);
    let c = v.diff_frame(l).unwrap();
    assert_eq!(c.review.map(|r| r.1), Some(PAIR));
    let mut sim = simulator(v.diff_rows(c));
    sim.click("3").unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        matches!(
            &sent[..],
            [Msg::Model(model::Msg::Review(ReviewMsg::Gutter { pair: PAIR, row, .. }))] if *row > 0
        ),
        "{sent:?}"
    );
}

#[test]
fn the_editing_card_opens_under_its_row_and_holds_the_draft() {
    let l = Look::DEFAULT;
    let (mut v, _rt) = stacked(Vec::new(), l, 600.0);
    v.lists.diff.scrolled(Port {
        offset: 0.0,
        height: 2.0 * l.row_h(),
        width: 600.0,
        content: 0.0,
    });
    let Some(DiffKey::Session(id)) = v.model.diff_state.selection else {
        unreachable!("the review is shown")
    };
    let doc = v.model.diff_state.diff.get().unwrap().clone();
    let row = (0..doc.len(Mode::Stacked))
        .rfind(|r| model::cell_of(&doc, Mode::Stacked, *r, CommentSide::New).is_some())
        .unwrap();
    let press = ReviewMsg::Gutter {
        session: id,
        pair: PAIR,
        row,
        side: CommentSide::New,
    };
    let _ = v.apply(model::Msg::Review(press));
    assert_eq!(v.diff_pane.box_seq, Some(1), "the box follows the draft");
    let n = doc.len(Mode::Stacked);
    let shown = v.model.shown().unwrap();
    assert_eq!(shown.count(), n + 1);
    let pos = shown.extras().next().unwrap().0;
    let extra = v.diff_extras(&shown);
    assert!(
        v.lists.diff.visible_sparse(n + 1, &extra).contains(&pos),
        "revealed"
    );
    assert!((v.diff_pane.cards.laid[0].height - editing_height(l)).abs() < 0.01);
    let _ = v.update(Msg::CommentBox(text_editor::Action::Edit(
        text_editor::Edit::Insert('x'),
    )));
    let draft = v.model.review(id).unwrap().draft.clone().unwrap();
    assert_eq!(draft.text, "x", "the model keeps the text");
    let c = v.diff_frame(l).unwrap();
    let mut sim = simulator(v.diff_rows(c));
    sim.click("Save").unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        matches!(
            &sent[..],
            [Msg::Model(model::Msg::Review(ReviewMsg::SaveDraft {
                pair: PAIR,
                ..
            }))]
        ),
        "{sent:?}"
    );
}

#[test]
fn send_puts_the_block_in_the_threads_composer_and_shows_it() {
    let (m, id) = reviewing(vec![comment(1, CommentSide::Old, 3, "c")]);
    let (mut v, _rt) = view_with(m);
    let tab = v.session_page.seat_agent(
        crate::views::session::model::Header::default(),
        None,
        Vec::new(),
    );
    v.session_page.model.set_session(tab, id);
    let _ = v.apply(model::Msg::Review(ReviewMsg::Send {
        session: id,
        pair: PAIR,
    }));
    let text = v.session_page.composer_text(tab).unwrap();
    assert_eq!(
        text.trim_end(),
        "## Review comments\n- letters.txt:3 (old, unstaged)\n  > c\n  note 1"
    );
    assert!(v.model.tabs.shows(&Tab::Session), "the thread is shown");
    assert_eq!(v.session_page.model.active, Some(tab));
    assert!(
        !v.model.review(id).unwrap().writing,
        "no repository: the mark ends"
    );
}

#[test]
fn send_without_a_live_thread_is_refused_with_its_reason() {
    let (m, id) = reviewing(vec![comment(1, CommentSide::Old, 3, "c")]);
    let (mut v, _rt) = view_with(m);
    let _ = v.apply(model::Msg::Review(ReviewMsg::Send {
        session: id,
        pair: PAIR,
    }));
    let r = v.model.review(id).unwrap();
    assert_eq!(r.notice.as_ref().map(|n| n.1.as_str()), Some(ENDED));
    assert!(!r.writing && !v.model.tabs.shows(&Tab::Session));
    assert_eq!(send_refusal(1, false), Some(ENDED));
    assert_eq!(send_refusal(0, true), Some(NOTHING_TO_SEND));
    assert_eq!(send_refusal(2, true), None);
}

#[test]
fn next_comment_puts_the_next_card_at_the_top() {
    let l = Look::DEFAULT;
    let comments = vec![
        comment(1, CommentSide::New, 3, "C"),
        comment(2, CommentSide::New, 6, "f"),
    ];
    let (mut v, _rt) = stacked(comments, l, 600.0);
    v.lists.diff.scrolled(Port {
        offset: 0.0,
        height: 60.0,
        width: 600.0,
        content: 0.0,
    });
    let shown = v.model.shown().unwrap();
    let cards: Vec<usize> = shown.extras().map(|(p, _)| p).collect();
    assert_eq!(cards.len(), 2);
    let extra = v.diff_extras(&shown);
    let n = shown.count();
    let _ = v.update(Msg::NextComment);
    assert_eq!(v.lists.diff.visible_sparse(n, &extra).start, cards[0]);
    let _ = v.update(Msg::NextComment);
    assert_eq!(v.lists.diff.visible_sparse(n, &extra).start, cards[1]);
}

#[test]
fn a_body_wraps_at_words_and_a_cut_last_line_ends_in_an_ellipsis() {
    let m = |t: &str| crate::widgets::virtual_list::px(t.chars().count(), 10.0);
    assert_eq!(wrap("one two three", 70.0, &m, 6), ["one two", "three"]);
    assert_eq!(wrap("a\n\nb\n", 70.0, &m, 6), ["a", "", "b"]);
    let long = wrap(&"word ".repeat(30), 100.0, &m, 2);
    assert_eq!(long.len(), 2);
    assert!(long[1].ends_with('…') && m(&long[1]) <= 100.0, "{long:?}");
    let word = wrap("abcdefghijklmnop", 50.0, &m, 6);
    assert_eq!(word, ["abcd…"]);
}

#[test]
fn a_card_box_is_inside_its_sides_code_column() {
    let l = Look::DEFAULT;
    let (left, w) = card_box(Mode::Stacked, CommentSide::Old, 600.0, l);
    assert!((left - (BAR_W + 2.0 * NO_W + l.mono)).abs() < 0.01);
    assert!((left + w - (600.0 - kit::card::PAD)).abs() < 0.01);
    let (old, ow) = card_box(Mode::Mirror, CommentSide::Old, 601.0, l);
    let (new, nw) = card_box(Mode::Mirror, CommentSide::New, 601.0, l);
    assert!((old - (BAR_W + NO_W)).abs() < 0.01);
    assert!(old + ow <= 300.0 && new >= 301.0 && new + nw <= 601.0);
    assert!((ow - nw).abs() < 0.01, "both halves alike");
    assert!((text_room(100.0) - (100.0 - 2.0 * kit::card::PAD)).abs() < 0.01);
    assert!((boot_width(l) - l.ui * BOOT_EMS).abs() < 0.01);
    assert!(
        boot_width(sized(16.0)) > boot_width(l),
        "it follows the font"
    );
}

#[test]
fn a_card_is_as_tall_as_its_lines_and_an_outdated_one_adds_its_line() {
    let l = Look::DEFAULT;
    let one = card_height(l, 1, false);
    assert!((card_height(l, 3, false) - one - 2.0 * line_h(l)).abs() < 0.01);
    assert!((card_height(l, 1, true) - one - GAP - meta_h(l)).abs() < 0.01);
    assert!(editing_height(l) > l.row_h() * AREA_ROWS);
    let big = sized(16.0);
    assert!(card_height(big, 1, false) > one, "it follows the font");
}

#[test]
fn the_words_of_the_tools_and_the_meta() {
    assert_eq!(count_label(3, 1, true), "3 · 1 outdated");
    assert_eq!(
        count_label(3, 1, false),
        "3",
        "the outdated part goes first"
    );
    assert_eq!(count_label(3, 0, true), "3");
    assert_eq!(send_tip(1), "Send 1 comment to agent");
    assert_eq!(send_tip(4), "Send 4 comments to agent");
    let (m, _) = reviewing(vec![comment(1, CommentSide::Old, 3, "c")]);
    let card = &m.review_shown().unwrap().1.comments[0];
    assert_eq!(meta_words(card), "line 3 · old · 1 h ago");
}

#[test]
fn ctrl_enter_saves_esc_cancels_and_other_keys_edit() {
    use iced::keyboard::{Key, Modifiers};
    use iced::widget::text_editor::Status;
    let kp = |key: Key, modifiers| KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: Status::Focused { is_hovered: false },
    };
    let id = SessionId::new();
    let enter = Key::Named(Named::Enter);
    let is = |b: Option<Binding<Msg>>, want: &str| match b {
        Some(Binding::Custom(Msg::Model(model::Msg::Review(m)))) => {
            format!("{m:?}").starts_with(want)
        }
        _ => false,
    };
    assert!(is(
        comment_keys(id, PAIR, kp(enter.clone(), Modifiers::COMMAND)),
        "SaveDraft"
    ));
    assert!(is(
        comment_keys(id, PAIR, kp(Key::Named(Named::Escape), Modifiers::empty())),
        "CancelDraft"
    ));
    assert!(matches!(
        comment_keys(id, PAIR, kp(enter, Modifiers::empty())),
        Some(Binding::Enter)
    ));
}

#[test]
fn an_outdated_card_shows_its_tag_and_line_and_a_gone_file_its_note() {
    let l = Look::DEFAULT;
    let mut gone = comment(2, CommentSide::New, 1, "zzz");
    gone.path = "gone.txt".into();
    let (v, _rt) = stacked(
        vec![comment(1, CommentSide::New, 3, "no longer"), gone],
        l,
        600.0,
    );
    let c = v.diff_frame(l).unwrap();
    let seen = texts(v.diff_rows(c), Size::new(600.0, 900.0));
    let has = |t: &str| seen.iter().any(|(s, _)| s == t);
    assert!(has(OUTDATED) && has("no longer") && has("zzz"), "{seen:?}");
    assert!(has("1 outdated comment"), "{seen:?}");
    let y = |t: &str| seen.iter().find(|(s, _)| s == t).unwrap().1.y;
    assert!(
        y("1 outdated comment") < y("zzz"),
        "the note, then the card"
    );
}

#[test]
fn editing_a_card_opens_its_body_in_its_place() {
    let l = Look::DEFAULT;
    let (mut v, _rt) = stacked(vec![comment(1, CommentSide::New, 3, "C")], l, 600.0);
    let Some(DiffKey::Session(session)) = v.model.diff_state.selection else {
        unreachable!("the review is shown")
    };
    let doc = v.model.review(session).unwrap().doc.clone().unwrap();
    let id = doc.comments[0].comment.id;
    let _ = v.apply(model::Msg::Review(ReviewMsg::EditComment {
        session,
        pair: PAIR,
        id,
    }));
    v.refresh_cards();
    let draft = v.model.review(session).unwrap().draft.clone().unwrap();
    assert_eq!(draft.text, "note 1", "the body to edit");
    let c = v.diff_frame(l).unwrap();
    let mut sim = simulator(v.diff_rows(c));
    assert!(sim.find("Save").is_ok(), "the editing card is drawn");
}

#[test]
fn a_card_is_drawn_before_the_list_has_a_width() {
    let l = Look::DEFAULT;
    let (m, _) = reviewing(vec![comment(1, CommentSide::New, 3, "C")]);
    let (mut v, _rt) = view_with(m);
    let _ = v.apply(model::Msg::DiffView(DiffMsg::Layout {
        mode: Mode::Stacked,
        top: 0,
    }));
    v.follow(l);
    assert!(v.lists.diff.width().is_none(), "no width yet");
    v.refresh_cards();
    let c = v.diff_frame(l).unwrap();
    let seen = texts(v.diff_rows(c), Size::new(600.0, 500.0));
    assert!(seen.iter().any(|(s, _)| s == "note 1"), "{seen:?}");
}

#[test]
fn typing_in_the_editing_card_reaches_the_comment_box() {
    let l = Look::DEFAULT;
    let (mut v, _rt) = stacked(Vec::new(), l, 600.0);
    v.lists.diff.scrolled(Port {
        offset: 0.0,
        height: 2.0 * l.row_h(),
        width: 600.0,
        content: 0.0,
    });
    let Some(DiffKey::Session(id)) = v.model.diff_state.selection else {
        unreachable!("the review is shown")
    };
    let doc = v.model.diff_state.diff.get().unwrap().clone();
    let row = (0..doc.len(Mode::Stacked))
        .rfind(|r| model::cell_of(&doc, Mode::Stacked, *r, CommentSide::New).is_some())
        .unwrap();
    let press = ReviewMsg::Gutter {
        session: id,
        pair: PAIR,
        row,
        side: CommentSide::New,
    };
    let _ = v.apply(model::Msg::Review(press));
    let c = v.diff_frame(l).unwrap();
    let mut sim = simulator(v.diff_rows(c));
    let save = sim.find("Save").unwrap().bounds();
    sim.point_at(iced::Point::new(save.x - 150.0, save.y - 2.0 * save.height));
    sim.simulate(iced_test::simulator::click());
    sim.typewrite("q");
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        sent.iter().any(|m| matches!(m, Msg::CommentBox(_))),
        "{sent:?}"
    );
}

fn key_press(
    key: iced::keyboard::Key,
    physical: iced::keyboard::key::Code,
    focused: bool,
) -> iced::widget::text_editor::KeyPress {
    use iced::keyboard::{Modifiers, key::Physical};
    use iced::widget::text_editor::{KeyPress, Status};
    KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(physical),
        modifiers: Modifiers::COMMAND,
        text: None,
        status: if focused {
            Status::Focused { is_hovered: false }
        } else {
            Status::Active
        },
    }
}

#[test]
fn the_comment_box_saves_and_cancels_only_while_focused() {
    use iced::keyboard::{Key, key::Code};
    let session = mono_core::domain::SessionId::new();
    let enter = || Key::Named(Named::Enter);
    let esc = || Key::Named(Named::Escape);
    assert!(comment_keys(session, PAIR, key_press(enter(), Code::Enter, false)).is_none());
    assert!(comment_keys(session, PAIR, key_press(esc(), Code::Escape, false)).is_none());
    assert!(comment_keys(session, PAIR, key_press(enter(), Code::Enter, true)).is_some());
}
