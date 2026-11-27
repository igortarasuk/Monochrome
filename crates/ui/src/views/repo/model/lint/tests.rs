use std::sync::Arc;

use mono_git::state::Op;

use super::super::fixtures::{kinds, loaded};
use super::super::{Msg, OpEnd, PanelAct, RepoAction};
use super::*;
use mono_git::state::Snapshot;

fn found(path: &str, line: u32, severity: Severity, tool: Tool, code: &str) -> Diagnostic {
    Diagnostic {
        path: path.into(),
        line,
        col: None,
        severity,
        tool,
        code: code.into(),
        message: format!("{code} at {line}"),
        url: None,
    }
}

fn warn(path: &str, line: u32) -> Diagnostic {
    found(path, line, Severity::Warning, Tool::Tflint, "unused")
}

fn error(path: &str, line: u32) -> Diagnostic {
    found(path, line, Severity::Error, Tool::GolangciLint, "errcheck")
}

fn delivered(m: &mut RepoModel, generation: u64, list: Vec<Diagnostic>) {
    let entry = Some(Box::new((generation, Arc::new(list))));
    m.update(Msg::Diagnostics(entry));
}

fn end(ticket: u64, statuses: Vec<(Tool, ToolStatus)>) -> Msg {
    Msg::LintDone(Some(Box::new(LintEnd {
        ticket,
        seq: ticket,
        files: None,
        asked: Tool::ALL.to_vec(),
        enabled: Tool::ALL.to_vec(),
        statuses,
    })))
}

fn scopes(fx: &[Effect]) -> Vec<LintScope> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Lint(ask) => Some(ask.scope.clone()),
            _ => None,
        })
        .collect()
}

fn end_of(seq: u64, files: Option<&[&str]>) -> Msg {
    Msg::LintDone(Some(Box::new(LintEnd {
        ticket: seq + 100,
        seq,
        files: files.map(|f| f.iter().map(|s| (*s).to_owned()).collect()),
        asked: Vec::new(),
        enabled: Tool::ALL.to_vec(),
        statuses: Vec::new(),
    })))
}

fn opened_doc(m: &mut RepoModel, rel: &str, text: &str) {
    m.update(Msg::OpenAt(rel.into(), 1));
    m.update(Msg::DocLoaded(
        rel.into(),
        Ok(Arc::new(crate::testing::editor_model(rel, text))),
    ));
}

fn asks(fx: &[Effect]) -> Vec<bool> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Lint(ask) => Some(ask.vulns),
            _ => None,
        })
        .collect()
}

#[test]
fn counts_hold_errors_and_warnings_and_colour_by_the_worst() {
    let list = [
        error("a.go", 1),
        warn("a.go", 2),
        warn("a.go", 3),
        found("a.go", 4, Severity::Info, Tool::Tflint, "note"),
    ];
    let counts = LintCounts::of(&list);
    assert_eq!((counts.errors, counts.warnings), (1, 2));
    assert!(counts.any());
    let warnings = LintCounts::of(&list[1..]);
    assert_eq!((warnings.errors, warnings.warnings), (0, 2));
    let none = LintCounts::of(&list[3..]);
    assert!(!none.any());
}

#[test]
fn a_line_takes_the_worst_severity_and_lists_every_message() {
    let list = [
        warn("a.tf", 3),
        error("a.tf", 3),
        warn("a.tf", 7),
        found("a.tf", 9, Severity::Info, Tool::Tflint, "note"),
    ];
    let refs: Vec<&Diagnostic> = list.iter().collect();
    let marks = line_marks(&refs);
    let lines: Vec<(usize, Severity)> = marks.iter().map(|m| (m.line, m.severity)).collect();
    assert_eq!(
        lines,
        [
            (2, Severity::Error),
            (6, Severity::Warning),
            (8, Severity::Info)
        ]
    );
    assert_eq!(
        marks[0].text,
        "tflint unused: unused at 3\ngolangci-lint errcheck: errcheck at 3"
    );
}

