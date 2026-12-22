use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::text::Wrapping;
use iced::widget::{column, row, text_editor};
use iced::{Element, Length, Task};
use mono_git::ops::OpRequest;
use mono_git::state::Snapshot;

use super::follow::Follow;
use super::model::{self, Effect, Group, Section, TreeId};
use super::{Msg, RepoView, SessionState, jobs};
use crate::icons::ui::Ui;
use crate::kit;
use crate::theme::{self, Look, color};

pub(crate) const STALE: &str = "The worktree changed: look again";
pub(crate) const BUSY: &str = "An action on the worktree is running";
pub(crate) const DISCARD: &str = "Discard";
pub(crate) const CANCEL: &str = "Cancel";

#[derive(Debug, Default)]
pub(crate) struct Acts {
    pub(crate) discard: Option<String>,
    pub(crate) busy: bool,
    pub(crate) notice: Option<String>,
    pub(crate) said: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum FollowMsg {
    Stage(u64, String),
    Unstage(u64, String),
    StageAll(u64),
    Discard(u64, String),
    DiscardYes(u64),
    DiscardNo,
    Done(u64, Result<String, String>),
}

impl From<FollowMsg> for Msg {
    fn from(m: FollowMsg) -> Self {
        Msg::Follow(m)
    }
}

pub(crate) fn to_follow(epoch: u64) -> impl Fn(Msg) -> Msg {
    move |m| match m {
        Msg::Model(m) => Msg::FollowModel(epoch, m),
        Msg::Editor(a) => Msg::FollowEditor(epoch, a),
        other => other,
    }
}

pub(crate) fn row_actions<'a>(l: Look, id: &TreeId, generation: u64) -> Option<Element<'a, Msg>> {
    let tool = |g: Ui, tip: &str, m: FollowMsg| {
        kit::button::tool_button(l, g, tip.to_owned(), Some(Msg::Follow(m)))
    };
    match id {
        TreeId::Section(Group::Changes) => {
            Some(tool(Ui::Plus, "Stage all", FollowMsg::StageAll(generation)))
        }
        TreeId::File { section, path, .. } => match section {
            Section::Staged => {
                let m = FollowMsg::Unstage(generation, path.clone());
                Some(tool(Ui::Minus, "Unstage", m))
            }
            Section::Unstaged | Section::Untracked => {
                let stage = FollowMsg::Stage(generation, path.clone());
                let discard = FollowMsg::Discard(generation, path.clone());
                Some(
                    row![
                        tool(Ui::ArrowCounterClockwise, DISCARD, discard),
                        tool(Ui::Plus, "Stage", stage),
                    ]
                    .into(),
                )
            }
            Section::Conflicted => None,
        },
        TreeId::Section(_) | TreeId::Dir(..) => None,
    }
}

pub(crate) fn same_state(a: &Snapshot, b: &Snapshot) -> bool {
    let b = Snapshot {
        generation: a.generation,
        ..b.clone()
    };
    *a == b
}

fn unstaged_paths(snap: &Snapshot) -> Vec<String> {
    let changed = snap
        .unstaged
        .iter()
        .flat_map(|c| std::iter::once(c.path.clone()).chain(c.from.clone()));
    changed.chain(snap.untracked.iter().cloned()).collect()
}

fn mr_died() -> model::MrEnd {
    model::MrEnd {
        end: model::OpEnd::Failed(model::ErrorCard::died()),
        created: None,
    }
}

impl RepoView {
    pub(super) fn follow_msg(&mut self, m: FollowMsg) -> Task<Msg> {
        match m {
            FollowMsg::Stage(g, path) => self.follow_op(g, OpRequest::Stage { paths: vec![path] }),
            FollowMsg::Unstage(g, path) => {
                self.follow_op(g, OpRequest::Unstage { paths: vec![path] })
            }
            FollowMsg::StageAll(g) => {
                let paths = self
                    .session_state
                    .fresh(g)
                    .map(|(snap, ..)| unstaged_paths(&snap));
                match paths {
                    Ok(paths) if !paths.is_empty() => self.follow_op(g, OpRequest::Stage { paths }),
                    Ok(_) => Task::none(),
                    Err(why) => self.session_state.follow_say(why),
                }
            }
            FollowMsg::Discard(g, path) => {
                if let Err(why) = self.session_state.fresh(g) {
                    return self.session_state.follow_say(why);
                }
                if let Some(f) = self.session_state.follow.as_mut() {
                    f.act.discard = Some(path);
                }
                Task::none()
            }
            FollowMsg::DiscardYes(g) => {
                let path = self
                    .session_state
                    .follow
                    .as_mut()
                    .and_then(|f| f.act.discard.take());
                match path {
                    Some(p) => self.follow_op(g, OpRequest::Discard { paths: vec![p] }),
                    None => Task::none(),
                }
            }
            FollowMsg::DiscardNo => {
                if let Some(f) = self.session_state.follow.as_mut() {
                    f.act.discard = None;
                }
                Task::none()
            }
            FollowMsg::Done(epoch, r) => {
                if let Some(f) = self
                    .session_state
                    .follow
                    .as_mut()
                    .filter(|f| f.epoch() == epoch)
                {
                    f.act.busy = false;
                    match r {
                        Ok(t) => f.act.said = (!t.is_empty()).then_some(t),
                        Err(e) => f.act.notice = Some(e),
                    }
                }
                Task::none()
            }
        }
    }

