use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::testing::simulator;
use mono_core::diagnostics::{Diagnostic, DiagnosticsCache, Severity, Tool};
use mono_core::domain::RepoId;
use mono_core::events::Bus;

use super::super::jobs::lint_testing::{Replay, bin_dir, fixtures};
use super::super::model::fixtures::loaded;
use super::super::model::{LintEnd, ToolStatus, Trigger};
use super::super::tests::pump;
use super::*;
use crate::pool::Pool;

const L: Look = Look::DEFAULT;

fn view_with(m: model::RepoModel) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = m;
    (v, rt)
}

fn found(path: &str, line: u32, severity: Severity, tool: Tool) -> Diagnostic {
    Diagnostic {
        path: path.into(),
        line,
        col: None,
        severity,
        tool,
        code: "rule".into(),
        message: format!("message {line}"),
        url: None,
    }
}

fn model_with(list: Vec<Diagnostic>) -> model::RepoModel {
    let mut m = loaded();
    m.update(model::Msg::Diagnostics(Some(Box::new((6, Arc::new(list))))));
    m.update(model::Msg::LintDone(Some(Box::new(LintEnd {
        ticket: 6,
        seq: 0,
        files: None,
        asked: Tool::ALL.to_vec(),
        enabled: Tool::ALL.to_vec(),
        statuses: vec![
            (Tool::Tflint, ToolStatus::Ran),
            (Tool::AnsibleLint, ToolStatus::Skipped),
        ],
    }))));
    m
}

fn two_findings() -> Vec<Diagnostic> {
    let mut linked = found("a.tf", 3, Severity::Warning, Tool::Tflint);
    linked.url = Some("https://docs.example.com/rule".into());
    vec![linked, found("b.tf", 8, Severity::Error, Tool::Tflint)]
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<String> {
    let mut ui = simulator(el);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages().map(|m| format!("{m:?}")).collect()
}

#[test]
fn the_panel_lists_each_tool_with_its_outcome_and_whole_findings() {
    let (v, _rt) = view_with(model_with(two_findings()));
    let mut ui = simulator(v.problems_section(L));
    assert!(
        ui.find("⊗ 1 ⚠ 1").is_err(),
        "the counts are the status bar's"
    );
    for text in [
        "tflint · 2 problems",
        "a.tf:3",
        "message 3",
        "b.tf:8",
        "message 8",
        "rule",
        "docs",
    ] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
    assert!(
        ui.find("error").is_ok() && ui.find("warn ").is_ok(),
        "the level is a word"
    );
    assert!(
        ui.find("ansible-lint · skipped: not found on the app's PATH")
            .is_ok(),
        "a skipped tool says why"
    );
}

#[test]
fn a_row_press_names_the_findings_it_was_drawn_from() {
    let (v, _rt) = view_with(model_with(two_findings()));
    let sent = click(v.problems_section(L), "b.tf:8");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("OpenProblem"), "{sent:?}");
    assert!(sent[0].contains("generation: 6"), "{sent:?}");
    assert!(
        sent[0].contains("\"b.tf\"") && sent[0].contains("line: 8"),
        "{sent:?}"
    );
}

#[test]
fn a_rule_link_opens_through_the_url_path() {
    let (v, _rt) = view_with(model_with(two_findings()));
    let sent = click(v.problems_section(L), "docs");
    assert!(sent[0].contains("OpenProblemUrl"), "{sent:?}");
    assert!(
        sent[0].contains("https://docs.example.com/rule"),
        "{sent:?}"
    );
}

#[test]
fn nothing_shows_before_a_scan_has_found_or_said_anything() {
    let (v, _rt) = view_with(loaded());
    assert!(v.problems_lead(Look::DEFAULT).is_none());
    let mut ui = simulator(v.terminal_pane(L));
    assert!(ui.find(PROBLEMS).is_err(), "no tab without findings");
}