#[test]
fn a_mark_names_at_most_six_findings() {
    let list: Vec<Diagnostic> = (0..9).map(|_| warn("a.tf", 1)).collect();
    let refs: Vec<&Diagnostic> = list.iter().collect();
    let text = &line_marks(&refs)[0].text;
    assert_eq!(text.lines().count(), 7);
    assert!(text.ends_with("… and 3 more"), "{text}");
}

#[test]
fn a_folded_header_shows_the_worst_mark_inside() {
    let list = [warn("a.tf", 3), error("a.tf", 5), warn("a.tf", 12)];
    let refs: Vec<&Diagnostic> = list.iter().collect();
    let marks = line_marks(&refs);
    assert_eq!(worst_in(&marks, 0, 1), None);
    assert_eq!(worst_in(&marks, 1, 6).map(|m| m.line), Some(4));
    assert_eq!(worst_in(&marks, 5, 20).map(|m| m.line), Some(11));
    assert_eq!(
        worst_in(&marks, 4, 4).map(|m| m.severity),
        Some(Severity::Error)
    );
}

#[test]
fn findings_become_marks_and_counts_per_file() {
    let mut m = loaded();
    delivered(
        &mut m,
        4,
        vec![warn("a.tf", 3), error("src/b.go", 8), warn("src/b.go", 9)],
    );
    assert_eq!(m.lint_marks("a.tf").len(), 1);
    assert_eq!(m.lint_marks("src/b.go").len(), 2);
    assert!(m.lint_marks("none.rs").is_empty());
    let c = m.lint_counts("src/b.go");
    assert_eq!((c.errors, c.warnings), (1, 1));
    let c = m.lint_counts("none.rs");
    assert_eq!((c.errors, c.warnings), (0, 0));
    let c = m.lint_totals();
    assert_eq!((c.errors, c.warnings), (1, 2));
    assert_eq!(m.problems_generation(), 4);
}

#[test]
fn an_older_generation_is_dropped_and_none_clears() {
    let mut m = loaded();
    delivered(&mut m, 5, vec![warn("a.tf", 1)]);
    delivered(&mut m, 4, vec![error("a.tf", 1), error("a.tf", 2)]);
    assert_eq!(m.problems_generation(), 5, "the older one is dropped");
    let c = m.lint_totals();
    assert_eq!((c.errors, c.warnings), (0, 1));
    delivered(&mut m, 5, vec![error("a.tf", 1)]);
    let c = m.lint_totals();
    assert_eq!((c.errors, c.warnings), (1, 0), "an equal one replaces");
    m.update(Msg::Diagnostics(None));
    assert!(m.lint_marks("a.tf").is_empty());
    assert_eq!(m.problems_generation(), 0);
}

#[test]
fn the_list_groups_findings_by_tool_with_each_outcome() {
    let list = vec![
        warn("a.tf", 3),
        error("src/b.go", 8),
        error("src/b.go", 9),
        found("play.yml", 2, Severity::Warning, Tool::AnsibleLint, "yaml"),
    ];
    let statuses = vec![
        (Tool::Tflint, ToolStatus::Ran),
        (
            Tool::AnsibleLint,
            ToolStatus::Failed("exited with 1".into()),
        ),
        (Tool::GolangciLint, ToolStatus::Ran),
        (Tool::Govulncheck, ToolStatus::Unsupported),
    ];
    let rows = problem_rows(&list, &statuses);
    let labels: Vec<String> = rows.iter().map(ProblemRow::label).collect();
    assert_eq!(
        labels,
        [
            "tflint · 1 problem",
            "a.tf:3  unused  unused at 3",
            "ansible-lint · failed: exited with 1",
            "play.yml:2  yaml  yaml at 2",
            "golangci-lint · 2 problems",
            "src/b.go:8  errcheck  errcheck at 8",
            "src/b.go:9  errcheck  errcheck at 9",
            "govulncheck · unsupported",
        ]
    );
    assert_eq!(problem_rows(&[], &[]), []);
    let skipped = outcome_text(Some(&ToolStatus::Skipped), 0).0;
    assert_eq!(skipped, "skipped: not found on the app's PATH");
    assert_eq!(outcome_text(None, 0).0, "no problems");
    assert_eq!(
        outcome_text(Some(&ToolStatus::Unsupported), 0).0,
        "unsupported"
    );
    let ProblemRow::Tool { tone, .. } = &rows[2] else {
        panic!("{rows:?}");
    };
    assert_eq!(*tone, theme::ERROR, "a failure is in the error token");
}

