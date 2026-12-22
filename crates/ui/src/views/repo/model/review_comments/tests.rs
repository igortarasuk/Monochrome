use super::super::fixtures::{PAIR, clean, comment, doc_with, kinds, load, reviewing};
use super::super::review::MOVED;
use super::super::{DiffMsg, Msg, ReviewMsg, place};
use super::*;
use crate::views::repo::diff::Entry;

fn row_of(m: &RepoModel, side: CommentSide, text: &str) -> usize {
    let doc = m.diff_state.diff.get().unwrap();
    let mode = m.diff_state.mode();
    (0..doc.len(mode))
        .find(|r| cell_of(doc, mode, *r, side).is_some_and(|(_, ix)| doc.lines[ix].text == text))
        .unwrap()
}

fn notice(m: &RepoModel, id: SessionId) -> Option<String> {
    m.review(id).unwrap().notice.clone().map(|n| n.1)
}

fn gutter(
    m: &mut RepoModel,
    id: SessionId,
    pair: (u64, u64),
    side: CommentSide,
    text: &str,
) -> Vec<Effect> {
    let row = row_of(m, side, text);
    m.update(Msg::Review(ReviewMsg::Gutter {
        session: id,
        pair,
        row,
        side,
    }))
}

#[test]
fn a_line_press_opens_a_draft_there_and_save_writes_it_once() {
    let (mut m, id) = reviewing(Vec::new());
    let fx = gutter(&mut m, id, PAIR, CommentSide::New, "C");
    assert_eq!(kinds(&fx), ["focus"], "the card takes the keys");
    let d = m.review(id).unwrap().draft.clone().unwrap();
    let Target::New(c) = &d.target else {
        panic!("{d:?}")
    };
    assert_eq!(
        (c.line, c.anchor.as_str(), c.side),
        (3, "C", CommentSide::New)
    );
    assert_eq!(c.hunk, "@@ -1,6 +1,6 @@");
    let around = (c.anchor_before.as_deref(), c.anchor_after.as_deref());
    assert_eq!(
        around,
        (Some("B"), Some("d")),
        "its neighbours on the new side"
    );
    let row = row_of(&m, CommentSide::New, "C");
    let ats = m.card_ats(m.diff_state.mode());
    assert_eq!(
        ats,
        [CardAt {
            after: Some(row),
            card: 0
        }],
        "under its row"
    );
    let shown = m.shown().unwrap();
    assert_eq!(
        shown.entry(shown.position(row).unwrap() + 1),
        Some(Entry::Card(0))
    );
    m.update(Msg::Review(ReviewMsg::DraftText {
        session: id,
        text: "  why upper case?\n".into(),
    }));
    let save = || {
        Msg::Review(ReviewMsg::SaveDraft {
            session: id,
            pair: PAIR,
        })
    };
    let fx = m.update(save());
    let [Effect::Review(ReviewFx::Comment { seq, act, doc, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!(*seq, Some(d.seq));
    assert_eq!(doc.pair(), PAIR, "tagged with the pair it was placed on");
    let CommentAct::Add(n) = act else {
        panic!("{act:?}")
    };
    assert_eq!(
        (n.body.as_str(), n.line, n.anchor.as_str()),
        ("why upper case?", 3, "C")
    );
    assert!(m.update(save()).is_empty(), "one write at a time");
    assert_eq!(notice(&m, id).as_deref(), Some(WRITING));
    let mut stored = comment(1, CommentSide::New, 3, "C");
    stored.session = id;
    let cards = doc_with(id, PAIR, vec![stored]).comments;
    let fx = m.update(Msg::Review(ReviewMsg::Commented {
        session: id,
        pair: PAIR,
        seq: Some(d.seq),
        out: Ok(cards),
    }));
    assert!(fx.is_empty());
    let r = m.review(id).unwrap();
    assert!(r.draft.is_none() && !r.writing, "its own draft ends");
    assert_eq!(r.doc.as_ref().unwrap().comments.len(), 1);
    assert_eq!(
        m.card_ats(m.diff_state.mode()).len(),
        1,
        "drawn from the shown doc"
    );
}

#[test]
fn an_empty_draft_is_refused_and_cancel_drops_it() {
    let (mut m, id) = reviewing(Vec::new());
    gutter(&mut m, id, PAIR, CommentSide::Old, "c");
    let fx = m.update(Msg::Review(ReviewMsg::SaveDraft {
        session: id,
        pair: PAIR,
    }));
    assert!(fx.is_empty());
    assert_eq!(notice(&m, id).as_deref(), Some(EMPTY));
    m.update(Msg::Review(ReviewMsg::CancelDraft(id)));
    assert!(m.review(id).unwrap().draft.is_none());
    assert!(m.card_ats(m.diff_state.mode()).is_empty());
}

#[test]
fn an_older_pair_result_is_dropped_and_a_newer_read_runs() {
    let (mut m, id) = reviewing(Vec::new());
    m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(clean("task", 6)),
    }));
    load(&mut m, id, doc_with(id, (2, 6), Vec::new()));
    let cards = doc_with(id, PAIR, vec![comment(1, CommentSide::New, 3, "C")]).comments;
    let fx = m.update(Msg::Review(ReviewMsg::Commented {
        session: id,
        pair: PAIR,
        seq: None,
        out: Ok(cards),
    }));
    assert_eq!(kinds(&fx), ["review"], "the store is read again");
    let doc = m.review(id).unwrap().doc.clone().unwrap();
    assert_eq!(doc.pair(), (2, 6));
    assert!(doc.comments.is_empty(), "older cards are not drawn");
    let e = ErrorCard::plain("Cannot read or write the review's comments", "locked");
    m.update(Msg::Review(ReviewMsg::Commented {
        session: id,
        pair: (2, 6),
        seq: None,
        out: Err(e),
    }));
    let said = notice(&m, id).unwrap();
    assert!(said.starts_with("Cannot read or write"), "{said}");
}

