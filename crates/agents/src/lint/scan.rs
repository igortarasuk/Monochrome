use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use mono_git::worktree::{self, is_worktree_path};

use super::modules::{self, Dir};
use super::runner::Place;
use super::{Diagnostic, Outcome, Tool, ToolRun, applies, run_tool};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    All,
    Files(Vec<PathBuf>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cover {
    All,
    Files(Vec<PathBuf>),
    Modules {
        ran: Vec<PathBuf>,
        all: Vec<PathBuf>,
    },
}

impl Cover {
    pub fn covers(&self, path: &Path) -> bool {
        match self {
            Cover::All => true,
            Cover::Files(list) => list.iter().any(|f| f == path),
            Cover::Modules { ran, all } => owner(all, path).is_some_and(|m| ran.contains(m)),
        }
    }
}

fn owner<'a>(all: &'a [PathBuf], path: &Path) -> Option<&'a PathBuf> {
    all.iter()
        .filter(|m| path.starts_with(m))
        .max_by_key(|m| m.components().count())
}

#[derive(Debug)]
pub struct Report {
    pub by_tool: Vec<(Tool, Outcome)>,
    pub diagnostics: Vec<Diagnostic>,
    pub covers: Vec<(Tool, Cover)>,
}

impl Report {
    pub fn cover(&self, tool: Tool) -> Cover {
        self.covers
            .iter()
            .find(|(t, _)| *t == tool)
            .map_or(Cover::All, |(_, c)| c.clone())
    }
}

fn places(tool: Tool, dirs: &[Dir]) -> Vec<PathBuf> {
    match tool {
        Tool::GolangciLint | Tool::Govulncheck => modules::modules_in(dirs),
        Tool::Tflint | Tool::AnsibleLint => vec![PathBuf::new()],
    }
}

fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| exts.contains(&e))
}

pub(crate) fn concerns(tool: Tool, path: &Path) -> bool {
    match tool {
        Tool::Tflint => has_ext(path, &["tf", "tfvars"]),
        Tool::AnsibleLint => has_ext(path, &["yml", "yaml"]),
        Tool::GolangciLint | Tool::Govulncheck => {
            has_ext(path, &["go"]) || path.ends_with("go.mod") || path.ends_with("go.sum")
        }
    }
}

fn skip_worktrees() -> String {
    format!("--exclude={}", worktree::DIR)
}

struct Run {
    rel: PathBuf,
    files: Vec<String>,
}

fn plan(tool: Tool, target: &Target, dirs: &[Dir], root: &Path) -> Option<(Vec<Run>, Cover)> {
    let whole = |places: Vec<PathBuf>| {
        let runs = places.into_iter().map(|rel| Run {
            rel,
            files: Vec::new(),
        });
        (runs.collect(), Cover::All)
    };
    let Target::Files(files) = target else {
        let (mut runs, cover): (Vec<Run>, Cover) = whole(places(tool, dirs));
        if tool == Tool::AnsibleLint {
            for r in &mut runs {
                r.files.push(skip_worktrees());
            }
        }
        return Some((runs, cover));
    };
    let mine: Vec<PathBuf> = files
        .iter()
        .filter(|f| concerns(tool, f) && !is_worktree_path(f))
        .cloned()
        .collect();
    if mine.is_empty() {
        return None;
    }
    match tool {
        Tool::Tflint => Some(whole(places(tool, dirs))),
        Tool::AnsibleLint => {
            let there = mine.iter().filter(|f| root.join(f).is_file());
            let args = there
                .map(|f| {
                    let f = f.to_string_lossy();
                    if f.starts_with('-') {
                        format!("./{f}")
                    } else {
                        f.into_owned()
                    }
                })
                .collect::<Vec<_>>();
            let runs = if args.is_empty() {
                Vec::new()
            } else {
                let files = std::iter::once(skip_worktrees()).chain(args).collect();
                vec![Run {
                    rel: PathBuf::new(),
                    files,
                }]
            };
            Some((runs, Cover::Files(mine)))
        }
        Tool::GolangciLint | Tool::Govulncheck => {
            let all = modules::modules_in(dirs);
            let mut ran: Vec<PathBuf> = mine
                .iter()
                .filter_map(|f| owner(&all, f).cloned())
                .collect();
            ran.sort();
            ran.dedup();
            if ran.is_empty() {
                return None;
            }
            let runs = ran
                .iter()
                .map(|rel| Run {
                    rel: rel.clone(),
                    files: Vec::new(),
                })
                .collect();
            Some((runs, Cover::Modules { ran, all }))
        }
    }
}

