//! Effects on files and the explorer: directory listings, the text of a file in the working tree, at
//! HEAD or committed, parse and layout work for open editors, saves, find, and the file-system
//! actions of the explorer.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use iced::Task;
use mono_core::domain::RepoId;
use mono_core::editor::find::FindJob;
use mono_core::editor::load::Loader;
use mono_core::editor::{CheckJob, HunkJob, MinimapJob, ParseJob, SaveJob};
use mono_core::environment::Launch;
use mono_core::layout::splits::Splits;

use super::Jobs;
use crate::views::repo::model::{self, ErrorCard, Tab};
use crate::views::repo::{Msg, died, jobs};
use model::Msg as M;

/// A file inside an agent's worktree: the worktree root and the path under it.
pub(super) type InWorktree = Option<(PathBuf, String)>;

pub(super) fn list_dir(j: &Jobs<'_>, (g, seq): (u64, u64), rel: String) -> Task<Msg> {
    let r2 = rel.clone();
    j.with_session(
        move |s| jobs::list_dir(s, &r2).map(|d| d.map(Arc::new)),
        move |r| M::Listed(g, seq, rel, r.unwrap_or_else(died)).into(),
    )
}

pub(super) fn layout_explorer(j: &Jobs<'_>, input: Box<model::LayoutInput>) -> Task<Msg> {
    let g = input.generation;
    j.run(
        move || model::layout(&input),
        move |d| match d {
            Some(d) => M::ExplorerLaid(g, Arc::new(d)).into(),
            None => M::OpDone(Err(ErrorCard::died())).into(),
        },
    )
}

pub(super) fn ignore_rules(
    j: &Jobs<'_>,
    g: u64,
    dir: String,
    names: Vec<(String, bool)>,
) -> Task<Msg> {
    let d2 = dir.clone();
    j.with_session(
        move |s| jobs::ignore_rules(s, &d2, &names),
        move |r| M::IgnoreRules(g, dir, r.unwrap_or_default()).into(),
    )
}

pub(super) fn fs_op(
    j: &Jobs<'_>,
    op: model::explorer_ops::FsOp,
    now: time::OffsetDateTime,
    env: &Launch,
) -> Task<Msg> {
    let asked = op.clone();
    let (data_home, home) = (env.data_home.clone(), env.home.clone());
    j.with_session(
        move |s| {
            let place = jobs::trash_place(data_home.as_deref(), home.as_deref(), now);
            jobs::run_fs(&s.root, &s.git, &op, &place)
        },
        move |r| {
            let r = r.unwrap_or(Err(model::explorer_ops::FsError::Died));
            M::FsDone(asked, r).into()
        },
    )
}

pub(super) fn open_path(j: &Jobs<'_>, rel: String, search_path: Option<OsString>) -> Task<Msg> {
    let Some(s) = j.session() else {
        return Task::none();
    };
    let target = if rel.is_empty() {
        s.root.clone()
    } else {
        s.root.join(rel)
    };
    j.run(
        move || jobs::open_url(&target.display().to_string(), search_path.as_deref()).map(drop),
        |r| M::UrlOpened(r.unwrap_or(Err("the open job died".into()))).into(),
    )
}

pub(super) fn open_url(j: &Jobs<'_>, url: String, search_path: Option<OsString>) -> Task<Msg> {
    j.run(
        move || jobs::open_url(&url, search_path.as_deref()).map(drop),
        |r| M::UrlOpened(r.unwrap_or(Err("the link job died".into()))).into(),
    )
}

pub(super) fn load_doc(j: &Jobs<'_>, rel: String) -> Task<Msg> {
    let r2 = rel.clone();
    j.with_session(
        move |s| jobs::open_doc(s, &r2),
        move |r| model::opened_msg(rel, r).into(),
    )
}

pub(super) fn load_step(j: &Jobs<'_>, rel: String, loader: &model::Handoff<Loader>) -> Task<Msg> {
    match loader.take() {
        Some(loader) => j.run(
            move || loader.next(),
            move |r| model::step_msg(rel, r).into(),
        ),
        None => Task::none(),
    }
}