#[test]
fn a_press_on_an_older_pair_refuses_and_changes_nothing() {
    let (mut m, id) = reviewing(vec![comment(1, CommentSide::New, 3, "C")]);
    let old = (2, 4);
    let card = ReviewCommentId(1);
    let presses = [
        ReviewMsg::EditComment {
            session: id,
            pair: old,
            id: card,
        },
        ReviewMsg::DeleteComment {
            session: id,
            pair: old,
            id: card,
        },
        ReviewMsg::Send {
            session: id,
            pair: old,
        },
        ReviewMsg::SaveDraft {
            session: id,
            pair: old,
        },
    ];
    for p in presses {
        m.review_mut(id).unwrap().notice = None;
        let fx = m.update(Msg::Review(p.clone()));
        let r = m.review(id).unwrap();
        assert!(fx.is_empty() && r.draft.is_none() && !r.writing, "{p:?}");
        let said = notice(&m, id);
        assert!(said.as_deref() == Some(MOVED) || said.is_none(), "{p:?}");
    }
    assert!(gutter(&mut m, id, old, CommentSide::New, "C").is_empty());
    assert_eq!(notice(&m, id).as_deref(), Some(MOVED));
    m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(clean("task", 6)),
    }));
    assert!(
        gutter(&mut m, id, PAIR, CommentSide::New, "C").is_empty(),
        "not live"
    );
    assert!(m.review(id).unwrap().draft.is_none());
}

#[test]
fn a_fold_hides_a_card_with_its_file() {
    let (mut m, _) = reviewing(vec![comment(1, CommentSide::New, 3, "C")]);
    let cards = |m: &RepoModel| {
        let s = m.shown().unwrap();
        s.extras().filter(|(_, e)| *e == Entry::Card(0)).count()
    };
    assert_eq!(cards(&m), 1);
    m.update(Msg::DiffView(DiffMsg::FoldFile(0)));
    assert_eq!(cards(&m), 0, "folded with letters.txt");
    m.update(Msg::DiffView(DiffMsg::FoldFile(0)));
    assert_eq!(cards(&m), 1);
}

#[test]
fn outdated_cards_follow_their_file_or_the_end() {
    let mut gone = comment(2, CommentSide::New, 1, "a");
    gone.path = "gone.txt".into();
    let (m, _) = reviewing(vec![comment(1, CommentSide::New, 3, "no longer"), gone]);
    let mode = m.diff_state.mode();
    let doc = m.diff_state.diff.get().unwrap();
    let ats = m.card_ats(mode);
    let last = doc.len(mode) - 1;
    assert_eq!(
        ats,
        [
            CardAt {
                after: Some(last),
                card: 0
            },
            CardAt {
                after: None,
                card: 1
            }
        ]
    );
    let r = m.review_shown().unwrap().1;
    assert_eq!(r.outdated(), 2);
    let shown = m.shown().unwrap();
    let n = shown.count();
    assert_eq!(shown.entry(n - 2), Some(Entry::Note));
    assert_eq!(shown.entry(n - 1), Some(Entry::Card(1)));
}

