//! Runs the effects the model asks for. `RepoView::effect` is the table from an effect to the
//! module of its area; the areas are `git`, `files`, `documents`, `search`, `forge`, `lint` and
//! `screen`. An area function takes `Jobs`, the pool with the open session, plus the payload and
//! whatever else it reads, not the view.

mod documents;
mod files;
pub(super) mod forge;
mod git;
mod lint;
mod screen;
mod search;

use std::sync::Arc;

use iced::Task;

use super::jobs::Session;
use super::model::{self, Effect, ErrorCard};
use super::{Msg, RepoView, job};
use crate::pool::{Lane, Pool, Stale};

pub(super) use lint::LintWiring;

/// The jobs every snapshot reruns, each keyed by the snapshot generation. A newer snapshot
/// supersedes the older job of the same lane that has not started.
#[derive(Default)]
pub(super) struct Lanes {
    tree: Lane,
    log: Lane,
    diff: Lane,
    numstat: Lane,
    committed: Lane,
}

/// Where a job runs: the pool, and the repository session it reads. Without a session a job that
/// needs one is not started and its task is empty.
pub(super) struct Jobs<'a> {
    pool: &'a Pool,
    session: Option<&'a Arc<Session>>,
}

impl<'a> Jobs<'a> {
    pub(super) fn new(pool: &'a Pool, session: Option<&'a Arc<Session>>) -> Self {
        Self { pool, session }
    }

    pub(super) fn session(&self) -> Option<&'a Arc<Session>> {
        self.session
    }

    pub(super) fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        job(self.pool, f, done)
    }

    pub(super) fn in_lane<T: Send + 'static>(
        &self,
        lane: &Lane,
        key: u64,
        f: impl FnOnce(&Stale) -> Option<T> + Send + 'static,
        done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        self.pool.task_in(lane, key, f, done)
    }

    pub(super) fn with_session<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Session) -> T + Send + 'static,
        done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        match self.session.cloned() {
            Some(s) => self.run(move || f(&s), done),
            None => Task::none(),
        }
    }

    pub(super) fn with_session_in<T: Send + 'static>(
        &self,
        lane: &Lane,
        key: u64,
        f: impl FnOnce(&Session, &Stale) -> Option<T> + Send + 'static,
        done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        match self.session.cloned() {
            Some(s) => self.in_lane(lane, key, move |stale| f(&s, stale), done),
            None => Task::none(),
        }
    }
}