#[test]
fn a_long_list_scrolls_inside_the_panel() {
    let many: Vec<Diagnostic> = (1..=400)
        .map(|n| found("a.tf", n, Severity::Warning, Tool::Tflint))
        .collect();
    let (v, _rt) = view_with(model_with(many));
    let mut ui = simulator(v.problems_section(L));
    assert!(ui.find("tflint · 400 problems").is_ok());
    let last = ui.find("message 400").unwrap();
    assert!(last.visible_bounds().is_none(), "off screen");
}

#[test]
fn the_status_count_opens_the_problems_tab_and_changes_has_no_section() {
    let mut m = model_with(two_findings());
    m.workspace = model::WorkspaceTab::Changes;
    let (mut v, _rt) = view_with(m);
    let mut ui = simulator(v.workspace(L));
    assert!(ui.find("Changes").is_ok());
    assert!(ui.find(PROBLEMS).is_err(), "no section in the column");
    assert!(ui.find("b.tf:8").is_err());
    let x = crate::testing::ph(crate::icons::ui::Ui::XCircle);
    let sent = click(iced::widget::row(v.status_right(L)).into(), x.as_str());
    assert!(
        matches!(sent.as_slice(), [s] if s == "ShowProblems"),
        "{sent:?}"
    );
    drop(ui);
    let _ = v.update(Msg::ShowProblems);
    assert!(v.term.terminal_open() && v.problems_shown());
    let mut ui = simulator(v.terminal_pane(L));
    assert!(ui.find(PROBLEMS).is_ok(), "the tab");
    assert!(ui.find("b.tf:8").is_ok() && ui.find("message 8").is_ok());
}

#[test]
fn the_problems_tab_leads_the_terminal_strip_and_its_press_shows_the_list() {
    let (mut v, _rt) = view_with(model_with(two_findings()));
    let _ = v.update(Msg::ShowProblems);
    let _ = v.term_msg(crate::views::session::Msg::Select(7), None);
    let lead = v.problems_lead(Look::DEFAULT).unwrap();
    assert_eq!((lead.count, lead.tone, lead.on), (2, theme::ERROR, false));
    let mut ui = simulator(v.terminal_pane(L));
    assert!(ui.find("b.tf:8").is_err(), "the shell side first");
    assert!(ui.find("2").is_ok(), "the count on the tab");
    let sent = click(v.terminal_pane(L), PROBLEMS);
    assert!(
        matches!(sent.as_slice(), [s] if s.contains("Term(Lead)")),
        "{sent:?}"
    );
    drop(ui);
    let _ = v.update(Msg::Term(crate::views::session::Msg::Lead));
    assert!(v.problems_shown());
    let mut ui = simulator(v.terminal_pane(L));
    assert!(ui.find("b.tf:8").is_ok());
    drop(ui);
    let _ = v.term_msg(crate::views::session::Msg::Select(7), None);
    assert!(!v.problems_shown(), "a shell tab takes the pane back");
}

#[test]
fn the_problems_tab_closes_and_the_hide_button_folds_the_whole_panel() {
    let (mut v, _rt) = view_with(model_with(two_findings()));
    let _ = v.update(Msg::ShowProblems);
    assert!(v.problems_shown());
    let x = crate::testing::ph(crate::icons::ui::Ui::X);
    let sent = click(v.terminal_pane(L), x.as_str());
    assert!(
        matches!(sent.as_slice(), [s] if s.contains("LeadClose")),
        "{sent:?}"
    );
    let _ = v.update(Msg::Term(crate::views::session::Msg::LeadClose));
    assert!(!v.problems_shown());
    assert!(
        !v.term.terminal_open(),
        "no shell open: the panel folds with the list"
    );
    let _ = v.update(Msg::ShowProblems);
    let down = crate::testing::ph(crate::icons::ui::Ui::CaretDown);
    let sent = click(v.terminal_pane(L), down.as_str());
    assert!(
        matches!(sent.as_slice(), [s] if s.contains("HideDock")),
        "{sent:?}"
    );
    let _ = v.update(Msg::Term(crate::views::session::Msg::HideDock));
    assert!(!v.term.terminal_open() && !v.problems_shown());
}

