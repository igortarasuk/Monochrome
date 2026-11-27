use std::sync::Mutex;

use mono_git::run::GitError;

use super::*;
use crate::forge::describe;

const GL_GET: &str = include_str!("../../../../../tests/fixtures/ci/glab_ci_get_branch.json");
const GL_LIST: &str = include_str!("../../../../../tests/fixtures/ci/glab_ci_list.json");
const GL_MISSING: &str = include_str!("../../../../../tests/fixtures/ci/glab_ci_get_missing.txt");
const GH_LIMIT1: &str =
    include_str!("../../../../../tests/fixtures/ci/gh_run_list_branch_limit1.json");
const GH_COMMIT: &str = include_str!("../../../../../tests/fixtures/ci/gh_run_list_commit.json");
const GH_NONE: &str = include_str!("../../../../../tests/fixtures/ci/gh_run_list_none.json");
const GH_VIEW: &str = include_str!("../../../../../tests/fixtures/ci/gh_run_view_jobs.json");

type Calls = Arc<Mutex<Vec<Vec<String>>>>;

fn job(stage: &str, status: Status, allow_failure: bool) -> Job {
    Job {
        id: 0,
        name: format!("{stage}-job"),
        stage: stage.into(),
        status,
        url: "https://example.com/job".into(),
        allow_failure,
    }
}

fn answering(answers: Vec<Result<&'static str, Error>>) -> (Calls, RunnerFor) {
    let calls: Calls = Arc::default();
    let queue = Arc::new(Mutex::new(answers.into_iter()));
    let seen = calls.clone();
    let runner_for: RunnerFor = Arc::new(move |_| {
        let seen = seen.clone();
        let queue = queue.clone();
        let run = move |_: &Path, argv: &[String], _: Duration| {
            seen.lock().unwrap().push(argv.to_vec());
            let next = queue.lock().unwrap().next().unwrap();
            next.map(|s| s.as_bytes().to_vec())
        };
        Ok(Box::new(run) as Box<dyn Runner>)
    });
    (calls, runner_for)
}

fn missing_error() -> Error {
    let failed = GitError::Failed {
        argv: Vec::new(),
        code: Some(1),
        stderr: GL_MISSING.into(),
    };
    Error::Tool {
        tool: "glab",
        message: describe(&failed),
    }
}

#[test]
fn gitlab_states_map_as_a_table() {
    use Status::*;
    let table = [
        ("created", Some(Pending)),
        ("waiting_for_resource", Some(Pending)),
        ("preparing", Some(Pending)),
        ("pending", Some(Pending)),
        ("scheduled", Some(Pending)),
        ("running", Some(Running)),
        ("success", Some(Success)),
        ("failed", Some(Failed)),
        ("canceled", Some(Canceled)),
        ("canceling", Some(Canceled)),
        ("skipped", Some(Skipped)),
        ("manual", Some(Manual)),
        ("", None),
        ("exploded", None),
    ];
    for (word, want) in table {
        assert_eq!(gitlab_status(word), want, "{word:?}");
    }
}

#[test]
fn github_states_map_as_a_table() {
    use Status::*;
    let table = [
        ("queued", "", Some(Pending)),
        ("waiting", "", Some(Pending)),
        ("requested", "", Some(Pending)),
        ("pending", "", Some(Pending)),
        ("in_progress", "", Some(Running)),
        ("completed", "success", Some(Success)),
        ("completed", "neutral", Some(Success)),
        ("completed", "failure", Some(Failed)),
        ("completed", "timed_out", Some(Failed)),
        ("completed", "startup_failure", Some(Failed)),
        ("completed", "cancelled", Some(Canceled)),
        ("completed", "stale", Some(Canceled)),
        ("completed", "skipped", Some(Skipped)),
        ("completed", "action_required", Some(Manual)),
        ("completed", "", None),
        ("completed", "melted", None),
        ("exploded", "", None),
    ];
    for (status, conclusion, want) in table {
        assert_eq!(
            github_status(status, conclusion),
            want,
            "{status} {conclusion}"
        );
    }
}