#[test]
fn a_finding_without_a_rule_name_reads_without_a_gap() {
    let mut f = warn("a.tf", 3);
    f.code = String::new();
    let rows = problem_rows(&[f], &[]);
    assert_eq!(rows[1].label(), "a.tf:3  unused at 3");
}

#[test]
fn statuses_of_tools_not_asked_are_kept_and_disabled_ones_go() {
    let old = vec![
        (Tool::Tflint, ToolStatus::Ran),
        (Tool::Govulncheck, ToolStatus::Unsupported),
        (Tool::AnsibleLint, ToolStatus::Ran),
    ];
    let end = LintEnd {
        ticket: 2,
        seq: 0,
        files: None,
        asked: vec![Tool::Tflint, Tool::AnsibleLint],
        enabled: vec![Tool::Tflint, Tool::Govulncheck],
        statuses: vec![(Tool::Tflint, ToolStatus::Failed("boom".into()))],
    };
    let merged = merge_statuses(&old, &end);
    assert_eq!(
        merged,
        [
            (Tool::Tflint, ToolStatus::Failed("boom".into())),
            (Tool::Govulncheck, ToolStatus::Unsupported),
        ],
        "tflint replaced, govulncheck kept, ansible-lint switched off"
    );
}

#[test]
fn a_scan_end_fills_the_list_and_a_late_one_is_dropped() {
    let mut m = loaded();
    delivered(&mut m, 3, vec![warn("a.tf", 1)]);
    m.update(end(
        9,
        vec![
            (Tool::Tflint, ToolStatus::Ran),
            (Tool::AnsibleLint, ToolStatus::Skipped),
        ],
    ));
    let labels: Vec<String> = m.problem_rows().iter().map(ProblemRow::label).collect();
    assert_eq!(
        labels,
        [
            "tflint · 1 problem",
            "a.tf:1  unused  unused at 1",
            "ansible-lint · skipped: not found on the app's PATH"
        ]
    );
    m.update(end(
        7,
        vec![(Tool::Tflint, ToolStatus::Failed("late".into()))],
    ));
    assert_eq!(m.problem_rows()[0].label(), "tflint · 1 problem");
}

#[test]
fn a_trigger_starts_one_scan_and_another_waits_for_it() {
    let mut m = loaded();
    let first = m.update(Msg::Lint(Trigger::Snapshot));
    assert_eq!(asks(&first), [false]);
    assert!(m.lint_running());
    assert!(m.update(Msg::Lint(Trigger::Snapshot)).is_empty());
    assert!(m.update(Msg::Lint(Trigger::Palette)).is_empty());
    let again = m.update(end(1, Vec::new()));
    assert_eq!(asks(&again), [false], "dirty: one re-run, not two");
    assert!(m.lint_running());
    let quiet = m.update(end(2, Vec::new()));
    assert!(quiet.is_empty() && !m.lint_running());
}

#[test]
fn a_commit_during_a_scan_re_runs_with_the_vulnerability_check() {
    let mut m = loaded();
    m.update(Msg::Lint(Trigger::Snapshot));
    assert!(m.update(Msg::Lint(Trigger::Commit)).is_empty());
    assert!(m.update(Msg::Lint(Trigger::Snapshot)).is_empty());
    let again = m.update(Msg::LintDone(None));
    assert_eq!(asks(&again), [true]);
}

