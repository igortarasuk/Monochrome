use std::sync::Arc;

use mono_core::domain::{CommentSide, ReviewComment, ReviewCommentId, SessionId};
use mono_core::store::review_comments::New;

use super::super::diff::{CardAt, DiffDoc, DiffKey, Entry, Mode, Row};
use super::comments::{CommentCard, DRAFT_ID, NO_ROW, Place, hunk_text, neighbours};
use super::review::{CommentAct, Draft, Review, ReviewDoc, ReviewFx, Target};
use super::{Effect, ErrorCard, Focus, RepoModel};

pub(crate) const NOTHING_TO_SEND: &str = "no unsent comment to send";
pub(crate) const ENDED: &str = "the thread has ended";
pub(crate) const EMPTY: &str = "the comment is empty";
pub(crate) const DRAFT_DELETED: &str = "the comment is gone, its edit is closed";
pub(crate) const DRAFT_FOLDED: &str = "its file was folded, the edit is closed";
pub(crate) const WRITING: &str = "a comment is being written, try again";

fn anchor_of(doc: &DiffDoc, ix: usize) -> Option<String> {
    doc.lines.get(ix).map(|l| l.text.clone())
}

pub(crate) fn cell_of(
    doc: &DiffDoc,
    mode: Mode,
    row: usize,
    side: CommentSide,
) -> Option<(u32, usize)> {
    match (doc.rows(mode).get(row)?, side) {
        (Row::Pair { left, .. }, CommentSide::Old) => left.map(|c| (c.no, c.line)),
        (Row::Pair { right, .. }, CommentSide::New) => right.map(|c| (c.no, c.line)),
        (Row::Line { old, line, .. }, CommentSide::Old) => old.map(|n| (n, *line)),
        (Row::Line { new, line, .. }, CommentSide::New) => new.map(|n| (n, *line)),
        _ => None,
    }
}

fn file_end(doc: &DiffDoc, mode: Mode, file: usize) -> Option<usize> {
    let next = doc.header_row(mode, file + 1).unwrap_or(doc.len(mode));
    next.checked_sub(1)
}

fn card_at(doc: &DiffDoc, mode: Mode, place: Place, card: usize) -> Option<CardAt> {
    let after = match place {
        Place::Row(rows) => Some(rows[mode.ix()]).filter(|r| *r != NO_ROW)?.into(),
        Place::Outdated { file: Some(f) } => file_end(doc, mode, f),
        Place::Outdated { file: None } => None,
    };
    Some(CardAt { after, card })
}

fn block_of<'a>(cards: impl Iterator<Item = &'a CommentCard>) -> (String, Vec<ReviewCommentId>) {
    let (lines, ids): (Vec<_>, Vec<_>) = cards
        .map(|card| {
            let c = &card.comment;
            let line = mono_agents::context::CommentLine {
                id: c.id.0,
                path: c.path.clone(),
                side: c.side,
                line: c.line,
                part: c.part,
                anchor: c.anchor.clone(),
                body: c.body.clone(),
            };
            (line, c.id)
        })
        .unzip();
    (mono_agents::context::review_comments_block(&lines), ids)
}

impl RepoModel {
    pub(crate) fn review_shown(&self) -> Option<(&Review, &Arc<ReviewDoc>)> {
        let Some(DiffKey::Session(id)) = self.diff_state.selection else {
            return None;
        };
        let r = self.review(id)?;
        let doc = r.doc.as_ref()?;
        Arc::ptr_eq(&doc.diff, self.diff_state.diff.get()?).then_some((r, doc))
    }

    pub(crate) fn card_ats(&self, mode: Mode) -> Vec<CardAt> {
        let Some((r, doc)) = self.review_shown() else {
            return Vec::new();
        };
        let d = &doc.diff;
        let mut out: Vec<CardAt> = doc
            .comments
            .iter()
            .enumerate()
            .filter_map(|(card, c)| card_at(d, mode, c.at, card))
            .collect();
        let placed = r.draft.as_ref().and_then(|x| match (&x.target, x.placed) {
            (Target::New(_), Some((pair, at))) if pair == doc.pair() => Some(at),
            _ => None,
        });
        let draft = doc.comments.len();
        out.extend(placed.and_then(|at| card_at(d, mode, at, draft)));
        out
    }