#[test]
fn marks_are_one_per_status() {
    use Status::*;
    let table = [
        (Pending, '·'),
        (Running, '›'),
        (Success, '✓'),
        (Failed, '✗'),
        (Canceled, '−'),
        (Skipped, '−'),
        (Manual, '?'),
    ];
    for (status, mark) in table {
        assert_eq!(status.mark(), mark, "{status:?}");
    }
}

#[test]
fn no_jobs_means_no_stages() {
    assert!(derive_stages(&[]).is_empty());
}

#[test]
fn gitlab_fixture_parses_with_stages_from_jobs() {
    let p = parse_pipeline(GL_GET.as_bytes(), "ada").unwrap();
    assert_eq!(p.number, 604);
    assert_eq!(
        p.url,
        "https://gitlab.example.com/acme/widget/-/pipelines/412472"
    );
    assert_eq!(p.status, Status::Success);
    assert_eq!(p.jobs.len(), 4);
    assert_eq!(p.jobs[0].name, "image-pin");
    assert_eq!(p.jobs[0].stage, "prepare");
    assert_eq!(p.jobs[0].id, 1_187_117);
    assert_eq!(
        p.jobs[0].url,
        "https://gitlab.example.com/acme/widget/-/jobs/1187117"
    );
    assert!(!p.jobs[0].allow_failure);
    let stages: Vec<_> = p
        .stages
        .iter()
        .map(|s| (s.name.as_str(), s.status))
        .collect();
    let want = ["prepare", "build", "verify", "apply"].map(|n| (n, Status::Success));
    assert_eq!(stages, want);
}

#[test]
fn gitlab_pipeline_without_jobs_parses() {
    let json =
        r#"{"iid": 7, "status": "pending", "web_url": "https://example.com/p/7", "jobs": null}"#;
    let p = parse_pipeline(json.as_bytes(), "ada").unwrap();
    assert_eq!((p.number, p.status), (7, Status::Pending));
    assert!(p.jobs.is_empty() && p.stages.is_empty());
    let bare = r#"{"iid": 8, "status": "running", "web_url": "https://example.com/p/8"}"#;
    assert!(
        parse_pipeline(bare.as_bytes(), "ada")
            .unwrap()
            .jobs
            .is_empty()
    );
}

#[test]
fn gitlab_parse_failures_are_errors() {
    let unknown_job = GL_GET.replacen(
        "\"status\": \"success\",\n      \"failure_reason\"",
        "\"status\": \"exploded\",\n      \"failure_reason\"",
        1,
    );
    assert_ne!(unknown_job, GL_GET);
    let unknown_pipeline = r#"{"iid": 1, "status": "exploded", "web_url": "u"}"#;
    for bad in [
        "not json",
        GL_LIST,
        r#"{"status": "success"}"#,
        unknown_pipeline,
        unknown_job.as_str(),
    ] {
        let err = parse_pipeline(bad.as_bytes(), "ada").unwrap_err();
        assert!(matches!(err, Error::Parse { tool: "glab", .. }), "{err}");
    }
}

#[test]
fn parse_errors_are_redacted() {
    let err = parse_err("gh", "see https://ada:hunter2@example.com/x");
    assert!(!err.to_string().contains("hunter2"), "{err}");
}

#[test]
fn gitlab_asks_for_the_branch_pipeline() {
    let (calls, runner_for) = answering(vec![Ok(GL_GET)]);
    let runner = runner_for(Forge::GitLab).unwrap();
    let got = gitlab_pipeline_for_branch(&*runner, Path::new("/repo"), "ada").unwrap();
    assert_eq!(got.unwrap().number, 604);
    let want: Vec<String> = ["ci", "get", "--branch=ada", "--output=json"]
        .map(Into::into)
        .into();
    assert_eq!(*calls.lock().unwrap(), vec![want]);
}

