use super::*;
use crate::forge::tests::fixture;

fn want(state: MergeRequestState) -> MergeRequest {
    MergeRequest {
        url: "https://gitlab.example.com/acme/widget/-/merge_requests/2".into(),
        number: 2,
        state,
    }
}

#[test]
fn a_merged_request_is_read_from_the_list_output() {
    let got = parse_list(fixture("glab_mr_list_branch_merged.json").as_bytes(), "ada").unwrap();
    assert_eq!(got, Some(want(MergeRequestState::Merged)));
}

#[test]
fn a_merged_request_is_read_from_the_view_output() {
    let got = parse_list(fixture("glab_mr_view_merged.json").as_bytes(), "ada").unwrap();
    assert_eq!(got, Some(want(MergeRequestState::Merged)));
}

#[test]
fn an_empty_list_is_no_request() {
    assert_eq!(
        parse_list(fixture("glab_mr_list_branch_none.json").as_bytes(), "ada").unwrap(),
        None
    );
}

#[test]
fn a_request_for_another_source_branch_is_ignored() {
    let json = fixture("glab_mr_list_branch_merged.json");
    assert_eq!(parse_list(json.as_bytes(), "other").unwrap(), None);
}

#[test]
fn the_state_words_map_one_to_one() {
    for (word, state) in [
        ("opened", Some(MergeRequestState::Open)),
        ("locked", Some(MergeRequestState::Open)),
        ("merged", Some(MergeRequestState::Merged)),
        ("closed", Some(MergeRequestState::Closed)),
        ("draft", None),
        ("", None),
    ] {
        assert_eq!(state_of(word), state, "{word}");
    }
}

#[test]
fn zero_required_approvals_and_nobody_approved_is_not_an_approval() {
    let json = fixture("glab_mr_approvals.json");
    assert!(json.contains("\"approved\": true"));
    assert!(!has_approver(json.as_bytes()).unwrap());
}

#[test]
fn the_approvals_reply_without_the_list_is_an_error() {
    for text in ["{}", "[]", "not json"] {
        let err = has_approver(text.as_bytes()).unwrap_err().to_string();
        assert!(err.starts_with("cannot read glab output"), "{err}");
    }
}

fn open_mr() -> MergeRequest {
    want(MergeRequestState::Open)
}

#[test]
fn an_open_request_asks_the_approvals_endpoint_once() {
    let seen = std::sync::Mutex::new(Vec::new());
    let runner = |_: &Path, argv: &[String], timeout: std::time::Duration| {
        seen.lock().unwrap().push((argv.to_vec(), timeout));
        Ok(fixture("glab_mr_approvals.json").into_bytes())
    };
    let got = resolve(&runner, Path::new("."), open_mr()).unwrap();
    assert_eq!(got.state, MergeRequestState::Open);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].0,
        ["api", "projects/:id/merge_requests/2/approvals"]
    );
    assert_eq!(seen[0].1, QUERY);
}

#[test]
fn merged_and_closed_requests_cost_no_approvals_call() {
    let asked = std::sync::Mutex::new(0);
    let runner = |_: &Path, _: &[String], _: std::time::Duration| {
        *asked.lock().unwrap() += 1;
        Ok(Vec::new())
    };
    for state in [MergeRequestState::Merged, MergeRequestState::Closed] {
        let got = resolve(&runner, Path::new("."), want(state)).unwrap();
        assert_eq!(got.state, state);
    }
    assert_eq!(*asked.lock().unwrap(), 0);
    let _ = runner(Path::new("."), &[], std::time::Duration::ZERO);
    assert_eq!(*asked.lock().unwrap(), 1, "the spy does count");
}

#[test]
fn a_failing_approvals_call_fails_the_lookup() {
    let runner = |_: &Path, _: &[String], _: std::time::Duration| -> Result<Vec<u8>, Error> {
        Err(Error::MissingTool("glab"))
    };
    assert!(resolve(&runner, Path::new("."), open_mr()).is_err());
}

