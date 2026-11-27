#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use mono_agents::forge::{Error, mr_for_branch};
use mono_core::domain::{MergeRequest, MergeRequestState};

#[test]
fn gitlab_origin_asks_glab_and_reads_the_merged_request() {
    let _turn = serial();
    let w = world(GITLAB_URL);
    let list = w.path("list.json");
    std::fs::write(&list, fixture("glab_mr_list_branch_merged.json")).unwrap();
    let log = w.path("glab.log");
    let glab = fake_tool(w.root.path(), "glab", "mr", &list, &log);
    let t = runners(Some(glab), None);
    let got = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap();
    assert_eq!(
        got,
        Some(MergeRequest {
            url: "https://gitlab.example.com/acme/widget/-/merge_requests/2".into(),
            number: 2,
            state: MergeRequestState::Merged,
        })
    );
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        calls.trim(),
        "mr list --source-branch=ada --all --output=json --per-page=20"
    );
}

#[test]
fn github_origin_asks_gh_and_reads_the_approved_request() {
    let _turn = serial();
    let w = world(GITHUB_URL);
    let list = w.path("list.json");
    std::fs::write(&list, fixture("gh_pr_approved.json")).unwrap();
    let log = w.path("gh.log");
    let gh = fake_tool(w.root.path(), "gh", "pr", &list, &log);
    let t = runners(None, Some(gh));
    let got = mr_for_branch(&w.git, &t, &w.work, "eng-2-rename-expiring-flag").unwrap();
    assert_eq!(got.unwrap().state, MergeRequestState::Approved);
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .starts_with("pr list --head=")
    );
}

#[test]
fn a_branch_without_a_request_is_none() {
    let _turn = serial();
    let w = world(GITLAB_URL);
    let list = w.path("list.json");
    std::fs::write(&list, fixture("glab_mr_list_branch_none.json")).unwrap();
    let glab = fake_tool(w.root.path(), "glab", "mr", &list, &w.path("log"));
    let t = runners(Some(glab), None);
    assert_eq!(mr_for_branch(&w.git, &t, &w.work, "ada").unwrap(), None);
}

#[test]
fn a_missing_tool_is_named() {
    let _turn = serial();
    let w = world(GITLAB_URL);
    let t = runners(None, None);
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::MissingTool("glab")), "{err}");
    let w = world(GITHUB_URL);
    let t = runners(None, None);
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::MissingTool("gh")), "{err}");
}

#[test]
fn a_local_path_origin_is_not_a_forge() {
    let _turn = serial();
    let w = world("/srv/git/widget.git");
    let t = runners(None, None);
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::UnknownForge(_)), "{err}");
}

#[test]
fn a_self_hosted_host_with_credentials_is_gitlab() {
    let _turn = serial();
    let w = world("https://ada:hunter2@git.example.com/acme/widget.git");
    let t = runners(None, None);
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::MissingTool("glab")), "{err}");
}

#[test]
fn a_repository_without_origin_is_an_error() {
    let _turn = serial();
    let w = world(GITLAB_URL);
    g(&w.git, &w.work, &["remote", "remove", "origin"]);
    let t = runners(None, None);
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::Git(_)), "{err}");
}

#[test]
fn a_failing_tool_reports_its_stderr_and_exit_code() {
    let _turn = serial();
    let w = world(GITLAB_URL);
    let stderr = w.path("stderr.txt");
    std::fs::write(&stderr, fixture("glab_mr_view_missing.txt")).unwrap();
    let script = format!("#!/bin/sh\ncat '{}' >&2\nexit 1\n", stderr.display());
    let glab = install(w.root.path(), "glab", &script);
    let t = runners(Some(glab), None);
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::Tool { tool: "glab", .. }), "{err}");
    assert!(
        err.to_string()
            .contains("failed to get merge request 999: 404 Not Found"),
        "{err}"
    );
}

#[test]
fn a_tool_that_prints_garbage_is_a_parse_error() {
    let _turn = serial();
    let w = world(GITHUB_URL);
    let gh = install(w.root.path(), "gh", "#!/bin/sh\necho 'not json'\n");
    let t = runners(None, Some(gh));
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::Parse { tool: "gh", .. }), "{err}");
}

#[test]
fn a_tool_that_is_not_there_is_a_tool_error() {
    let _turn = serial();
    let w = world(GITLAB_URL);
    let t = runners(Some(w.path("no-such-glab")), None);
    let err = mr_for_branch(&w.git, &t, &w.work, "ada").unwrap_err();
    assert!(matches!(err, Error::Tool { tool: "glab", .. }), "{err}");
}