#[test]
fn gitlab_other_failures_are_redacted_errors() {
    let failed = Error::Tool {
        tool: "glab",
        message: "exited with 1: cannot reach https://ada:hunter2@example.com/api".into(),
    };
    let (_, runner_for) = answering(vec![Err(failed), Ok("not json")]);
    let runner = runner_for(Forge::GitLab).unwrap();
    let err = gitlab_pipeline_for_branch(&*runner, Path::new("/repo"), "ada").unwrap_err();
    assert!(matches!(err, Error::Tool { .. }));
    assert!(!err.to_string().contains("hunter2"), "{err}");
    let err = gitlab_pipeline_for_branch(&*runner, Path::new("/repo"), "ada").unwrap_err();
    assert!(matches!(err, Error::Parse { .. }));
}

#[test]
fn scrub_leaves_other_errors_alone() {
    let e = scrub(Error::MissingTool("gh"));
    assert!(matches!(e, Error::MissingTool("gh")));
}

#[test]
fn branch_tip_reads_the_local_branch_only() {
    let dir = tempfile::tempdir().unwrap();
    let git = super::loop_tests::test_git();
    let run = |argv: &[&str]| git.run(dir.path(), argv, Duration::from_secs(20)).unwrap();
    run(&["init", "-q", "-b", "main"]);
    run(&["commit", "-q", "--allow-empty", "-m", "base"]);
    let oid = String::from_utf8(run(&["rev-parse", "main"]).stdout).unwrap();
    assert_eq!(
        branch_tip(&git, dir.path(), "main").as_deref(),
        Some(oid.trim())
    );
    assert_eq!(branch_tip(&git, dir.path(), "no-such-branch"), None);
}

const PUSH_LIST: &str = r#"[
    {"databaseId": 38873861244, "number": 8322, "workflowName": "Triage Scheduled Tasks", "event": "push"},
    {"databaseId": 41, "number": 70, "workflowName": "Nightly", "event": "schedule"},
    {"databaseId": 42, "number": 12, "workflowName": "CI", "event": "pull_request"},
    {"databaseId": 40, "number": 8321, "workflowName": "Triage Scheduled Tasks", "event": "push"}]"#;
const CI_VIEW: &str = r#"{"databaseId": 42, "status": "in_progress", "conclusion": "", "url": "https://github.com/acme/widget/actions/runs/42", "workflowName": "CI", "jobs": [{"databaseId": 7, "name": "build", "status": "in_progress", "conclusion": "", "url": "https://github.com/acme/widget/actions/runs/42/job/7"}]}"#;

fn view(workflow: &str, status: Status) -> RunView {
    RunView {
        url: format!("https://example.com/{workflow}"),
        workflow: workflow.into(),
        status,
        jobs: vec![job(workflow, status, false)],
    }
}

fn sample(number: u64, branch: &str) -> Pipeline {
    Pipeline {
        number,
        url: "https://example.com/p".into(),
        branch: branch.into(),
        status: Status::Running,
        stages: Vec::new(),
        jobs: Vec::new(),
    }
}

fn not_cancelled() -> AtomicBool {
    AtomicBool::new(false)
}

fn describe_missing() -> String {
    match missing_error() {
        Error::Tool { message, .. } => message,
        other => other.to_string(),
    }
}

#[test]
fn severity_orders_worst_first() {
    use Status::*;
    let worst_first = [Failed, Running, Pending, Manual, Canceled, Success, Skipped];
    for pair in worst_first.windows(2) {
        assert!(pair[0].severity() > pair[1].severity(), "{pair:?}");
    }
}

#[test]
fn stages_keep_first_seen_order_and_take_the_worst_job() {
    let jobs = [
        job("build", Status::Success, false),
        job("test", Status::Running, false),
        job("build", Status::Failed, false),
        job("test", Status::Success, false),
        job("lint", Status::Skipped, false),
        job("lint", Status::Skipped, false),
    ];
    let got: Vec<_> = derive_stages(&jobs)
        .into_iter()
        .map(|s| (s.name, s.status))
        .collect();
    let want = [
        ("build".to_owned(), Status::Failed),
        ("test".to_owned(), Status::Running),
        ("lint".to_owned(), Status::Skipped),
    ];
    assert_eq!(got, want);
}

