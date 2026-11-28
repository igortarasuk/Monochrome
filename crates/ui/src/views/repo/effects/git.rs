//! Effects that read or change the repository: the snapshot jobs on their lanes, operations and
//! panel steps, history reads, blame, attach and the stash list.

use std::collections::HashSet;
use std::sync::Arc;

use iced::Task;
use mono_core::domain::TaskId;
use mono_git::ops::{OpRequest, Policy};
use mono_git::read::RefScope;
use mono_git::state::Snapshot;

use super::{Jobs, Lanes};
use crate::views::repo::diff::{self, DiffDoc, DiffKey, Side};
use crate::views::repo::model::{self, ErrorCard, Layout, TreeDoc, TreeId};
use crate::views::repo::{Msg, died, jobs};
use model::Msg as M;

pub(super) fn load_tree(
    j: &Jobs<'_>,
    lanes: &Lanes,
    snap: Arc<Snapshot>,
    collapsed: HashSet<TreeId>,
    layout: Layout,
) -> Task<Msg> {
    let g = snap.generation;
    j.in_lane(
        &lanes.tree,
        g,
        move |_| Some(model::tree_doc(&snap, &collapsed, layout)),
        move |t| tree_msg(g, t),
    )
}

pub(super) fn refold(
    j: &Jobs<'_>,
    g: u64,
    doc: Arc<TreeDoc>,
    collapsed: HashSet<TreeId>,
) -> Task<Msg> {
    j.run(
        move || model::refold(&doc, &collapsed),
        move |t| tree_msg(g, t),
    )
}

fn tree_msg(g: u64, t: Option<TreeDoc>) -> Msg {
    match t {
        Some(t) => M::Tree(g, Arc::new(t)).into(),
        None => M::OpDone(Err(ErrorCard::died())).into(),
    }
}

pub(super) fn load_log(j: &Jobs<'_>, lanes: &Lanes, g: u64, scope: RefScope) -> Task<Msg> {
    j.with_session_in(
        &lanes.log,
        g,
        move |s, stale| jobs::log(s, scope, stale).map(|r| r.map(Arc::new)),
        move |r| M::Log(g, r.unwrap_or_else(died)).into(),
    )
}

pub(super) fn load_branches(
    j: &Jobs<'_>,
    lanes: &Lanes,
    snap: Arc<Snapshot>,
    read: u64,
) -> Task<Msg> {
    let g = snap.generation;
    let layer = snap.clone();
    let committed = j.with_session_in(
        &lanes.committed,
        g,
        move |s, _| Some(jobs::committed(s, &layer)),
        move |r| M::Committed(g, r.flatten()).into(),
    );
    let branches = j.with_session(
        move |s| {
            jobs::branches(s, &snap).map(|mut doc| {
                doc.read = read;
                Arc::new(doc)
            })
        },
        move |r| M::Branches(g, r.unwrap_or_else(died)).into(),
    );
    Task::batch([committed, branches])
}

pub(super) fn read_policy(j: &Jobs<'_>) -> Task<Msg> {
    j.with_session(jobs::read_policy, |r| match r {
        Some(p) => M::PolicyRead(p).into(),
        None => M::Branches(u64::MAX, Err(ErrorCard::died())).into(),
    })
}

pub(super) fn load_diff(j: &Jobs<'_>, lanes: &Lanes, g: u64, key: DiffKey) -> Task<Msg> {
    let k = key.clone();
    j.with_session_in(
        &lanes.diff,
        g,
        move |s, stale| jobs::diff(s, &k, stale).map(|r| r.map(Arc::new)),
        move |r| M::Diff(g, key, r.unwrap_or_else(died)).into(),
    )
}

pub(super) fn op(j: &Jobs<'_>, snap: Arc<Snapshot>, policy: Policy, req: OpRequest) -> Task<Msg> {
    j.with_session(
        move |s| jobs::op(s, &snap, &policy, req),
        move |r| M::OpDone(r.unwrap_or_else(died)).into(),
    )
}

pub(super) fn panel_op(
    j: &Jobs<'_>,
    snap: Arc<Snapshot>,
    policy: Policy,
    req: OpRequest,
) -> Task<Msg> {
    j.with_session(
        move |s| jobs::panel_op(s, &snap, &policy, req),
        move |r| M::PanelEnd(r.unwrap_or_else(|| model::OpEnd::Failed(ErrorCard::died()))).into(),
    )
}

