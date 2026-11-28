use super::*;

pub(crate) fn fixture(name: &str) -> String {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/forge/");
    std::fs::read_to_string(format!("{dir}{name}")).unwrap()
}

fn mr(number: u64, state: MergeRequestState) -> MergeRequest {
    MergeRequest {
        url: format!("https://example.com/mr/{number}"),
        number,
        state,
    }
}

#[test]
fn host_of_reads_every_remote_form() {
    for (url, want) in [
        ("https://github.com/acme/widget.git", Some("github.com")),
        (
            "https://user:pw@GitLab.Example.com/acme/w.git",
            Some("gitlab.example.com"),
        ),
        (
            "ssh://git@gitlab.example.com:2222/acme/w.git",
            Some("gitlab.example.com"),
        ),
        ("git@github.com:acme/widget.git", Some("github.com")),
        ("gitlab.example.com:acme/w.git", Some("gitlab.example.com")),
        ("/srv/git/widget.git", None),
        ("./widget", None),
        ("", None),
        ("https:///path", None),
    ] {
        assert_eq!(host_of(url).as_deref(), want, "{url}");
    }
}

#[test]
fn detect_names_github_and_treats_every_other_host_as_gitlab() {
    for (url, want) in [
        ("git@github.com:acme/widget.git", Some(Forge::GitHub)),
        ("https://github.com/acme/widget", Some(Forge::GitHub)),
        (
            "git@gitlab.example.com:acme/widget.git",
            Some(Forge::GitLab),
        ),
        (
            "https://gitlab.example.com/acme/widget.git",
            Some(Forge::GitLab),
        ),
        ("https://git.example.com/acme/w", Some(Forge::GitLab)),
        ("/srv/git/widget.git", None),
        ("", None),
    ] {
        assert_eq!(detect(url), want, "{url}");
    }
}

#[test]
fn pick_prefers_a_live_request_then_the_newest() {
    use MergeRequestState::*;
    assert_eq!(pick(vec![]), None);
    let found = vec![mr(5, Merged), mr(3, Open), mr(9, Closed)];
    assert_eq!(pick(found), Some(mr(3, Open)));
    let found = vec![mr(5, Merged), mr(9, Closed)];
    assert_eq!(pick(found), Some(mr(9, Closed)));
    let found = vec![mr(3, Open), mr(4, Approved)];
    assert_eq!(pick(found), Some(mr(4, Approved)));
}

#[test]
fn find_in_returns_only_executable_files_by_absolute_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("glab");
    std::fs::write(&run, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plain = dir.path().join("gh");
    std::fs::write(&plain, "x").unwrap();
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
    let path = std::env::join_paths([dir.path()]).unwrap();
    assert_eq!(find_in(&path, "glab"), Some(run));
    assert_eq!(find_in(&path, "gh"), None);
    assert_eq!(find_in(&path, "nothing"), None);
    let relative = std::env::join_paths(["relative/bin"]).unwrap();
    assert_eq!(find_in(&relative, "glab"), None);
}

#[test]
fn describe_prefers_the_json_error_message_of_the_whole_captured_stderr() {
    let failed = ProcessError::Failed {
        program: "glab".into(),
        argv: vec!["mr".into()],
        code: Some(1),
        stderr: fixture("glab_mr_view_missing.txt"),
    };
    assert_eq!(
        describe(&failed),
        "exited with 1: failed to get merge request 999: 404 Not Found"
    );
}

#[test]
fn describe_keeps_every_line_of_plain_stderr() {
    let plain = fixture("gh_pr_view_missing.txt");
    let failed = ProcessError::Failed {
        program: "glab".into(),
        argv: vec![],
        code: Some(1),
        stderr: format!("first line\n\n{plain}"),
    };
    let text = describe(&failed);
    assert!(
        text.starts_with("exited with 1: first line GraphQL: Could not resolve"),
        "{text}"
    );
}

#[test]
fn describe_covers_the_other_failures() {
    let signal = ProcessError::Failed {
        program: "glab".into(),
        argv: vec![],
        code: None,
        stderr: String::new(),
    };
    assert_eq!(describe(&signal), "exited with a signal: ");
    let timeout = ProcessError::Timeout {
        program: "glab".into(),
        argv: vec![],
        after: Duration::from_secs(3),
    };
    assert_eq!(describe(&timeout), "timed out after 3s");
    let io = ProcessError::Io {
        program: "glab".into(),
        argv: vec![],
        source: std::io::Error::other("boom"),
    };
    assert_eq!(describe(&io), "cannot run: boom");
}

#[test]
fn describe_masks_credentials_in_urls() {
    let failed = ProcessError::Failed {
        program: "glab".into(),
        argv: vec![],
        code: Some(128),
        stderr: "fatal: https://ada:hunter2@example.com/acme/w.git denied".into(),
    };
    let text = describe(&failed);
    assert!(!text.contains("hunter2"), "{text}");
    assert!(text.contains("https://***@example.com"), "{text}");
}

fn script(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("tool");
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn a_tool_runner_returns_stdout_and_names_itself_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let ok = script(dir.path(), "#!/bin/sh\necho \"$1\"\n");
    let runner = ToolRunner::new("glab", ok);
    let out = runner.run(dir.path(), &["hi".to_owned()], QUERY).unwrap();
    assert_eq!(out, b"hi\n");
    let bad = script(dir.path(), "#!/bin/sh\necho nope >&2\nexit 3\n");
    let err = ToolRunner::new("gh", bad)
        .run(dir.path(), &[], QUERY)
        .unwrap_err();
    assert!(matches!(err, Error::Tool { tool: "gh", .. }), "{err}");
    assert!(err.to_string().contains("exited with 3: nope"), "{err}");
}