    fn follow_op(&mut self, generation: u64, req: OpRequest) -> Task<Msg> {
        let (snap, path, epoch) = match self.session_state.fresh(generation) {
            Ok(v) => v,
            Err(why) => return self.session_state.follow_say(why),
        };
        let policy = self.model.policy();
        if let Some(f) = self.session_state.follow.as_mut() {
            f.act.busy = true;
            f.act.notice = None;
            f.act.said = None;
        }
        self.jobs().with_session(
            move |s| {
                let title = format!("{:?} failed", req.op());
                s.apply_audited(&path, &snap, &policy, &req)
                    .map(|_| String::new())
                    .map_err(|e| model::ErrorCard::op(&title, &e).detail)
            },
            move |r| FollowMsg::Done(epoch, r.unwrap_or_else(|| Err("the job died".into()))).into(),
        )
    }

    pub(super) fn follow_apply(&mut self, epoch: u64, msg: model::Msg) -> Task<Msg> {
        let Some(f) = self
            .session_state
            .follow
            .as_mut()
            .filter(|f| f.epoch() == epoch)
        else {
            return Task::none();
        };
        let fx = f.model.update(msg);
        if f.model.message_epoch() != f.message_epoch {
            f.message_epoch = f.model.message_epoch();
            f.message = text_editor::Content::with_text(f.model.message());
        }
        let at = f.checkout();
        Task::batch(
            fx.into_iter()
                .map(|e| self.follow_effect(epoch, at.clone(), e))
                .collect::<Vec<_>>(),
        )
    }

    pub(super) fn follow_editor(&mut self, epoch: u64, action: text_editor::Action) -> Task<Msg> {
        let Some(f) = self
            .session_state
            .follow
            .as_mut()
            .filter(|f| f.epoch() == epoch)
        else {
            return Task::none();
        };
        let edit = action.is_edit();
        f.message.perform(action);
        if edit {
            let text = f.message.text();
            self.follow_apply(epoch, model::Msg::MessageEdited(text))
        } else {
            Task::none()
        }
    }

    pub(super) fn follow_branches(&mut self) -> Task<Msg> {
        match self.session_state.follow.as_ref() {
            Some(f) if self.model.branch_state.branches.get().is_some() => {
                self.follow_apply(f.epoch(), model::Msg::TasksChanged)
            }
            _ => Task::none(),
        }
    }

