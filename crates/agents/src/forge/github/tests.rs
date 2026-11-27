use super::*;
use crate::forge::tests::fixture;

const BRANCH: &str = "docs/gh-skill-gh-api-field-passing";

fn want(number: u64, state: MergeRequestState) -> MergeRequest {
    MergeRequest {
        url: format!("https://github.com/acme/widget/pull/{number}"),
        number,
        state,
    }
}

#[test]
fn an_open_request_in_review_is_open() {
    let got = parse_list(fixture("gh_pr_list_branch.json").as_bytes(), BRANCH);
    assert_eq!(got.unwrap(), Some(want(14700, MergeRequestState::Open)));
}

#[test]
fn an_approved_request_is_approved() {
    let got = parse_list(
        fixture("gh_pr_approved.json").as_bytes(),
        "eng-2-rename-expiring-flag",
    );
    assert_eq!(got.unwrap(), Some(want(14665, MergeRequestState::Approved)));
}

#[test]
fn the_view_output_parses_with_and_without_a_branch_name() {
    let open = parse_list(fixture("gh_pr_open.json").as_bytes(), BRANCH);
    assert_eq!(open.unwrap(), Some(want(14700, MergeRequestState::Open)));
    let merged = parse_list(fixture("gh_pr_merged.json").as_bytes(), "anything");
    assert_eq!(merged.unwrap(), Some(want(1, MergeRequestState::Merged)));
}

#[test]
fn an_empty_list_is_no_request() {
    let got = parse_list(fixture("gh_pr_list_branch_none.json").as_bytes(), "x");
    assert_eq!(got.unwrap(), None);
}

#[test]
fn a_request_for_another_head_branch_is_ignored() {
    let got = parse_list(fixture("gh_pr_list_branch.json").as_bytes(), "other");
    assert_eq!(got.unwrap(), None);
}

#[test]
fn state_and_review_decision_map_to_one_state() {
    use MergeRequestState::*;
    for (state, review, want) in [
        ("OPEN", "", Some(Open)),
        ("OPEN", "REVIEW_REQUIRED", Some(Open)),
        ("OPEN", "CHANGES_REQUESTED", Some(Open)),
        ("OPEN", "APPROVED", Some(Approved)),
        ("MERGED", "APPROVED", Some(Merged)),
        ("CLOSED", "", Some(Closed)),
        ("DRAFT", "", None),
    ] {
        assert_eq!(state_of(state, review), want, "{state} {review}");
    }
}

#[test]
fn malformed_output_is_an_error_naming_the_item() {
    let json = fixture("gh_pr_list_branch.json");
    let unknown = json.replacen("\"OPEN\"", "\"WEIRD\"", 1);
    let cut = json.replacen("\"number\": 14700,", "", 1);
    for (text, needle) in [
        (unknown.as_str(), "item 0: unknown state \"WEIRD\""),
        (cut.as_str(), "item 0"),
        ("not json", "expected"),
        ("\"x\"", "expected a list or an object"),
    ] {
        let err = parse_list(text.as_bytes(), BRANCH).unwrap_err().to_string();
        assert!(err.contains(needle), "{err}");
        assert!(err.starts_with("cannot read gh output"), "{err}");
    }
}

#[test]
fn the_list_command_asks_for_all_states_with_review_decision() {
    assert_eq!(
        list_argv("ENG-1-x"),
        [
            "pr",
            "list",
            "--head=ENG-1-x",
            "--state=all",
            "--limit=20",
            "--json=number,url,state,reviewDecision,headRefName"
        ]
    );
}

#[test]
fn the_create_command_is_argv_with_every_value_attached_to_its_flag() {
    assert_eq!(
        create_argv("ENG-1-x", "main", "-t [ENG-1] x", "line\n\nRefs ENG-1"),
        [
            "pr",
            "create",
            "--head=ENG-1-x",
            "--base=main",
            "--title=-t [ENG-1] x",
            "--body=line\n\nRefs ENG-1"
        ]
    );
}