#[test]
fn send_puts_the_unsent_placed_comments_in_one_block() {
    let mut done = comment(2, CommentSide::New, 3, "C");
    done.sent_at = Some(time::OffsetDateTime::UNIX_EPOCH);
    let comments = vec![
        comment(1, CommentSide::Old, 3, "c"),
        done,
        comment(3, CommentSide::New, 3, "gone"),
    ];
    let (mut m, id) = reviewing(comments);
    let fx = m.update(Msg::Review(ReviewMsg::Send {
        session: id,
        pair: PAIR,
    }));
    let [Effect::Review(ReviewFx::Send { ids, block, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!(ids, &[ReviewCommentId(1)], "unsent, placed only");
    assert_eq!(
        block,
        "## Review comments\n- letters.txt:3 (old, unstaged)\n  > c\n  note 1"
    );
    assert!(m.review(id).unwrap().writing);
    m.update(Msg::Review(ReviewMsg::SendRefused {
        session: id,
        why: ENDED.into(),
    }));
    assert!(!m.review(id).unwrap().writing);
    assert_eq!(notice(&m, id).as_deref(), Some(ENDED));
    let (mut none, id) = reviewing(vec![comment(3, CommentSide::New, 3, "gone")]);
    let press = Msg::Review(ReviewMsg::Send {
        session: id,
        pair: PAIR,
    });
    assert!(none.update(press).is_empty());
    assert_eq!(notice(&none, id).as_deref(), Some(NOTHING_TO_SEND));
}

#[test]
fn edit_opens_the_body_and_delete_asks_nothing() {
    let (mut m, id) = reviewing(vec![comment(1, CommentSide::New, 3, "C")]);
    let card = ReviewCommentId(1);
    let fx = m.update(Msg::Review(ReviewMsg::EditComment {
        session: id,
        pair: PAIR,
        id: card,
    }));
    assert_eq!(kinds(&fx), ["focus"]);
    let d = m.review(id).unwrap().draft.clone().unwrap();
    assert_eq!((d.target, d.text.as_str()), (Target::Edit(card), "note 1"));
    let fx = m.update(Msg::Review(ReviewMsg::SaveDraft {
        session: id,
        pair: PAIR,
    }));
    let [Effect::Review(ReviewFx::Comment { act, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!(*act, CommentAct::Edit(card, "note 1".into()));
    m.update(Msg::Review(ReviewMsg::Commented {
        session: id,
        pair: PAIR,
        seq: None,
        out: Ok(m.review(id).unwrap().doc.as_ref().unwrap().comments.clone()),
    }));
    assert!(m.review(id).unwrap().draft.is_some(), "not its draft: kept");
    let fx = m.update(Msg::Review(ReviewMsg::DeleteComment {
        session: id,
        pair: PAIR,
        id: card,
    }));
    let [Effect::Review(ReviewFx::Comment { act, seq, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!((act, seq), (&CommentAct::Delete(card), &None));
}

#[test]
fn a_draft_is_placed_again_on_each_newer_read() {
    let (mut m, id) = reviewing(Vec::new());
    gutter(&mut m, id, PAIR, CommentSide::New, "C");
    let seq = m.review(id).unwrap().draft.as_ref().unwrap().seq;
    let fx = m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(clean("task", 6)),
    }));
    let [
        Effect::Review(ReviewFx::Load {
            draft: Some((s, c)),
            ..
        }),
    ] = &fx[..]
    else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!((*s, c.anchor.as_str()), (seq, "C"), "the read places it");
    let mut doc = doc_with(id, (2, 6), Vec::new());
    let mut probe = c.clone();
    probe.line = 3;
    let placed = place(&[probe], &doc.diff, &doc.parts).remove(0);
    doc.draft = Some((seq, placed));
    assert!(load(&mut m, id, doc).is_empty());
    let d = m.review(id).unwrap().draft.clone().unwrap();
    assert_eq!(d.placed.map(|p| p.0), Some((2, 6)));
    assert_eq!(
        m.card_ats(m.diff_state.mode()).len(),
        1,
        "drawn on the new pair"
    );
    m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(clean("task", 7)),
    }));
    let fx = load(&mut m, id, doc_with(id, (2, 7), Vec::new()));
    assert_eq!(kinds(&fx), ["review"], "read without it: read again");
    assert!(
        m.card_ats(m.diff_state.mode()).is_empty(),
        "hidden until placed"
    );
}

#[test]
fn a_read_started_before_a_write_landed_is_dropped_and_read_again() {
    let (mut m, id) = reviewing(Vec::new());
    gutter(&mut m, id, PAIR, CommentSide::New, "C");
    m.update(Msg::Review(ReviewMsg::DraftText {
        session: id,
        text: "why?".into(),
    }));
    let save = m.update(Msg::Review(ReviewMsg::SaveDraft {
        session: id,
        pair: PAIR,
    }));
    assert_eq!(kinds(&save), ["comment"]);
    let read = m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(clean("task", 6)),
    }));
    let [Effect::Review(ReviewFx::Load { written, .. })] = &read[..] else {
        panic!("{:?}", kinds(&read))
    };
    let seq = m.review(id).unwrap().draft.as_ref().map(|d| d.seq);
    let cards = doc_with(id, PAIR, vec![comment(1, CommentSide::New, 3, "C")]).comments;
    m.update(Msg::Review(ReviewMsg::Commented {
        session: id,
        pair: PAIR,
        seq,
        out: Ok(cards),
    }));
    let doc = m.review(id).unwrap().doc.clone().unwrap();
    assert_eq!(doc.comments.len(), 1, "the write's answer is drawn");
    let stale = Arc::new(doc_with(id, (2, 6), Vec::new()));
    let fx = m.update(Msg::Review(ReviewMsg::Loaded {
        session: id,
        pair: (2, 6),
        written: *written,
        out: Ok(stale),
    }));
    assert_eq!(kinds(&fx), ["review"], "read again after the write");
    let doc = m.review(id).unwrap().doc.clone().unwrap();
    assert_eq!(doc.comments.len(), 1, "the new comment does not vanish");
    let [Effect::Review(ReviewFx::Load { written: now, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    let fresh = Arc::new(doc_with(
        id,
        (2, 6),
        vec![comment(1, CommentSide::New, 3, "C")],
    ));
    m.update(Msg::Review(ReviewMsg::Loaded {
        session: id,
        pair: (2, 6),
        written: *now,
        out: Ok(fresh),
    }));
    assert_eq!(m.review(id).unwrap().doc.as_ref().unwrap().pair(), (2, 6));
}

#[test]
fn an_edit_whose_card_is_deleted_or_folded_closes_with_a_notice() {
    let (mut m, id) = reviewing(vec![comment(1, CommentSide::New, 3, "C")]);
    let card = ReviewCommentId(1);
    let edit = |m: &mut RepoModel, id| {
        m.update(Msg::Review(ReviewMsg::EditComment {
            session: id,
            pair: PAIR,
            id: card,
        }))
    };
    edit(&mut m, id);
    m.update(Msg::Review(ReviewMsg::Commented {
        session: id,
        pair: PAIR,
        seq: None,
        out: Ok(Vec::new()),
    }));
    assert!(m.review(id).unwrap().draft.is_none(), "no Save on nothing");
    assert_eq!(notice(&m, id).as_deref(), Some(DRAFT_DELETED));
    let (mut m, id) = reviewing(vec![comment(1, CommentSide::New, 3, "C")]);
    edit(&mut m, id);
    assert!(m.review(id).unwrap().draft.is_some());
    m.update(Msg::DiffView(DiffMsg::FoldFile(0)));
    assert!(m.review(id).unwrap().draft.is_none());
    assert_eq!(notice(&m, id).as_deref(), Some(DRAFT_FOLDED));
    m.update(Msg::DiffView(DiffMsg::FoldFile(0)));
    gutter(&mut m, id, PAIR, CommentSide::New, "C");
    m.update(Msg::DiffView(DiffMsg::FoldAll));
    assert!(
        m.review(id).unwrap().draft.is_none(),
        "a new draft folds too"
    );
}
