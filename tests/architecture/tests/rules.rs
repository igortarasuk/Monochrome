#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const README: &str = "architecture/README.md";

const EDGES: &[(&str, &[&str])] = &[
    ("mono-core", &[]),
    ("mono-git", &["mono-core"]),
    ("mono-agents", &["mono-core", "mono-git"]),
    ("mono-ui", &["mono-core", "mono-git", "mono-agents"]),
    (
        "monochrome",
        &[
            "mono-core",
            "mono-git",
            "mono-agents",
            "mono-ui",
            "mono-sync",
        ],
    ),
    ("mono-sync", &["mono-core", "mono-git"]),
    ("mono-architecture", &[]),
];

const FROZEN_EDGES: &[(&str, &str)] = &[("mono-ui", "mono-sync")];

const LINTS_MISSING: &[&str] = &[];

const GIT_HOME: &str = "crates/git/";

const PROCESS_HOME: &str = "crates/core/src/process.rs";

/// Each needs what the runner does not do: replace the current process (`exec`), a pty, a
/// cleared environment with `arg0`, an interactive login shell on the terminal, a daemon that
/// outlives the parent.
const FROZEN_PROCESS_SPAWNS: &[(&str, usize)] = &[
    ("apps/mono-sync/src/daemon.rs", 1),
    ("apps/monochrome/src/login_path.rs", 1),
    ("apps/monochrome/src/main.rs", 1),
    ("crates/agents/src/broker/child.rs", 1),
    ("crates/agents/src/harness/clean.rs", 1),
    ("crates/agents/src/harness/pty.rs", 1),
];

const SQL_HOMES: &[&str] = &[
    "crates/core/src/store.rs",
    "crates/core/src/store/",
    "crates/agents/src/audit/",
    "apps/mono-sync/src/store.rs",
    "apps/mono-sync/src/store/",
    "apps/mono-sync/src/queue.rs",
];

/// Settings keep their rows in the core database and take the store's connection, so their
/// signatures name the driver type; they still may not run SQL (`SQL_HOMES` is for that).
const DRIVER_HOMES: &[&str] = &["crates/core/src/settings.rs", "crates/core/src/settings/"];

const SQL_CALLS: &[&str] = &[
    ".execute(",
    ".execute_batch(",
    ".query_row(",
    ".query_map(",
    ".query_and_then(",
    ".prepare(",
    ".prepare_cached(",
];

const DRIVER_NAME: &[&str] = &["rusqlite"];

const FROZEN_SQL_CALLS: &[(&str, usize)] = &[];

const FROZEN_DRIVER_USE: &[(&str, usize)] = &[];

const LINE_BUDGET: usize = 1500;

const FROZEN_SIZES: &[(&str, usize)] = &[
    ("crates/core/src/editor/model.rs", 1622),
    ("crates/ui/src/widgets/editor.rs", 1865),
];

const FROZEN_LINT_BYPASSES: &[(&str, usize)] = &[("apps/monochrome/src/login_path.rs", 1)];

const LINT_BYPASSES: &[&str] = &[
    "allow(unsafe_code",
    "allow(clippy::unwrap_used",
    "allow(clippy::todo",
    "allow(clippy::dbg_macro",
    "allow(clippy::print_stdout",
    "allow(clippy::print_stderr",
];

const UI_HOME: &str = "crates/ui/src/";

const STATE_HOLDERS: &[&str] = &["OnceLock", "Mutex", "RwLock", "LazyLock", "Atomic"];