#[test]
fn stage_status_is_the_worst_job_in_the_documented_order() {
    use Status::*;
    let table = [
        (vec![Canceled, Running], Running),
        (vec![Running, Failed], Failed),
        (vec![Success, Skipped], Success),
        (vec![Skipped, Skipped], Skipped),
        (vec![Canceled, Success], Canceled),
        (vec![Manual, Canceled], Manual),
        (vec![Pending, Manual], Pending),
        (vec![Success, Manual], Manual),
    ];
    for (statuses, want) in table {
        let jobs: Vec<Job> = statuses.iter().map(|s| job("s", *s, false)).collect();
        assert_eq!(derive_stages(&jobs)[0].status, want, "{statuses:?}");
    }
}

#[test]
fn a_job_allowed_to_fail_never_raises_its_stage_above_success() {
    use Status::*;
    for soft in [Failed, Manual, Canceled] {
        let jobs = [job("test", soft, true), job("test", Success, false)];
        assert_eq!(derive_stages(&jobs)[0].status, Success, "{soft:?}");
    }
    let alone = derive_stages(&[job("deploy", Failed, true)]);
    assert_eq!(alone[0].status, Success);
    for live in [Running, Pending] {
        let stages = derive_stages(&[job("test", live, true)]);
        assert_eq!(stages[0].status, live);
    }
    let hard = derive_stages(&[job("test", Failed, false)]);
    assert_eq!(hard[0].status, Failed);
}

#[test]
fn gitlab_jobs_are_sorted_by_id_and_ties_keep_the_order_seen() {
    let json = r#"{"iid": 1, "status": "running", "web_url": "u", "jobs": [
        {"id": 9, "name": "c", "stage": "deploy", "status": "pending", "web_url": "u"},
        {"id": 5, "name": "a", "stage": "test", "status": "success", "web_url": "u"},
        {"id": 5, "name": "b", "stage": "build", "status": "success", "web_url": "u"}]}"#;
    let p = parse_pipeline(json.as_bytes(), "ada").unwrap();
    let names: Vec<_> = p.jobs.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "c"]);
    let stages: Vec<_> = p.stages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(stages, ["test", "build", "deploy"]);
    assert_eq!(p.branch, "ada");
}

#[test]
fn glab_no_pipeline_wordings_are_all_none() {
    let said = [
        describe_missing(),
        "exited with 1: no pipeline found for merge request !4".to_owned(),
        "exited with 1: ERROR no pipeline found. It might not exist yet".to_owned(),
        "exited with 1: No pipelines running or available on branch ada".to_owned(),
    ];
    for message in said {
        let e = Error::Tool {
            tool: "glab",
            message: message.clone(),
        };
        let (_, runner_for) = answering(vec![Err(e)]);
        let runner = runner_for(Forge::GitLab).unwrap();
        let got = gitlab_pipeline_for_branch(&*runner, Path::new("/repo"), "ada");
        assert_eq!(got.unwrap(), None, "{message}");
    }
}

#[test]
fn the_captured_missing_stderr_is_none() {
    assert!(describe_missing().contains("No pipeline found"));
    let (_, runner_for) = answering(vec![Err(missing_error())]);
    let runner = runner_for(Forge::GitLab).unwrap();
    let got = gitlab_pipeline_for_branch(&*runner, Path::new("/repo"), "no-such-branch");
    assert_eq!(got.unwrap(), None);
}

#[test]
fn other_glab_failures_are_not_none() {
    let e = Error::Tool {
        tool: "glab",
        message: "exited with 1: 401 Unauthorized".into(),
    };
    let (_, runner_for) = answering(vec![Err(e)]);
    let runner = runner_for(Forge::GitLab).unwrap();
    let got = gitlab_pipeline_for_branch(&*runner, Path::new("/repo"), "ada");
    assert!(got.is_err());
}

#[test]
fn github_captured_lists_hold_no_push_run() {
    for list in [GH_LIMIT1, GH_COMMIT, GH_NONE] {
        assert_eq!(select_runs(list.as_bytes()).unwrap(), []);
    }
}

#[test]
fn github_keeps_the_newest_run_of_each_workflow_for_kept_events() {
    let runs = select_runs(PUSH_LIST.as_bytes()).unwrap();
    let want = [
        RunRef {
            id: 38_873_861_244,
            number: 8322,
        },
        RunRef { id: 42, number: 12 },
    ];
    assert_eq!(runs, want);
}

