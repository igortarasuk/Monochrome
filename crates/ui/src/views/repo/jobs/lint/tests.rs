use mono_agents::lint::MissingTool;
use mono_core::diagnostics::Severity;
use mono_core::events::Event;
use mono_core::settings::{RepositorySettings, Setting};
use mono_core::store::Store;

use super::testing::{Replay, TFLINT_CLEAN, bin_dir, fixtures, raw};
use super::*;

fn repo(go: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    crate::testing::put(dir.path().join("main.tf"), "");
    if go {
        crate::testing::put(dir.path().join("go.mod"), "module acme\n");
    }
    dir
}

const ALL: [Tool; 4] = Tool::ALL;

fn job(runner: &Arc<Replay>, bins: &tempfile::TempDir, vulns: bool) -> LintJob {
    LintJob {
        repo: RepoId::new(),
        vulns,
        scope: LintScope::All,
        seq: 1,
        stamps: Arc::default(),
        bus: Bus::new(),
        cache: Arc::new(DiagnosticsCache::new()),
        cancel: Arc::new(AtomicBool::new(false)),
        runner: runner.clone(),
        path: bins.path().as_os_str().to_owned(),
        home: None,
    }
}

fn again(job: &LintJob, runner: &Arc<Replay>, bins: &tempfile::TempDir, vulns: bool) -> LintJob {
    LintJob {
        runner: runner.clone(),
        path: bins.path().as_os_str().to_owned(),
        vulns,
        ..job.clone()
    }
}

fn held(job: &LintJob) -> Vec<Diagnostic> {
    job.cache
        .latest(job.repo)
        .map(|(_, d)| d.as_ref().clone())
        .unwrap_or_default()
}

fn finding(tool: Tool, line: u32) -> Diagnostic {
    Diagnostic {
        path: "a.tf".into(),
        line,
        col: None,
        severity: Severity::Warning,
        tool,
        code: "rule".into(),
        message: "text".into(),
        url: None,
    }
}

fn report(runs: Vec<(Tool, Outcome)>) -> Report {
    Report {
        by_tool: runs,
        diagnostics: Vec::new(),
        covers: Vec::new(),
    }
}

#[test]
fn a_run_replaces_the_tools_findings_and_announces_them() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let job = job(&Replay::new(fixtures), &bins, false);
    let mut rx = job.bus.subscribe();
    let end = scan_repo(&job, repo.path(), vec![Tool::Tflint]);
    let found = held(&job);
    assert!(!found.is_empty());
    assert!(found.iter().all(|d| d.tool == Tool::Tflint));
    assert!(found.iter().any(|d| d.path.ends_with("variables.tf")));
    assert_eq!(end.statuses, vec![(Tool::Tflint, ToolStatus::Ran)]);
    let Ok(Event::LintChanged {
        repo: id,
        generation,
    }) = rx.try_recv()
    else {
        panic!("no announcement");
    };
    assert_eq!((id, generation), (job.repo, end.ticket));
}

#[test]
fn a_clean_run_clears_what_the_tool_had() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let first = job(&Replay::new(fixtures), &bins, false);
    scan_repo(&first, repo.path(), vec![Tool::Tflint]);
    assert!(!held(&first).is_empty());
    let clean = Replay::new(|_| raw(0, TFLINT_CLEAN));
    let end = scan_repo(
        &again(&first, &clean, &bins, false),
        repo.path(),
        vec![Tool::Tflint],
    );
    assert!(held(&first).is_empty());
    assert_eq!(end.statuses, vec![(Tool::Tflint, ToolStatus::Ran)]);
}

#[test]
fn a_failed_run_keeps_the_old_findings() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let first = job(&Replay::new(fixtures), &bins, false);
    scan_repo(&first, repo.path(), vec![Tool::Tflint]);
    let before = held(&first);
    let broken = Replay::new(|_| raw(2, b"this is not json"));
    let end = scan_repo(
        &again(&first, &broken, &bins, false),
        repo.path(),
        vec![Tool::Tflint],
    );
    assert_eq!(held(&first), before);
    assert!(matches!(
        end.statuses[0],
        (Tool::Tflint, ToolStatus::Failed(_))
    ));
}

#[test]
fn a_missing_tool_keeps_the_old_findings_and_reads_skipped() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let first = job(&Replay::new(fixtures), &bins, false);
    scan_repo(&first, repo.path(), vec![Tool::Tflint]);
    let before = held(&first);
    let (none, empty) = (Replay::new(fixtures), bin_dir(&[]));
    let end = scan_repo(
        &again(&first, &none, &empty, false),
        repo.path(),
        vec![Tool::Tflint],
    );
    assert_eq!(held(&first), before);
    assert_eq!(end.statuses, vec![(Tool::Tflint, ToolStatus::Skipped)]);
    assert!(none.called().is_empty());
}

#[test]
fn a_tool_switched_off_loses_its_findings() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let first = job(&Replay::new(fixtures), &bins, false);
    scan_repo(&first, repo.path(), vec![Tool::Tflint]);
    assert!(!held(&first).is_empty());
    let end = scan_repo(&first, repo.path(), Vec::new());
    assert!(held(&first).is_empty());
    assert!(end.statuses.is_empty() && end.enabled.is_empty());
}