/// Process-wide state in the UI crate: what it is and why a value passed down cannot replace it.
const FROZEN_UI_STATE: &[(&str, usize, &str)] = &[
    (
        "crates/ui/src/notify/linux.rs",
        4,
        "click queue, shown-notification map, D-Bus connection and badge channel: written by \
         the notification server's callbacks on threads the UI does not own",
    ),
    (
        "crates/ui/src/notify/macos.rs",
        2,
        "click queue and the retained delegate: written by the notification center's callback \
         and kept alive for it",
    ),
    (
        "crates/ui/src/glyphs.rs",
        2,
        "the person glyph parsed once and the rendered-glyph cache: immutable constant and a \
         render cache of pure data",
    ),
    (
        "crates/ui/src/kit/activity.rs",
        1,
        "the instant the shimmer measures from: a constant that must exist once per process",
    ),
    (
        "crates/ui/src/kit/avatar/sprites.rs",
        1,
        "the sprite frames expanded once from the const specs: immutable table",
    ),
    (
        "crates/ui/src/views/calendar/detail_view.rs",
        2,
        "two hint strings built once from key names: immutable constants",
    ),
    (
        "crates/ui/src/views/repo/commit_panel.rs",
        1,
        "a placeholder string built once from a key name: immutable constant",
    ),
    (
        "crates/ui/src/views/repo/comments_view.rs",
        1,
        "a placeholder string built once from a key name: immutable constant",
    ),
    (
        "crates/ui/src/views/repo/preview_view.rs",
        2,
        "two tooltip strings built once from key names: immutable constants",
    ),
    (
        "crates/ui/src/views/session/term_view.rs",
        1,
        "the measured cell size per font: a pure memo read by `cell`, which has no state to \
         hang it on",
    ),
    (
        "crates/ui/src/views/session/view.rs",
        1,
        "a placeholder string built once from a key name: immutable constant",
    ),
    (
        "crates/ui/src/widgets/hatch.rs",
        1,
        "hatch paths by size: a render cache of pure data",
    ),
    (
        "crates/ui/src/widgets/menu.rs",
        1,
        "the pointer position the last event saw, read by widgets that draw outside an event",
    ),
];

struct Rule {
    name: &'static str,
    statement: &'static str,
    why: &'static str,
}

impl Rule {
    fn check(&self, problems: &[String]) {
        assert!(
            problems.is_empty(),
            "\narchitecture rule broken: {}\n  rule: {}\n  why:  {}\n  read: {README} and \
             architecture/decisions/0001-architecture-is-checked-by-tests.md\n\n{}\n",
            self.name,
            self.statement,
            self.why,
            problems.join("\n")
        );
    }