pub(super) fn hunk_patch(
    j: &Jobs<'_>,
    snapshot: Arc<Snapshot>,
    policy: Policy,
    doc: Arc<DiffDoc>,
    (file, hunk): (usize, usize),
) -> Task<Msg> {
    j.with_session(
        move |s| jobs::hunk(s, &snapshot, &policy, &doc, file, hunk),
        move |r| M::OpDone(r.unwrap_or_else(died)).into(),
    )
}

pub(super) fn numstat(j: &Jobs<'_>, lanes: &Lanes, g: u64) -> Task<Msg> {
    j.with_session_in(
        &lanes.numstat,
        g,
        |s, _| Some(jobs::numstat(s)),
        move |r| M::Dirty(g, r.flatten()).into(),
    )
}

pub(super) fn commit_detail(j: &Jobs<'_>, id: String) -> Task<Msg> {
    let asked = id.clone();
    j.with_session(
        move |s| jobs::commit_detail(s, &asked).map(Arc::new),
        move |r| {
            let r = r.unwrap_or_else(died);
            M::History(model::HistoryMsg::Detail(id, r)).into()
        },
    )
}

pub(super) fn filter_log(j: &Jobs<'_>, work: Box<model::FilterJob>) -> Task<Msg> {
    let (seq, generation) = (work.seq, work.generation);
    j.run(
        move || model::history_filter(&work.log, &work.query, work.case),
        move |rows| {
            let rows = Arc::new(rows.unwrap_or_default());
            M::History(model::HistoryMsg::Filtered {
                seq,
                generation,
                rows,
            })
            .into()
        },
    )
}

pub(super) fn commit_message(j: &Jobs<'_>, oid: String) -> Task<Msg> {
    let asked = oid.clone();
    j.with_session(
        move |s| jobs::commit_message(s, &asked),
        move |text| {
            M::CommitMessage {
                oid,
                text: text.flatten(),
            }
            .into()
        },
    )
}

pub(super) fn blame(j: &Jobs<'_>, work: model::BlameJob) -> Task<Msg> {
    let (rel, seq) = (work.rel.clone(), work.seq);
    j.with_session(
        move |s| {
            (
                jobs::blame(s, &work.rel, work.known.as_ref()),
                jobs::now_unix(),
            )
        },
        move |r| {
            let lost = || (model::BlameOut::Failed("lost".into()), 0);
            let (out, now_unix) = r.unwrap_or_else(lost);
            M::Blamed {
                rel,
                seq,
                now_unix,
                out: Arc::new(out),
            }
            .into()
        },
    )
}

pub(super) fn attach(j: &Jobs<'_>, branch: String, task: TaskId) -> Task<Msg> {
    j.with_session(
        move |s| jobs::attach(s, &branch, task),
        |r| M::Attached(r.unwrap_or_else(died)).into(),
    )
}

pub(super) fn expand(
    j: &Jobs<'_>,
    doc: Arc<DiffDoc>,
    (file, hunk): (usize, usize),
    side: Side,
) -> Task<Msg> {
    let base = doc.clone();
    j.with_session(
        move |s| jobs::expand(s, &doc, file, hunk, side).map(Arc::new),
        move |r| {
            let out = r.unwrap_or_else(died);
            M::DiffView(model::DiffMsg::Expanded { base, out }).into()
        },
    )
}

pub(super) fn diff_find(j: &Jobs<'_>, doc: Arc<DiffDoc>, query: String, seq: u64) -> Task<Msg> {
    j.run(
        move || diff::search(&doc, &query, seq),
        move |h| match h {
            Some(h) => M::DiffView(model::DiffMsg::Found(Arc::new(h))).into(),
            None => M::OpDone(Err(ErrorCard::died())).into(),
        },
    )
}

pub(super) fn load_stashes(j: &Jobs<'_>, g: u64) -> Task<Msg> {
    j.with_session(
        |s| jobs::stashes(s).map(Arc::new),
        move |r| M::Pop(model::PopMsg::Stashes(g, r.unwrap_or_else(died))).into(),
    )
}

pub(super) fn stash_stat(j: &Jobs<'_>, oid: String) -> Task<Msg> {
    let asked = oid.clone();
    j.with_session(
        move |s| jobs::stash_stat(s, &asked),
        move |r| M::Pop(model::PopMsg::Stat(oid, r.unwrap_or_else(died))).into(),
    )
}

pub(super) fn stash(j: &Jobs<'_>, work: model::StashJob) -> Task<Msg> {
    let verb = work.verb();
    j.with_session(
        move |s| jobs::run_stash(s, &work),
        move |r| {
            let lost = model::OpEnd::Failed(ErrorCard::died());
            let end = r.unwrap_or(model::StashEnd::Ended(lost, None));
            M::Pop(model::PopMsg::StashDone(verb, end)).into()
        },
    )
}
