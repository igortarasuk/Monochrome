use std::sync::Arc;

use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use iced::{Element, Length, Task};
use mono_core::domain::SessionId;
use mono_core::events::Event;

use super::model::{self, RangeRow, Review, ReviewDoc, ReviewFx, ReviewMsg, SyncEnd, SyncPlan};
use super::{List, Msg, RepoView, died, error_card, faint, jobs};
use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::kit::row::{GAP, RowState, fit_meta, two_line_room, two_line_row};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::widgets::virtual_list::px;

pub(crate) const SYNC: &str = "Sync";
pub(crate) const APPLIED: &str = "applied";
pub(crate) const EMPTY: &str = "empty";

fn plan_tip(p: &SyncPlan) -> String {
    match p {
        SyncPlan::FastForward { .. } => "Sync: fast-forward the checkout".into(),
        SyncPlan::Pick { oids, .. } if oids.len() == 1 => "Sync: pick 1 commit".into(),
        SyncPlan::Pick { oids, .. } => format!("Sync: pick {} commits", oids.len()),
    }
}

pub(crate) fn left_behind(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 uncommitted file stays in the worktree".into()),
        n => Some(format!("{n} uncommitted files stay in the worktree")),
    }
}

pub(crate) fn notes(l: Look, r: &Review, doc: &ReviewDoc) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    if r.syncing {
        out.push(("syncing…".to_owned(), l.ink_muted()));
    }
    if let Some(stop) = &r.stopped {
        let at = model::short_id(&stop.at);
        let line = format!("Sync stopped on {at}: resolve in Changes");
        out.push((line, theme::MODIFIED));
        if let Some(why) = &stop.why {
            out.push((why.clone(), theme::ERROR));
        }
    }
    if let Some((_, n)) = &r.notice {
        out.push((n.clone(), theme::ERROR));
    }
    if let Some(n) = left_behind(doc.uncommitted) {
        out.push((n, l.ink_muted()));
    }
    out
}

pub(crate) fn commit_row(l: Look, c: &RangeRow, width: f32) -> Element<'_, Msg> {
    let word = if c.empty {
        Some(EMPTY)
    } else {
        c.applied.then_some(APPLIED)
    };
    let tag_w = word.map_or(0.0, |w| kit::chip::tag_width(l, w, false) + GAP);
    let room = (two_line_room(l, width) - tag_w).max(0.0);
    let measure = |t: &str| ui_width(t, l.ui);
    let title = l
        .text(elide_to(&c.subject, room, &measure))
        .color(color(l.ink()))
        .wrapping(Wrapping::None);
    let short = model::short_id(&c.id);
    let meta = fit_meta(
        l,
        &[short.as_str(), c.author.as_str(), c.age.as_str()],
        room,
    );
    let lead = ui::bare(Ui::GitCommit, l.icon()).color(color(l.ink_muted()));
    let tag = word.map(|w| kit::chip::tag(l, None, w));
    two_line_row(
        l,
        lead.into(),
        title.into(),
        meta,
        tag,
        RowState::Rest,
        None,
    )
}

pub(crate) fn commits_height(n: usize, each: f32, room: f32) -> f32 {
    if n == 0 {
        return 0.0;
    }
    let half = crate::widgets::virtual_list::rows_in(room / 2.0, each, f32::floor).max(1);
    px(n.min(half), each)
}