    fn ratchet(
        &self,
        found: &BTreeMap<String, usize>,
        frozen: &[(&str, usize)],
        exact: bool,
        table: &str,
    ) {
        let frozen: BTreeMap<&str, usize> = frozen.iter().copied().collect();
        let mut problems = Vec::new();
        for (file, &n) in found {
            let allowed = frozen.get(file.as_str()).copied().unwrap_or(0);
            if n > allowed {
                problems.push(format!(
                    "  {file}: {n} (allowed {allowed}); fix it, or if it is truly new debt \
                     add it to {table} with a decision record"
                ));
            } else if exact && n < allowed {
                problems.push(format!(
                    "  {file}: now {n}, frozen at {allowed}; lower the number in {table}"
                ));
            }
        }
        for (file, n) in &frozen {
            if !found.contains_key(*file) {
                problems.push(format!(
                    "  {file}: frozen at {n} but now clean; remove it from {table}"
                ));
            }
        }
        self.check(&problems);
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn read(relative: &str) -> String {
    fs::read_to_string(root().join(relative)).unwrap_or_else(|e| panic!("{relative}: {e}"))
}

fn sections(manifest: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in manifest.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(header) = line.strip_prefix('[') {
            let name = header.trim_matches(|c| c == '[' || c == ']');
            out.push((name.to_owned(), Vec::new()));
        } else if let Some((_, lines)) = out.last_mut() {
            lines.push(line.to_owned());
        }
    }
    out
}

fn members() -> Vec<String> {
    let manifest = read("Cargo.toml");
    let list = manifest
        .split("members = [")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("root Cargo.toml has a members list");
    list.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

struct Member {
    dir: String,
    name: String,
    sections: Vec<(String, Vec<String>)>,
}

fn workspace() -> Vec<Member> {
    members()
        .into_iter()
        .map(|dir| {
            let sections = sections(&read(&format!("{dir}/Cargo.toml")));
            let name = sections
                .iter()
                .filter(|(header, _)| header == "package")
                .flat_map(|(_, lines)| lines)
                .find_map(|l| {
                    l.strip_prefix("name = ")?
                        .trim_matches('"')
                        .to_owned()
                        .into()
                })
                .unwrap_or_else(|| panic!("{dir}: no package name"));
            Member {
                dir,
                name,
                sections,
            }
        })
        .collect()
}

fn production_lines(text: &str) -> Vec<&str> {
    let mut kept = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line != "#[cfg(test)]" {
            kept.push(line);
            continue;
        }
        let item = lines.next().unwrap_or_default();
        if !item.trim_end().ends_with(';') {
            for l in lines.by_ref() {
                if l.starts_with('}') {
                    break;
                }
            }
        }
    }
    kept
}

fn is_test_file(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap();
    path.contains("/tests/")
        || file == "tests.rs"
        || file == "testing.rs"
        || file.ends_with("_tests.rs")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn production_sources() -> Vec<(String, String)> {
    let root = root();
    let mut files = Vec::new();
    for member in members() {
        let src = root.join(&member).join("src");
        if src.is_dir() {
            collect(&src, &mut files);
        }
    }
    files
        .into_iter()
        .map(|p| {
            let relative = p
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (relative, fs::read_to_string(&p).unwrap())
        })
        .filter(|(relative, _)| !is_test_file(relative))
        .collect()
}

fn contains_any(line: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| line.contains(n))
}

fn count_matches(
    skip: impl Fn(&str) -> bool,
    matches: impl Fn(&str) -> bool,
) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    for (path, text) in production_sources() {
        if skip(&path) {
            continue;
        }
        let n = production_lines(&text)
            .into_iter()
            .filter(|l| !l.trim_start().starts_with("//"))
            .filter(|l| matches(l))
            .count();
        if n > 0 {
            found.insert(path, n);
        }
    }
    found
}

#[test]
fn crate_edges_are_the_allowed_ones() {
    let rule = Rule {
        name: "crate edges",
        statement: "workspace crates may depend on each other only along the edges in EDGES, plus \
               the frozen debt in FROZEN_EDGES",
        why: "the layering core <- git <- agents <- ui <- monochrome keeps each crate buildable \
              and testable without the ones above it",
    };
    let workspace = workspace();
    let names: BTreeSet<&str> = workspace.iter().map(|m| m.name.as_str()).collect();
    let mut actual = BTreeSet::new();
    for member in &workspace {
        for (header, lines) in &member.sections {
            if header != "dependencies"
                && !(header.starts_with("target.") && header.ends_with(".dependencies"))
            {
                continue;
            }
            for line in lines {
                let key = line.split(['=', '.', ' ']).next().unwrap();
                if names.contains(key) {
                    actual.insert((member.name.as_str(), key));
                }
            }
        }
    }
    let frozen: BTreeSet<_> = FROZEN_EDGES.iter().copied().collect();
    let allowed: BTreeSet<_> = EDGES
        .iter()
        .flat_map(|(from, tos)| tos.iter().map(move |to| (*from, *to)))
        .collect();
    let mut problems = Vec::new();
    for name in &names {
        if !EDGES.iter().any(|(from, _)| from == name) {
            problems.push(format!(
                "  {name}: new workspace member; add a row to EDGES"
            ));
        }
    }
    for (from, to) in &actual {
        if !allowed.contains(&(*from, *to)) && !frozen.contains(&(*from, *to)) {
            problems.push(format!("  {from} -> {to}: not an allowed edge"));
        }
    }
    for edge in allowed.difference(&actual) {
        problems.push(format!(
            "  {} -> {}: allowed but absent; remove it from EDGES",
            edge.0, edge.1
        ));
    }
    for edge in frozen.difference(&actual) {
        problems.push(format!(
            "  {} -> {}: frozen debt that no longer exists; remove it from FROZEN_EDGES",
            edge.0, edge.1
        ));
    }
    rule.check(&problems);
}