#[test]
fn govulncheck_waits_for_a_commit_and_a_go_module() {
    let bins = bin_dir(&["tflint", "golangci-lint", "go"]);
    let go = repo(true);
    let runner = Replay::new(fixtures);
    let saved = scan_repo(&job(&runner, &bins, false), go.path(), ALL.to_vec());
    assert!(!saved.asked.contains(&Tool::Govulncheck));
    assert!(saved.statuses.iter().all(|(t, _)| *t != Tool::Govulncheck));
    let committed = scan_repo(&job(&runner, &bins, true), go.path(), ALL.to_vec());
    assert!(committed.asked.contains(&Tool::Govulncheck));
    assert!(
        committed
            .statuses
            .contains(&(Tool::Govulncheck, ToolStatus::Ran))
    );
    let no_go = repo(false);
    let plain = scan_repo(&job(&runner, &bins, true), no_go.path(), ALL.to_vec());
    assert!(plain.statuses.iter().all(|(t, _)| *t != Tool::Govulncheck));
    let vulns = runner.called().iter().filter(|c| *c == "go").count();
    assert_eq!(vulns, 1, "only the committed Go repository");
}

#[test]
fn a_cancelled_scan_writes_nothing() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let job = job(&Replay::new(fixtures), &bins, false);
    job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut rx = job.bus.subscribe();
    scan_repo(&job, repo.path(), vec![Tool::Tflint]);
    assert!(job.cache.latest(job.repo).is_none());
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_late_scan_cannot_overwrite_a_newer_one() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let job = job(&Replay::new(fixtures), &bins, false);
    let late = job.cache.begin();
    scan_repo(&job, repo.path(), vec![Tool::Tflint]);
    let before = held(&job);
    let wrote = job
        .cache
        .update(&job.bus, job.repo, late, Vec::new(), &job.cancel);
    assert_eq!(wrote, None);
    assert_eq!(held(&job), before);
}

#[test]
fn merge_replaces_what_ran_and_keeps_what_did_not() {
    let old = [
        finding(Tool::Tflint, 1),
        finding(Tool::AnsibleLint, 2),
        finding(Tool::GolangciLint, 3),
        finding(Tool::Govulncheck, 4),
    ];
    let rep = report(vec![
        (Tool::Tflint, Outcome::Ran(vec![finding(Tool::Tflint, 9)])),
        (Tool::AnsibleLint, Outcome::Failed("boom".into())),
        (
            Tool::GolangciLint,
            Outcome::Skipped(MissingTool(Tool::GolangciLint)),
        ),
        (
            Tool::Govulncheck,
            Outcome::Skipped(MissingTool(Tool::Govulncheck)),
        ),
    ]);
    let found = merge(&old, &rep, &ALL, &ALL);
    let seen: Vec<(Tool, u32)> = found.iter().map(|d| (d.tool, d.line)).collect();
    assert_eq!(
        seen,
        [
            (Tool::AnsibleLint, 2),
            (Tool::GolangciLint, 3),
            (Tool::Govulncheck, 4),
            (Tool::Tflint, 9),
        ]
    );
}

#[test]
fn merge_drops_a_tool_with_nothing_to_look_at_or_switched_off() {
    let old = [finding(Tool::Tflint, 1), finding(Tool::AnsibleLint, 2)];
    let empty = report(Vec::new());
    let both = [Tool::Tflint, Tool::AnsibleLint];
    let gone = merge(&old, &empty, &both, &both);
    assert!(gone.is_empty(), "asked, nothing applies: {gone:?}");
    let off = merge(&old, &empty, &[], &[Tool::AnsibleLint]);
    let seen: Vec<Tool> = off.iter().map(|d| d.tool).collect();
    assert_eq!(seen, [Tool::AnsibleLint], "tflint is switched off");
}

#[test]
fn merge_keeps_a_tool_that_was_not_asked() {
    let old = [finding(Tool::Govulncheck, 4), finding(Tool::Tflint, 1)];
    let rep = report(vec![(Tool::Tflint, Outcome::Ran(Vec::new()))]);
    let asked = [Tool::Tflint];
    let found = merge(&old, &rep, &asked, &[Tool::Tflint, Tool::Govulncheck]);
    let seen: Vec<Tool> = found.iter().map(|d| d.tool).collect();
    assert_eq!(seen, [Tool::Govulncheck]);
}

