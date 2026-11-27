use std::collections::HashMap;
use std::ffi::OsStr;
use std::time::Duration;

use mono_agents::forge::RunnerFor;
use mono_agents::forge::create_mr::{MrRequest, PushGate, push_and_open};
use mono_core::domain::{MergeRequest, Repo, RepoId, Stage, TaskId, Workstream, WorkstreamId};
use mono_core::events::Event;
use mono_core::rules::orphans::{self, BranchOnDisk};
use mono_core::store::{Store, tasks, workstreams};
use mono_git::read;

use super::super::model::{self, ErrorCard, MrEnd, MrJob, MrLink, OpEnd, OrphanRow, RootTask};
use super::{Checkout, Session, refreshed_in};

pub(super) struct OrphanCtx<'a> {
    pub(super) repo: RepoId,
    pub(super) default: &'a str,
    pub(super) delete_allowed: bool,
    pub(super) held: &'a [String],
}

#[derive(Default)]
pub(super) struct OrphanData {
    pub(super) rows: Vec<OrphanRow>,
    pub(super) error: Option<String>,
    pub(super) roots: Vec<RootTask>,
    pub(super) more: usize,
}

pub(super) fn orphan_data(store: &Store, list: &read::Branches, ctx: &OrphanCtx<'_>) -> OrphanData {
    let on_disk: Vec<BranchOnDisk> = list
        .list
        .iter()
        .map(|b| BranchOnDisk {
            name: b.name.clone(),
            last_commit: b.committed,
            merged_into_default: list.is_merged(&b.name) == Some(true),
        })
        .collect();
    let found = orphans::in_repo(store, ctx.repo, &on_disk, ctx.default);
    let roots = tasks::roots(store.conn());
    let (found, roots) = match (found, roots) {
        (Ok(f), Ok(r)) => (f, r),
        (Err(e), _) | (_, Err(e)) => return failed(e.to_string()),
    };
    let tips: HashMap<&str, (&str, bool)> = list
        .list
        .iter()
        .map(|b| (b.name.as_str(), (b.oid.as_str(), b.head)))
        .collect();
    let rows = found
        .iter()
        .filter(|o| !ctx.held.contains(&o.branch))
        .map(|o| {
            let (oid, head) = tips.get(o.branch.as_str()).copied().unwrap_or(("", false));
            model::orphan_row(o, oid, head, ctx.default, ctx.delete_allowed)
        })
        .collect();
    let (roots, more) = model::root_tasks(roots);
    OrphanData {
        rows,
        error: None,
        roots,
        more,
    }
}

fn failed(why: String) -> OrphanData {
    OrphanData {
        error: Some(why),
        ..OrphanData::default()
    }
}

pub fn push_mr(s: &Session, runners: &RunnerFor, job: &MrJob) -> MrEnd {
    push_mr_in(s, &s.checkout(), runners, job)
}

pub fn push_mr_in(s: &Session, at: &Checkout, runners: &RunnerFor, job: &MrJob) -> MrEnd {
    let title = "Create MR failed";
    if let Some(card) = head_moved(s, &at.root, &job.branch) {
        return MrEnd {
            end: refreshed_in(s, &at.handle, title, OpEnd::Failed(card)).0,
            created: None,
        };
    }
    let repo = Repo {
        id: s.handle.id(),
        path: at.root.clone(),
        name: String::new(),
        default_branch: job.policy.default_branch.clone(),
        allow_direct_commits: job.policy.direct_commits_allowed,
        meta: mono_core::domain::RepoMeta::default(),
    };
    let gate = PushGate { confirmed: true };
    let req = MrRequest {
        base: &job.base,
        title: &job.title,
        linear_ids: &job.linear_ids,
        composer_text: &job.body,
    };
    let (end, created) = match push_and_open(&s.git, runners, &repo, gate, req) {
        Ok(mr) => {
            let link = MrLink {
                branch: job.branch.clone(),
                number: mr.number,
                url: mr.url.clone(),
            };
            (record_mr(s, &job.branch, &mr), Some(link))
        }
        Err(e) => (OpEnd::Failed(model::mr_failure(&e)), None),
    };
    MrEnd {
        end: refreshed_in(s, &at.handle, title, end).0,
        created,
    }
}

fn head_moved(s: &Session, root: &std::path::Path, branch: &str) -> Option<ErrorCard> {
    let argv = ["symbolic-ref", "--short", "-q", "HEAD"];
    let now = s.git.run(root, &argv, Duration::from_secs(10));
    let now = match now {
        Ok(out) => String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        Err(_) => String::new(),
    };
    if now == branch {
        return None;
    }
    let was = if now.is_empty() {
        "detached".to_owned()
    } else {
        now
    };
    Some(ErrorCard::plain(
        "Create MR failed",
        format!("HEAD is {was}, not {branch}: nothing was committed or pushed"),
    ))
}