#[test]
fn a_closure_is_a_runner() {
    let fake = |_: &Path, argv: &[String], _: Duration| Ok(argv.join(" ").into_bytes());
    let out = Runner::run(&fake, Path::new("."), &["a".into(), "b".into()], QUERY);
    assert_eq!(out.unwrap(), b"a b");
}

#[test]
fn each_forge_names_its_tool() {
    assert_eq!(Forge::GitLab.tool(), "glab");
    assert_eq!(Forge::GitHub.tool(), "gh");
}

fn executable(dir: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn locating_skips_a_relative_entry_and_goes_on_to_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let want = executable(dir.path(), "glab");
    let path = std::env::join_paths([Path::new("."), Path::new("bin"), dir.path()]).unwrap();
    assert_eq!(find_in(&path, "glab"), Some(want));
    let found = ToolRunner::locate(Forge::GitLab, &path).unwrap();
    assert_eq!(found.tool, "glab");
}

#[test]
fn locating_a_missing_tool_names_it() {
    let dir = tempfile::tempdir().unwrap();
    executable(dir.path(), "glab");
    let path = std::env::join_paths([dir.path()]).unwrap();
    let err = ToolRunner::locate(Forge::GitHub, &path).unwrap_err();
    assert!(matches!(err, Error::MissingTool("gh")), "{err}");
}

#[test]
fn path_runners_find_tools_over_the_process_path() {
    let runners = path_runners();
    for forge in [Forge::GitLab, Forge::GitHub] {
        match runners(forge) {
            Ok(_) => {}
            Err(Error::MissingTool(t)) => assert_eq!(t, forge.tool()),
            Err(e) => panic!("{e}"),
        }
    }
}

#[test]
fn mr_for_branch_in_a_repository_without_origin_is_a_git_error() {
    let dir = tempfile::tempdir().unwrap();
    let git = Git::locate().unwrap();
    git.raw(dir.path(), &["init", "-q"], QUERY).unwrap();
    let err = mr_for_branch(&git, &path_runners(), dir.path(), "x").unwrap_err();
    assert!(matches!(err, Error::Git(_)), "{err}");
}

#[test]
fn a_forge_is_reachable_with_a_known_origin_and_its_tool() {
    let git = Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
    let dir = tempfile::tempdir().unwrap();
    let wait = Duration::from_secs(10);
    git.raw(dir.path(), &["init", "-q"], wait).unwrap();
    let found: RunnerFor = Arc::new(|forge| {
        Ok(Box::new(ToolRunner::new(forge.tool(), "/bin/true".into())) as Box<dyn Runner>)
    });
    let missing: RunnerFor = Arc::new(|forge| Err(Error::MissingTool(forge.tool())));
    assert!(!reachable(&git, dir.path(), &found), "no origin");
    let set = |url: &str| {
        let _ = git.raw(dir.path(), &["remote", "remove", "origin"], wait);
        git.raw(dir.path(), &["remote", "add", "origin", url], wait)
            .unwrap();
    };
    set("/srv/acme/widget");
    assert!(
        !reachable(&git, dir.path(), &found),
        "a local path is no forge"
    );
    set("git@gitlab.example.com:acme/widget.git");
    assert!(reachable(&git, dir.path(), &found));
    assert!(!reachable(&git, dir.path(), &missing), "no glab");
}

#[test]
fn only_a_missing_forge_or_tool_is_absent() {
    assert!(Error::UnknownForge("/srv/acme".into()).absent());
    assert!(Error::MissingTool("glab").absent());
    let failed = Error::Tool {
        tool: "glab",
        message: "401".into(),
    };
    assert!(!failed.absent());
}

#[test]
fn the_forge_remote_follows_the_branch_then_the_default_then_origin() {
    let git = Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
    let dir = tempfile::tempdir().unwrap();
    let wait = Duration::from_secs(10);
    let run = |argv: &[&str]| {
        git.raw(dir.path(), argv, wait).unwrap();
    };
    run(&["init", "-q", "-b", "main"]);
    assert_eq!(
        forge_remote(&git, dir.path(), "main"),
        "origin",
        "no remote"
    );
    run(&["remote", "add", "only", "/srv/acme/widget"]);
    assert_eq!(
        forge_remote(&git, dir.path(), "main"),
        "only",
        "the only remote"
    );
    run(&["remote", "add", "origin", "/srv/acme/other"]);
    run(&["remote", "add", "fork", "/srv/acme/fork"]);
    assert_eq!(forge_remote(&git, dir.path(), "main"), "origin");
    run(&["config", "branch.main.remote", "fork"]);
    assert_eq!(
        forge_remote(&git, dir.path(), "main"),
        "fork",
        "the branch's own"
    );
    run(&["switch", "-q", "-c", "feat"]);
    assert_eq!(
        forge_remote(&git, dir.path(), "main"),
        "fork",
        "no own remote: the default branch's"
    );
    run(&["config", "branch.feat.remote", "only"]);
    assert_eq!(forge_remote(&git, dir.path(), "main"), "only");
}