fn mode_fixture(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/../../tests/fixtures/forge/github/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn refusal(err: &str) -> Error {
    let said = String::from_utf8(mode_fixture(err)).unwrap();
    Error::Tool {
        tool: "gh",
        message: format!("exited with 1: {}", said.trim()),
    }
}

#[test]
fn the_repository_reads_its_push_permission() {
    assert!(can_push(&mode_fixture("repo_admin.json")).unwrap());
    assert!(!can_push(&mode_fixture("repo_noadmin.json")).unwrap());
    assert!(can_push(b"{}").is_err());
}

#[test]
fn the_protection_read_tells_unprotected_from_not_visible() {
    let un = protection_of(Err(refusal("protection_unprotected.err")));
    assert_eq!(un, Protection::Unprotected);
    let hidden = protection_of(Err(refusal("protection_not_visible.err")));
    assert_eq!(hidden, Protection::Unreadable);
    let missing = protection_of(Err(refusal("protection_branch_not_found.err")));
    assert_eq!(missing, Protection::Unreadable);
    assert_eq!(protection_of(Ok(b"{}".to_vec())), Protection::Protected);
}

fn repo_with_origin(url: &str) -> (tempfile::TempDir, Git) {
    let git = Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
    let dir = tempfile::tempdir().unwrap();
    let wait = std::time::Duration::from_secs(10);
    git.run(dir.path(), &["init", "-q", "-b", "main"], wait)
        .unwrap();
    git.run(dir.path(), &["remote", "add", "origin", url], wait)
        .unwrap();
    (dir, git)
}

fn gh(repo: &'static str, protection: &'static str) -> (tempfile::TempDir, GithubSource) {
    let (dir, git) = repo_with_origin("git@github.com:acme-dev/widget.git");
    let source = GithubSource::new(
        Arc::new(move |_: &Path, argv: &[String], _: std::time::Duration| {
            if argv == repo_argv("acme-dev/widget") {
                Ok(mode_fixture(repo))
            } else if argv[1].starts_with("repos/acme-dev/widget/branches/")
                && argv[1].ends_with("/protection")
            {
                Err(refusal(protection))
            } else {
                panic!("unexpected {argv:?}");
            }
        }),
        git,
    );
    (dir, source)
}

#[test]
fn the_github_source_follows_permission_then_protection() {
    let (d, own) = gh("repo_admin.json", "protection_unprotected.err");
    assert_eq!(own.can_push_default(d.path(), "monochrome"), Some(true));
    let (d, public) = gh("repo_noadmin.json", "protection_not_visible.err");
    assert_eq!(public.can_push_default(d.path(), "trunk"), Some(false));
    let (d, blind) = gh("repo_admin.json", "protection_not_visible.err");
    assert_eq!(blind.can_push_default(d.path(), "monochrome"), None);
    let (d, git) = repo_with_origin("git@github.com:acme-dev/widget.git");
    let broken = GithubSource::new(
        Arc::new(|_: &Path, _: &[String], _: std::time::Duration| Err(Error::MissingTool("gh"))),
        git,
    );
    assert_eq!(broken.can_push_default(d.path(), "main"), None);
    let (d, git) = repo_with_origin("/srv/acme/widget");
    let local = GithubSource::new(
        Arc::new(
            |_: &Path, argv: &[String], _: std::time::Duration| -> Result<Vec<u8>, Error> {
                panic!("asked {argv:?}")
            },
        ),
        git,
    );
    assert_eq!(local.can_push_default(d.path(), "main"), None);
}

#[test]
fn the_api_path_comes_from_the_remote_and_escapes_the_branch() {
    assert_eq!(
        slug_of("git@github.com:acme-dev/widget.git").as_deref(),
        Some("acme-dev/widget")
    );
    assert_eq!(
        slug_of("https://github.com/acme-dev/widget").as_deref(),
        Some("acme-dev/widget")
    );
    assert_eq!(
        slug_of("https://user@github.com/o/r.git/").as_deref(),
        Some("o/r")
    );
    assert_eq!(slug_of("/srv/acme/widget"), None);
    assert_eq!(slug_of("git@github.com:onlyowner"), None);
    assert_eq!(repo_argv("o/r"), ["api", "repos/o/r"]);
    assert_eq!(
        protection_argv("o/r", "release/1.x"),
        ["api", "repos/o/r/branches/release%2F1.x/protection"]
    );
    assert_eq!(path_segment("main"), "main");
}