#[test]
fn the_terminal_opens_without_problems_and_a_closed_problems_tab_leaves_the_shells() {
    let (v, _rt) = view_with(model_with(two_findings()));
    let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
    let mut v = v.with_sessions(Arc::new(fake), crate::views::session::SessionEnv::default());
    let _ = v.update(Msg::ToggleTerminal);
    assert!(v.term.terminal_open());
    let mut ui = simulator(v.terminal_pane(L));
    assert!(
        ui.find(PROBLEMS).is_err(),
        "the terminal alone opens no Problems tab"
    );
    drop(ui);
    let _ = v.update(Msg::ShowProblems);
    assert!(v.problems_shown());
    let _ = v.update(Msg::Term(crate::views::session::Msg::LeadClose));
    assert!(v.term.terminal_open(), "the shell keeps the panel open");
    assert!(!v.problems_shown());
    let mut ui = simulator(v.terminal_pane(L));
    assert!(
        ui.find(PROBLEMS).is_err(),
        "a closed Problems tab leaves the strip"
    );
    drop(ui);
    let _ = v.update(Msg::ToggleTerminal);
    let _ = v.update(Msg::ToggleTerminal);
    let mut ui = simulator(v.terminal_pane(L));
    assert!(
        ui.find(PROBLEMS).is_err(),
        "reopening the terminal brings no Problems tab"
    );
}

fn wired(
    dir: &std::path::Path,
    bins: &std::path::Path,
) -> (
    RepoView,
    Arc<DiagnosticsCache>,
    Arc<Replay>,
    tokio::runtime::Runtime,
) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    crate::testing::put(dir.join("repo/main.tf"), "");
    let cache = Arc::new(DiagnosticsCache::new());
    let runner = Replay::new(fixtures);
    let v = RepoView::new(
        RepoId::new(),
        "repo".into(),
        dir.join("repo"),
        Some(dir.join("m.db")),
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    )
    .with_lint(cache.clone(), Arc::new(AtomicBool::new(false)))
    .with_lint_runner(runner.clone())
    .with_search_path(bins.as_os_str().to_owned());
    (v, cache, runner, rt)
}

#[test]
fn opening_a_project_scans_it_once_through_the_runner() {
    let dir = crate::testing::temp_repo();
    let bins = bin_dir(&["tflint"]);
    let (mut v, cache, runner, _rt) = wired(dir.path(), bins.path());
    let seen = pump(&mut v, |v| v.boot());
    assert_eq!(runner.called(), ["tflint"], "one scan, at open");
    let done = seen
        .iter()
        .filter(|m| matches!(m, Msg::Model(model::Msg::LintDone(Some(_)))))
        .count();
    assert_eq!(done, 1);
    assert!(!v.model.lint.lint_running());
    let (generation, list) = cache.latest(v.id()).expect("findings cached");
    assert!(list.iter().any(|d| d.path.ends_with("variables.tf")));
    pump(&mut v, |v| {
        let entry = Some(Box::new((generation, list)));
        v.apply(model::Msg::Diagnostics(entry))
    });
    let rel = "environments/reference/04-secrets/variables.tf";
    assert!(!v.model.lint.lint_marks(rel).is_empty());
    assert!(v.model.lint.lint_totals().any());
    let rows = v.model.lint.problem_rows();
    assert!(rows[0].label().starts_with("tflint · "), "{:?}", rows[0]);
}

#[test]
fn the_palette_action_and_a_settings_change_scan_again() {
    let dir = crate::testing::temp_repo();
    let bins = bin_dir(&["tflint"]);
    let (mut v, _cache, runner, _rt) = wired(dir.path(), bins.path());
    pump(&mut v, |v| v.boot());
    pump(&mut v, |v| v.perform(model::RepoAction::LintNow));
    pump(&mut v, |v| v.apply(model::Msg::Lint(Trigger::Settings)));
    assert_eq!(runner.called().len(), 3, "open, palette, settings");
}