#[test]
fn a_scan_that_could_not_run_frees_the_next_trigger() {
    let mut m = loaded();
    assert_eq!(asks(&m.update(Msg::Lint(Trigger::Open))), [false]);
    assert!(m.update(Msg::LintDone(None)).is_empty());
    assert_eq!(asks(&m.update(Msg::Lint(Trigger::Settings))), [false]);
}

#[test]
fn the_palette_action_scans_and_is_offered_with_a_snapshot() {
    let mut m = RepoModel::default();
    assert!(!m.available(RepoAction::LintNow, 0));
    let mut m2 = loaded();
    assert!(m2.available(RepoAction::LintNow, 0));
    let fx = m2.update(Msg::Action {
        action: RepoAction::LintNow,
        top: 0,
    });
    assert_eq!(asks(&fx), [false]);
    assert_eq!(RepoAction::LintNow.title(), "Lint now");
    assert_eq!(m.update(Msg::Lint(Trigger::Palette)).len(), 1);
}

#[test]
fn a_successful_save_scans_and_a_failed_one_does_not() {
    use super::super::{EditorInput, Input};
    let mut m = loaded();
    m.update(Msg::OpenAt("a.txt".into(), 1));
    m.update(Msg::DocLoaded(
        "a.txt".into(),
        Ok(Arc::new(crate::testing::editor_model("a.txt", "a\n"))),
    ));
    let typed = |m: &mut RepoModel| {
        let input = Input::Command(mono_core::editor::Command::Type("x".into()));
        let input = EditorInput {
            input,
            rows: 10,
            cols: 40,
        };
        m.update(Msg::Edit {
            group: 0,
            rel: "a.txt".into(),
            input,
        })
    };
    let save = |m: &mut RepoModel| {
        let input = EditorInput {
            input: Input::Save,
            rows: 10,
            cols: 40,
        };
        m.update(Msg::Edit {
            group: 0,
            rel: "a.txt".into(),
            input,
        })
    };
    typed(&mut m);
    let fx = save(&mut m);
    let [Effect::Save(_, job)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    crate::testing::put(&path, "a\n");
    let fx = m.update(Msg::Saved("a.txt".into(), job.clone().run(&path)));
    assert_eq!(asks(&fx), [false], "{:?}", kinds(&fx));
    assert_eq!(scopes(&fx), [LintScope::Files(vec!["a.txt".into()])]);
    m.update(Msg::LintDone(None));
    typed(&mut m);
    let fx = save(&mut m);
    let [Effect::Save(_, job)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    let fx = m.update(Msg::Saved("a.txt".into(), job.lost()));
    assert!(asks(&fx).is_empty(), "a failed save scans nothing");
}

#[test]
fn a_completed_commit_scans_with_the_vulnerability_check() {
    let mut m = loaded();
    m.update(Msg::MessageEdited("add the thing".into()));
    let generation = m.latest();
    let fx = m.update(Msg::Panel {
        generation,
        act: PanelAct::Op(Op::Commit),
    });
    assert_eq!(kinds(&fx), ["panel-op"], "the commit started");
    let fx = m.update(Msg::PanelEnd(OpEnd::Done));
    assert_eq!(asks(&fx), [true]);
    let mut again = loaded();
    again.update(Msg::MessageEdited("x".into()));
    again.update(Msg::Panel {
        generation,
        act: PanelAct::Op(Op::Commit),
    });
    let failed = OpEnd::Stale;
    assert!(asks(&again.update(Msg::PanelEnd(failed))).is_empty());
}

#[test]
fn a_press_on_a_row_opens_the_file_only_for_the_latest_findings() {
    let mut m = loaded();
    delivered(&mut m, 6, vec![warn("a.txt", 2)]);
    let stale = m.update(Msg::OpenProblem {
        generation: 5,
        rel: "a.txt".into(),
        line: 2,
        col: None,
    });
    assert!(stale.is_empty());
    assert_eq!(m.notice.as_ref().map(|n| n.1.as_str()), Some(STALE));
    let fx = m.update(Msg::OpenProblem {
        generation: 6,
        rel: "a.txt".into(),
        line: 2,
        col: None,
    });
    assert!(kinds(&fx).contains(&"load-doc"), "{:?}", kinds(&fx));
}

#[test]
fn a_rule_link_opens_only_a_url_the_latest_findings_hold() {
    let mut m = loaded();
    let mut f = warn("a.tf", 2);
    f.url = Some("https://docs.example.com/rule".into());
    delivered(&mut m, 6, vec![f]);
    let open = |m: &mut RepoModel, generation: u64, url: &str| {
        m.update(Msg::OpenProblemUrl {
            generation,
            url: url.into(),
        })
    };
    assert!(open(&mut m, 5, "https://docs.example.com/rule").is_empty());
    assert!(open(&mut m, 6, "https://elsewhere.example.com/").is_empty());
    let fx = open(&mut m, 6, "https://docs.example.com/rule");
    assert_eq!(kinds(&fx), ["open-url"]);
}

#[test]
fn the_problems_section_folds_and_unfolds() {
    let mut m = loaded();
    assert!(m.problems_open());
    m.update(Msg::ToggleProblems);
    assert!(!m.problems_open());
    m.update(Msg::ToggleProblems);
    assert!(m.problems_open());
}

#[test]
fn trigger_and_tone_helpers_say_what_they_mean() {
    assert!(Trigger::Commit.vulns());
    for t in [
        Trigger::Open,
        Trigger::Snapshot,
        Trigger::Palette,
        Trigger::Settings,
        Trigger::Refresh,
    ] {
        assert!(!t.vulns(), "{t:?}");
    }
    let whole = [
        Trigger::Open,
        Trigger::Palette,
        Trigger::Settings,
        Trigger::Refresh,
    ];
    assert!(whole.iter().all(|t| t.scope() == LintScope::All));
    assert_eq!(Trigger::Snapshot.scope(), LintScope::Changed);
    assert_eq!(Trigger::Commit.scope(), LintScope::Changed);
    let all = [Severity::Error, Severity::Warning, Severity::Info];
    let tones = [theme::ERROR, theme::MODIFIED, theme::INFO];
    assert_eq!(all.map(severity_tone), tones);
    assert_eq!(all.map(severity_icon), [Ui::XCircle, Ui::Warning, Ui::Info]);
}

#[test]
fn marks_are_not_drawn_while_the_buffer_is_unsaved() {
    use super::super::{EditorInput, Input};
    let mut m = loaded();
    m.update(Msg::OpenAt("a.txt".into(), 1));
    m.update(Msg::DocLoaded(
        "a.txt".into(),
        Ok(Arc::new(crate::testing::editor_model("a.txt", "a\n"))),
    ));
    delivered(&mut m, 3, vec![warn("a.txt", 1)]);
    assert_eq!(m.lint_marks_shown("a.txt").len(), 1);
    let input = Input::Command(mono_core::editor::Command::Type("x".into()));
    let input = EditorInput {
        input,
        rows: 10,
        cols: 40,
    };
    m.update(Msg::Edit {
        group: 0,
        rel: "a.txt".into(),
        input,
    });
    assert!(m.lint_marks_shown("a.txt").is_empty(), "dirty: hidden");
    assert_eq!(m.lint_marks("a.txt").len(), 1, "the findings are kept");
    assert!(m.lint_marks_shown("unopened.rs").is_empty());
}

#[test]
fn a_save_hides_the_files_marks_until_a_scan_begun_after_it_ends() {
    let mut m = loaded();
    opened_doc(&mut m, "a.txt", "a\nb\n");
    delivered(&mut m, 3, vec![warn("a.txt", 1), warn("b.txt", 1)]);
    assert_eq!(m.lint_marks_shown("a.txt").len(), 1);
    assert_eq!(
        scopes(&m.update(Msg::Lint(Trigger::Palette))),
        [LintScope::All]
    );
    assert!(m.lint_saved("a.txt").is_empty(), "joined to the next scan");
    assert!(m.lint_marks_shown("a.txt").is_empty(), "its text is newer");
    assert_eq!(m.lint_marks_shown("b.txt").len(), 1, "another file stays");
    let next = m.update(end_of(0, None));
    assert!(
        m.lint_marks_shown("a.txt").is_empty(),
        "the old scan began before"
    );
    assert_eq!(scopes(&next), [LintScope::Files(vec!["a.txt".into()])]);
    m.update(end_of(1, Some(&["a.txt"])));
    assert_eq!(
        m.lint_marks_shown("a.txt").len(),
        1,
        "scan 1 began after the save"
    );
}

#[test]
fn a_file_scan_shows_only_the_files_it_looked_at() {
    let mut m = loaded();
    delivered(&mut m, 3, vec![warn("a.txt", 1), warn("b.txt", 1)]);
    let fx = m.lint_saved("a.txt");
    assert_eq!(scopes(&fx), [LintScope::Files(vec!["a.txt".into()])]);
    m.lint_reloaded("b.txt");
    m.update(end_of(0, Some(&["a.txt"])));
    assert_eq!(m.lint_marks_shown("a.txt").len(), 1);
    assert!(
        m.lint_marks_shown("b.txt").is_empty(),
        "b was not looked at"
    );
    m.lint_trigger(Trigger::Snapshot);
    m.update(end_of(1, None));
    assert_eq!(
        m.lint_marks_shown("b.txt").len(),
        1,
        "a whole look covers b"
    );
}

#[test]
fn a_moved_head_hides_every_mark_until_a_scan_after_it_ends() {
    use mono_git::state::HeadState;
    let mut m = loaded();
    delivered(&mut m, 3, vec![warn("a.txt", 1)]);
    assert_eq!(m.lint_marks_shown("a.txt").len(), 1);
    let mut moved = (*super::super::fixtures::at(2)).clone();
    moved.head = HeadState::OnBranch {
        name: "other".into(),
    };
    let fx = m.update(Msg::Changed(Arc::new(moved.clone())));
    assert_eq!(scopes(&fx), [LintScope::Changed], "{:?}", kinds(&fx));
    assert!(
        m.lint_marks_shown("a.txt").is_empty(),
        "another branch's text"
    );
    m.update(end_of(0, None));
    assert_eq!(m.lint_marks_shown("a.txt").len(), 1);
    let same = Snapshot {
        generation: 3,
        ..moved
    };
    let fx = m.update(Msg::Changed(Arc::new(same)));
    assert_eq!(
        scopes(&fx),
        [LintScope::Changed],
        "every snapshot looks again"
    );
    assert_eq!(
        m.lint_marks_shown("a.txt").len(),
        1,
        "same head: still drawn"
    );
}

#[test]
fn the_first_snapshot_scans_nothing_the_open_does() {
    let mut m = RepoModel::default();
    let fx = m.update(Msg::Opened {
        snapshot: super::super::fixtures::at(1),
        policy: None,
        watch_error: None,
    });
    assert!(scopes(&fx).is_empty(), "{:?}", kinds(&fx));
}

#[test]
fn scopes_join_to_the_widest() {
    let files = |l: &[&str]| LintScope::Files(l.iter().map(|s| (*s).to_owned()).collect());
    assert_eq!(
        files(&["b", "a"]).join(files(&["a", "c"])),
        files(&["a", "b", "c"])
    );
    assert_eq!(files(&["a"]).join(LintScope::Changed), LintScope::Changed);
    assert_eq!(LintScope::Changed.join(LintScope::All), LintScope::All);
    assert_eq!(LintScope::All.join(files(&["a"])), LintScope::All);
}

#[test]
fn the_cursor_lines_message_is_its_first_finding_and_only_when_drawn() {
    let mut m = loaded();
    opened_doc(&mut m, "a.txt", "a\nb\n");
    let mut first = found("a.txt", 2, Severity::Error, Tool::GolangciLint, "errcheck");
    first.message = "unchecked".into();
    delivered(&mut m, 3, vec![first, warn("a.txt", 2)]);
    let (severity, text) = m.lint_message("a.txt", 1).unwrap();
    assert_eq!(severity, Severity::Error);
    assert_eq!(text, "golangci-lint errcheck: unchecked");
    assert!(m.lint_message("a.txt", 0).is_none());
    m.lint_reloaded("a.txt");
    assert!(m.lint_message("a.txt", 1).is_none(), "not drawn: not said");
}

#[test]
fn a_row_press_puts_the_cursor_on_the_findings_column() {
    let mut m = loaded();
    opened_doc(&mut m, "a.txt", "first\n  second line\n");
    let mut f = warn("a.txt", 2);
    f.col = Some(3);
    delivered(&mut m, 6, vec![f]);
    let rows = m.problem_rows().to_vec();
    assert_eq!(rows[1].place(), "2:3");
    assert!(
        rows[1].label().starts_with("a.txt:2:3  unused"),
        "{:?}",
        rows[1]
    );
    m.update(Msg::OpenProblem {
        generation: 6,
        rel: "a.txt".into(),
        line: 2,
        col: Some(3),
    });
    let doc = m.editors.model("a.txt").unwrap().doc();
    assert_eq!(doc.line_col(doc.selection().head), (1, 2));
    m.update(Msg::OpenProblem {
        generation: 6,
        rel: "a.txt".into(),
        line: 1,
        col: None,
    });
    let doc = m.editors.model("a.txt").unwrap().doc();
    assert_eq!(
        doc.line_col(doc.selection().head),
        (0, 0),
        "no column: the line"
    );
}

#[test]
fn a_marks_ranges_keep_each_findings_column_worst_last() {
    let mut at = error("a.go", 4);
    at.col = Some(7);
    let list = [warn("a.go", 4), at];
    let refs: Vec<&Diagnostic> = list.iter().collect();
    let marks = line_marks(&refs);
    let ranges: Vec<(Option<usize>, Severity)> = marks[0]
        .ranges
        .iter()
        .map(|r| (r.col, r.severity))
        .collect();
    assert_eq!(
        ranges,
        [(None, Severity::Warning), (Some(6), Severity::Error)]
    );
}

#[test]
fn every_outcome_of_a_tool_that_applied_has_a_heading() {
    let statuses = vec![
        (Tool::Tflint, ToolStatus::Ran),
        (Tool::AnsibleLint, ToolStatus::Skipped),
        (Tool::Govulncheck, ToolStatus::Unsupported),
    ];
    let labels: Vec<String> = problem_rows(&[], &statuses)
        .iter()
        .map(ProblemRow::label)
        .collect();
    assert_eq!(
        labels,
        [
            "tflint · no problems",
            "ansible-lint · skipped: not found on the app's PATH",
            "govulncheck · unsupported",
        ]
    );
}

#[test]
fn a_running_scan_and_a_scan_where_nothing_applies_say_so() {
    let mut m = loaded();
    assert_eq!(m.lint_note(), None, "before any scan");
    m.update(Msg::Lint(Trigger::Open));
    assert_eq!(m.lint_note(), Some(LINTING));
    m.update(end(1, vec![]));
    assert_eq!(m.lint_note(), Some(NO_LINTER));
    m.update(Msg::Lint(Trigger::Refresh));
    m.update(end(2, vec![(Tool::GolangciLint, ToolStatus::Ran)]));
    assert_eq!(m.lint_note(), None, "a heading says it");
}