#[test]
fn every_member_inherits_the_workspace_lints_and_rust_version() {
    let rule = Rule {
        name: "workspace lints",
        statement: "every member has `[lints] workspace = true` and `rust-version.workspace = true`, \
               except the crates frozen in LINTS_MISSING",
        why: "the bans on unsafe, unwrap, println and the disallowed methods are workspace \
              lints; a member that does not inherit them is not checked at all",
    };
    let mut problems = Vec::new();
    for member in workspace() {
        let has = |section: &str, line: &str| {
            member
                .sections
                .iter()
                .any(|(h, ls)| h == section && ls.iter().any(|l| l == line))
        };
        let lints = has("lints", "workspace = true");
        let frozen = LINTS_MISSING.contains(&member.name.as_str());
        if !lints && !frozen {
            problems.push(format!("  {}: add `[lints] workspace = true`", member.dir));
        }
        if lints && frozen {
            problems.push(format!(
                "  {}: now inherits the lints; remove it from LINTS_MISSING",
                member.name
            ));
        }
        if !has("package", "rust-version.workspace = true") {
            problems.push(format!(
                "  {}: add `rust-version.workspace = true`",
                member.dir
            ));
        }
    }
    rule.check(&problems);
}

#[test]
fn lints_are_not_switched_off_in_production_code() {
    let rule = Rule {
        name: "no lint bypass",
        statement: "production code does not `allow` unsafe_code, unwrap_used, todo, dbg_macro or \
               the print lints",
        why: "those are denied workspace-wide; an allow turns the rule into a suggestion. \
              Other allows (disallowed_methods for the boot-time environment read) carry a reason \
              and stay with review",
    };
    let found = count_matches(|_| false, |l| contains_any(l, LINT_BYPASSES));
    rule.ratchet(&found, FROZEN_LINT_BYPASSES, true, "FROZEN_LINT_BYPASSES");
}

fn declares_ui_state(line: &str) -> bool {
    let t = line.trim_start();
    let t = t
        .strip_prefix("pub(crate) ")
        .or_else(|| t.strip_prefix("pub(super) "))
        .or_else(|| t.strip_prefix("pub "))
        .unwrap_or(t);
    let hidden_in_a_thread = t.starts_with("thread_local!");
    let static_state = t.starts_with("static ") && contains_any(t, STATE_HOLDERS);
    hidden_in_a_thread || static_state
}

#[test]
fn the_ui_keeps_no_process_wide_state_but_the_frozen_list() {
    let rule = Rule {
        name: "no service locator in the UI",
        statement: "production code in crates/ui/src declares no `static` holding a lock, a \
                    once-cell, a lazy value or an atomic and no `thread_local!` outside \
                    FROZEN_UI_STATE",
        why: "a view that reaches its gate, audit or bus through a global gets a silent default \
              when the shell forgot to install it, and two tests share one hidden bus. The shell \
              owns `AgentWiring` and the `Bus` and hands each view what it uses; \
              `testing::wired` gives a test its own",
    };
    let found = count_matches(|path| !path.starts_with(UI_HOME), declares_ui_state);
    let frozen: Vec<(&str, usize)> = FROZEN_UI_STATE.iter().map(|&(f, n, _)| (f, n)).collect();
    rule.ratchet(&found, &frozen, true, "FROZEN_UI_STATE");
}

#[test]
fn git_runs_only_through_mono_git() {
    let rule = Rule {
        name: "git only through mono-git",
        statement: "no process is spawned with a git binary outside crates/git",
        why: "mono-git owns argv, environment scrubbing, timeouts and output caps for every git \
              call; a second spawn site bypasses all of them",
    };
    let found = count_matches(
        |path| path.starts_with(GIT_HOME),
        |line| line.contains("Command::new(") && line.to_ascii_lowercase().contains("git"),
    );
    rule.check(
        &found
            .iter()
            .map(|(file, n)| format!("  {file}: {n} spawn(s) of git; use a mono_git function"))
            .collect::<Vec<_>>(),
    );
}