#[test]
fn github_reads_at_most_five_workflows() {
    let items: Vec<String> = (0..7)
        .map(|n| {
            format!(
                r#"{{"databaseId": {n}, "number": 1, "workflowName": "w{n}", "event": "push"}}"#
            )
        })
        .collect();
    let json = format!("[{}]", items.join(","));
    let runs = select_runs(json.as_bytes()).unwrap();
    let ids: Vec<u64> = runs.iter().map(|r| r.id).collect();
    assert_eq!(ids, [0, 1, 2, 3, 4]);
}

#[test]
fn github_run_view_fixture_parses() {
    let v = parse_run_view(GH_VIEW.as_bytes()).unwrap();
    assert_eq!(
        v.url,
        "https://github.com/acme/widget/actions/runs/38873861244"
    );
    assert_eq!(v.workflow, "Triage Scheduled Tasks");
    assert_eq!(v.status, Status::Success);
    let jobs: Vec<_> = v.jobs.iter().map(|j| (j.name.as_str(), j.status)).collect();
    let want = [
        ("no-response / noResponse", Status::Success),
        ("stale", Status::Skipped),
        ("pitch-surface", Status::Skipped),
    ];
    assert_eq!(jobs, want);
    assert!(
        v.jobs
            .iter()
            .all(|j| j.stage == v.workflow && !j.allow_failure)
    );
    assert_eq!(v.jobs[0].id, 116_884_107_887);
    assert!(v.jobs[0].url.ends_with("/job/116884107887"));
}

#[test]
fn github_run_in_progress_has_a_null_or_empty_conclusion() {
    for conclusion in ["null", "\"\""] {
        let json = format!(
            r#"{{"status": "in_progress", "conclusion": {conclusion}, "url": "https://example.com/r/5", "workflowName": "ci", "jobs": [{{"name": "a", "status": "queued", "conclusion": {conclusion}, "url": "https://example.com/j/1"}}]}}"#
        );
        let v = parse_run_view(json.as_bytes()).unwrap();
        assert_eq!(v.status, Status::Running);
        assert_eq!(v.jobs[0].status, Status::Pending);
        assert_eq!(v.jobs[0].id, 0);
    }
    let no_jobs = r#"{"status": "queued", "url": "u", "workflowName": "ci"}"#;
    assert!(parse_run_view(no_jobs.as_bytes()).unwrap().jobs.is_empty());
}

#[test]
fn github_parse_failures_are_errors() {
    let run = r#"{"status": "exploded", "url": "u", "workflowName": "ci"}"#;
    let job = r#"{"status": "completed", "conclusion": "success", "url": "u", "workflowName": "ci", "jobs": [{"name": "a", "status": "exploded", "url": "u"}]}"#;
    for bad in ["not json", "{}", run, job] {
        let err = parse_run_view(bad.as_bytes()).unwrap_err();
        assert!(matches!(err, Error::Parse { tool: "gh", .. }), "{err}");
    }
    for bad in ["{}", "[{}]", "nope"] {
        let err = select_runs(bad.as_bytes()).unwrap_err();
        assert!(matches!(err, Error::Parse { tool: "gh", .. }), "{bad}");
    }
}

#[test]
fn github_pipeline_joins_runs_into_stages() {
    assert_eq!(github_pipeline("trunk", Vec::new()), None);
    let runs = vec![
        (8322, view("Triage", Status::Success)),
        (12, view("CI", Status::Failed)),
        (3, view("Lint", Status::Skipped)),
    ];
    let p = github_pipeline("trunk", runs).unwrap();
    assert_eq!((p.number, p.status), (8322, Status::Failed));
    assert_eq!(p.url, "https://example.com/Triage");
    assert_eq!(p.branch, "trunk");
    let stages: Vec<_> = p
        .stages
        .iter()
        .map(|s| (s.name.as_str(), s.status))
        .collect();
    let want = [
        ("Triage", Status::Success),
        ("CI", Status::Failed),
        ("Lint", Status::Skipped),
    ];
    assert_eq!(stages, want);
    assert_eq!(p.jobs.len(), 3);
}