    fn live_at(&mut self, session: SessionId, pair: (u64, u64)) -> Option<Arc<ReviewDoc>> {
        let live = self
            .review_live(session)
            .filter(|d| d.pair() == pair)
            .cloned();
        if live.is_none() {
            self.review_moved(session);
        }
        live
    }

    fn review_says(&mut self, session: SessionId, why: &str) {
        let latest = self.latest();
        if let Some(r) = self.review_mut(session) {
            r.notice = Some(((latest, r.wt_latest()), why.to_owned()));
        }
    }

    fn open_draft(
        &mut self,
        session: SessionId,
        (target, text): (Target, String),
        placed: Option<((u64, u64), Place)>,
    ) -> Vec<Effect> {
        let Some(r) = self.review_mut(session) else {
            return Vec::new();
        };
        r.drafts += 1;
        r.draft = Some(Draft {
            seq: r.drafts,
            target,
            text,
            placed,
        });
        vec![Effect::Focus(Focus::Comment)]
    }

    pub(super) fn close_lost_draft(&mut self, session: SessionId) {
        let Some(r) = self.review(session) else {
            return;
        };
        let (Some(d), Some(doc)) = (r.draft.as_ref(), r.doc.as_ref()) else {
            return;
        };
        let card = match &d.target {
            Target::Edit(id) => doc.comments.iter().position(|c| c.comment.id == *id),
            Target::New(_) if d.placed.is_some_and(|(p, _)| p == doc.pair()) => {
                Some(doc.comments.len())
            }
            Target::New(_) => return,
        };
        let why = match card {
            None => DRAFT_DELETED,
            Some(k) => {
                let shown = self
                    .review_shown()
                    .is_some_and(|(r, _)| r.session == session);
                let seen =
                    |s: super::super::diff::Shown| s.extras().any(|(_, e)| e == Entry::Card(k));
                if !shown || self.shown().is_none_or(seen) {
                    return;
                }
                DRAFT_FOLDED
            }
        };
        if let Some(r) = self.review_mut(session) {
            r.draft = None;
        }
        self.review_says(session, why);
    }

    pub(super) fn gutter(
        &mut self,
        session: SessionId,
        pair: (u64, u64),
        row: usize,
        side: CommentSide,
    ) -> Vec<Effect> {
        let Some(doc) = self.live_at(session, pair) else {
            return Vec::new();
        };
        let (mode, d) = (self.diff_state.mode(), &doc.diff);
        let found = cell_of(d, mode, row, side).zip(d.hunk_at(mode, row));
        let Some(((no, ix), (fi, hi))) = found else {
            return Vec::new();
        };
        let (Some(f), Some(&part), Some(anchor)) =
            (d.files.get(fi), doc.parts.get(fi), anchor_of(d, ix))
        else {
            return Vec::new();
        };
        let rows = [Mode::Mirror, Mode::Stacked].map(|m| doc.line_rows[m.ix()][ix]);
        let (anchor_before, anchor_after) = neighbours(d, &doc.line_rows, side, ix);
        let c = ReviewComment {
            id: DRAFT_ID,
            session,
            path: f.path().to_owned(),
            side,
            line: no,
            part,
            hunk: hunk_text(&f.hunks[hi]),
            anchor,
            anchor_before,
            anchor_after,
            body: String::new(),
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            edited_at: None,
            sent_at: None,
            outdated: false,
        };
        let placed = Some((pair, Place::Row(rows)));
        self.open_draft(session, (Target::New(Box::new(c)), String::new()), placed)
    }