fn merge(runs: Vec<(PathBuf, Outcome)>, diagnostics: &mut Vec<Diagnostic>) -> Outcome {
    let mut found = Vec::new();
    let mut failed = Vec::new();
    for (rel, outcome) in runs {
        match outcome {
            Outcome::Skipped(missing) => return Outcome::Skipped(missing),
            Outcome::Ran(list) => {
                found.extend(list.into_iter().filter(|d| !is_worktree_path(&d.path)));
            }
            Outcome::Failed(text) if rel.as_os_str().is_empty() => failed.push(text),
            Outcome::Failed(text) => failed.push(format!("{}: {text}", rel.display())),
        }
    }
    diagnostics.extend(found.iter().cloned());
    if failed.is_empty() {
        Outcome::Ran(found)
    } else {
        Outcome::Failed(failed.join("; "))
    }
}

pub fn scan(
    repo_root: &Path,
    enabled: &[Tool],
    runner: &dyn ToolRun,
    path_env: &OsStr,
    home: Option<&str>,
) -> Report {
    scan_target(repo_root, enabled, &Target::All, runner, path_env, home)
}

pub fn scan_target(
    repo_root: &Path,
    enabled: &[Tool],
    target: &Target,
    runner: &dyn ToolRun,
    path_env: &OsStr,
    home: Option<&str>,
) -> Report {
    let mut by_tool: Vec<(Tool, Outcome)> = Vec::new();
    let mut covers = Vec::new();
    let mut diagnostics = Vec::new();
    let dirs = modules::walk(repo_root);
    for &tool in enabled {
        if by_tool.iter().any(|(t, _)| *t == tool) || !applies(tool, repo_root, &dirs) {
            continue;
        }
        let Some((runs, cover)) = plan(tool, target, &dirs, repo_root) else {
            continue;
        };
        let runs = runs
            .into_iter()
            .map(|run| {
                let at = Place {
                    root: repo_root,
                    rel: &run.rel,
                    files: &run.files,
                };
                let outcome = run_tool(runner, tool, &at, path_env, home, tool.timeout());
                (run.rel, outcome)
            })
            .collect();
        by_tool.push((tool, merge(runs, &mut diagnostics)));
        covers.push((tool, cover));
    }
    diagnostics.sort_by(|a, b| {
        (
            &a.path, a.line, a.col, a.severity, a.tool, &a.code, &a.message,
        )
            .cmp(&(
                &b.path, b.line, b.col, b.severity, b.tool, &b.code, &b.message,
            ))
    });
    Report {
        by_tool,
        diagnostics,
        covers,
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{
        ANSIBLE_FILE, ANSIBLE_FINDINGS, ANSIBLE_WORKTREE, GOLANGCI_CLEAN, GOLANGCI_FINDINGS,
        GOVULNCHECK_CLEAN, TFLINT_FINDINGS,
    };
    use super::super::testing::{Replay, bin_dir, raw};
    use super::super::{MissingTool, Severity};
    use super::*;

    fn touch(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "main.tf", "");
        touch(dir.path(), "roles/web/tasks/main.yml", "- name: x\n");
        touch(dir.path(), "go.mod", "module a\n");
        touch(dir.path(), "svc/go.mod", "module b\n");
        dir
    }

    fn fixtures(name: &str, _: &Path) -> super::super::Raw {
        match name {
            "tflint" => raw(2, TFLINT_FINDINGS, ""),
            "ansible-lint" => raw(2, ANSIBLE_FINDINGS, ""),
            _ => raw(1, GOLANGCI_FINDINGS, ""),
        }
    }

    const ALL: [Tool; 3] = [Tool::Tflint, Tool::AnsibleLint, Tool::GolangciLint];

    #[derive(Default)]
    struct Record(std::sync::Mutex<Vec<(String, PathBuf, Vec<String>)>>);

    impl ToolRun for Record {
        fn run(
            &self,
            binary: &Path,
            cwd: &Path,
            argv: &[&str],
            _: &OsStr,
            _: std::time::Duration,
        ) -> Result<super::super::Raw, mono_core::process::Error> {
            let name = binary.file_name().unwrap().to_string_lossy().into_owned();
            let owned: Vec<String> = argv.iter().map(|a| (*a).to_owned()).collect();
            self.0
                .lock()
                .unwrap()
                .push((name.clone(), cwd.to_path_buf(), owned));
            Ok(match name.as_str() {
                "ansible-lint" => raw(2, ANSIBLE_FILE, ""),
                other => fixtures(other, cwd),
            })
        }
    }

    fn files(list: &[&str]) -> Target {
        Target::Files(list.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn a_file_target_hands_ansible_lint_its_yaml_files_only() {
        let (repo, bins) = (
            repo(),
            bin_dir(&["tflint", "ansible-lint", "golangci-lint"]),
        );
        let rec = Record::default();
        let target = files(&["roles/web/tasks/main.yml", "README.md", "gone.yml"]);
        let path = bins.path().as_os_str();
        let report = scan_target(repo.path(), &ALL, &target, &rec, path, None);
        let calls = rec.0.lock().unwrap().clone();
        assert_eq!(calls.len(), 1, "no tf, no go: only ansible-lint ran");
        let (name, cwd, argv) = &calls[0];
        assert_eq!(
            (name.as_str(), cwd.as_path()),
            ("ansible-lint", repo.path())
        );
        assert_eq!(
            argv,
            &[
                "--offline",
                "-f",
                "json",
                "--exclude=.monochrome-worktrees",
                "roles/web/tasks/main.yml"
            ],
            "the file after the options, the gone one left out"
        );
        let cover = report.cover(Tool::AnsibleLint);
        assert_eq!(
            cover,
            Cover::Files(vec!["roles/web/tasks/main.yml".into(), "gone.yml".into()])
        );
        assert!(
            cover.covers(Path::new("gone.yml")),
            "a gone file is covered"
        );
        assert!(!cover.covers(Path::new("roles/db/tasks/main.yml")));
        let Outcome::Ran(found) = &report.by_tool[0].1 else {
            panic!("{:?}", report.by_tool);
        };
        let at: Vec<(u32, Option<u32>)> = found.iter().map(|d| (d.line, d.col)).collect();
        assert_eq!(at, [(2, Some(9)), (10, None), (15, Some(10))]);
    }

    #[test]
    fn a_whole_scan_tells_ansible_lint_to_skip_session_worktrees() {
        let (repo, bins) = (repo(), bin_dir(&["ansible-lint"]));
        let rec = Record::default();
        let path = bins.path().as_os_str();
        scan_target(repo.path(), &ALL, &Target::All, &rec, path, None);
        let calls = rec.0.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].2,
            ["--offline", "-f", "json", "--exclude=.monochrome-worktrees"]
        );
    }

    #[test]
    fn a_session_worktree_file_is_neither_linted_nor_covered() {
        let (repo, bins) = (repo(), bin_dir(&["ansible-lint"]));
        let inside = ".monochrome-worktrees/0a0b0c0d/site.yml";
        touch(repo.path(), inside, "- hosts: all\n");
        let rec = Record::default();
        let path = bins.path().as_os_str();
        let target = files(&[inside]);
        let report = scan_target(repo.path(), &ALL, &target, &rec, path, None);
        assert!(rec.0.lock().unwrap().is_empty(), "nothing to run");
        assert!(report.by_tool.is_empty() && report.covers.is_empty());
    }

    #[test]
    fn findings_inside_session_worktrees_are_dropped() {
        let (repo, bins) = (repo(), bin_dir(&["ansible-lint"]));
        let runner = Replay(|_: &str, _: &Path| raw(2, ANSIBLE_WORKTREE, ""));
        let path = bins.path().as_os_str();
        let report = scan(repo.path(), &[Tool::AnsibleLint], &runner, path, None);
        let paths: Vec<&Path> = report
            .diagnostics
            .iter()
            .map(|d| d.path.as_path())
            .collect();
        assert_eq!(paths.len(), 4, "{paths:?}");
        assert!(
            paths
                .iter()
                .all(|p| !mono_git::worktree::is_worktree_path(p))
        );
        let Outcome::Ran(found) = &report.by_tool[0].1 else {
            panic!("{:?}", report.by_tool);
        };
        assert_eq!(found.len(), 4, "the outcome agrees with the list");
    }

    #[test]
    fn only_gone_files_clear_their_findings_without_a_run() {
        let (repo, bins) = (repo(), bin_dir(&["ansible-lint"]));
        let rec = Record::default();
        let target = files(&["roles/web/tasks/old.yml"]);
        let path = bins.path().as_os_str();
        let report = scan_target(repo.path(), &[Tool::AnsibleLint], &target, &rec, path, None);
        assert!(rec.0.lock().unwrap().is_empty());
        assert_eq!(
            report.by_tool,
            [(Tool::AnsibleLint, Outcome::Ran(Vec::new()))]
        );
        let cover = report.cover(Tool::AnsibleLint);
        assert!(cover.covers(Path::new("roles/web/tasks/old.yml")));
    }

    #[test]
    fn a_go_file_runs_only_its_module_and_tflint_runs_whole() {
        let (repo, bins) = (repo(), bin_dir(&["tflint", "golangci-lint"]));
        let rec = Record::default();
        let target = files(&["svc/api/handler.go", "net/main.tf"]);
        let path = bins.path().as_os_str();
        let report = scan_target(repo.path(), &ALL, &target, &rec, path, None);
        let cwds: Vec<(String, PathBuf)> = rec
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|(n, c, _)| (n.clone(), c.clone()))
            .collect();
        assert_eq!(
            cwds,
            [
                ("tflint".to_owned(), repo.path().to_path_buf()),
                ("golangci-lint".to_owned(), repo.path().join("svc")),
            ]
        );
        assert_eq!(report.cover(Tool::Tflint), Cover::All);
        let go = report.cover(Tool::GolangciLint);
        assert!(go.covers(Path::new("svc/other.go")));
        assert!(!go.covers(Path::new("cmd/main.go")), "the root did not run");
    }

    #[test]
    fn a_go_file_outside_every_module_runs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "svc/go.mod", "module b\n");
        let bins = bin_dir(&["golangci-lint"]);
        let rec = Record::default();
        let path = bins.path().as_os_str();
        let target = files(&["tools/gen.go"]);
        let report = scan_target(dir.path(), &ALL, &target, &rec, path, None);
        assert!(report.by_tool.is_empty() && rec.0.lock().unwrap().is_empty());
    }

    #[test]
    fn the_whole_target_covers_everything_and_concerns_follow_extensions() {
        assert!(Cover::All.covers(Path::new("any")));
        assert!(concerns(Tool::Tflint, Path::new("a/vars.tfvars")));
        assert!(concerns(Tool::GolangciLint, Path::new("svc/go.sum")));
        assert!(!concerns(Tool::AnsibleLint, Path::new("a.json")));
        let all = vec![PathBuf::new(), PathBuf::from("svc")];
        assert_eq!(owner(&all, Path::new("svc/a.go")), Some(&all[1]));
        assert_eq!(owner(&all, Path::new("a.go")), Some(&all[0]));
        assert_eq!(owner(&all[1..], Path::new("a.go")), None);
        let report = Report {
            by_tool: Vec::new(),
            diagnostics: Vec::new(),
            covers: Vec::new(),
        };
        assert_eq!(report.cover(Tool::Tflint), Cover::All);
    }

    #[test]
    fn a_dash_file_name_is_not_read_as_an_option() {
        let (repo, bins) = (repo(), bin_dir(&["ansible-lint"]));
        touch(repo.path(), "-x.yml", "- name: x\n");
        let rec = Record::default();
        let path = bins.path().as_os_str();
        let target = files(&["-x.yml"]);
        let _ = scan_target(repo.path(), &[Tool::AnsibleLint], &target, &rec, path, None);
        let argv = rec.0.lock().unwrap()[0].2.clone();
        assert_eq!(argv.last().map(String::as_str), Some("./-x.yml"));
    }

    #[test]
    fn every_applicable_tool_runs_and_findings_are_joined() {
        let (repo, bins) = (
            repo(),
            bin_dir(&["tflint", "ansible-lint", "golangci-lint"]),
        );
        let report = scan(
            repo.path(),
            &ALL,
            &Replay(fixtures),
            bins.path().as_os_str(),
            None,
        );
        let counts: Vec<(Tool, usize)> = report
            .by_tool
            .iter()
            .map(|(t, o)| match o {
                Outcome::Ran(found) => (*t, found.len()),
                other => panic!("{t:?}: {other:?}"),
            })
            .collect();
        assert_eq!(
            counts,
            [
                (Tool::Tflint, 3),
                (Tool::AnsibleLint, 37),
                (Tool::GolangciLint, 24)
            ]
        );
        assert_eq!(report.diagnostics.len(), 64);
    }

    #[test]
    fn golangci_runs_once_per_module_and_prefixes_paths() {
        let (repo, bins) = (repo(), bin_dir(&["golangci-lint"]));
        let seen = std::sync::Mutex::new(Vec::new());
        let runner = Replay(|name: &str, cwd: &Path| {
            seen.lock().unwrap().push(cwd.to_path_buf());
            fixtures(name, cwd)
        });
        let report = scan(
            repo.path(),
            &[Tool::GolangciLint],
            &runner,
            bins.path().as_os_str(),
            None,
        );
        assert_eq!(
            *seen.lock().unwrap(),
            [repo.path().to_path_buf(), repo.path().join("svc")]
        );
        let nested = report
            .diagnostics
            .iter()
            .filter(|d| d.path.starts_with("svc"))
            .count();
        assert_eq!(nested, 12);
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.path == Path::new("sandbox/docker.go"))
        );
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.path == Path::new("svc/sandbox/docker.go"))
        );
    }

    #[test]
    fn tools_that_do_not_apply_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "main.tf", "");
        let bins = bin_dir(&["tflint", "ansible-lint", "golangci-lint"]);
        let report = scan(
            dir.path(),
            &ALL,
            &Replay(fixtures),
            bins.path().as_os_str(),
            None,
        );
        let tools: Vec<Tool> = report.by_tool.iter().map(|(t, _)| *t).collect();
        assert_eq!(tools, [Tool::Tflint]);
    }

    #[test]
    fn only_enabled_tools_run_and_a_repeat_runs_once() {
        let (repo, bins) = (
            repo(),
            bin_dir(&["tflint", "ansible-lint", "golangci-lint"]),
        );
        let tools = [Tool::Tflint, Tool::Tflint];
        let report = scan(
            repo.path(),
            &tools,
            &Replay(fixtures),
            bins.path().as_os_str(),
            None,
        );
        assert_eq!(report.by_tool.len(), 1);
        let none = scan(
            repo.path(),
            &[],
            &Replay(fixtures),
            bins.path().as_os_str(),
            None,
        );
        assert!(none.by_tool.is_empty() && none.diagnostics.is_empty());
    }

    #[test]
    fn a_missing_tool_is_skipped_and_govulncheck_is_listed_as_missing() {
        let (repo, bins) = (repo(), bin_dir(&["tflint"]));
        let tools = [Tool::Tflint, Tool::GolangciLint, Tool::Govulncheck];
        let report = scan(
            repo.path(),
            &tools,
            &Replay(fixtures),
            bins.path().as_os_str(),
            None,
        );
        assert_eq!(
            report.by_tool[1].1,
            Outcome::Skipped(MissingTool(Tool::GolangciLint))
        );
        assert_eq!(
            report.by_tool[2].1,
            Outcome::Skipped(MissingTool(Tool::Govulncheck))
        );
        assert_eq!(report.diagnostics.len(), 3);
    }

    #[test]
    fn an_installed_go_scans_every_module_with_govulncheck() {
        let (repo, bins) = (repo(), bin_dir(&["go"]));
        let ran = std::sync::Mutex::new(Vec::new());
        let runner = Replay(|name: &str, cwd: &Path| {
            ran.lock().unwrap().push((name.to_owned(), cwd.to_owned()));
            raw(0, GOVULNCHECK_CLEAN, "")
        });
        let report = scan(
            repo.path(),
            &[Tool::Govulncheck],
            &runner,
            bins.path().as_os_str(),
            None,
        );
        assert_eq!(report.by_tool[0].1, Outcome::Ran(Vec::new()));
        let mut ran = ran.into_inner().unwrap();
        ran.sort();
        assert_eq!(
            ran,
            [
                ("go".to_owned(), repo.path().to_owned()),
                ("go".to_owned(), repo.path().join("svc")),
            ]
        );
    }

    #[test]
    fn a_failing_module_fails_the_tool_but_keeps_the_others_findings() {
        let (repo, bins) = (repo(), bin_dir(&["golangci-lint"]));
        let runner = Replay(|_: &str, cwd: &Path| {
            if cwd.ends_with("svc") {
                raw(3, b"", "boom")
            } else {
                raw(1, GOLANGCI_FINDINGS, "")
            }
        });
        let report = scan(
            repo.path(),
            &[Tool::GolangciLint],
            &runner,
            bins.path().as_os_str(),
            None,
        );
        let Outcome::Failed(text) = &report.by_tool[0].1 else {
            panic!("expected a failure");
        };
        assert!(text.starts_with("svc: boom (exited with 3: "), "{text}");
        assert_eq!(report.diagnostics.len(), 12);
    }

    #[test]
    fn clean_runs_give_an_empty_ran() {
        let (repo, bins) = (repo(), bin_dir(&["golangci-lint"]));
        let runner = Replay(|_: &str, _: &Path| raw(0, GOLANGCI_CLEAN, ""));
        let report = scan(
            repo.path(),
            &[Tool::GolangciLint],
            &runner,
            bins.path().as_os_str(),
            None,
        );
        assert_eq!(report.by_tool[0].1, Outcome::Ran(Vec::new()));
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn diagnostics_are_sorted_by_path_then_line() {
        let (repo, bins) = (repo(), bin_dir(&["tflint", "ansible-lint"]));
        let tools = [Tool::Tflint, Tool::AnsibleLint];
        let report = scan(
            repo.path(),
            &tools,
            &Replay(fixtures),
            bins.path().as_os_str(),
            None,
        );
        let keys: Vec<_> = report
            .diagnostics
            .iter()
            .map(|d| (d.path.clone(), d.line))
            .collect();
        assert!(keys.windows(2).all(|w| w[0] <= w[1]));
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Info)
        );
    }

    #[test]
    fn places_and_merge_follow_the_tool_kind() {
        let repo = repo();
        let dirs = modules::walk(repo.path());
        assert_eq!(places(Tool::Tflint, &dirs), [PathBuf::new()]);
        assert_eq!(places(Tool::Govulncheck, &dirs).len(), 2);
        let mut sink = Vec::new();
        let out = merge(vec![(PathBuf::new(), Outcome::Ran(Vec::new()))], &mut sink);
        assert_eq!(out, Outcome::Ran(Vec::new()));
    }
}