#[test]
fn github_lists_the_tip_then_views_each_kept_run() {
    let (calls, runner_for) = answering(vec![Ok(PUSH_LIST), Ok(GH_VIEW), Ok(CI_VIEW)]);
    let runner = runner_for(Forge::GitHub).unwrap();
    let got = github_pipeline_for_branch(&*runner, Path::new("/repo"), "trunk", "abc123").unwrap();
    let p = got.unwrap();
    assert_eq!((p.number, p.status), (8322, Status::Running));
    assert_eq!(p.stages.len(), 2);
    assert_eq!(p.jobs.len(), 4);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[0],
        [
            "run",
            "list",
            "--branch=trunk",
            "--commit=abc123",
            "--limit=20",
            "--json=status,conclusion,headBranch,url,databaseId,number,workflowName,createdAt,event,headSha"
        ]
    );
    let json = "--json=databaseId,status,conclusion,url,headBranch,workflowName,jobs";
    assert_eq!(calls[1], ["run", "view", "38873861244", json]);
    assert_eq!(calls[2], ["run", "view", "42", json]);
}

#[test]
fn github_without_a_kept_run_is_none_after_one_call() {
    for list in [GH_NONE, GH_COMMIT] {
        let (calls, runner_for) = answering(vec![Ok(list)]);
        let runner = runner_for(Forge::GitHub).unwrap();
        let got = github_pipeline_for_branch(&*runner, Path::new("/repo"), "trunk", "abc").unwrap();
        assert_eq!(got, None);
        assert_eq!(calls.lock().unwrap().len(), 1);
    }
}

#[test]
fn github_tool_failures_are_redacted_at_either_step() {
    let bad = || Error::Tool {
        tool: "gh",
        message: "exited with 1: https://ada:hunter2@example.com/x".into(),
    };
    let (_, runner_for) = answering(vec![Err(bad()), Ok(PUSH_LIST), Err(bad())]);
    let runner = runner_for(Forge::GitHub).unwrap();
    for _ in 0..2 {
        let err = github_pipeline_for_branch(&*runner, Path::new("/repo"), "t", "abc").unwrap_err();
        assert!(!err.to_string().contains("hunter2"), "{err}");
    }
}

#[test]
fn refresh_pipeline_picks_the_forge_by_origin() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let runner_for: RunnerFor = Arc::new(move |forge| {
        log.lock().unwrap().push(forge);
        let body = if forge == Forge::GitLab {
            GL_GET
        } else {
            GH_NONE
        };
        let run = move |_: &Path, _: &[String], _: Duration| Ok(body.as_bytes().to_vec());
        Ok(Box::new(run) as Box<dyn Runner>)
    });
    let path = Path::new("/repo");
    let gl = "git@gitlab.example.com:acme/widget.git";
    let got = refresh_pipeline(&runner_for, path, gl, "m", Some("abc")).unwrap();
    assert_eq!(got.unwrap().number, 604);
    let got = refresh_pipeline(&runner_for, path, gl, "m", None).unwrap();
    assert_eq!(got.unwrap().branch, "m");
    let gh = "https://github.com/acme/widget.git";
    assert_eq!(
        refresh_pipeline(&runner_for, path, gh, "m", Some("abc")).unwrap(),
        None
    );
    let asked = asked.lock().unwrap();
    assert_eq!(*asked, [Forge::GitLab, Forge::GitLab, Forge::GitHub]);
}