pub(super) fn read_base(j: &Jobs<'_>, g: u64, rel: String, worktree: InWorktree) -> Task<Msg> {
    if let Some((wt, inner)) = worktree {
        return j.with_session(
            move |s| jobs::worktree_head_text(s, &wt, &inner),
            move |r| M::Base(g, rel, r.flatten()).into(),
        );
    }
    let r2 = rel.clone();
    j.with_session(
        move |s| jobs::head_text(s, &r2),
        move |r| M::Base(g, rel, r.flatten()).into(),
    )
}

pub(super) fn read_committed(
    j: &Jobs<'_>,
    g: u64,
    rel: String,
    spec: Option<String>,
    worktree: InWorktree,
) -> Task<Msg> {
    match (worktree, spec) {
        (Some((wt, inner)), _) => j.with_session(
            move |s| jobs::session_text(s, &wt, &inner),
            move |r| M::CommittedBase(g, rel, r.flatten()).into(),
        ),
        (None, Some(spec)) => j.with_session(
            move |s| jobs::committed_text(s, &spec),
            move |r| M::CommittedBase(g, rel, r.flatten()).into(),
        ),
        (None, None) => Task::done(M::CommittedBase(g, rel, None).into()),
    }
}

pub(super) fn parse(j: &Jobs<'_>, rel: String, work: ParseJob) -> Task<Msg> {
    j.run(
        move || work.run(),
        move |p| match p {
            Some(p) => M::Parsed(rel, Arc::new(p)).into(),
            None => M::JobLost(rel).into(),
        },
    )
}

pub(super) fn hunks(j: &Jobs<'_>, rel: String, work: HunkJob) -> Task<Msg> {
    j.run(
        move || work.run(),
        move |d| match d {
            Some(d) => M::HunksDone(rel, Arc::new(d)).into(),
            None => M::JobLost(rel).into(),
        },
    )
}

pub(super) fn minimap(j: &Jobs<'_>, rel: String, work: MinimapJob) -> Task<Msg> {
    j.run(
        move || work.run(),
        move |d| match d {
            Some(d) => M::MinimapDone(rel, Arc::new(d)).into(),
            None => M::JobLost(rel).into(),
        },
    )
}

pub(super) fn save(j: &Jobs<'_>, rel: String, work: SaveJob) -> Task<Msg> {
    let lost = work.lost();
    let Some(root) = j.session().map(|s| s.root.clone()) else {
        return Task::done(M::Saved(rel, lost).into());
    };
    let path = root.join(&rel);
    j.run(
        move || work.run(&path),
        move |r| M::Saved(rel, r.unwrap_or(lost)).into(),
    )
}

pub(super) fn find(j: &Jobs<'_>, group: u32, rel: String, work: FindJob) -> Task<Msg> {
    j.run(
        move || work.run(),
        move |f| match f {
            Some(f) => M::Found {
                group,
                rel,
                found: Arc::new(f),
            }
            .into(),
            None => M::FindLost(group).into(),
        },
    )
}

pub(super) fn check(j: &Jobs<'_>, rel: String, work: CheckJob) -> Task<Msg> {
    let Some(root) = j.session().map(|s| s.root.clone()) else {
        return Task::none();
    };
    let path = root.join(&rel);
    j.run(
        move || work.run(&path),
        move |c| match c {
            Some(c) => M::Checked(rel, Arc::new(c)).into(),
            None => M::JobLost(rel).into(),
        },
    )
}

pub(super) fn save_layout(
    j: &Jobs<'_>,
    db: PathBuf,
    (id, seq): (RepoId, u64),
    gate: Arc<std::sync::Mutex<u64>>,
    splits: Box<Splits<Tab>>,
) -> Task<Msg> {
    j.run(
        move || jobs::write_layout(&db, id, &splits, seq, &gate),
        |r| Msg::LayoutSaved(r.unwrap_or_else(|| Err("the layout writer stopped".into()))),
    )
}