#[test]
fn mr_for_branch_lists_then_resolves_without_approvals_for_merged() {
    let calls = std::sync::Mutex::new(Vec::new());
    let runner = |_: &Path, argv: &[String], _: std::time::Duration| {
        calls.lock().unwrap().push(argv[0].clone());
        Ok(fixture("glab_mr_list_branch_merged.json").into_bytes())
    };
    let got = mr_for_branch(&runner, Path::new("."), "ada").unwrap();
    assert_eq!(got, Some(want(MergeRequestState::Merged)));
    assert_eq!(*calls.lock().unwrap(), ["mr"]);
}

#[test]
fn malformed_output_is_an_error_naming_the_item() {
    let json = fixture("glab_mr_list_branch_merged.json");
    let unknown = json.replacen("\"state\": \"merged\"", "\"state\": \"weird\"", 1);
    let cut = json.replacen("\"iid\": 2,", "", 1);
    for (text, needle) in [
        (unknown.as_str(), "item 0: unknown state \"weird\""),
        (cut.as_str(), "item 0"),
        ("not json", "expected"),
        ("42", "expected a list or an object"),
        ("", "EOF"),
    ] {
        let err = parse_list(text.as_bytes(), "ada").unwrap_err().to_string();
        assert!(err.contains(needle), "{err}");
        assert!(err.starts_with("cannot read glab output"), "{err}");
    }
}

#[test]
fn the_list_command_asks_for_all_states_as_json() {
    assert_eq!(
        list_argv("ENG-1-x"),
        [
            "mr",
            "list",
            "--source-branch=ENG-1-x",
            "--all",
            "--output=json",
            "--per-page=20"
        ]
    );
}

#[test]
fn the_create_command_is_argv_with_every_value_attached_to_its_flag() {
    assert_eq!(
        create_argv("ENG-1-x", "main", "-t [ENG-1] x", "line\n\nRefs ENG-1"),
        [
            "mr",
            "create",
            "--source-branch=ENG-1-x",
            "--target-branch=main",
            "--title=-t [ENG-1] x",
            "--description=line\n\nRefs ENG-1",
            "--yes"
        ]
    );
}