#[test]
fn a_view_without_the_app_wiring_ends_its_scan_at_once() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = super::super::tests::real_view(dir.path());
    assert!(!v.model.lint.lint_running(), "the open scan ended unwired");
    pump(&mut v, |v| v.apply(model::Msg::Lint(Trigger::Palette)));
    assert!(!v.model.lint.lint_running());
}

#[test]
fn a_session_less_view_ends_the_scan_instead_of_waiting() {
    let (mut v, _rt) = view_with(loaded());
    let cache = Arc::new(DiagnosticsCache::new());
    v = v.with_lint(cache, Arc::new(AtomicBool::new(false)));
    pump(&mut v, |v| v.apply(model::Msg::Lint(Trigger::Snapshot)));
    assert!(!v.model.lint.lint_running());
}

#[test]
fn a_commit_scan_adds_the_vulnerability_status_and_a_refresh_keeps_it() {
    let dir = crate::testing::temp_repo();
    let bins = bin_dir(&["tflint", "go"]);
    crate::testing::put(dir.path().join("repo/go.mod"), "module acme\n");
    let (mut v, _cache, runner, _rt) = wired(dir.path(), bins.path());
    pump(&mut v, |v| v.boot());
    let vuln = |v: &RepoView| v.model.tool_status(Tool::Govulncheck).cloned();
    assert_eq!(vuln(&v), None, "not at open");
    pump(&mut v, |v| v.apply(model::Msg::Lint(Trigger::Commit)));
    assert_eq!(vuln(&v), Some(ToolStatus::Ran), "after a commit");
    pump(&mut v, |v| v.apply(model::Msg::Lint(Trigger::Refresh)));
    assert_eq!(
        vuln(&v),
        Some(ToolStatus::Ran),
        "a refresh keeps what it did not run"
    );
    let labels: Vec<String> = v
        .model
        .lint
        .problem_rows()
        .iter()
        .map(model::ProblemRow::label)
        .collect();
    assert!(
        labels.iter().any(|l| l == "govulncheck · no problems"),
        "{labels:?}"
    );
    let vulns = runner.called().iter().filter(|c| *c == "go").count();
    assert_eq!(vulns, 1, "the refresh did not run it again");
}

#[test]
fn a_long_problem_list_reports_its_scroll() {
    let many: Vec<Diagnostic> = (1..=400)
        .map(|n| found("a.tf", n, Severity::Warning, Tool::Tflint))
        .collect();
    let (v, _rt) = view_with(model_with(many));
    let seen = crate::testing::scroll(
        v.problems_section(L),
        iced::Size::new(800.0, 600.0),
        iced::Point::new(300.0, 100.0),
    );
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Scrolled(List::Problems, _))),
        "{seen:?}"
    );
}

const WHY: &str = "ERROR: Ansible requires the locale encoding to be UTF-8; Detected None. \
                   subprocess.CalledProcessError: Command returned non-zero exit status 1. \
                   (exited with 1: cannot read ansible-lint output: EOF)";

fn failed_heading() -> ProblemRow {
    ProblemRow::Tool {
        tool: Tool::AnsibleLint,
        text: format!("failed: {WHY}"),
        tone: theme::ERROR,
    }
}

#[test]
fn a_failed_tool_shows_its_whole_cause_wrapped() {
    let rows = [failed_heading()];
    let el: Element<'_, Msg> = container(problem_row(L, &rows[0], 1))
        .id("row")
        .width(320)
        .into();
    let mut ui = iced_test::Simulator::with_size(
        iced::Settings::default(),
        iced::Size::new(320.0, 400.0),
        el,
    );
    assert!(
        ui.find(rows[0].label().as_str()).is_ok(),
        "every word, no tip"
    );
    let b = ui.find(iced::widget::Id::new("row")).unwrap().bounds();
    assert!(
        b.width <= 320.5 && b.height > 3.0 * L.meta(),
        "it wraps: {b:?}"
    );
}

