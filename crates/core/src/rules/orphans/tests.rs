use super::*;
use crate::domain::{RepoId, Stage, TaskId, WorkstreamId};
use crate::store::{repos, tasks};
use time::macros::datetime;

fn disk(name: &str, at: OffsetDateTime, merged: bool) -> BranchOnDisk {
    BranchOnDisk {
        name: name.into(),
        last_commit: at,
        merged_into_default: merged,
    }
}

const R: RepoId = RepoId(uuid::Uuid::from_u128(1));
const OTHER: RepoId = RepoId(uuid::Uuid::from_u128(2));

fn owned_in(repo: RepoId, branch: &str) -> Workstream {
    Workstream {
        id: WorkstreamId::new(),
        task: TaskId::new(),
        repo,
        branch: branch.into(),
        merge_request: None,
        stage: Stage::Doing,
    }
}

fn owned(branch: &str) -> Workstream {
    owned_in(R, branch)
}

fn names(v: &[Orphan]) -> Vec<&str> {
    v.iter().map(|o| o.branch.as_str()).collect()
}

#[test]
fn unowned_branches_are_listed_newest_first_with_their_merge_flag() {
    let branches = [
        disk("old", datetime!(2026-01-01 0:00 UTC), true),
        disk("new", datetime!(2026-10-01 0:00 UTC), false),
        disk("mid", datetime!(2026-05-01 0:00 UTC), false),
    ];
    let got = orphans(R, &branches, "main", &[]);
    assert_eq!(names(&got), ["new", "mid", "old"]);
    assert!(!got[0].merged && got[2].merged);
    assert_eq!(got[0].last_commit, datetime!(2026-10-01 0:00 UTC));
}

#[test]
fn the_default_branch_is_never_an_orphan() {
    let branches = [
        disk("main", datetime!(2026-10-01 0:00 UTC), true),
        disk("x", datetime!(2026-09-01 0:00 UTC), false),
    ];
    assert_eq!(names(&orphans(R, &branches, "main", &[])), ["x"]);
}

#[test]
fn a_branch_with_a_workstream_is_never_an_orphan() {
    let at = datetime!(2026-10-01 0:00 UTC);
    let branches = [disk("a", at, false), disk("b", at, false)];
    assert_eq!(names(&orphans(R, &branches, "main", &[owned("a")])), ["b"]);
}

#[test]
fn equal_dates_sort_by_name_and_duplicates_count_once() {
    let at = datetime!(2026-10-01 0:00 UTC);
    let branches = [
        disk("b", at, false),
        disk("a", at, false),
        disk("b", at, true),
    ];
    let got = orphans(R, &branches, "main", &[]);
    assert_eq!(names(&got), ["a", "b"]);
    assert!(!got[1].merged, "the first listing wins");
}

#[test]
fn no_branches_no_orphans() {
    assert!(orphans(R, &[], "main", &[owned("a")]).is_empty());
}

#[test]
fn a_same_named_branch_owned_in_another_repo_is_still_an_orphan_here() {
    let at = datetime!(2026-10-01 0:00 UTC);
    let branches = [disk("feat", at, false)];
    let elsewhere = [owned_in(OTHER, "feat")];
    assert_eq!(names(&orphans(R, &branches, "main", &elsewhere)), ["feat"]);
    assert!(orphans(OTHER, &branches, "main", &elsewhere).is_empty());
}

#[test]
fn the_store_backed_form_agrees_with_the_pure_one() {
    let store = Store::open_in_memory().unwrap();
    let repo = repos::tests::sample("/src/acme");
    let other = repos::tests::sample("/src/other");
    repos::insert(store.conn(), &repo).unwrap();
    repos::insert(store.conn(), &other).unwrap();
    let task = tasks::tests::sample("t", None);
    tasks::insert(store.conn(), &task).unwrap();
    let mut all = Vec::new();
    for (r, branch) in [(repo.id, "owned"), (other.id, "stray")] {
        let w = Workstream {
            repo: r,
            task: task.id,
            ..owned_in(r, branch)
        };
        workstreams::insert(store.conn(), &w).unwrap();
        all.push(w);
    }
    let branches = [
        disk("main", datetime!(2026-10-03 0:00 UTC), true),
        disk("owned", datetime!(2026-10-02 0:00 UTC), false),
        disk("stray", datetime!(2026-10-01 0:00 UTC), true),
        disk("fresh", datetime!(2026-10-04 0:00 UTC), false),
    ];
    let unknown = RepoId::new();
    for id in [repo.id, other.id, unknown] {
        let from_store = in_repo(&store, id, &branches, "main").unwrap();
        assert_eq!(from_store, orphans(id, &branches, "main", &all));
    }
    let here = in_repo(&store, repo.id, &branches, "main").unwrap();
    assert_eq!(names(&here), ["fresh", "stray"]);
    let none = in_repo(&store, unknown, &branches, "main").unwrap();
    assert_eq!(names(&none), ["fresh", "owned", "stray"]);
}
