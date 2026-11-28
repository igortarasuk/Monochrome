use std::collections::HashMap;

use mono_core::domain::{MergeRequest, Stage, Task, TaskId, TaskSource};
use mono_core::rules::orphans::Orphan;
use mono_git::ops::Policy;
use mono_git::parse::branch::Branch;
use time::OffsetDateTime;

use super::words::age;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    Task {
        task: TaskId,
        identifier: Option<String>,
        title: String,
        stage: String,
        mr: Option<MergeRequest>,
    },
    Orphan,
    Session,
    NoStore,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub name: String,
    pub oid: String,
    pub current: bool,
    pub default: bool,
    pub binding: Binding,
    pub tracking: String,
    pub age: String,
    pub date: String,
    pub subject: String,
    pub merged: bool,
    pub offer_attach: bool,
    pub offer_delete: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct CardCtx<'a> {
    pub default: Option<&'a str>,
    pub merged: Option<bool>,
    pub binding: Binding,
    pub delete_allowed: bool,
    pub now_unix: i64,
}

pub(crate) fn remotes_or_error<E: std::fmt::Display>(
    read: Result<Vec<RemoteBranch>, E>,
) -> (Vec<RemoteBranch>, Option<String>) {
    match read {
        Ok(rows) => (rows, None),
        Err(e) => (Vec::new(), Some(format!("remote branches not read: {e}"))),
    }
}

pub(super) fn when(t: OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    )
}