fn record_mr(s: &Session, branch: &str, mr: &MergeRequest) -> OpEnd {
    let (Some(store), Some(row)) = (&s.store, &s.repo_row) else {
        return OpEnd::Done;
    };
    let guard = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match record_in(&guard, row.id, branch, mr) {
        Ok(Some(task)) => {
            s.bus.publish(Event::TaskChanged(task));
            OpEnd::Done
        }
        Ok(None) => OpEnd::Done,
        Err(e) => OpEnd::Failed(ErrorCard::plain(
            "The merge request was created, but not recorded",
            e.to_string(),
        )),
    }
}

fn record_in(
    store: &Store,
    repo: RepoId,
    branch: &str,
    mr: &MergeRequest,
) -> mono_core::store::Result<Option<TaskId>> {
    let Some(ws) = workstreams::by_repo_branch(store.conn(), repo, branch)? else {
        return Ok(None);
    };
    workstreams::set_merge_request(store.conn(), ws.id, Some(mr))?;
    Ok(Some(ws.task))
}

pub fn attach(s: &Session, branch: &str, task: TaskId) -> Result<(), ErrorCard> {
    let title = "Cannot attach the branch";
    let (Some(store), Some(row)) = (&s.store, &s.repo_row) else {
        return Err(ErrorCard::plain(
            title,
            "no task store, or the project is not registered",
        ));
    };
    let guard = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    attach_in(&guard, row.id, branch, task).map_err(|e| ErrorCard::plain(title, e))?;
    s.bus.publish(Event::TaskChanged(task));
    Ok(())
}