impl RepoView {
    pub(super) fn review_pane(&self, l: Look, id: SessionId) -> Element<'_, Msg> {
        let m = &self.model;
        let Some(r) = m.review(id) else {
            return faint(l, "the review is closed");
        };
        let (Some(doc), Some(c)) = (r.doc.as_ref(), self.diff_frame(l)) else {
            if let Some(e) = &r.error {
                return error_card(l, None, e);
            }
            let what = if r.worktree.is_none() {
                "opening the session's worktree…"
            } else {
                "reading the session's work…"
            };
            return faint(l, what);
        };
        let tools = row![self.comment_tools(l, r, doc), self.sync_button(l, r, doc)]
            .spacing(8)
            .align_y(iced::alignment::Vertical::Center);
        let bar = self.diff_bar(c, Some(tools.into()));
        let mut col = column![bar].height(Length::Fill);
        for (line, tone) in notes(l, r, doc) {
            let t = l
                .text(line)
                .size(l.meta())
                .color(color(tone))
                .wrapping(Wrapping::WordOrGlyph);
            col = col.push(container(t).padding([4.0, theme::MAX_PAD]));
        }
        let lists = iced::widget::responsive(move |size| {
            let each = self.lists.review.row_height();
            let h = commits_height(doc.commits.len(), each, size.height);
            let list = self.diff_rows(c);
            if doc.commits.is_empty() {
                return list;
            }
            let commits = &doc.commits;
            let width = size.width;
            let rows = self.lists.review.view(
                commits.len(),
                move |ix| commit_row(l, &commits[ix], width),
                |v| Msg::Scrolled(List::Review, v),
            );
            column![container(rows).height(h), kit::line::hline(l), list].into()
        });
        col.push(lists).into()
    }

    fn sync_button<'a>(&self, l: Look, r: &Review, doc: &ReviewDoc) -> Element<'a, Msg> {
        let press: Msg = model::Msg::Review(ReviewMsg::Sync {
            session: r.session,
            pair: (doc.main_gen, doc.wt_gen),
        })
        .into();
        let (face, tip) = if r.syncing {
            (kit::button::primary(l, SYNC, None), "syncing…".to_owned())
        } else {
            match self.model.sync_offer(r.session) {
                Some(Ok(p)) => (kit::button::primary(l, SYNC, Some(press)), plan_tip(&p)),
                Some(Err(why)) => (
                    kit::button::primary_refused(l, SYNC, press),
                    why.to_string(),
                ),
                None => (kit::button::primary(l, SYNC, None), SYNC.to_owned()),
            }
        };
        let pos = iced::widget::tooltip::Position::Bottom;
        row![kit::tip::with_tip(l, face, tip, pos)].into()
    }

    pub(super) fn review_effect(&mut self, fx: ReviewFx) -> Task<Msg> {
        use model::Msg as M;
        match fx {
            ReviewFx::Watch { session, path } => self.jobs().with_session(
                move |s| jobs::watch(s, &path).map(Arc::new),
                move |r| Msg::Watched(session, r.unwrap_or_else(died)),
            ),
            ReviewFx::Unwatch(session) => self.unwatch(session),
            ReviewFx::Comment {
                session,
                seq,
                act,
                doc,
            } => self.comment_write(session, seq, act, doc),
            ReviewFx::Send {
                session,
                block,
                ids,
                doc,
            } => self.send_comments(session, (block, ids), doc),
            ReviewFx::Load {
                session,
                path,
                main,
                worktree,
                draft,
                written,
            } => {
                let pair = (main.generation, worktree.generation);
                self.jobs().with_session(
                    move |s| {
                        let snaps = (&*main, &*worktree);
                        jobs::review(s, session, &path, snaps, draft).map(Arc::new)
                    },
                    move |r| {
                        let out = r.unwrap_or_else(died);
                        let m = ReviewMsg::Loaded {
                            session,
                            pair,
                            written,
                            out,
                        };
                        M::Review(m).into()
                    },
                )
            }
            ReviewFx::Hunk {
                session,
                worktree,
                policy,
                doc,
                file,
                hunk,
            } => {
                let Some(w) = self.session_state.watched.get(&session).cloned() else {
                    return Task::none();
                };
                self.jobs().with_session(
                    move |s| jobs::review_hunk(s, &w, (&worktree, &policy), &doc, (file, hunk)),
                    move |r| {
                        let out = r.unwrap_or_else(died);
                        M::Review(ReviewMsg::HunkDone { session, out }).into()
                    },
                )
            }
            ReviewFx::Sync {
                session,
                main,
                policy,
                plan,
                tip,
            } => {
                let gate = self.wiring.gate.clone();
                self.jobs().with_session(
                    move |s| {
                        let at = (&*main, &policy);
                        jobs::run_sync(s, gate.as_deref(), session, at, (&plan, &tip))
                    },
                    move |r| {
                        let end = r.unwrap_or_else(|| SyncEnd::Failed(model::ErrorCard::died()));
                        M::Review(ReviewMsg::Synced { session, end }).into()
                    },
                )
            }
            ReviewFx::Refused { session, argv, why } => {
                let (Some(s), gate) = (self.session.clone(), self.wiring.gate.clone()) else {
                    return Task::none();
                };
                let run = move || jobs::sync_refused(&s, gate.as_deref(), session, (argv, &why));
                Task::perform(self.pool.run(run), |_| ()).discard()
            }
        }
    }

    fn unwatch(&mut self, session: SessionId) -> Task<Msg> {
        match self.session_state.watched.remove(&session) {
            Some(w) => Task::perform(self.pool.run(move || drop(w)), |_| ()).discard(),
            None => Task::none(),
        }
    }

    pub(super) fn watched(
        &mut self,
        session: SessionId,
        r: Result<Arc<jobs::Watched>, model::ErrorCard>,
    ) -> Task<Msg> {
        let out = match r {
            Ok(w) if self.model.review(session).is_some() => {
                let snap = w.handle.latest();
                let old = self.session_state.watched.insert(session, w);
                let drop_old = match old {
                    Some(o) => Task::perform(self.pool.run(move || drop(o)), |_| ()).discard(),
                    None => Task::none(),
                };
                return Task::batch([drop_old, self.apply_review(session, Ok(snap))]);
            }
            Ok(w) => {
                return Task::perform(self.pool.run(move || drop(w)), |_| ()).discard();
            }
            Err(e) => Err(e),
        };
        self.apply_review(session, out)
    }

    fn apply_review(
        &mut self,
        session: SessionId,
        out: Result<Arc<mono_git::state::Snapshot>, model::ErrorCard>,
    ) -> Task<Msg> {
        self.apply(model::Msg::Review(ReviewMsg::Watched { session, out }))
    }

    pub(super) fn review_bus(&mut self, event: &Event) -> Option<Task<Msg>> {
        let Event::RepoChanged { repo, .. } = event else {
            return None;
        };
        let (session, w) = self
            .session_state
            .watched
            .iter()
            .find(|(_, w)| w.handle.id() == *repo)?;
        let snapshot = w.handle.latest();
        let msg = ReviewMsg::Changed {
            session: *session,
            snapshot,
        };
        Some(self.apply(model::Msg::Review(msg)))
    }

    pub(super) fn review_lag(&mut self) -> Task<Msg> {
        let ids: Vec<SessionId> = self.session_state.watched.keys().copied().collect();
        let mut tasks = Vec::with_capacity(ids.len());
        for session in ids {
            let Some(w) = self.session_state.watched.get(&session) else {
                continue;
            };
            let snapshot = w.handle.latest();
            let msg = ReviewMsg::Changed { session, snapshot };
            tasks.push(self.apply(model::Msg::Review(msg)));
        }
        Task::batch(tasks)
    }
}

#[cfg(test)]
mod tests;