    pub(super) fn edit_press(
        &mut self,
        session: SessionId,
        pair: (u64, u64),
        id: ReviewCommentId,
    ) -> Vec<Effect> {
        let Some(doc) = self.live_at(session, pair) else {
            return Vec::new();
        };
        let Some(card) = doc.comments.iter().find(|c| c.comment.id == id) else {
            return Vec::new();
        };
        let body = card.comment.body.clone();
        self.open_draft(session, (Target::Edit(id), body), None)
    }

    pub(super) fn write_press(
        &mut self,
        session: SessionId,
        pair: (u64, u64),
        seq: Option<u64>,
        act: CommentAct,
    ) -> Vec<Effect> {
        let Some(doc) = self.live_at(session, pair) else {
            return Vec::new();
        };
        if self.review(session).is_some_and(|r| r.writing) {
            self.review_says(session, WRITING);
            return Vec::new();
        }
        let Some(r) = self.review_mut(session) else {
            return Vec::new();
        };
        r.writing = true;
        vec![Effect::Review(ReviewFx::Comment {
            session,
            seq,
            act,
            doc,
        })]
    }

    pub(super) fn save_draft(&mut self, session: SessionId, pair: (u64, u64)) -> Vec<Effect> {
        let Some(d) = self.review(session).and_then(|r| r.draft.clone()) else {
            return Vec::new();
        };
        let body = d.text.trim().to_owned();
        if body.is_empty() {
            self.review_says(session, EMPTY);
            return Vec::new();
        }
        let act = match d.target {
            Target::New(boxed) => {
                let c = *boxed;
                if d.placed.is_none_or(|(p, _)| p != pair) {
                    self.review_moved(session);
                    return Vec::new();
                }
                CommentAct::Add(Box::new(New {
                    session,
                    path: c.path,
                    side: c.side,
                    line: c.line,
                    part: c.part,
                    hunk: c.hunk,
                    anchor: c.anchor,
                    anchor_before: c.anchor_before,
                    anchor_after: c.anchor_after,
                    body,
                    at: time::OffsetDateTime::UNIX_EPOCH,
                }))
            }
            Target::Edit(id) => CommentAct::Edit(id, body),
        };
        self.write_press(session, pair, Some(d.seq), act)
    }

    pub(super) fn commented(
        &mut self,
        session: SessionId,
        pair: (u64, u64),
        seq: Option<u64>,
        out: Result<Vec<CommentCard>, ErrorCard>,
    ) -> Vec<Effect> {
        let Some(r) = self.review_mut(session) else {
            return Vec::new();
        };
        r.writing = false;
        r.written += 1;
        let cards = match out {
            Ok(cards) => cards,
            Err(e) => {
                let why = e.title.clone();
                self.error(e);
                self.review_says(session, &why);
                return Vec::new();
            }
        };
        if seq.is_some() && r.draft.as_ref().map(|d| d.seq) == seq {
            r.draft = None;
        }
        match r.doc.as_ref() {
            Some(doc) if doc.pair() == pair => {
                let mut next = ReviewDoc::clone(doc);
                next.comments = cards;
                r.doc = Some(Arc::new(next));
                self.close_lost_draft(session);
                Vec::new()
            }
            _ => self.load_review(session).into_iter().collect(),
        }
    }

    pub(super) fn send_press(&mut self, session: SessionId, pair: (u64, u64)) -> Vec<Effect> {
        let Some(doc) = self.live_at(session, pair) else {
            return Vec::new();
        };
        if self.review(session).is_some_and(|r| r.writing) {
            self.review_says(session, WRITING);
            return Vec::new();
        }
        let (block, ids) = block_of(doc.unsent());
        if ids.is_empty() {
            self.review_says(session, NOTHING_TO_SEND);
            return Vec::new();
        }
        if let Some(r) = self.review_mut(session) {
            r.writing = true;
        }
        vec![Effect::Review(ReviewFx::Send {
            session,
            block,
            ids,
            doc,
        })]
    }
}

#[cfg(test)]
mod tests;