    fn follow_effect(&mut self, epoch: u64, at: Option<jobs::Checkout>, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        let back = move |m: M| Msg::FollowModel(epoch, m);
        let Some(at) = at else {
            return Task::none();
        };
        match e {
            Effect::PanelOp(snap, policy, req) => self.jobs().with_session(
                move |s| jobs::panel_op_in(s, &at, &snap, &policy, req),
                move |r| {
                    back(M::PanelEnd(r.unwrap_or_else(|| {
                        model::OpEnd::Failed(model::ErrorCard::died())
                    })))
                },
            ),
            Effect::PushMr(work) => {
                let runners = self.env.runners.clone();
                self.jobs().with_session(
                    move |s| jobs::push_mr_in(s, &at, &runners, &work),
                    move |r| back(M::MrEnd(Box::new(r.unwrap_or_else(mr_died)))),
                )
            }
            Effect::LoadBranches(snap, read) => {
                let g = snap.generation;
                match self.model.branch_state.branches.get() {
                    Some(d) => {
                        let mut d = (**d).clone();
                        d.read = read;
                        Task::done(back(M::Branches(g, Ok(Arc::new(d)))))
                    }
                    None => Task::none(),
                }
            }
            Effect::OpenUrl(url) => self.effect(Effect::OpenUrl(url)),
            Effect::Generate(kind) => {
                let tab = self.session_state.follow.as_ref().map(|f| f.target.tab);
                self.generate_task(tab, kind, back)
            }
            _ => Task::none(),
        }
    }

    pub(super) fn follow_acts<'a>(&'a self, l: Look, f: &'a Follow) -> Element<'a, Msg> {
        let mut col = column![].spacing(6).width(Length::Fill);
        let Some(doc) = f.doc.as_deref() else {
            return col.into();
        };
        let g = doc.generation;
        if let Some(n) = &f.act.notice {
            col = col.push(say(l, n, theme::ERROR));
        }
        if let Some(n) = &f.act.said {
            col = col.push(say(l, n, l.ink_muted()));
        }
        if let Some(path) = &f.act.discard {
            col = col.push(ask(
                l,
                &format!("Discard the changes to {path}?"),
                (DISCARD, FollowMsg::DiscardYes(g)),
                FollowMsg::DiscardNo,
            ));
        }

        for (ix, e) in f.model.errors.iter().enumerate() {
            col = col.push(super::error_card(l, Some(ix), e).map(to_follow(f.epoch())));
        }
        for part in self.commit_area(l, &f.model, &f.message) {
            col = col.push(part.map(to_follow(f.epoch())));
        }
        if f.act.busy {
            col = col.push(say(l, "running…", l.ink_muted()));
        }
        col.into()
    }
}

impl SessionState {
    fn fresh(&self, generation: u64) -> Result<(Arc<Snapshot>, PathBuf, u64), String> {
        let f = self.follow.as_ref().ok_or(STALE)?;
        if f.act.busy || f.model.panel().is_some_and(|p| p.running) {
            return Err(BUSY.to_owned());
        }
        let doc = f.doc.as_ref().ok_or(STALE)?;
        let snap = f.latest().ok_or(STALE)?;
        if doc.generation != generation || !same_state(&doc.snapshot, &snap) {
            return Err(STALE.to_owned());
        }
        Ok((snap, f.target.path.clone(), f.epoch()))
    }

    fn follow_say(&mut self, why: String) -> Task<Msg> {
        if let Some(f) = self.follow.as_mut() {
            f.act.notice = Some(why);
        }
        Task::none()
    }
}

fn say<'a>(l: Look, text: &str, tone: u32) -> Element<'a, Msg> {
    l.text(text.to_owned())
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

fn ask<'a>(l: Look, q: &str, (yes, m): (&str, FollowMsg), no: FollowMsg) -> Element<'a, Msg> {
    column![
        say(l, q, l.ink()),
        row![
            kit::button::primary(l, yes.to_owned(), Some(Msg::Follow(m))),
            kit::button::secondary(l, CANCEL, Some(Msg::Follow(no))),
        ]
        .spacing(6),
    ]
    .spacing(4)
    .into()
}
