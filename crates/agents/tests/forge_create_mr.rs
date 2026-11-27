#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};

use common::*;
use mono_agents::forge::create_mr::{CreateMrError as Error, MrRequest, PushGate, push_and_open};
use mono_agents::forge::{Error as ForgeError, RunnerFor};
use mono_core::domain::{MergeRequest, MergeRequestState, Repo, RepoId, RepoMeta};

const BRANCH: &str = "docs/gh-skill-gh-api-field-passing";

struct Rig {
    w: World,
    branch: String,
    log: PathBuf,
    glab: PathBuf,
}

fn stateful(dir: &Path, name: &str, noun: &str, none: &Path, opened: &Path, log: &Path) -> PathBuf {
    let made = dir.join(format!("{name}.made"));
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\n\
         case \"$1 $2\" in\n\
         '{noun} list') if [ -f '{made}' ]; then cat '{opened}'; else cat '{none}'; fi ;;\n\
         '{noun} create') touch '{made}'; echo 'https://example.com/created' ;;\n\
         *) echo \"unexpected $*\" >&2; exit 2 ;;\nesac\n",
        log = log.display(),
        made = made.display(),
        opened = opened.display(),
        none = none.display(),
    );
    install(dir, name, &script)
}

fn rig(url: &str, noun: &str, none: &str, after: &str, branch: &str) -> Rig {
    let w = world(url);
    let none_path = w.path("none.json");
    std::fs::write(&none_path, fixture(none)).unwrap();
    let after_path = w.path("after.json");
    std::fs::write(&after_path, fixture(after)).unwrap();
    let log = w.path("tool.log");
    let name = if noun == "mr" { "glab" } else { "gh" };
    let glab = stateful(w.root.path(), name, noun, &none_path, &after_path, &log);
    g(&w.git, &w.work, &["switch", "-q", "-c", branch]);
    Rig {
        w,
        branch: branch.to_owned(),
        log,
        glab,
    }
}

fn gitlab_rig() -> Rig {
    let (none, live) = ("gh_pr_list_branch_none.json", "gh_pr_list_branch.json");
    rig(GITHUB_URL, "pr", none, live, BRANCH)
}

fn lab_rig(after: &str) -> Rig {
    rig(
        GITLAB_URL,
        "mr",
        "glab_mr_list_branch_none.json",
        after,
        "ada",
    )
}

struct Args {
    confirmed: bool,
    base: String,
    title: String,
    ids: Vec<String>,
    text: String,
}

fn args() -> Args {
    Args {
        confirmed: false,
        base: "main".into(),
        title: "Rename the expiring flag".into(),
        ids: vec!["ENG-1".into()],
        text: "Rename the expiring flag\n\nWhy it matters.".into(),
    }
}

fn repo_of(r: &Rig) -> Repo {
    Repo {
        id: RepoId::new(),
        path: r.w.work.clone(),
        name: "widget".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    }
}

fn go(r: &Rig, runners: &RunnerFor, a: &Args) -> Result<MergeRequest, Error> {
    let repo = repo_of(r);
    let gate = PushGate {
        confirmed: a.confirmed,
    };
    let req = MrRequest {
        base: &a.base,
        title: &a.title,
        linear_ids: &a.ids,
        composer_text: &a.text,
    };
    push_and_open(&r.w.git, runners, &repo, gate, req)
}

fn tools_of(r: &Rig) -> RunnerFor {
    runners(None, Some(r.glab.clone()))
}

fn dirty(r: &Rig) {
    std::fs::write(r.w.work.join("a.txt"), "changed\n").unwrap();
    std::fs::write(r.w.work.join("new.txt"), "new\n").unwrap();
}

fn ahead(r: &Rig) {
    std::fs::write(r.w.work.join("a.txt"), "renamed\n").unwrap();
    g(
        &r.w.git,
        &r.w.work,
        &["commit", "-q", "-am", "Rename the expiring flag"],
    );
}

