//! Effects of project search and the file finder: the file list, text search with its context and
//! replace, and fuzzy ranking.

use std::sync::Arc;

use iced::Task;

use super::Jobs;
use crate::views::repo::model::{self, ContextJob, RankJob, ReplaceJob, SearchJob};
use crate::views::repo::{Msg, jobs};
use model::Msg as M;

/// The files of the project, or of a followed session's worktree, for the finder and the search
/// scope. The answer is scoped to the search that asked.
pub(super) fn list_files(
    j: &Jobs<'_>,
    g: u64,
    stamp: u64,
    tree: Option<std::path::PathBuf>,
) -> Task<Msg> {
    j.with_session(
        move |s| jobs::list_files_in(s, tree.as_deref()),
        move |r| {
            let r = r.unwrap_or_else(|| Err("the file list job stopped".into()));
            Msg::Scoped(stamp, Box::new(M::Search(model::SearchMsg::Listed(g, r))))
        },
    )
}

pub(super) fn search(j: &Jobs<'_>, work: Box<SearchJob>) -> Task<Msg> {
    let (seq, generation) = (work.seq, work.generation);
    j.with_session(
        move |s| jobs::run_search(&s.root, &work),
        move |r| {
            let out = r.unwrap_or_else(|| Err("the search job stopped".into()));
            let out = out.map(Arc::new);
            M::Search(model::SearchMsg::Done {
                seq,
                generation,
                out,
            })
            .into()
        },
    )
}

pub(super) fn read_context(j: &Jobs<'_>, work: Box<ContextJob>) -> Task<Msg> {
    let (seq, generation, path) = (work.seq, work.generation, work.path.clone());
    j.with_session(
        move |s| jobs::search_context(&s.root, &work),
        move |r| {
            let (lines, total) = r.flatten().unwrap_or_default();
            M::Search(model::SearchMsg::Context {
                seq,
                generation,
                path,
                lines,
                total,
            })
            .into()
        },
    )
}

pub(super) fn replace(j: &Jobs<'_>, work: Box<ReplaceJob>) -> Task<Msg> {
    j.with_session(
        move |s| jobs::search_replace(s, &work),
        |r| match r {
            Some((out, wait_for)) => M::Search(model::SearchMsg::Replaced { out, wait_for }).into(),
            None => M::Search(model::SearchMsg::Lost).into(),
        },
    )
}

pub(super) fn rank(j: &Jobs<'_>, work: Box<RankJob>) -> Task<Msg> {
    let (seq, generation, files) = (work.seq, work.generation, work.files.clone());
    j.run(
        move || model::rank(&work.query, &work.files, &work.recent),
        move |order| match order {
            Some(order) => M::Finder(model::FinderMsg::Ranked {
                seq,
                generation,
                files,
                order: Arc::new(order),
            })
            .into(),
            None => M::Finder(model::FinderMsg::Lost).into(),
        },
    )
}
