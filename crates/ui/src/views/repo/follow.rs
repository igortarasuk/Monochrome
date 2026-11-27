use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Element, Length, Task};
use mono_core::domain::SessionId;
use mono_core::events::Event;
use mono_git::base::remote_for;
use mono_git::read::{self, ReadError};
use mono_git::run::Git;
use mono_git::state::{Change, ChangeKind, Snapshot};

use super::diff::DiffKey;
use super::explorer_view::{
    boxed_letter, committed_letter, has_ring, lead, letter, name_colour, ring, state_letter,
};
use super::model::{
    self, ExplorerDoc, ExplorerId, Layout, LayoutInput, Listing, Mark, TreeDoc, TreeId,
};
use super::{List, Msg, RepoView, died, faint, jobs};
use crate::icons::{self, ui::Ui};
use crate::kit;
use crate::kit::row::{RowState, caret, list_button};
use crate::tabs::Tab;
use crate::theme::{self, Look, color};
use crate::views::session::{self, model::TabId};
use crate::widgets::tree::Row;

pub(crate) const LABEL: &str = "Session worktree";
pub(crate) const REVIEW: &str = "Review";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) tab: TabId,
    pub(crate) session: SessionId,
    pub(crate) path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FollowDoc {
    pub(crate) seq: u64,
    pub(crate) generation: u64,
    pub(crate) head: String,
    pub(crate) changed: usize,
    pub(crate) branch: Option<String>,
    pub(crate) ahead: Option<u64>,
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) tree: TreeDoc,
    pub(crate) committed: Vec<Row<TreeId>>,
    pub(crate) committed_changes: Vec<Change>,
    pub(crate) committed_marks: HashMap<String, Mark>,
    pub(crate) files: ExplorerDoc,
}

impl FollowDoc {
    fn shown(&self) -> usize {
        self.tree.rows.len() + self.committed.len()
    }