fn mode_fixture(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/../../tests/fixtures/forge/gitlab/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn refusal(case: &str) -> Error {
    let said = String::from_utf8(mode_fixture(&format!("{case}_protected_404.err"))).unwrap();
    Error::Tool {
        tool: "glab",
        message: format!("exited with 1: {}", said.trim()),
    }
}

#[test]
fn the_access_is_the_larger_of_project_and_group() {
    assert_eq!(
        access_of(&mode_fixture("direct_project.json")).unwrap(),
        Some(40)
    );
    assert_eq!(
        access_of(&mode_fixture("mr_project.json")).unwrap(),
        Some(30)
    );
    assert_eq!(
        access_of(&mode_fixture("nopush_project.json")).unwrap(),
        Some(50)
    );
    let both = br#"{"permissions":{"project_access":{"access_level":30},"group_access":{"access_level":50}}}"#;
    assert_eq!(access_of(both).unwrap(), Some(50));
    let none = br#"{"permissions":{"project_access":null,"group_access":null}}"#;
    assert_eq!(access_of(none).unwrap(), None);
    assert!(access_of(b"{}").is_err());
}

#[test]
fn the_protection_reads_levels_and_tells_unprotected_from_unreadable() {
    let direct = protection_of(Ok(mode_fixture("direct_protected_main.json")));
    assert_eq!(
        direct,
        Protection::Protected(vec![PushLevel {
            level: 40,
            scoped: false
        }])
    );
    let nopush = protection_of(Ok(mode_fixture("nopush_protected_main.json")));
    assert_eq!(
        nopush,
        Protection::Protected(vec![PushLevel {
            level: 0,
            scoped: false
        }])
    );
    assert_eq!(
        protection_of(Err(refusal("direct"))),
        Protection::Unprotected
    );
    let other = Error::Tool {
        tool: "glab",
        message: "exited with 1: glab: 403 Forbidden (HTTP 403)".into(),
    };
    assert_eq!(protection_of(Err(other)), Protection::Unreadable);
    assert_eq!(protection_of(Ok(b"{}".to_vec())), Protection::Unreadable);
}

#[test]
fn the_captured_projects_decide_direct_or_merge_requests() {
    let case = |name: &str| {
        let access = access_of(&mode_fixture(&format!("{name}_project.json")))
            .unwrap()
            .unwrap();
        let p = protection_of(Ok(mode_fixture(&format!("{name}_protected_main.json"))));
        may_push(access, &p)
    };
    assert_eq!(case("direct"), Some(true), "push 40, access 40");
    assert_eq!(case("mr"), Some(false), "push 40, access 30");
    assert_eq!(
        case("nopush"),
        Some(false),
        "push 0: no one, whatever the access"
    );
    assert_eq!(may_push(30, &Protection::Unprotected), Some(true));
    assert_eq!(may_push(20, &Protection::Unprotected), Some(false));
    let scoped = Protection::Protected(vec![PushLevel {
        level: 40,
        scoped: true,
    }]);
    assert_eq!(may_push(30, &scoped), None);
    assert_eq!(may_push(50, &Protection::Unreadable), None);
}

#[test]
fn the_api_path_comes_from_the_remote_and_escapes_the_branch() {
    assert_eq!(
        project_path("git@git.example.org:group/sub/project.git").as_deref(),
        Some("group%2Fsub%2Fproject")
    );
    assert_eq!(
        project_path("https://git.example.org/group/project").as_deref(),
        Some("group%2Fproject")
    );
    assert_eq!(project_path("/srv/acme/widget"), None);
    assert_eq!(project_path("git@host:onlyone"), None);
    assert_eq!(project_argv("g%2Fp"), ["api", "projects/g%2Fp"]);
    assert_eq!(
        protection_argv("g%2Fp", "release/1.x"),
        ["api", "projects/g%2Fp/protected_branches/release%2F1.x"]
    );
}

fn repo_with_origin(url: &str) -> (tempfile::TempDir, Git) {
    let git = Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
    let dir = tempfile::tempdir().unwrap();
    let wait = std::time::Duration::from_secs(10);
    git.raw(dir.path(), &["init", "-q", "-b", "main"], wait)
        .unwrap();
    git.raw(dir.path(), &["remote", "add", "origin", url], wait)
        .unwrap();
    (dir, git)
}

#[test]
fn the_gitlab_source_asks_about_the_remotes_project() {
    let (dir, git) = repo_with_origin("git@git.example.org:acme/widget.git");
    let source = |case: &'static str| {
        GitlabSource::new(
            Arc::new(move |_: &Path, argv: &[String], _: std::time::Duration| {
                if argv == project_argv("acme%2Fwidget") {
                    Ok(mode_fixture(&format!("{case}_project.json")))
                } else if argv[1].starts_with("projects/acme%2Fwidget/protected_branches/") {
                    Ok(mode_fixture(&format!("{case}_protected_main.json")))
                } else {
                    panic!("unexpected {argv:?}");
                }
            }),
            git.clone(),
        )
    };
    assert_eq!(
        source("direct").can_push_default(dir.path(), "main"),
        Some(true)
    );
    assert_eq!(
        source("mr").can_push_default(dir.path(), "main"),
        Some(false)
    );
    assert_eq!(
        source("nopush").can_push_default(dir.path(), "main"),
        Some(false)
    );
    let broken = GitlabSource::new(
        Arc::new(|_: &Path, _: &[String], _: std::time::Duration| Err(Error::MissingTool("glab"))),
        git,
    );
    assert_eq!(broken.can_push_default(dir.path(), "main"), None);
}