#[test]
fn github_without_a_local_tip_has_no_pipeline_and_asks_nothing() {
    let (calls, runner_for) = answering(vec![]);
    let gh = "https://github.com/acme/widget.git";
    let got = refresh_pipeline(&runner_for, Path::new("/repo"), gh, "m", None).unwrap();
    assert_eq!(got, None);
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn refresh_pipeline_refuses_an_unknown_origin_and_a_missing_tool() {
    let (_, runner_for) = answering(vec![]);
    let err = refresh_pipeline(&runner_for, Path::new("/repo"), "nonsense", "m", None).unwrap_err();
    assert!(matches!(err, Error::UnknownForge(_)));
    let none: RunnerFor = Arc::new(|_| Err(Error::MissingTool("glab")));
    let url = "https://gitlab.example.com/a/b";
    let err = refresh_pipeline(&none, Path::new("/repo"), url, "m", None).unwrap_err();
    assert!(matches!(err, Error::MissingTool("glab")));
}

#[test]
fn cache_set_bumps_the_generation_and_stays_silent_when_unchanged() {
    let cache = PipelineCache::new();
    let off = not_cancelled();
    let repo = RepoId::new();
    assert_eq!(cache.latest(repo), None);
    let mut rx = cache.subscribe();
    assert!(cache.set(repo, Some(sample(1, "ada")), &off));
    assert!(rx.has_changed().unwrap());
    rx.mark_unchanged();
    let (first, _) = cache.latest(repo).unwrap();
    assert!(!cache.set(repo, Some(sample(1, "ada")), &off));
    assert!(!rx.has_changed().unwrap());
    assert!(cache.set(repo, Some(sample(2, "ada")), &off));
    let (second, got) = cache.latest(repo).unwrap();
    assert!(second > first);
    assert_eq!(got.number, 2);
    assert!(cache.set(repo, Some(sample(2, "bob")), &off));
    assert!(cache.latest(repo).unwrap().0 > second);
}

#[test]
fn cache_removes_on_none_and_works_without_receivers() {
    let cache = PipelineCache::default();
    let off = not_cancelled();
    let repo = RepoId::new();
    assert!(!cache.set(repo, None, &off));
    assert!(cache.set(repo, Some(sample(3, "ada")), &off));
    assert!(cache.set(repo, None, &off));
    assert_eq!(cache.latest(repo), None);
    assert!(cache.subscribe().borrow().is_empty());
}

#[test]
fn a_cancelled_cache_takes_no_write_and_no_removal() {
    let cache = PipelineCache::new();
    let repo = RepoId::new();
    assert!(cache.set(repo, Some(sample(1, "ada")), &not_cancelled()));
    let on = AtomicBool::new(true);
    assert!(!cache.set(repo, Some(sample(2, "ada")), &on));
    assert!(!cache.set(repo, None, &on));
    assert_eq!(cache.latest(repo).unwrap().1.number, 1);
}

#[test]
fn the_tip_key_names_branch_and_commit() {
    assert_eq!(tip_key("ada", "abc"), "ada abc");
    assert_ne!(tip_key("ada", "abc"), tip_key("bob", "abc"));
}

#[test]
fn warnings_are_redacted() {
    let text = warning("exited with 1: https://ada:hunter2@example.com/x failed");
    assert!(!text.contains("hunter2"), "{text}");
    assert!(text.contains("exited with 1"));
}

#[test]
fn report_warns_once_and_notes_recovery() {
    let mut state = State::default();
    let id = RepoId::new();
    report(&mut state, id, Some("boom"));
    assert!(state.failing.contains(&id));
    report(&mut state, id, Some("boom again"));
    assert!(state.failing.contains(&id));
    report(&mut state, id, None);
    assert!(state.failing.is_empty());
}

#[test]
fn a_moving_pipeline_is_asked_on_every_live_pass_and_a_settled_one_waits_its_interval() {
    let cache = PipelineCache::new();
    let id = RepoId::new();
    let mut state = State::default();
    let times = (Duration::from_secs(60), Duration::from_secs(10));
    assert!(wanted(&state, &cache, id, times), "never asked yet");
    state.asked.insert(id, std::time::Instant::now());
    assert!(
        !wanted(&state, &cache, id, times),
        "nothing cached, asked just now"
    );
    let mut p = parse_pipeline(GL_GET.as_bytes(), "main").unwrap();
    p.status = Status::Success;
    for j in &mut p.jobs {
        j.status = Status::Success;
    }
    cache.set(id, Some(p.clone()), &AtomicBool::new(false));
    assert!(
        !wanted(&state, &cache, id, times),
        "settled: wait the interval"
    );
    p.jobs[0].status = Status::Pending;
    cache.set(id, Some(p), &AtomicBool::new(false));
    assert!(
        wanted(&state, &cache, id, times),
        "a pending job keeps it live"
    );
}