const ROLE: &str = "roles/web/tasks/main.yml";
const ROLE_TEXT: &str =
    include_str!("../../../../../../tests/fixtures/lint/ansible_lint_file_input.yml");

fn git(dir: &std::path::Path, argv: &[&str]) {
    let git = crate::testing::isolated_git(&dir.join("home"));
    let run = git.raw(&dir.join("repo"), argv, std::time::Duration::from_secs(30));
    if let Err(e) = run {
        panic!("{argv:?}: {e}");
    }
}

fn calls_after(runner: &Replay, skip: usize) -> Vec<(String, String)> {
    let names = runner.called().into_iter().skip(skip);
    let argvs = runner.argvs().into_iter().skip(skip);
    names
        .zip(argvs)
        .map(|(n, a)| (n, a.last().cloned().unwrap_or_default()))
        .collect()
}

#[test]
fn a_save_lints_only_the_saved_file() {
    let dir = crate::testing::temp_repo();
    let bins = bin_dir(&["tflint", "ansible-lint"]);
    let role = dir.path().join("repo").join(ROLE);
    std::fs::create_dir_all(role.parent().unwrap()).unwrap();
    crate::testing::put(&role, ROLE_TEXT);
    let (mut v, _cache, runner, _rt) = wired(dir.path(), bins.path());
    pump(&mut v, |v| v.boot());
    let opened = runner.called().len();
    assert_eq!(
        runner.called(),
        ["tflint", "ansible-lint"],
        "the whole tree at open"
    );
    pump(&mut v, |v| v.apply(model::Msg::OpenAt(ROLE.into(), 2)));
    let edit = |input| model::Msg::Edit {
        group: 0,
        rel: ROLE.into(),
        input: model::EditorInput {
            input,
            rows: 20,
            cols: 80,
        },
    };
    let typed = mono_core::editor::Command::Type("x".into());
    pump(&mut v, |v| v.apply(edit(model::Input::Command(typed))));
    pump(&mut v, |v| v.apply(edit(model::Input::Save)));
    assert_eq!(
        calls_after(&runner, opened),
        [("ansible-lint".to_owned(), ROLE.to_owned())],
        "one run of the tool that reads YAML, on the saved file only"
    );
    assert!(!v.model.lint.lint_running());
}

#[test]
fn a_branch_change_lints_the_files_it_changed() {
    let dir = crate::testing::temp_repo();
    let bins = bin_dir(&["tflint", "ansible-lint"]);
    let role = dir.path().join("repo").join(ROLE);
    std::fs::create_dir_all(role.parent().unwrap()).unwrap();
    crate::testing::put(&role, ROLE_TEXT);
    git(dir.path(), &["add", ROLE]);
    git(dir.path(), &["commit", "-q", "-m", "role"]);
    git(dir.path(), &["checkout", "-q", "-b", "other"]);
    crate::testing::put(&role, format!("{ROLE_TEXT}# other\n"));
    git(dir.path(), &["commit", "-q", "-am", "other"]);
    git(dir.path(), &["checkout", "-q", "main"]);
    let (mut v, _cache, runner, _rt) = wired(dir.path(), bins.path());
    pump(&mut v, |v| v.boot());
    let opened = runner.called().len();
    git(dir.path(), &["checkout", "-q", "other"]);
    let handle = v.session.as_ref().expect("open").handle.clone();
    let generation = handle
        .refresh(&crate::testing::isolated_git(&dir.path().join("home")))
        .unwrap()
        .expect("a newer snapshot");
    let event = mono_core::events::Event::RepoChanged {
        repo: handle.id(),
        generation,
    };
    pump(&mut v, |v| v.on_bus(&event));
    assert_eq!(
        calls_after(&runner, opened),
        [("ansible-lint".to_owned(), ROLE.to_owned())],
        "the changed role file only; main.tf did not change"
    );
    crate::testing::put(dir.path().join("repo/notes.md"), "n\n");
    let generation = handle
        .refresh(&crate::testing::isolated_git(&dir.path().join("home")))
        .unwrap()
        .expect("a newer snapshot");
    let event = mono_core::events::Event::RepoChanged {
        repo: handle.id(),
        generation,
    };
    pump(&mut v, |v| v.on_bus(&event));
    assert_eq!(
        calls_after(&runner, opened).len(),
        1,
        "no lint file changed"
    );
    assert!(!v.model.lint.lint_running());
}