fn calls(r: &Rig) -> Vec<String> {
    std::fs::read_to_string(&r.log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn pushed(r: &Rig) -> bool {
    r.w.git
        .run(
            &r.w.bare,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{}", r.branch),
            ],
            std::time::Duration::from_secs(30),
        )
        .is_ok()
}

fn status(r: &Rig) -> String {
    g(&r.w.git, &r.w.work, &["status", "--porcelain"])
}

#[test]
fn committed_work_is_pushed_and_opened_with_its_title_and_body() {
    let _turn = serial();
    let r = gitlab_rig();
    ahead(&r);
    dirty(&r);
    let before = status(&r);
    let mr = go(&r, &tools_of(&r), &args()).unwrap();
    assert_eq!(mr.state, MergeRequestState::Open);
    assert_eq!(mr.number, 14700);
    assert_eq!(status(&r), before, "nothing is staged or committed");
    assert!(pushed(&r));
    let log = std::fs::read_to_string(&r.log).unwrap();
    assert!(log.contains(&format!("pr create --head={} --base=main ", r.branch)));
    assert!(log.contains("--title=[ENG-1] Rename the expiring flag "));
    assert!(log.contains("--body=Rename the expiring flag\n\nWhy it matters.\n\nRefs: ENG-1"));
}

#[test]
fn a_clean_branch_with_commits_is_pushed_and_opened_without_a_commit() {
    let _turn = serial();
    let r = gitlab_rig();
    std::fs::write(r.w.work.join("a.txt"), "ahead\n").unwrap();
    g(&r.w.git, &r.w.work, &["commit", "-q", "-am", "ahead"]);
    let mr = go(&r, &tools_of(&r), &args()).unwrap();
    assert_eq!(mr.state, MergeRequestState::Open);
    assert!(pushed(&r));
    assert!(calls(&r).iter().any(|c| c.starts_with("pr create")));
    assert_eq!(
        g(&r.w.git, &r.w.work, &["log", "-1", "--format=%s"]),
        "ahead"
    );
}

#[test]
fn nothing_to_commit_and_nothing_ahead_is_refused_before_any_push() {
    let _turn = serial();
    let r = gitlab_rig();
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(
        matches!(err, Error::NothingToCommit(ref b) if b == "main"),
        "{err}"
    );
    assert!(!pushed(&r));
    assert!(calls(&r).is_empty());
}

#[test]
fn a_live_request_is_updated_by_the_push_not_duplicated() {
    let _turn = serial();
    let r = gitlab_rig();
    std::fs::write(r.w.path("gh.made"), "").unwrap();
    ahead(&r);
    let mr = go(&r, &tools_of(&r), &args()).unwrap();
    assert_eq!(mr.number, 14700);
    assert!(pushed(&r));
    assert!(calls(&r).iter().all(|c| !c.starts_with("pr create")));
}

#[test]
fn the_default_branch_is_refused_and_the_work_tree_is_untouched() {
    let _turn = serial();
    let r = gitlab_rig();
    g(&r.w.git, &r.w.work, &["switch", "-q", "main"]);
    dirty(&r);
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(
        matches!(err, Error::DefaultBranch(ref b) if b == "main"),
        "{err}"
    );
    assert!(status(&r).contains("new.txt"));
}

#[test]
fn a_feature_branch_pushes_without_the_callers_confirmation() {
    let _turn = serial();
    let r = gitlab_rig();
    ahead(&r);
    let a = args();
    assert!(!a.confirmed, "docs/02 2.5: only the default branch asks");
    go(&r, &tools_of(&r), &a).unwrap();
    assert!(pushed(&r));
}

#[test]
fn a_repository_without_origin_is_refused() {
    let _turn = serial();
    let r = gitlab_rig();
    g(&r.w.git, &r.w.work, &["remote", "remove", "origin"]);
    dirty(&r);
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(matches!(err, Error::NoRemote), "{err}");
    assert!(status(&r).contains("new.txt"));
}

#[test]
fn a_missing_forge_tool_is_found_out_before_anything_is_committed() {
    let _turn = serial();
    let r = gitlab_rig();
    dirty(&r);
    let t = runners(None, None);
    let err = go(&r, &t, &args()).unwrap_err();
    assert!(
        matches!(err, Error::Forge(ForgeError::MissingTool("gh"))),
        "{err}"
    );
    assert!(status(&r).contains("new.txt"));
    assert!(!pushed(&r));
}

#[test]
fn a_local_path_origin_is_refused_before_anything_is_committed() {
    let _turn = serial();
    let r = gitlab_rig();
    g(
        &r.w.git,
        &r.w.work,
        &["remote", "set-url", "origin", "/srv/git/widget.git"],
    );
    dirty(&r);
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(
        matches!(err, Error::Forge(ForgeError::UnknownForge(_))),
        "{err}"
    );
    assert!(status(&r).contains("new.txt"));
}

#[test]
fn unusable_fields_are_refused_without_running_anything() {
    let _turn = serial();
    let r = gitlab_rig();
    dirty(&r);
    let cases: Vec<(&str, Args)> = vec![
        (
            "base branch",
            Args {
                base: "-d".into(),
                ..args()
            },
        ),
        (
            "base branch",
            Args {
                base: r.branch.clone(),
                ..args()
            },
        ),
        (
            "title",
            Args {
                title: "  ".into(),
                ..args()
            },
        ),
        (
            "issue id",
            Args {
                ids: vec!["eng 1".into()],
                ..args()
            },
        ),
    ];
    for (what, a) in cases {
        match go(&r, &tools_of(&r), &a) {
            Err(Error::Invalid { what: got, .. }) => assert_eq!(got, what),
            other => panic!("{what}: {other:?}"),
        }
    }
    assert!(status(&r).contains("new.txt"));
    assert!(calls(&r).is_empty());
}

#[test]
fn a_failed_create_leaves_a_pushed_branch_and_a_retry_opens_it() {
    let _turn = serial();
    let r = gitlab_rig();
    ahead(&r);
    let good = std::fs::read_to_string(&r.glab).unwrap();
    install(
        r.w.root.path(),
        "gh",
        "#!/bin/sh\ncase \"$2\" in list) echo '[]' ;; *) echo 'boom' >&2; exit 1 ;; esac\n",
    );
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(
        matches!(err, Error::Forge(ForgeError::Tool { tool: "gh", .. })),
        "{err}"
    );
    assert!(err.to_string().contains("boom"), "{err}");
    assert!(pushed(&r));
    assert_eq!(status(&r), "");
    install(r.w.root.path(), "gh", &good);
    let mr = go(&r, &tools_of(&r), &args()).unwrap();
    assert_eq!(mr.state, MergeRequestState::Open);
}

#[test]
fn gitlab_gets_the_create_command_and_a_merged_readback_is_not_found() {
    let _turn = serial();
    let r = lab_rig("glab_mr_list_branch_merged.json");
    ahead(&r);
    let t = runners(Some(r.glab.clone()), None);
    let err = go(&r, &t, &args()).unwrap_err();
    assert!(matches!(err, Error::NotFound), "{err}");
    let log = std::fs::read_to_string(&r.log).unwrap();
    assert!(log.contains("mr create --source-branch=ada --target-branch=main "));
    assert!(log.contains("--title=[ENG-1] Rename the expiring flag "));
    assert!(log.contains(
        "--description=Rename the expiring flag\n\nWhy it matters.\n\nRefs: ENG-1 --yes"
    ));
    assert!(pushed(&r));
}

#[test]
fn a_branch_reused_after_a_merged_request_is_not_found() {
    let _turn = serial();
    let r = rig(
        GITHUB_URL,
        "pr",
        "gh_pr_list_branch_none.json",
        "gh_pr_merged.json",
        BRANCH,
    );
    ahead(&r);
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(matches!(err, Error::NotFound), "{err}");
}

#[test]
fn without_a_remote_base_ref_the_local_base_counts_commits_ahead() {
    let _turn = serial();
    let r = gitlab_rig();
    g(
        &r.w.git,
        &r.w.work,
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(
        matches!(err, Error::NothingToCommit(ref b) if b == "main"),
        "{err}"
    );
    std::fs::write(r.w.work.join("a.txt"), "ahead\n").unwrap();
    g(&r.w.git, &r.w.work, &["commit", "-q", "-am", "ahead"]);
    let mr = go(&r, &tools_of(&r), &args()).unwrap();
    assert_eq!(mr.state, MergeRequestState::Open);
}

#[test]
fn a_failed_push_keeps_the_commit_and_says_so() {
    let _turn = serial();
    let r = gitlab_rig();
    std::fs::remove_dir_all(&r.w.bare).unwrap();
    ahead(&r);
    let err = go(&r, &tools_of(&r), &args()).unwrap_err();
    assert!(matches!(err, Error::Push(_)), "{err}");
    assert!(
        err.to_string()
            .starts_with("the push failed and the commit stays local"),
        "{err}"
    );
    assert_eq!(status(&r), "");
    assert_eq!(
        g(&r.w.git, &r.w.work, &["log", "-1", "--format=%s"]),
        "Rename the expiring flag"
    );
}

fn open_only(r: &Rig) -> Result<MergeRequest, Error> {
    let a = args();
    let req = MrRequest {
        base: &a.base,
        title: &a.title,
        linear_ids: &a.ids,
        composer_text: &a.text,
    };
    push_and_open(
        &r.w.git,
        &tools_of(r),
        &repo_of(r),
        PushGate { confirmed: false },
        req,
    )
}

#[test]
fn push_and_open_pushes_what_is_committed_and_leaves_the_rest_alone() {
    let _turn = serial();
    let r = gitlab_rig();
    std::fs::write(r.w.work.join("a.txt"), "ahead\n").unwrap();
    g(&r.w.git, &r.w.work, &["commit", "-q", "-am", "ahead"]);
    dirty(&r);
    let before = status(&r);
    let mr = open_only(&r).unwrap();
    assert_eq!(mr.state, MergeRequestState::Open);
    assert!(pushed(&r));
    assert!(calls(&r).iter().any(|c| c.starts_with("pr create")));
    assert_eq!(status(&r), before, "nothing else is staged or committed");
    assert_eq!(
        g(&r.w.git, &r.w.work, &["log", "-1", "--format=%s"]),
        "ahead"
    );
}

#[test]
fn push_and_open_with_nothing_committed_ahead_is_refused_even_when_dirty() {
    let _turn = serial();
    let r = gitlab_rig();
    dirty(&r);
    let err = open_only(&r).unwrap_err();
    assert!(
        matches!(err, Error::NothingToCommit(ref b) if b == "main"),
        "{err}"
    );
    assert!(!pushed(&r));
    assert!(calls(&r).is_empty());
}