#[test]
fn the_tools_follow_the_global_switch_and_the_repo_override() {
    let s = Settings::new(Store::open_in_memory().unwrap());
    let id = RepositorySettings::register(&s, Path::new("/src/acme"), "acme")
        .unwrap()
        .id;
    let (global, repo) = (Scope::Global, Scope::Repo(id));
    assert_eq!(enabled_tools(Some(&s), &repo), Tool::ALL);
    assert_eq!(enabled_tools(None, &repo), Tool::ALL);
    let off = Setting::LintTflint.parse("false").unwrap();
    s.write(&global, Setting::LintTflint, &off).unwrap();
    assert!(!enabled_tools(Some(&s), &repo).contains(&Tool::Tflint));
    let on = Setting::LintTflint.parse("true").unwrap();
    s.write(&repo, Setting::LintTflint, &on).unwrap();
    assert!(enabled_tools(Some(&s), &repo).contains(&Tool::Tflint));
    assert!(!enabled_tools(Some(&s), &global).contains(&Tool::Tflint));
    s.clear(&repo, Setting::LintTflint).unwrap();
    assert!(!enabled_tools(Some(&s), &repo).contains(&Tool::Tflint));
}

#[test]
fn unreadable_lint_settings_leave_every_tool_on() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    {
        let store = Store::open(&db).unwrap();
        mono_core::settings::Setting::LintTflint
            .plant(store.conn(), "\"maybe\"")
            .unwrap();
    }
    let s = Settings::open_at(&db).unwrap();
    assert_eq!(enabled_tools(Some(&s), &Scope::Global), Tool::ALL);
}

fn scoped(job: &LintJob, scope: LintScope, vulns: bool) -> LintJob {
    LintJob {
        vulns,
        scope,
        ..job.clone()
    }
}

#[test]
fn a_changed_scope_runs_only_when_a_lint_file_changed_since_the_last_look() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let runner = Replay::new(fixtures);
    let first = job(&runner, &bins, false);
    let changed = scoped(&first, LintScope::Changed, false);
    let unseen = scan_repo(&changed, repo.path(), vec![Tool::Tflint]);
    assert_eq!(runner.called(), ["tflint"], "no look yet: the whole tree");
    assert_eq!(unseen.files, None);
    let found = held(&first);
    crate::testing::put(repo.path().join("notes.md"), "n");
    let quiet = scan_repo(&changed, repo.path(), vec![Tool::Tflint]);
    assert_eq!(runner.called().len(), 1, "no lint file changed");
    assert!(quiet.statuses.is_empty() && quiet.asked.is_empty());
    assert_eq!(quiet.files, None, "the whole tree is as last looked at");
    assert_eq!(held(&first), found, "the findings stay");
    crate::testing::put(repo.path().join("main.tf"), "variable \"x\" {}\n");
    let again = scan_repo(&changed, repo.path(), vec![Tool::Tflint]);
    assert_eq!(runner.called(), ["tflint", "tflint"]);
    assert_eq!(again.statuses, [(Tool::Tflint, ToolStatus::Ran)]);
}

#[test]
fn a_file_scope_reports_its_files_and_keeps_tools_it_had_nothing_for() {
    let (repo, bins) = (repo(false), bin_dir(&["tflint"]));
    let runner = Replay::new(fixtures);
    let first = job(&runner, &bins, false);
    scan_repo(&first, repo.path(), vec![Tool::Tflint]);
    let found = held(&first);
    let saved = scoped(&first, LintScope::Files(vec!["README.md".into()]), false);
    let end = scan_repo(&saved, repo.path(), vec![Tool::Tflint]);
    assert_eq!(end.files, Some(vec!["README.md".to_owned()]));
    assert_eq!(runner.called().len(), 1, "tflint has nothing in README.md");
    assert!(end.asked.is_empty(), "nothing cleared");
    assert_eq!(held(&first), found);
}

#[test]
fn a_commit_runs_the_vulnerability_check_even_when_nothing_changed() {
    let bins = bin_dir(&["tflint", "go"]);
    let go = repo(true);
    let runner = Replay::new(fixtures);
    let first = job(&runner, &bins, false);
    scan_repo(&first, go.path(), ALL.to_vec());
    let commit = scoped(&first, LintScope::Changed, true);
    let end = scan_repo(&commit, go.path(), ALL.to_vec());
    assert_eq!(end.statuses, [(Tool::Govulncheck, ToolStatus::Ran)]);
    assert_eq!(end.asked, [Tool::Govulncheck]);
    assert_eq!(runner.called(), ["tflint", "go"], "no linter ran again");
}

#[test]
fn a_run_replaces_only_the_findings_it_covers() {
    let at = |path: &str, line| Diagnostic {
        path: path.into(),
        ..finding(Tool::AnsibleLint, line)
    };
    let old = vec![at("a.yml", 1), at("b.yml", 2), finding(Tool::Tflint, 3)];
    let rep = Report {
        by_tool: vec![(
            Tool::AnsibleLint,
            Outcome::Ran(vec![at("a.yml", 9), at("c.yml", 1)]),
        )],
        diagnostics: Vec::new(),
        covers: vec![(Tool::AnsibleLint, lint::Cover::Files(vec!["a.yml".into()]))],
    };
    let found = merge(&old, &rep, &[], &ALL);
    let kept: Vec<(String, u32)> = found
        .iter()
        .map(|d| (d.path.display().to_string(), d.line))
        .collect();
    assert_eq!(
        kept,
        [("a.tf".into(), 3), ("a.yml".into(), 9), ("b.yml".into(), 2)],
        "a.yml replaced, b.yml and tflint kept, c.yml was not looked at"
    );
}