fn attach_in(store: &Store, repo: RepoId, branch: &str, task: TaskId) -> Result<(), String> {
    let line = |e: mono_core::store::Error| e.to_string();
    let conn = store.conn();
    let Some(found) = tasks::get(conn, task).map_err(line)? else {
        return Err("the task is gone".into());
    };
    if let Some(why) = model::attach_block(&found) {
        return Err(why.into());
    }
    if workstreams::by_repo_branch(conn, repo, branch)
        .map_err(line)?
        .is_some()
    {
        return Err(format!("{branch} already belongs to a task"));
    }
    let ws = Workstream {
        id: WorkstreamId::new(),
        task,
        repo,
        branch: branch.to_owned(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(conn, &ws).map_err(line)
}

pub fn open_url(
    url: &str,
    path_var: Option<&OsStr>,
) -> Result<std::thread::JoinHandle<Option<std::process::ExitStatus>>, String> {
    use crate::views::repo::editor::{OPENER, find_program, is_executable};
    let binary = find_program(OPENER, path_var, &is_executable)
        .ok_or(format!("`{OPENER}` not found on PATH"))?;
    mono_git::run::spawn_detached(&binary, &[url.to_owned()])
        .map_err(|e| format!("{}: {e}", binary.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_core::domain::TaskSource;
    use mono_core::store::repos;
    use mono_git::run::Git;
    use std::time::Duration;

    fn store_with_task() -> (Store, RepoId, TaskId) {
        let store = Store::open_in_memory().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: "/src/acme".into(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: mono_core::domain::RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        let task = mono_core::domain::Task {
            id: TaskId::new(),
            parent: None,
            source: TaskSource::Local,
            title: "fix".into(),
            purpose: String::new(),
            stage: Stage::Todo,
            tags: Vec::new(),
            blocked_by: Vec::new(),
        };
        tasks::insert(store.conn(), &task).unwrap();
        (store, repo.id, task.id)
    }

    fn mr() -> MergeRequest {
        MergeRequest {
            url: "https://forge.example.com/acme/x/-/merge_requests/12".into(),
            number: 12,
            state: mono_core::domain::MergeRequestState::Open,
        }
    }

    #[test]
    fn a_merge_request_is_stored_on_the_workstream_of_its_branch() {
        let (store, repo, task) = store_with_task();
        assert_eq!(record_in(&store, repo, "feat", &mr()).unwrap(), None);
        attach_in(&store, repo, "feat", task).unwrap();
        assert_eq!(record_in(&store, repo, "feat", &mr()).unwrap(), Some(task));
        let ws = workstreams::by_repo_branch(store.conn(), repo, "feat").unwrap();
        assert_eq!(ws.unwrap().merge_request, Some(mr()));
    }

    #[test]
    fn attaching_gives_the_branch_a_doing_workstream_once() {
        let (store, repo, task) = store_with_task();
        attach_in(&store, repo, "feat", task).unwrap();
        let ws = workstreams::by_repo_branch(store.conn(), repo, "feat")
            .unwrap()
            .unwrap();
        assert_eq!(
            (ws.task, ws.stage, ws.merge_request),
            (task, Stage::Doing, None)
        );
        let again = attach_in(&store, repo, "feat", task).unwrap_err();
        assert_eq!(again, "feat already belongs to a task");
        let gone = attach_in(&store, repo, "other", TaskId::new()).unwrap_err();
        assert_eq!(gone, "the task is gone");
        assert!(
            workstreams::by_repo_branch(store.conn(), repo, "other")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn an_attach_the_store_cannot_answer_says_why() {
        let (store, repo, task) = store_with_task();
        store.conn().execute_batch("DROP TABLE workstream").unwrap();
        let e = attach_in(&store, repo, "feat", task).unwrap_err();
        assert!(e.contains("workstream"), "{e}");
        store.conn().execute_batch("DROP TABLE task").unwrap();
        let e = attach_in(&store, repo, "feat", task).unwrap_err();
        assert!(e.contains("task"), "{e}");
    }

    #[test]
    fn orphans_come_from_the_rules_and_tasks_from_the_store() {
        let (store, repo, task) = store_with_task();
        let git = Git::locate().unwrap();
        let dir = crate::testing::temp_repo();
        let root = dir.path().join("repo");
        let run = |argv: &[&str]| git.run(&root, argv, Duration::from_secs(30)).unwrap();
        run(&["branch", "old"]);
        run(&["branch", "bound"]);
        attach_in(&store, repo, "bound", task).unwrap();
        let list = read::branches(&git, &root, Some("main")).unwrap();
        let ctx = OrphanCtx {
            repo,
            default: "main",
            delete_allowed: true,
            held: &[],
        };
        let found = orphan_data(&store, &list, &ctx);
        let names: Vec<&str> = found.rows.iter().map(|r| r.branch.as_str()).collect();
        assert!(names.contains(&"old"), "{names:?}");
        assert!(
            !names.contains(&"bound") && !names.contains(&"main"),
            "{names:?}"
        );
        let old = found.rows.iter().find(|r| r.branch == "old").unwrap();
        assert!(old.merged && old.delete_blocked.is_none());
        assert_eq!(old.oid.len(), 40);
        assert_eq!((found.roots.len(), found.more, found.error), (1, 0, None));
        let unknown = read::branches(&git, &root, Some("nope")).unwrap();
        let found = orphan_data(&store, &unknown, &ctx);
        assert!(
            found
                .rows
                .iter()
                .all(|r| !r.merged && r.delete_blocked.is_some())
        );
    }

    #[test]
    fn a_store_that_cannot_be_read_is_said_in_the_section() {
        let (store, repo, _) = store_with_task();
        store.conn().execute_batch("DROP TABLE workstream").unwrap();
        let list = read::Branches {
            list: Vec::new(),
            default: None,
            merged: Vec::new(),
        };
        let ctx = OrphanCtx {
            repo,
            default: "main",
            delete_allowed: true,
            held: &[],
        };
        let found = orphan_data(&store, &list, &ctx);
        assert!(found.error.is_some() && found.rows.is_empty() && found.roots.is_empty());
        store.conn().execute_batch("DROP TABLE task").unwrap();
        let again = orphan_data(&store, &list, &ctx);
        assert!(again.error.is_some());
    }

    #[test]
    fn a_link_opens_through_xdg_open_by_argv_and_is_reaped() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("argv");
        let bin = tmp.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let fake = bin.join(crate::views::repo::editor::OPENER);
        crate::testing::put(
            &fake,
            format!("#!/bin/sh\necho \"$#:$1\" > '{}'\nexit 5\n", out.display()),
        );
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let url = "https://forge.example.com/a?b=1&c=2;d";
        let reaper = open_url(url, Some(bin.as_os_str())).unwrap();
        assert_eq!(reaper.join().unwrap().and_then(|s| s.code()), Some(5));
        assert_eq!(
            crate::testing::read(&out).unwrap().trim(),
            format!("1:{url}")
        );
        let e = open_url(url, Some(OsStr::new(""))).unwrap_err();
        assert!(e.contains(crate::views::repo::editor::OPENER), "{e}");
    }

    #[test]
    fn a_link_opener_that_cannot_start_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join(crate::views::repo::editor::OPENER);
        crate::testing::put(&fake, [0u8, 1, 2, 3]);
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let opened = open_url("https://example.com", Some(tmp.path().as_os_str()));
        if cfg!(target_os = "macos") {
            let status = opened.unwrap().join().unwrap();
            assert!(status.is_some_and(|s| !s.success()), "{status:?}");
        } else {
            let e = opened.unwrap_err();
            assert!(e.contains(crate::views::repo::editor::OPENER), "{e}");
        }
    }

    #[test]
    fn canceled_and_verified_tasks_are_refused_by_the_store_part_too() {
        let (store, repo, task) = store_with_task();
        let mut t = tasks::get(store.conn(), task).unwrap().unwrap();
        t.tags = vec!["canceled".into()];
        tasks::update(store.conn(), &t).unwrap();
        let e = attach_in(&store, repo, "feat", task).unwrap_err();
        assert_eq!(e, "the task is canceled");
        t.tags.clear();
        t.stage = Stage::Verified;
        tasks::update(store.conn(), &t).unwrap();
        let e = attach_in(&store, repo, "feat", task).unwrap_err();
        assert_eq!(e, "the task is verified");
        assert!(
            workstreams::by_repo_branch(store.conn(), repo, "feat")
                .unwrap()
                .is_none()
        );
    }
}