impl RepoView {
    pub(super) fn jobs(&self) -> Jobs<'_> {
        Jobs::new(&self.pool, self.session.as_ref())
    }

    pub(super) fn effect(&mut self, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        let j = Jobs::new(&self.pool, self.session.as_ref());
        let lanes = &self.lanes;
        match e {
            Effect::LoadTree(snap, collapsed, layout) => {
                git::load_tree(&j, lanes, snap, collapsed, layout)
            }
            Effect::Refold(g, doc, collapsed) => git::refold(&j, g, doc, collapsed),
            Effect::LoadLog(g, scope) => git::load_log(&j, lanes, g, scope),
            Effect::LoadBranches(snap, read) => git::load_branches(&j, lanes, snap, read),
            Effect::ReadPolicy => git::read_policy(&j),
            Effect::LoadDiff(g, key) => git::load_diff(&j, lanes, g, key),
            Effect::Op(snap, policy, req) => git::op(&j, snap, policy, req),
            Effect::PanelOp(snap, policy, req) => git::panel_op(&j, snap, policy, req),
            Effect::Resolve(snap) => self.resolve(snap),
            Effect::HunkPatch {
                snapshot,
                policy,
                doc,
                file,
                hunk,
            } => git::hunk_patch(&j, snapshot, policy, doc, (file, hunk)),
            Effect::Numstat(g) => git::numstat(&j, lanes, g),
            Effect::LoadDetail(id) => git::commit_detail(&j, id),
            Effect::FilterLog(work) => git::filter_log(&j, work),
            Effect::CommitMessage(oid) => git::commit_message(&j, oid),
            Effect::Blame(work) => git::blame(&j, work),
            Effect::Attach { branch, task, .. } => git::attach(&j, branch, task),
            Effect::Expand {
                doc,
                file,
                hunk,
                side,
            } if self.session.is_some() => git::expand(&j, doc, (file, hunk), side),
            Effect::Expand { doc, .. } => {
                let (base, out) = (doc, Err(ErrorCard::died()));
                self.apply(M::DiffView(model::DiffMsg::Expanded { base, out }))
            }
            Effect::DiffFind { doc, query, seq } => git::diff_find(&j, doc, query, seq),
            Effect::LoadStashes(g) => git::load_stashes(&j, g),
            Effect::StashStat(oid) => git::stash_stat(&j, oid),
            Effect::Stash(work) => git::stash(&j, work),

            Effect::ListDir(g, seq, rel) => files::list_dir(&j, (g, seq), rel),
            Effect::LayoutExplorer(input) => files::layout_explorer(&j, input),
            Effect::IgnoreRules(g, dir, names) => files::ignore_rules(&j, g, dir, names),
            Effect::Fs(op) => {
                let now = self.zone.to_local(time::OffsetDateTime::now_utc());
                files::fs_op(&j, op, now, &self.launch_env)
            }
            Effect::OpenPath(rel) => files::open_path(&j, rel, self.search_path.clone()),
            Effect::OpenUrl(url) => files::open_url(&j, url, self.search_path.clone()),
            Effect::LoadDoc(rel) => files::load_doc(&j, rel),
            Effect::LoadStep(rel, loader) => files::load_step(&j, rel, &loader),
            Effect::ReadBase(g, rel) => {
                let worktree = self.worktree_file(&rel);
                files::read_base(&j, g, rel, worktree)
            }
            Effect::ReadCommitted(g, rel, spec) => {
                let worktree = self.worktree_file(&rel);
                files::read_committed(&j, g, rel, spec, worktree)
            }
            Effect::Parse(rel, work) => files::parse(&j, rel, work),
            Effect::Hunks(rel, work) => files::hunks(&j, rel, work),
            Effect::Minimap(rel, work) => files::minimap(&j, rel, work),
            Effect::Save(rel, work) => files::save(&j, rel, work),
            Effect::Find(group, rel, work) => files::find(&j, group, rel, work),
            Effect::Check(rel, work) => files::check(&j, rel, work),
            Effect::SaveLayout(splits) => match self.db.clone() {
                Some(db) => {
                    self.layout_seq += 1;
                    let (id, seq) = (self.id, self.layout_seq);
                    files::save_layout(&j, db, (id, seq), self.layout_gate.clone(), splits)
                }
                None => Task::none(),
            },

            Effect::KeepPdfs(keep) => documents::keep_pdfs(&j, keep),
            Effect::OpenPdf(rel) => documents::open_pdf(&j, rel),
            Effect::DrawPdf { rel, page, scale } => documents::draw_pdf(&j, rel, page, scale),
            Effect::AllocPdf { rel, page, handle } => documents::alloc_pdf(rel, page, handle),
            Effect::PreviewParse(work) => documents::preview_parse(&j, work),
            Effect::PreviewCheck { rel, target } => documents::preview_check(&j, rel, target),

            Effect::ListFiles(g) => {
                let tree = self.follow.as_ref().map(|f| f.target.path.clone());
                search::list_files(&j, g, self.search_stamp, tree)
            }
            Effect::Search(work) => search::search(&j, work),
            Effect::ReadContext(work) => search::read_context(&j, work),
            Effect::Replace(work) => search::replace(&j, work),
            Effect::Rank(work) => search::rank(&j, work),

            Effect::PushMr(work) => forge::push_mr(&j, self.runners.clone(), work),
            Effect::Lint(ask) => self.lint_scan(ask),
            Effect::Review(fx) => self.review_effect(fx),
            Effect::Generate(kind) => self.generate_task(None, kind, Msg::Model),

            Effect::Focus(focus) => self.focus(focus),
            Effect::ScrollDiff(row, n) => self.scroll_diff(row, n),
            Effect::RevealHistory(ix, n) => self.history_list.reveal(ix, n),
            Effect::RevealSearch(row) => self.reveal_search(row),
            Effect::RevealFinder(ix, n) => self.finder_list.reveal(ix, n),
            Effect::Copy(rel) => self.copy_path(&rel),
            Effect::CopyText(text) => iced::clipboard::write(text),
            Effect::ShowIgnored(show) => Task::done(M::ShowIgnored(show).into()),
            Effect::Why(rel) => self.explain_ignored(&rel),
            Effect::OpenTerminal(rel) => self.open_terminal_at(&rel),
        }
    }
}

#[cfg(test)]
mod tests;