    fn folded(&self, open: &HashSet<TreeId>, done: &HashSet<TreeId>) -> Self {
        Self {
            tree: model::tree_doc(&self.snapshot, open, Layout::Tree),
            committed: committed_rows(self.committed_changes.clone(), done),
            ..self.clone()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fold {
    Open,
    Done,
}

pub(crate) const COMMITTED: &str = "Committed on the branch";

#[derive(Debug)]
pub(crate) struct Follow {
    pub(crate) target: Target,
    watched: Option<Arc<jobs::Watched>>,
    pub(crate) doc: Option<Arc<FollowDoc>>,
    pub(crate) error: Option<String>,
    pub(crate) expanded: BTreeSet<String>,
    pub(crate) folded: (HashSet<TreeId>, HashSet<TreeId>),
    epoch: u64,
    seq: u64,
    reading: Option<u64>,
    pub(crate) act: super::follow_act::Acts,
    pub(crate) model: model::RepoModel,
    pub(crate) message: iced::widget::text_editor::Content,
    pub(crate) message_epoch: u32,
}

impl Follow {
    fn new(target: Target, epoch: u64) -> Self {
        Self {
            target,
            watched: None,
            doc: None,
            error: None,
            expanded: BTreeSet::new(),
            folded: (HashSet::new(), HashSet::new()),
            epoch,
            seq: 0,
            reading: None,
            act: super::follow_act::Acts::default(),
            model: model::RepoModel::for_worktree(),
            message: iced::widget::text_editor::Content::new(),
            message_epoch: 0,
        }
    }
}

impl Follow {
    pub(crate) fn latest(&self) -> Option<Arc<Snapshot>> {
        Some(self.watched.as_ref()?.handle.latest())
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(crate) fn checkout(&self) -> Option<jobs::Checkout> {
        Some(jobs::Checkout {
            root: self.target.path.clone(),
            handle: self.watched.as_ref()?.handle.clone(),
        })
    }
}

fn listing(git: &Git, root: &Path, rel: &str) -> Result<Option<Vec<read::DirEntry>>, String> {
    match read::list_dir(git, root, rel) {
        Ok(v) => Ok(Some(v)),
        Err(ReadError::Io { source, .. })
            if matches!(
                source.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(format!("cannot list {rel:?}: {e}")),
    }
}

pub(crate) fn read(
    git: &Git,
    root: &Path,
    snap: &Arc<Snapshot>,
    (expanded, default): (&BTreeSet<String>, &str),
    seq: u64,
) -> Result<FollowDoc, String> {
    let mut listings = HashMap::new();
    let dirs = std::iter::once("").chain(expanded.iter().map(String::as_str));
    for rel in dirs {
        if let Some(entries) = listing(git, root, rel)? {
            let l = Listing {
                generation: snap.generation,
                seq,
                entries: Arc::new(entries),
                base: Some(snap.clone()),
            };
            listings.insert(rel.to_owned(), l);
        }
    }
    let changes = committed(git, root, snap, default).unwrap_or_default();
    let input = LayoutInput {
        generation: snap.generation,
        seq,
        snapshot: snap.clone(),
        listings,
        expanded: expanded.clone(),
        show_ignored: false,
    };
    Ok(FollowDoc {
        seq,
        generation: snap.generation,
        head: model::chip_words(&snap.head),
        changed: jobs::uncommitted(snap),
        branch: match &snap.head {
            mono_git::state::HeadState::OnBranch { name } => Some(name.clone()),
            _ => None,
        },
        ahead: ahead_of(git, root, default),
        snapshot: snap.clone(),
        tree: model::tree_doc(snap, &HashSet::<TreeId>::new(), Layout::Tree),
        committed_marks: model::change_marks(&changes),
        committed: committed_rows(changes.clone(), &HashSet::new()),
        committed_changes: changes,
        files: model::layout(&input),
    })
}

fn committed_rows(changes: Vec<Change>, folded: &HashSet<TreeId>) -> Vec<Row<TreeId>> {
    if changes.is_empty() {
        return Vec::new();
    }
    let only = Snapshot {
        unstaged: changes,
        ..Snapshot::no_repo(0)
    };
    let mut rows = model::tree_doc(&only, folded, Layout::Tree).rows;
    for r in &mut rows {
        if matches!(r.id, TreeId::Section(_)) {
            COMMITTED.clone_into(&mut r.label);
        }
    }
    rows
}

fn committed(git: &Git, root: &Path, snap: &Snapshot, default: &str) -> Option<Vec<Change>> {
    let wait = std::time::Duration::from_secs(10);
    let tracked = snap.upstream.clone().filter(|_| !snap.upstream_gone);
    let against = tracked
        .or_else(|| remote_for(git, root, default).map(|r| format!("{r}/{default}")))
        .unwrap_or_else(|| default.to_owned());
    let argv = ["merge-base", "--end-of-options", "HEAD", &against];
    let out = git.run(root, &argv, wait).ok()?;
    let base = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let argv = [
        "--no-optional-locks",
        "diff",
        "--name-status",
        "-z",
        "-M",
        "--end-of-options",
        &base,
        "HEAD",
        "--",
    ];
    let out = git.run(root, &argv, wait).ok()?;
    Some(name_status(&out.stdout))
}

pub(crate) fn name_status(raw: &[u8]) -> Vec<Change> {
    let mut words = raw
        .split(|b| *b == 0)
        .map(|w| String::from_utf8_lossy(w).into_owned());
    let mut out = Vec::new();
    while let Some(status) = words.next() {
        let Some(code) = status.chars().next() else {
            break;
        };
        let kind = match code {
            'A' => ChangeKind::Added,
            'D' => ChangeKind::Deleted,
            'R' | 'C' => ChangeKind::Renamed,
            'T' => ChangeKind::TypeChanged,
            _ => ChangeKind::Modified,
        };
        let from = matches!(code, 'R' | 'C').then(|| words.next()).flatten();
        let Some(path) = words.next() else {
            break;
        };
        out.push(Change { path, kind, from });
    }
    out
}

fn ahead_of(git: &Git, root: &Path, default: &str) -> Option<u64> {
    let range = format!("{default}..HEAD");
    let argv = ["rev-list", "--count", "--end-of-options", &range];
    let out = git
        .run(root, &argv, std::time::Duration::from_secs(10))
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

pub(crate) fn changed_words(doc: Option<&FollowDoc>) -> Option<String> {
    doc.map(|d| format!("{} changed", d.changed))
}

fn change_row(
    l: Look,
    r: &Row<TreeId>,
    tab: TabId,
    (generation, fold): (Option<u64>, Fold),
) -> Element<'_, Msg> {
    let depth = r.depth.saturating_sub(1);
    let name = |tone: u32| {
        container(
            l.text(r.label.as_str())
                .color(color(tone))
                .wrapping(Wrapping::None),
        )
        .width(Length::Fill)
        .clip(true)
    };
    let (face, press): (Element<'_, Msg>, Option<Msg>) = match &r.id {
        TreeId::Section(_) => (name(theme::TEXT_MUTED).into(), None),
        TreeId::Dir(..) => {
            let icon = icons::folder(l, r.expanded, l.ui, false);
            let c = caret(l, true, r.expanded, None);
            (
                lead(l, depth, None, c, icon).push(name(theme::TEXT)).into(),
                Some(Msg::FollowFold(fold, r.id.clone())),
            )
        }
        TreeId::File { path, marker, .. } => {
            let icon = icons::view(l, icons::for_file(path, None), l.ui, false);
            let tone = theme::marker(marker);
            let c = caret(l, false, false, None);
            let face = lead(l, depth, None, c, icon)
                .push(name(tone))
                .push(state_letter(l, marker, tone));
            (face.into(), Some(Msg::FollowReview(tab, path.clone())))
        }
    };
    let button = list_button(l, face, RowState::Rest, press);
    let acts = generation.and_then(|g| super::follow_act::row_actions(l, &r.id, g));
    match acts {
        Some(acts) => row![button, acts].align_y(Vertical::Center).into(),
        None => button,
    }
}

fn file_row<'a>(
    l: Look,
    r: &'a Row<ExplorerId>,
    marks: &HashMap<String, Mark>,
) -> Element<'a, Msg> {
    let id = &r.id;
    let icon = if id.dir {
        icons::folder(l, r.expanded, l.ui, false)
    } else {
        icons::view(l, icons::for_file(&id.path, None), l.ui, false)
    };
    let c = caret(l, r.has_children, r.expanded, None);
    let name = l
        .text(r.label.as_str())
        .color(color(name_colour(id)))
        .wrapping(Wrapping::None);
    let mut named = row![name]
        .spacing(4)
        .align_y(iced::alignment::Vertical::Center);
    if has_ring(id, marks) {
        named = named.push(ring());
    }
    let mut face =
        lead(l, r.depth, None, c, icon).push(container(named).width(Length::Fill).clip(true));
    if let Some(mark) = committed_letter(id, marks) {
        face = face.push(boxed_letter(l, mark));
    }
    if let Some((mark, tone)) = letter(id) {
        face = face.push(state_letter(l, mark, tone));
    }
    let press = if id.dir {
        Msg::FollowToggle(id.path.clone())
    } else {
        Msg::FollowOpen(id.path.clone())
    };
    let press = Some(press);
    list_button(l, face, RowState::Rest, press)
}

impl RepoView {
    pub(super) fn follow_target(&self) -> Option<Target> {
        let page = &self.session_page.model;
        let tab = match self.model.tabs.active()? {
            Tab::Session => page.active?,
            Tab::Diff(DiffKey::Session(sid)) => page.tab_owning(*sid)?,
            Tab::Search => self.follow.as_ref()?.target.tab,
            Tab::File(rel) => {
                let f = self.follow.as_ref()?;
                self.inside_worktree(&f.target.path, rel)?;
                f.target.tab
            }
            _ => return None,
        };
        let w = page.agent(tab)?.worktree.as_ref()?;
        Some(Target {
            tab,
            session: w.session,
            path: w.path.clone(),
        })
    }

    fn worktree_rel(&self, wt: &Path) -> Option<String> {
        let rel = wt.strip_prefix(&self.path).ok()?.to_str()?;
        (!rel.is_empty()).then(|| rel.to_owned())
    }

    fn inside_worktree(&self, wt: &Path, rel: &str) -> Option<String> {
        let prefix = self.worktree_rel(wt)?;
        let inner = rel.strip_prefix(&prefix)?.strip_prefix('/')?;
        (!inner.is_empty()).then(|| inner.to_owned())
    }

    pub(super) fn worktree_file(&self, rel: &str) -> Option<(PathBuf, String)> {
        let page = &self.session_page.model;
        page.tabs.iter().find_map(|t| {
            let w = page.agent(t.id)?.worktree.as_ref()?;
            let inner = self.inside_worktree(&w.path, rel)?;
            Some((w.path.clone(), inner))
        })
    }

    pub(super) fn follow_open(&mut self, inner: &str) -> Task<Msg> {
        let wt = self.follow.as_ref().map(|f| f.target.path.clone());
        let Some(prefix) = wt.and_then(|w| self.worktree_rel(&w)) else {
            return Task::none();
        };
        self.apply(model::Msg::OpenWorktree(format!("{prefix}/{inner}")))
    }

    pub(super) fn follow_sync(&mut self) -> Task<Msg> {
        let want = self.follow_target();
        if self.follow.as_ref().map(|f| &f.target) == want.as_ref() {
            return Task::none();
        }
        let old = self.follow.take();
        let mut tasks = Vec::new();
        if let Some(o) = old {
            self.session_page.model.set_changed(o.target.tab, None);
            if let Some(w) = o.watched {
                tasks.push(self.drop_watched(w));
            }
        }
        if let Some(t) = want {
            self.follow_epoch += 1;
            let (epoch, path) = (self.follow_epoch, t.path.clone());
            self.follow = Some(Follow::new(t, epoch));
            tasks.push(self.with_session(
                move |s| jobs::watch(s, &path).map(Arc::new),
                move |r| Msg::FollowWatched(epoch, r.unwrap_or_else(died)),
            ));
        }
        tasks.push(self.search_rescope());
        tasks.push(self.term_follow());
        Task::batch(tasks)
    }

    fn drop_watched(&self, w: Arc<jobs::Watched>) -> Task<Msg> {
        Task::perform(self.pool.run(move || drop(w)), |_| ()).discard()
    }

    pub(super) fn follow_watched(
        &mut self,
        epoch: u64,
        r: Result<Arc<jobs::Watched>, model::ErrorCard>,
    ) -> Task<Msg> {
        let mine = self
            .follow
            .as_mut()
            .filter(|f| f.epoch == epoch && f.watched.is_none());
        let Some(f) = mine else {
            return match r {
                Ok(w) => self.drop_watched(w),
                Err(_) => Task::none(),
            };
        };
        match r {
            Ok(w) => {
                f.watched = Some(w);
                self.follow_read()
            }
            Err(e) => {
                f.error = Some(format!("{}: {}", e.title, e.detail));
                Task::none()
            }
        }
    }

    fn follow_read(&mut self) -> Task<Msg> {
        let Some(f) = self.follow.as_mut() else {
            return Task::none();
        };
        if f.watched.is_none() {
            return Task::none();
        }
        f.seq += 1;
        if f.reading.is_some() {
            return Task::none();
        }
        self.follow_issue()
    }

    fn follow_issue(&mut self) -> Task<Msg> {
        let Some(f) = self.follow.as_mut() else {
            return Task::none();
        };
        let Some(w) = &f.watched else {
            return Task::none();
        };
        let (seq, epoch) = (f.seq, f.epoch);
        f.reading = Some(seq);
        let (snap, path, expanded) = (w.handle.latest(), f.target.path.clone(), f.expanded.clone());
        self.with_session(
            move |s| {
                let default = &s.policy.default_branch;
                read(&s.git, &path, &snap, (&expanded, default), seq).map(Arc::new)
            },
            move |r| {
                let r = r.unwrap_or_else(|| Err("the read was lost".into()));
                Msg::FollowRead(epoch, seq, r)
            },
        )
    }

    pub(super) fn follow_done(
        &mut self,
        epoch: u64,
        seq: u64,
        r: Result<Arc<FollowDoc>, String>,
    ) -> Task<Msg> {
        let Some(f) = self.follow.as_mut() else {
            return Task::none();
        };
        if f.epoch != epoch || f.reading != Some(seq) {
            return Task::none();
        }
        f.reading = None;
        let mut rescope = Task::none();
        let mut card = Task::none();
        match r {
            Ok(doc) => {
                let n = doc.changed;
                let was = f.doc.as_ref().map(|d| d.snapshot.generation);
                let moved = was.is_some_and(|g| g != doc.snapshot.generation);
                let snap = doc.snapshot.clone();
                f.doc = Some(Arc::new(doc.folded(&f.folded.0, &f.folded.1)));
                f.error = None;
                let tab = f.target.tab;
                self.session_page.model.set_changed(tab, Some(n));
                card = self.follow_apply(epoch, model::Msg::Changed(snap));
                if moved {
                    rescope = self.search_rescope();
                }
            }
            Err(e) => f.error = Some(e),
        }
        let rescope = Task::batch([card, rescope]);
        let again = self.follow.as_ref().is_some_and(|f| f.seq != seq);
        if again {
            Task::batch([rescope, self.follow_issue()])
        } else {
            rescope
        }
    }

    pub(super) fn search_rescope(&mut self) -> Task<Msg> {
        self.search_stamp += 1;
        self.apply(model::Msg::Search(model::SearchMsg::Rescoped))
    }

    pub(super) fn follow_fold(&mut self, fold: Fold, id: TreeId) -> Task<Msg> {
        let Some(f) = self.follow.as_mut() else {
            return Task::none();
        };
        let set = match fold {
            Fold::Open => &mut f.folded.0,
            Fold::Done => &mut f.folded.1,
        };
        if !set.remove(&id) {
            set.insert(id);
        }
        if let Some(d) = &f.doc {
            f.doc = Some(Arc::new(d.folded(&f.folded.0, &f.folded.1)));
        }
        Task::none()
    }

    pub(super) fn follow_toggle(&mut self, dir: String) -> Task<Msg> {
        let Some(f) = self.follow.as_mut() else {
            return Task::none();
        };
        if !f.expanded.remove(&dir) {
            f.expanded.insert(dir);
        }
        self.follow_read()
    }

    pub(super) fn follow_bus(&mut self, event: &Event) -> Option<Task<Msg>> {
        let Event::RepoChanged { repo, .. } = event else {
            return None;
        };
        let w = self.follow.as_ref()?.watched.as_ref()?;
        (w.handle.id() == *repo).then(|| self.follow_read())
    }

    pub(super) fn follow_lag(&mut self) -> Task<Msg> {
        self.follow_read()
    }

    fn follow_label(l: Look, f: &Follow) -> Element<'_, Msg> {
        let doc = f.doc.as_deref();
        let head = match (doc, &f.error) {
            (Some(d), _) => d.head.clone(),
            (None, Some(_)) => "worktree not read".to_owned(),
            (None, None) => "reading…".to_owned(),
        };
        let mut line = row![
            crate::icons::ui::bare(Ui::GitBranch, l.icon_sm()).color(color(theme::ACCENT)),
            container(
                l.text(head)
                    .color(color(theme::TEXT_STRONG))
                    .wrapping(Wrapping::None)
            )
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(6)
        .height(l.ctrl())
        .align_y(Vertical::Center);
        if let Some(n) = changed_words(doc) {
            line = line.push(
                l.text(n)
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None),
            );
        }
        let review = Msg::Session(session::Msg::Review(f.target.tab));
        line = line.push(kit::button::secondary(l, REVIEW, Some(review)));
        let epoch = f.epoch;
        line = line.push(kit::button::icon_menu(l, Ui::DotsThree, move |p| {
            Msg::FollowModel(
                epoch,
                model::Msg::ChangesMenu {
                    target: model::ChangesTarget::More,
                    at: (p.x, p.y),
                },
            )
        }));
        let slot = f
            .target
            .path
            .file_name()
            .map_or_else(String::new, |n| format!("{LABEL} {}", n.to_string_lossy()));
        let mut col = column![
            l.text(slot)
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::None),
            line
        ]
        .spacing(2);
        if let Some(e) = &f.error {
            col = col.push(
                l.text(e.clone())
                    .size(l.meta())
                    .color(color(theme::ERROR))
                    .wrapping(Wrapping::WordOrGlyph),
            );
        }
        col.into()
    }

    pub(super) fn follow_changes<'a>(&'a self, l: Look, f: &'a Follow) -> Element<'a, Msg> {
        let tab = f.target.tab;
        let body: Element<'a, Msg> = match f.doc.as_deref() {
            None if f.error.is_some() => space().into(),
            None => faint(l, "reading the worktree…"),
            Some(d) if d.shown() == 0 => faint(l, "no changes in the worktree"),
            Some(d) => {
                let (rows, generation) = (d.tree.rows.as_slice(), d.generation);
                let done = d.committed.as_slice();
                self.follow_tree_list.view(
                    d.shown(),
                    move |ix| match rows.get(ix) {
                        Some(r) => change_row(l, r, tab, (Some(generation), Fold::Open)),
                        None => change_row(l, &done[ix - rows.len()], tab, (None, Fold::Done)),
                    },
                    |v| Msg::Scrolled(List::FollowTree, v),
                )
            }
        };
        let mut col = column![Self::follow_label(l, f)].spacing(4);
        if let Some(mr) = f.model.current_mr() {
            let epoch = f.epoch;
            let press = f.model.branches_live().then(|| {
                Msg::FollowModel(
                    epoch,
                    model::Msg::OpenMr {
                        generation: f.model.branches.generation(),
                        url: mr.url.clone(),
                    },
                )
            });
            col = col.push(super::mr_view::mr_chip(l, mr, press));
        }
        col.push(body)
            .push(self.follow_acts(l, f))
            .height(Length::Fill)
            .into()
    }

    pub(super) fn follow_files<'a>(&'a self, l: Look, f: &'a Follow) -> Element<'a, Msg> {
        let body: Element<'a, Msg> = match f.doc.as_deref() {
            None if f.error.is_some() => space().into(),
            None => faint(l, "listing the worktree…"),
            Some(d) if d.files.rows.is_empty() => faint(l, "empty directory"),
            Some(d) => {
                let rows = d.files.rows.as_slice();
                let marks = &d.committed_marks;
                self.follow_files_list.view(
                    rows.len(),
                    move |ix| file_row(l, &rows[ix], marks),
                    |v| Msg::Scrolled(List::FollowFiles, v),
                )
            }
        };
        let body = container(body).height(Length::Fill).width(Length::Fill);
        column![Self::follow_label(l, f), space().height(2), body]
            .spacing(4)
            .height(Length::Fill)
            .into()
    }
}

#[cfg(test)]
mod tests;