#[test]
fn the_refresh_button_scans_again_and_waits_while_a_scan_runs() {
    let (v, _rt) = view_with(model_with(two_findings()));
    let again = crate::testing::ph(crate::icons::ui::Ui::ArrowsClockwise);
    let sent = click(v.problems_section(L), again.as_str());
    assert!(sent[0].contains("Lint(Refresh)"), "{sent:?}");
    let mut m = model_with(two_findings());
    m.update(model::Msg::Lint(Trigger::Palette));
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.problems_section(L));
    let _ = ui.click(again.as_str());
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    let asked = sent.iter().any(|m| m.contains("Lint("));
    assert!(!asked, "disabled while running: {sent:?}");
}

#[test]
fn a_row_shows_its_whole_place_and_message_and_its_press_carries_the_column() {
    let mut f = found(
        "roles/web/tasks/a-very-long-directory-name/main.yml",
        2,
        Severity::Warning,
        Tool::AnsibleLint,
    );
    f.col = Some(9);
    let no_col = found("b.tf", 1, Severity::Info, Tool::Tflint);
    let (v, _rt) = view_with(model_with(vec![f, no_col]));
    let place = "roles/web/tasks/a-very-long-directory-name/main.yml:2:9";
    let mut ui = simulator(v.problems_section(L));
    assert!(ui.find(place).is_ok() && ui.find("message 2").is_ok());
    assert!(ui.find("info ").is_ok());
    let sent = click(v.problems_section(L), place);
    assert!(sent[0].contains("col: Some(9)"), "{sent:?}");
    let sent = click(v.problems_section(L), "b.tf:1");
    assert!(sent[0].contains("col: None"), "{sent:?}");
}

#[test]
fn the_rescan_takes_its_own_press() {
    let rescan = crate::testing::ph(Ui::ArrowsClockwise);
    let (v, _rt) = view_with(model_with(two_findings()));
    let sent = click(v.problems_section(L), &rescan);
    assert!(
        matches!(sent.as_slice(), [s] if s.contains("Lint(Refresh)")),
        "the rescan alone: {sent:?}"
    );
    let mut m = model_with(two_findings());
    m.update(model::Msg::Lint(Trigger::Refresh));
    assert!(m.lint.lint_running(), "the case this guards");
    let (v, _rt) = view_with(m);
    let sent = click(v.problems_section(L), &rescan);
    assert!(sent.is_empty(), "a refused rescan sends nothing: {sent:?}");
}

#[test]
fn a_running_or_empty_scan_says_so() {
    let mut m = loaded();
    m.update(model::Msg::Lint(Trigger::Open));
    let (v, _rt) = view_with(m);
    assert!(
        v.problems_lead(Look::DEFAULT).is_some(),
        "a running scan has its tab"
    );
    let mut ui = simulator(v.problems_section(L));
    assert!(ui.find(model::LINTING).is_ok());
    let mut m = loaded();
    m.update(model::Msg::Lint(Trigger::Open));
    m.update(model::Msg::LintDone(Some(Box::new(LintEnd {
        ticket: 1,
        seq: 0,
        files: None,
        asked: Tool::ALL.to_vec(),
        enabled: Tool::ALL.to_vec(),
        statuses: vec![],
    }))));
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.problems_section(L));
    assert!(ui.find(model::NO_LINTER).is_ok());
}