pub(crate) fn card(b: &Branch, ctx: CardCtx<'_>) -> Card {
    let default = ctx.default == Some(b.name.as_str());
    let tracking = match (&b.upstream, b.upstream_gone) {
        (_, true) => "upstream gone".to_owned(),
        (Some(_), false) => format!("↑{} ↓{}", b.ahead, b.behind),
        (None, false) => "no upstream".to_owned(),
    };
    let offer_attach = ctx.binding == Binding::Orphan && !default;
    let held = ctx.binding == Binding::Session;
    Card {
        name: b.name.clone(),
        oid: b.oid.clone(),
        current: b.head,
        default,
        offer_attach,
        offer_delete: ctx.merged == Some(true)
            && !b.head
            && !default
            && !held
            && ctx.delete_allowed,
        binding: ctx.binding,
        tracking,
        age: age(ctx.now_unix, b.committed.unix_timestamp()),
        date: when(b.committed),
        subject: b.subject.clone(),
        merged: ctx.merged == Some(true),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteBranch {
    pub name: String,
    pub local: String,
    pub age: String,
    pub date: String,
    pub subject: String,
}

pub(crate) fn remote_branch(b: &Branch, now_unix: i64) -> Option<RemoteBranch> {
    let name = b.name.strip_prefix("refs/remotes/")?;
    let (_, local) = name.split_once('/')?;
    if local == "HEAD" {
        return None;
    }
    Some(RemoteBranch {
        name: name.to_owned(),
        local: local.to_owned(),
        age: age(now_unix, b.committed.unix_timestamp()),
        date: when(b.committed),
        subject: b.subject.clone(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BranchDoc {
    pub cards: Vec<Card>,
    pub remotes: Vec<RemoteBranch>,
    pub remote_error: Option<String>,
    pub policy: Policy,
    pub names: HashMap<String, String>,
    pub no_store: bool,
    pub read: u64,
    pub registered: bool,
    pub orphans: Vec<OrphanRow>,
    pub orphan_error: Option<String>,
    pub roots: Vec<RootTask>,
    pub roots_more: usize,
}

pub(crate) const MAX_ROOTS: usize = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OrphanRow {
    pub branch: String,
    pub oid: String,
    pub merged: bool,
    pub last: String,
    pub delete_blocked: Option<String>,
    pub checked_out: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RootTask {
    pub id: TaskId,
    pub label: String,
}

pub(crate) fn orphan_row(
    o: &Orphan,
    oid: &str,
    head: bool,
    default: &str,
    delete_allowed: bool,
) -> OrphanRow {
    let t = o.last_commit;
    let delete_blocked = if !o.merged {
        Some(format!("not merged into {default}"))
    } else if head {
        Some("it is checked out".to_owned())
    } else if !delete_allowed {
        Some("not allowed in this repository state".to_owned())
    } else {
        None
    };
    OrphanRow {
        branch: o.branch.clone(),
        oid: oid.to_owned(),
        merged: o.merged,
        last: format!("{:04}-{:02}-{:02}", t.year(), u8::from(t.month()), t.day()),
        delete_blocked,
        checked_out: None,
    }
}

pub(crate) fn task_label(t: &Task) -> String {
    match &t.source {
        TaskSource::Linear { identifier, .. } => format!("[{identifier}] {}", t.title),
        TaskSource::Local => t.title.clone(),
    }
}

pub(crate) fn attach_block(t: &Task) -> Option<&'static str> {
    if t.tags.iter().any(|tag| tag == "canceled") {
        Some("the task is canceled")
    } else if t.stage == Stage::Verified {
        Some("the task is verified")
    } else {
        None
    }
}

pub(crate) fn root_tasks(mut roots: Vec<Task>) -> (Vec<RootTask>, usize) {
    roots.retain(|t| attach_block(t).is_none());
    roots.reverse();
    let more = roots.len().saturating_sub(MAX_ROOTS);
    let list = roots
        .iter()
        .take(MAX_ROOTS)
        .map(|t| RootTask {
            id: t.id,
            label: task_label(t),
        })
        .collect();
    (list, more)
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{branch, ctx};
    use super::*;

    #[test]
    fn cards_offer_attach_for_orphans_and_delete_when_merged() {
        let b = branch("old", false);
        let c = card(&b, ctx(Some(true), Binding::Orphan));
        assert!(c.offer_attach && c.offer_delete);
        assert_eq!(c.tracking, "↑1 ↓0");
        assert_eq!(c.subject, "tip");
        assert_eq!(c.date, "2026-10-15 10:00");

        let c = card(&b, ctx(Some(false), Binding::Orphan));
        assert!(c.offer_attach && !c.offer_delete);

        let bound = Binding::Task {
            task: TaskId::new(),
            identifier: None,
            title: "ENG-1 fix".into(),
            stage: "doing".into(),
            mr: None,
        };
        let c = card(&b, ctx(Some(true), bound));
        assert!(!c.offer_attach && c.offer_delete);

        assert!(!card(&branch("cur", true), ctx(Some(true), Binding::Orphan)).offer_delete);
        let main = card(&branch("main", false), ctx(Some(true), Binding::Orphan));
        assert!(main.default && !main.offer_delete && !main.offer_attach);
        assert!(!card(&b, ctx(None, Binding::Orphan)).offer_delete);
        let mut no = ctx(Some(true), Binding::Orphan);
        no.delete_allowed = false;
        assert!(!card(&b, no).offer_delete);
        assert!(!card(&b, ctx(Some(true), Binding::NoStore)).offer_attach);
        let held = card(&b, ctx(Some(true), Binding::Session));
        assert!(!held.offer_delete && !held.offer_attach, "a session's own");
    }
    const REMOTES: &[u8] =
        include_bytes!("../../../../../../tests/fixtures/git/branches-remote.txt");

    #[test]
    fn remote_rows_come_from_captured_output_without_head() {
        let all = mono_git::parse::branch::parse_branches(REMOTES).unwrap();
        assert_eq!(all.len(), 4);
        let rows: Vec<RemoteBranch> = all
            .iter()
            .filter_map(|b| remote_branch(b, 1_792_000_000))
            .collect();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            ["origin/feature/login", "origin/fix-typo", "origin/main"]
        );
        let locals: Vec<&str> = rows.iter().map(|r| r.local.as_str()).collect();
        assert_eq!(locals, ["feature/login", "fix-typo", "main"]);
        assert_eq!(rows[0].subject, "add login form");
        assert!(rows[0].date.starts_with("2026-10-16 "));
    }

    #[test]
    fn a_name_outside_remotes_or_without_a_remote_has_no_row() {
        let mut b = branch("old", false);
        assert_eq!(remote_branch(&b, 0), None);
        b.name = "refs/remotes/origin".into();
        assert_eq!(remote_branch(&b, 0), None);
        b.name = "refs/remotes/up/stream/x".into();
        let row = remote_branch(&b, 1_791_000_000).unwrap();
        assert_eq!(
            (row.name.as_str(), row.local.as_str()),
            ("up/stream/x", "stream/x")
        );
    }

    #[test]
    fn a_failed_remote_read_leaves_no_rows_and_a_line() {
        let row = remote_branch(&branch("old", false), 0);
        assert!(row.is_none(), "local names are not remote rows");
        let ok: Result<Vec<RemoteBranch>, String> = Ok(Vec::new());
        assert_eq!(remotes_or_error(ok), (Vec::new(), None));
        let (rows, line) = remotes_or_error::<String>(Err("boom".into()));
        assert!(rows.is_empty());
        assert_eq!(line.as_deref(), Some("remote branches not read: boom"));
    }

    #[test]
    fn cards_know_when_they_are_merged() {
        let b = branch("old", false);
        assert!(card(&b, ctx(Some(true), Binding::Orphan)).merged);
        assert!(!card(&b, ctx(Some(false), Binding::Orphan)).merged);
        assert!(!card(&b, ctx(None, Binding::Orphan)).merged);
    }

    #[test]
    fn cards_say_no_upstream_or_gone() {
        let mut b = branch("old", false);
        b.upstream = None;
        assert_eq!(card(&b, ctx(None, Binding::Orphan)).tracking, "no upstream");
        b.upstream_gone = true;
        assert_eq!(
            card(&b, ctx(None, Binding::Orphan)).tracking,
            "upstream gone"
        );
    }

    #[test]
    fn dates_are_zero_padded_in_their_own_offset() {
        let t = time::macros::datetime!(2026-01-02 03:04 +03:00);
        assert_eq!(when(t), "2026-01-02 03:04");
    }

    fn orphan(name: &str, merged: bool) -> Orphan {
        Orphan {
            branch: name.into(),
            merged,
            last_commit: branch(name, false).committed,
        }
    }

    #[test]
    fn an_orphan_row_says_why_delete_is_off() {
        let row = |merged, head, allowed| {
            orphan_row(&orphan("old", merged), "abc", head, "main", allowed)
        };
        let free = row(true, false, true);
        assert_eq!(free.delete_blocked, None);
        assert_eq!((free.branch.as_str(), free.oid.as_str()), ("old", "abc"));
        assert_eq!(free.last, "2026-10-15");
        assert!(free.merged);
        let why = |r: OrphanRow| r.delete_blocked.unwrap();
        assert_eq!(why(row(false, false, true)), "not merged into main");
        assert_eq!(why(row(true, true, true)), "it is checked out");
        assert!(why(row(true, false, false)).starts_with("not allowed"));
        assert!(!row(false, false, true).merged);
    }

    fn task(title: &str, source: TaskSource) -> Task {
        Task {
            id: TaskId::new(),
            parent: None,
            source,
            title: title.into(),
            purpose: String::new(),
            stage: mono_core::domain::Stage::Todo,
            tags: Vec::new(),
            blocked_by: Vec::new(),
        }
    }

    #[test]
    fn task_labels_carry_the_linear_identifier() {
        let linear = TaskSource::Linear {
            identifier: "ENG-1".into(),
            url: "https://linear.example.com/ENG-1".into(),
        };
        assert_eq!(task_label(&task("fix", linear)), "[ENG-1] fix");
        assert_eq!(task_label(&task("fix", TaskSource::Local)), "fix");
    }

    #[test]
    fn root_tasks_list_the_newest_first_and_count_the_rest() {
        let all: Vec<Task> = (0..MAX_ROOTS + 3)
            .map(|i| task(&format!("t{i}"), TaskSource::Local))
            .collect();
        let newest = all.last().unwrap().id;
        let (list, more) = root_tasks(all);
        assert_eq!((list.len(), more), (MAX_ROOTS, 3));
        assert_eq!(list[0].id, newest);
        assert_eq!(list[0].label, format!("t{}", MAX_ROOTS + 2));
        assert_eq!(root_tasks(Vec::new()), (Vec::new(), 0));
    }

    #[test]
    fn canceled_and_verified_tasks_take_no_branch() {
        let plain = task("fix", TaskSource::Local);
        assert_eq!(attach_block(&plain), None);
        let canceled = Task {
            tags: vec!["canceled".into()],
            ..task("old", TaskSource::Local)
        };
        assert_eq!(attach_block(&canceled), Some("the task is canceled"));
        let done = Task {
            stage: Stage::Verified,
            ..task("done", TaskSource::Local)
        };
        assert_eq!(attach_block(&done), Some("the task is verified"));
        let (list, more) = root_tasks(vec![canceled, plain, done]);
        let labels: Vec<_> = list.iter().map(|t| t.label.as_str()).collect();
        assert_eq!((labels, more), (vec!["fix"], 0));
    }
}