#[test]
fn processes_start_through_the_process_module() {
    let rule = Rule {
        name: "processes start through mono_core::process",
        statement: "outside crates/core/src/process.rs, production code does not call \
                    `Command::new`; it runs a `Program` or calls `spawn_detached`",
        why: "the process module owns the process group, the timeout with TERM then KILL, the \
              output cap and the reaping of detached children; a second spawn site gets none of \
              them. The spawns frozen in FROZEN_PROCESS_SPAWNS need what the runner does not do",
    };
    let found = count_matches(|path| path == PROCESS_HOME, |l| l.contains("Command::new("));
    rule.ratchet(&found, FROZEN_PROCESS_SPAWNS, true, "FROZEN_PROCESS_SPAWNS");
}

#[test]
fn sql_calls_stay_in_the_stores_that_own_a_database() {
    let rule = Rule {
        name: "SQL only in store modules",
        statement: "raw SQL calls (execute, prepare, query_row, ...) appear only in SQL_HOMES; \
               everything else calls typed functions of mono_core::store::<table>",
        why: "schema knowledge in one place per database keeps migrations and redaction \
              complete",
    };
    let found = count_matches(in_sql_home, |l| {
        contains_any(l, SQL_CALLS) && !l.contains("self.prepare(")
    });
    rule.ratchet(&found, FROZEN_SQL_CALLS, true, "FROZEN_SQL_CALLS");
}

#[test]
fn the_sql_driver_stays_in_the_stores_that_own_a_database() {
    let rule = Rule {
        name: "rusqlite only in store modules",
        statement: "`rusqlite` is named only in SQL_HOMES and DRIVER_HOMES; elsewhere pass the typed store handle",
        why: "a driver type in a signature outside the store leaks the storage choice into the \
              callers",
    };
    let found = count_matches(in_driver_home, |l| contains_any(l, DRIVER_NAME));
    rule.ratchet(&found, FROZEN_DRIVER_USE, true, "FROZEN_DRIVER_USE");
}

fn in_driver_home(path: &str) -> bool {
    in_sql_home(path) || DRIVER_HOMES.iter().any(|home| path.starts_with(home))
}

fn in_sql_home(path: &str) -> bool {
    SQL_HOMES.iter().any(|home| path.starts_with(home))
}

#[test]
fn source_files_stay_under_the_line_budget() {
    let rule = Rule {
        name: "file size budget",
        statement: "a production source file (inline #[cfg(test)] modules not counted) has at most \
               LINE_BUDGET lines; the larger files are frozen in FROZEN_SIZES and may only shrink",
        why: "files of several thousand lines hide mixed responsibilities and make review and \
              merges hard; the planned splits only stick if the big files cannot grow back",
    };
    let found: BTreeMap<String, usize> = production_sources()
        .into_iter()
        .map(|(path, text)| {
            let n = production_lines(&text).len();
            (path, n)
        })
        .filter(|(_, n)| *n > LINE_BUDGET)
        .collect();
    rule.ratchet(&found, FROZEN_SIZES, false, "FROZEN_SIZES");
}

#[test]
fn the_msrv_job_reads_the_declared_rust_version() {
    let rule = Rule {
        name: "MSRV in CI",
        statement: "ci.yml has a job that checks the workspace on the toolchain named by \
               `rust-version` in the root Cargo.toml, read from the file rather than repeated",
        why: "a second copy of the version drifts, and an MSRV nobody builds with is not a promise",
    };
    let ci = read(".github/workflows/ci.yml");
    let manifest = read("Cargo.toml");
    let mut problems = Vec::new();
    if !manifest.contains("\nrust-version = \"") {
        problems.push("  root Cargo.toml has no `rust-version`".to_owned());
    }
    for needle in [
        "rust-version",
        "cargo check --workspace --all-targets --locked",
        "toolchain: ${{ steps.msrv.outputs.version }}",
    ] {
        if !ci.contains(needle) {
            problems.push(format!("  ci.yml does not contain `{needle}`"));
        }
    }
    rule.check(&problems);
}
