#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const EDGES: &[(&str, &[&str])] = &[
    ("mono-core", &[]),
    ("mono-git", &["mono-core"]),
    ("mono-agents", &["mono-core", "mono-git"]),
    (
        "mono-ui",
        &["mono-core", "mono-git", "mono-agents", "mono-sync"],
    ),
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
    ("mono-sync-server", &["mono-core", "mono-sync"]),
    ("mono-architecture", &[]),
];

const FROZEN_EDGES: &[(&str, &str)] = &[];

const LINTS_MISSING: &[&str] = &[];

const UI_LIB: &str = "crates/ui/src/lib.rs";

/// What the binary takes from `mono-ui`: the entry point and the wiring it hands in.
const UI_EXPORTS: &[&str] = &["run", "AgentWiring"];

const GIT_HOME: &str = "crates/git/";

const PROCESS_HOME: &str = "crates/core/src/process.rs";

/// Each needs what the runner does not do: replace the current process (`exec`), a pty, a
/// cleared environment with `arg0`, an interactive login shell on the terminal, a daemon that
/// outlives the parent.
const FROZEN_PROCESS_SPAWNS: &[(&str, usize)] = &[
    ("crates/sync/src/daemon.rs", 1),
    ("apps/monochrome/src/login_path.rs", 1),
    ("apps/monochrome/src/main.rs", 1),
    ("crates/agents/src/broker/child.rs", 1),
    ("crates/agents/src/harness/clean.rs", 1),
    ("crates/agents/src/harness/pty.rs", 1),
];

const ZONE_HOME: &str = "crates/core/src/zone.rs";

const LOCAL_OFFSET_READS: &[&str] = &["current_local_offset", "local_offset_at", "now_local"];

/// The binaries' boot modules: the only files that read the process environment. Each reads it
/// once, into the value it hands down (`Environment` in `apps/monochrome`, the same in `mono-sync`'s
/// `main`); `login_path` writes `PATH` once, before any thread starts.
const BOOT_MODULES: &[&str] = &[
    "apps/monochrome/src/environment.rs",
    "apps/monochrome/src/login_path.rs",
    "apps/mono-sync/src/main.rs",
];

/// A path, not a call: `unwrap_or_else(std::env::temp_dir)` reads the environment as well.
const ENVIRONMENT_READS: &[&str] = &[
    "env::var",
    "env::home_dir",
    "env::current_exe",
    "env::current_dir",
    "env::temp_dir",
    "env::args",
    "env::set_var",
    "env::remove_var",
    "from_default_env",
];

/// Reads below the boot modules that no boot value reaches yet, shrink-only.
const FROZEN_ENVIRONMENT_READS: &[(&str, usize)] = &[
    // `Git::locate`: no production caller is left (task 41); mono-sync takes the boot `PATH` in
    // its daemon `Options`, the UI the launch `PATH`, both through `Git::locate_in`.
    ("crates/git/src/run.rs", 1),
];

/// Settings rows kept by hand: keys that are not a `Setting`, so they have no typed accessor.
/// Everything else reaches the settings table through `mono_core::settings::Settings`.
const SETTINGS_ROW_HOMES: &[&str] = &[
    "crates/core/src/store/settings.rs",
    "crates/core/src/settings.rs",
    "crates/core/src/settings/",
];

const SETTINGS_ROW_CALLS: &[&str] = &[
    "settings::get_text(",
    "settings::set_text(",
    "settings::delete(",
];

const FROZEN_SETTINGS_ROWS: &[(&str, usize)] = &[];

/// The only files that build a log subscriber or a log writer.
const LOG_HOMES: &[&str] = &[
    "crates/core/src/logging.rs",
    "apps/monochrome/src/logfile.rs",
];

/// Field names a log call may not carry: the value of any of them is a secret.
const SECRET_FIELDS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passphrase",
    "mnemonic",
    "api_key",
    "proof",
];

const SQL_HOMES: &[&str] = &[
    "crates/core/src/store.rs",
    "crates/core/src/store/",
    "crates/agents/src/audit/",
    "apps/mono-sync/src/store.rs",
    "apps/mono-sync/src/store/",
    "crates/sync/src/queue.rs",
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

/// Items in production files that exist only for tests (`#[cfg(test)]` on a fn, field, variant,
/// match arm, constant or `use`; a test module is not counted). Each is a test accessor or a
/// field the tests read, never a feature: code that only tests reach is deleted with its tests.
/// Frozen at today's count per file; it may only shrink.
const FROZEN_TEST_GATES: &[(&str, usize)] = &[
    ("apps/monochrome/src/logfile.rs", 1),
    ("crates/agents/src/audit/store.rs", 2),
    ("crates/agents/src/broker/child.rs", 1),
    ("crates/agents/src/broker/mod.rs", 2),
    ("crates/agents/src/context.rs", 1),
    ("crates/agents/src/harness/transcript.rs", 1),
    ("crates/agents/src/proxy/mod.rs", 3),
    ("crates/agents/src/proxy/parts.rs", 1),
    ("crates/agents/src/rpc/server/caller.rs", 2),
    ("crates/core/src/editor/document.rs", 2),
    ("crates/core/src/editor/file.rs", 1),
    ("crates/core/src/editor/layout.rs", 1),
    ("crates/core/src/editor/model.rs", 2),
    ("crates/core/src/editor/text.rs", 1),
    ("crates/core/src/redact/builtin.rs", 1),
    ("crates/core/src/redact/builtin/assign.rs", 1),
    ("crates/core/src/redact/gitleaks.rs", 2),
    ("crates/core/src/redact/memory.rs", 1),
    ("crates/core/src/redact/rules.rs", 1),
    ("crates/core/src/settings.rs", 1),
    ("crates/git/src/parse/mod.rs", 1),
    ("crates/ui/src/app/titlebar.rs", 1),
    ("crates/ui/src/glyphs.rs", 2),
    ("crates/ui/src/icons.rs", 1),
    ("crates/ui/src/icons/ui.rs", 2),
    ("crates/ui/src/kit/avatar/mod.rs", 1),
    ("crates/ui/src/palette.rs", 2),
    ("crates/ui/src/pool.rs", 1),
    ("crates/ui/src/refresher.rs", 4),
    ("crates/ui/src/tabs.rs", 1),
    ("crates/ui/src/theme.rs", 2),
    ("crates/ui/src/theme/motion.rs", 1),
    ("crates/ui/src/views/audit/mod.rs", 5),
    ("crates/ui/src/views/audit/rules.rs", 1),
    ("crates/ui/src/views/audit/shape.rs", 1),
    ("crates/ui/src/views/board/jobs.rs", 1),
    ("crates/ui/src/views/board/mod.rs", 1),
    ("crates/ui/src/views/board/model.rs", 1),
    ("crates/ui/src/views/board/model/purpose.rs", 1),
    ("crates/ui/src/views/calendar/mod.rs", 1),
    ("crates/ui/src/views/calendar/model.rs", 1),
    ("crates/ui/src/views/memory/model.rs", 1),
    ("crates/ui/src/views/monos/editor.rs", 2),
    ("crates/ui/src/views/projects/mod.rs", 2),
    ("crates/ui/src/views/projects/model.rs", 1),
    ("crates/ui/src/views/repo/diff.rs", 2),
    ("crates/ui/src/views/repo/diff_view.rs", 2),
    ("crates/ui/src/views/repo/empty.rs", 1),
    ("crates/ui/src/views/repo/jobs.rs", 2),
    ("crates/ui/src/views/repo/lint_view.rs", 1),
    ("crates/ui/src/views/repo/mod.rs", 10),
    ("crates/ui/src/views/repo/model/blame.rs", 1),
    ("crates/ui/src/views/repo/model/ci.rs", 1),
    ("crates/ui/src/views/repo/model/editors.rs", 3),
    ("crates/ui/src/views/repo/model/explorer.rs", 2),
    ("crates/ui/src/views/repo/model/history.rs", 1),
    ("crates/ui/src/views/repo/model/lint.rs", 2),
    ("crates/ui/src/views/repo/model/markdown.rs", 1),
    ("crates/ui/src/views/repo/model/mod.rs", 4),
    ("crates/ui/src/views/repo/model/reveal.rs", 1),
    ("crates/ui/src/views/repo/model/stash_acts.rs", 2),
    ("crates/ui/src/views/repo/mr_view.rs", 2),
    ("crates/ui/src/views/search/mod.rs", 1),
    ("crates/ui/src/views/search/model.rs", 4),
    ("crates/ui/src/views/secrets/model.rs", 1),
    ("crates/ui/src/views/session/gate.rs", 2),
    ("crates/ui/src/views/session/mod.rs", 5),
    ("crates/ui/src/views/session/model.rs", 5),
    ("crates/ui/src/views/session/select.rs", 2),
    ("crates/ui/src/views/session/slash.rs", 1),
    ("crates/ui/src/views/session/term.rs", 4),
    ("crates/ui/src/views/session/transcript.rs", 2),
    ("crates/ui/src/views/session/transcript/md.rs", 1),
    ("crates/ui/src/views/session/view.rs", 1),
    ("crates/ui/src/views/settings/mod.rs", 1),
    ("crates/ui/src/views/settings/model.rs", 1),
    ("crates/ui/src/widgets/menu.rs", 1),
    ("crates/ui/src/widgets/virtual_list.rs", 2),
    ("crates/ui/src/wiring.rs", 1),
];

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
        "crates/ui/src/tray/linux.rs",
        1,
        "the connection that serves the icon: its callbacks run on the bus's own thread, a thread \
         the UI does not own",
    ),
    (
        "crates/ui/src/tray/macos.rs",
        1,
        "the status item, which only the main thread may touch: AppKit calls the menu back there, \
         outside any value the UI passes down",
    ),
    (
        "crates/ui/src/tray/mod.rs",
        1,
        "the channel the menu's callbacks write to and the subscription reads: written by native \
         callbacks outside any value the UI passes down (D-Bus threads on Linux, AppKit callbacks \
         on macOS)",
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

const THEME_HOMES: &[&str] = &["crates/ui/src/theme.rs", "crates/ui/src/theme/"];

const KIT_HOME: &str = "crates/ui/src/kit/";

const SCROLL_HOME: &str = "crates/ui/src/kit/scroll.rs";

const BUTTON_HOME: &str = "crates/ui/src/kit/button.rs";

const COLOUR_CONSTRUCTORS: &[&str] = &[
    "Color::from_rgb",
    "Color::from_linear",
    "Color::new(",
    "color!(",
];

const FROZEN_RAW_COLOURS: &[(&str, usize)] = &[];

const FROZEN_RADIUS_LITERALS: &[(&str, usize)] = &[];

const FROZEN_FONT_SIZE_LITERALS: &[(&str, usize)] = &[];

const FROZEN_BARE_SCROLLS: &[(&str, usize)] = &[];

const FROZEN_SPACING_COPIES: &[(&str, usize)] = &[];

const FROZEN_HOVER_READS: &[(&str, usize)] = &[];

/// Raw iced widgets a view builds with its own look instead of asking the kit. Each entry is a
/// look that is not the kit's and awaits a design decision; none may be added.
const FROZEN_RAW_CHECKBOXES: &[(&str, usize)] = &[("crates/ui/src/views/repo/branch_view.rs", 1)];

const FROZEN_RAW_TEXT_INPUTS: &[(&str, usize)] = &[
    ("crates/ui/src/views/projects/mod.rs", 1),
    ("crates/ui/src/views/repo/chrome.rs", 1),
    ("crates/ui/src/views/repo/explorer_view.rs", 1),
    ("crates/ui/src/views/repo/mr_view.rs", 1),
    ("crates/ui/src/views/repo/search_view.rs", 1),
];

const FROZEN_RAW_TOOLTIPS: &[(&str, usize)] = &[
    ("crates/ui/src/views/projects/mod.rs", 3),
    ("crates/ui/src/views/repo/branch_view.rs", 3),
    ("crates/ui/src/views/repo/explorer_view.rs", 1),
    ("crates/ui/src/views/repo/mr_view.rs", 1),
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
            "\narchitecture rule broken: {}\n  rule: {}\n  why:  {}\n\n{}\n",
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
        statement: "no process is spawned with a git binary outside crates/git (`src/` of each \
                    member; the one build script is covered by `build_scripts_are_the_known_one`)",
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
fn local_time_comes_only_from_the_zone() {
    let rule = Rule {
        name: "one local zone",
        statement: "outside crates/core/src/zone.rs, production code reads no local offset from \
                    the host and names no `UtcOffset` (but the constant `UtcOffset::UTC`); a \
                    time in the user's zone is `LocalZone::to_local` or `offset_at` of its own \
                    instant",
        why: "one offset carried from boot is wrong for every instant on the other side of a DST \
              change and for a process that runs across one; the zone type answers per instant \
              and is built once, before the threads start, because the host call is unsound \
              afterwards",
    };
    let found = count_matches(
        |path| path == ZONE_HOME,
        |line| {
            contains_any(line, LOCAL_OFFSET_READS)
                || line.replace("UtcOffset::UTC", "").contains("UtcOffset")
        },
    );
    rule.check(
        &found
            .iter()
            .map(|(file, n)| format!("  {file}: {n} line(s); take a `LocalZone` and ask it"))
            .collect::<Vec<_>>(),
    );
}

#[test]
fn the_environment_is_read_only_in_the_boot_modules() {
    let rule = Rule {
        name: "environment read once at boot",
        statement: "production code reads the process environment (`env::var`, `var_os`, `vars`, \
                    `args`, `current_exe`, `home_dir`, `temp_dir`, a tracing `from_default_env`) \
                    only in BOOT_MODULES; the rest of FROZEN_ENVIRONMENT_READS may only shrink",
        why: "a read deep below main is a hidden input: a test reaches the real PATH or HOME, and \
              two layers can disagree about the value. The binary reads once into its \
              `Environment` and passes values down; `std::env::var` is also \
              disallowed by clippy, but an allow per site made that a suggestion",
    };
    let found = count_matches(
        |path| BOOT_MODULES.contains(&path),
        |line| contains_any(line, ENVIRONMENT_READS),
    );
    rule.ratchet(
        &found,
        FROZEN_ENVIRONMENT_READS,
        true,
        "FROZEN_ENVIRONMENT_READS",
    );
}

#[test]
fn settings_rows_are_reached_through_the_typed_api() {
    let rule = Rule {
        name: "typed settings",
        statement: "production code outside the settings modules does not call \
                    `store::settings::{get_text, set_text, delete}`; a setting is read and written \
                    through `mono_core::settings::Settings` and its `Setting` key. The files in \
                    FROZEN_SETTINGS_ROWS keep rows that are not settings and may only shrink",
        why: "the typed API owns the key, the default, the bounds and the scope rule; a raw row \
              has a second spelling of the key and no validation, so the settings page and the \
              consumer can disagree about it",
    };
    let found = count_matches(
        |path| SETTINGS_ROW_HOMES.iter().any(|h| path.starts_with(h)),
        |line| contains_any(line, SETTINGS_ROW_CALLS),
    );
    rule.ratchet(&found, FROZEN_SETTINGS_ROWS, true, "FROZEN_SETTINGS_ROWS");
}

#[test]
fn log_sinks_are_built_only_where_every_line_is_masked() {
    let rule = Rule {
        name: "masked log sinks",
        statement: "a tracing subscriber or writer is built only in LOG_HOMES, and every \
                    `with_writer` there takes `lines(..)` (the masking writer of \
                    `mono_core::logging`); binaries call `logging::init_stderr`",
        why: "a binary with its own `fmt().with_writer(stderr)` writes whatever the error text \
              holds, tokens included; the mono-sync daemon did exactly that. One masking writer \
              means no sink can forget the redaction",
    };
    let builds = |l: &str| contains_any(l, &["tracing_subscriber::", ".with_writer("]);
    let found = count_matches(|path| LOG_HOMES.contains(&path), builds);
    let mut problems: Vec<String> = found
        .iter()
        .map(|(file, n)| format!("  {file}: {n} line(s) build a log sink; use mono_core::logging"))
        .collect();
    for home in LOG_HOMES {
        let text = read(home);
        for line in production_lines(&text)
            .into_iter()
            .filter(|l| l.contains(".with_writer("))
        {
            if !line.contains("lines(") {
                problems.push(format!(
                    "  {home}: `{}` bypasses the masking writer",
                    line.trim()
                ));
            }
        }
    }
    rule.check(&problems);
}

/// The text of every `tracing::<level>!( .. )` call in `text`, parentheses balanced.
fn log_calls(text: &str) -> Vec<String> {
    let mut calls = Vec::new();
    for level in ["error", "warn", "info", "debug", "trace"] {
        let open = format!("tracing::{level}!(");
        let mut rest = text;
        while let Some(at) = rest.find(&open) {
            let body = &rest[at + open.len()..];
            let mut depth = 1usize;
            let end = body
                .char_indices()
                .find(|&(_, c)| {
                    match c {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .map_or(body.len(), |(i, _)| i);
            calls.push(body[..end].to_owned());
            rest = &body[end..];
        }
    }
    calls
}

/// A field of a log call named like a secret: `token = ..`, `?secret,` or `%password)`.
fn names_a_secret_field(call: &str) -> Option<&'static str> {
    names_a_field(call, SECRET_FIELDS)
}

/// The first of `names` that a log call has as a field: `name = ..`, `?name,` or `%name)`; never
/// a word inside the message or a longer name.
fn names_a_field(call: &str, names: &[&'static str]) -> Option<&'static str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    names.iter().copied().find(|name| {
        call.match_indices(name).any(|(at, _)| {
            let before = call[..at].chars().next_back();
            let after = call[at + name.len()..].trim_start().chars().next();
            let whole = before.is_none_or(|c| !word(c) && c != '.');
            let field = matches!(after, Some('=' | ',' | ')') | None);
            let in_the_message = call[..at].matches('"').count() % 2 == 1;
            whole && field && !in_the_message
        })
    })
}

#[test]
fn log_calls_carry_no_field_named_like_a_secret() {
    let rule = Rule {
        name: "no secret in a log field",
        statement: "no `tracing::<level>!` call names a field `token`, `secret`, `password`, \
                    `passphrase`, `mnemonic`, `api_key` or `proof`",
        why: "the writer masks known secret shapes, not every value; a field that is named for a \
              secret is a value that should never have been handed to a log call",
    };
    let mut problems = Vec::new();
    for (path, text) in production_sources() {
        let kept = production_lines(&text).join("\n");
        for call in log_calls(&kept) {
            if let Some(name) = names_a_secret_field(&call) {
                problems.push(format!(
                    "  {path}: a log call carries `{name}`: {}",
                    call.lines().next().unwrap_or_default().trim()
                ));
            }
        }
    }
    rule.check(&problems);
}

/// Code that acts for an agent session runs inside `logging::session_span`, which carries the
/// session and the repository on every line; a call there does not name them again.
const SESSION_OWNED: &[&str] = &["crates/agents/src/harness/", "crates/agents/src/rpc/server"];

/// Field names the session span owns, in any spelling a call site has used.
const SPAN_FIELDS: &[&str] = &["session", "session_id", "sid", "repo", "repo_id"];

#[test]
fn session_code_logs_without_naming_the_session_the_span_carries() {
    let rule = Rule {
        name: "the session span owns the session field",
        statement: "no `tracing::<level>!` call in crates/agents/src/harness or \
                    crates/agents/src/rpc/server has a field named `session`, `session_id`, \
                    `sid`, `repo` or `repo_id`",
        why: "every line logged while acting for a session carries `session=` and `repo=` from \
              `logging::session_span`; a call that adds its own spelling prints the id twice, \
              and a different spelling is not found by the one filter",
    };
    let mut problems = Vec::new();
    for (path, text) in production_sources() {
        if !SESSION_OWNED.iter().any(|home| path.starts_with(home)) {
            continue;
        }
        let kept = production_lines(&text).join("\n");
        for call in log_calls(&kept) {
            if let Some(name) = names_a_field(&call, SPAN_FIELDS) {
                problems.push(format!(
                    "  {path}: a log call carries `{name}`, the session span owns it: {}",
                    call.lines().next().unwrap_or_default().trim()
                ));
            }
        }
    }
    rule.check(&problems);
}

#[test]
fn the_span_field_check_sees_every_spelling_and_ignores_prose() {
    for call in [
        "session = %id, \"x\"",
        "?session_id, \"x\"",
        "sid = 3, \"x\"",
        "repo = %r, \"x\"",
        "\"x\", session",
    ] {
        assert!(names_a_field(call, SPAN_FIELDS).is_some(), "{call}");
    }
    for call in [
        "\"session {id} not recorded: {e}\"",
        "path = %p, \"repo not found\"",
        "sessions = 3, \"x\"",
        "self.session = 3",
        "reporter = %r, \"x\"",
    ] {
        assert_eq!(names_a_field(call, SPAN_FIELDS), None, "{call}");
    }
}

#[test]
fn the_secret_field_check_sees_a_field_and_ignores_prose() {
    assert_eq!(names_a_secret_field("token = %t, \"sent\""), Some("token"));
    assert_eq!(names_a_secret_field("\"x\", ?secret"), Some("secret"));
    assert_eq!(names_a_secret_field("proof,\n\"minted\""), Some("proof"));
    assert_eq!(names_a_secret_field("\"no token for {name}\""), None);
    assert_eq!(
        names_a_secret_field("session = %id, \"token store: {e}\""),
        None
    );
    assert_eq!(names_a_secret_field("self.tokens = 3"), None);
    let calls = log_calls("tracing::warn!(token = %t, \"x\"); tracing::info!(a(b), \"y\");");
    assert_eq!(calls, ["token = %t, \"x\"", "a(b), \"y\""]);
}

#[test]
fn build_scripts_are_the_known_one() {
    let rule = Rule {
        name: "build scripts",
        statement: "the workspace has one build script, crates/ui/build.rs; it is outside the \
                    rule `git_runs_only_through_mono_git`, which scans `src/` only",
        why: "the script reads the checkout's own HEAD to stamp the version, at build time on the \
              developer's or CI's machine. mono-git's job (scrubbed environment, timeouts, output \
              caps for untrusted repositories at run time) does not apply, and a build script \
              cannot depend on mono-git without building it for the host first. A new build \
              script must be looked at against the same question, so it fails here",
    };
    let mut found = Vec::new();
    for member in members() {
        if root().join(&member).join("build.rs").is_file() {
            found.push(format!("{member}/build.rs"));
        }
    }
    let known = ["crates/ui/build.rs".to_owned()];
    rule.check(
        &found
            .iter()
            .filter(|f| !known.contains(f))
            .map(|f| format!("  {f}: new build script; decide whether it spawns programs"))
            .chain(
                known
                    .iter()
                    .filter(|k| !found.contains(k))
                    .map(|k| format!("  {k} is gone; update this rule")),
            )
            .collect::<Vec<_>>(),
    );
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

fn in_theme(path: &str) -> bool {
    THEME_HOMES.iter().any(|home| path.starts_with(home))
}

fn has_hex_colour(line: &str) -> bool {
    line.match_indices("0x").any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let digits = line[at + 2..]
            .chars()
            .take_while(|c| c.is_ascii_hexdigit() || *c == '_')
            .filter(|c| *c != '_')
            .count();
        before.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_') && matches!(digits, 6 | 8)
    })
}

fn builds_colour(line: &str) -> bool {
    let literal = line.trim_end().ends_with("Color {") && !line.contains("->");
    contains_any(line, COLOUR_CONSTRUCTORS) || literal || has_hex_colour(line)
}

fn has_radius_literal(line: &str) -> bool {
    ["radius: ", "border::radius("].iter().any(|key| {
        line.match_indices(key).any(|(at, _)| {
            let number: String = line[at + key.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            number.chars().any(|c| c.is_ascii_digit() && c != '0')
        })
    })
}

fn has_font_size_literal(line: &str) -> bool {
    [".size(", ".text_size("].iter().any(|key| {
        line.match_indices(key)
            .any(|(at, _)| line[at + key.len()..].starts_with(|c: char| c.is_ascii_digit()))
    })
}

fn is_bare_scroll(line: &str) -> bool {
    if line.contains("fn scrollable(") {
        return false;
    }
    let call = line
        .match_indices("scrollable(")
        .any(|(at, _)| !line[..at].ends_with('_') && !line[..at].ends_with("::Scrollable::"));
    call || line.contains("Scrollable::new(")
}

fn is_spacing_copy(line: &str) -> bool {
    let Some(rest) = line.trim_start().split("const ").nth(1) else {
        return false;
    };
    let Some((name, value)) = rest.split_once(": f32 = ") else {
        return false;
    };
    value.starts_with("8.0;") && ["PAD", "GAP", "MARGIN"].iter().any(|k| name.ends_with(k))
}

fn calls_widget(line: &str, name: &str) -> bool {
    let call = format!("{name}(");
    !line.contains(&format!("fn {call}"))
        && line.match_indices(&call).any(|(at, _)| {
            let before = line[..at].chars().next_back();
            before.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
        })
}

fn ui_outside(
    home: impl Fn(&str) -> bool,
    matches: impl Fn(&str) -> bool,
) -> BTreeMap<String, usize> {
    count_matches(|path| !path.starts_with(UI_HOME) || home(path), matches)
}

#[test]
fn colours_are_built_only_in_the_theme() {
    let rule = Rule {
        name: "colours come from the theme",
        statement: "production code in crates/ui/src outside theme.rs and theme/ builds no \
                    colour: no `Color::from_rgb*`, `Color::new`, `color!`, `Color { .. }` literal \
                    or six- or eight-digit hex literal; it names a `theme` token",
        why: "a colour typed into a view is a second palette: the Black look, the contrast tests \
              in theme.rs and a later palette change cannot reach it. A new colour is a token",
    };
    let found = ui_outside(in_theme, builds_colour);
    rule.ratchet(&found, FROZEN_RAW_COLOURS, true, "FROZEN_RAW_COLOURS");
}

#[test]
fn radii_and_font_sizes_come_from_the_look() {
    let rule = Rule {
        name: "radii and font sizes come from the look",
        statement: "production code in crates/ui/src outside theme.rs has no non-zero corner \
                    radius literal (`radius: 3.0`, `border::radius(2)`) and no numeric `.size(..)` \
                    or `.text_size(..)`; it asks `Look` (`radius_row`, `ui`, `meta`, `icon`)",
        why: "`Look` scales every box and size with the user's font size and the theme; a literal \
              stays the same size next to text that moved",
    };
    let radius = ui_outside(in_theme, has_radius_literal);
    rule.ratchet(
        &radius,
        FROZEN_RADIUS_LITERALS,
        true,
        "FROZEN_RADIUS_LITERALS",
    );
    let sizes = ui_outside(in_theme, has_font_size_literal);
    rule.ratchet(
        &sizes,
        FROZEN_FONT_SIZE_LITERALS,
        true,
        "FROZEN_FONT_SIZE_LITERALS",
    );
}

#[test]
fn every_scroll_comes_from_the_kit() {
    let rule = Rule {
        name: "scroll containers come from the kit",
        statement: "outside crates/ui/src/kit/scroll.rs, production code in crates/ui/src calls \
                    neither `scrollable(..)` nor `Scrollable::new(..)`; it uses `kit::scroll`",
        why: "the kit scroller keeps room for its bar and the one bar look; a bare scrollable \
              overlaps its content with the bar and looks different",
    };
    let found = ui_outside(|path| path == SCROLL_HOME, is_bare_scroll);
    rule.ratchet(&found, FROZEN_BARE_SCROLLS, true, "FROZEN_BARE_SCROLLS");
}

#[test]
fn the_eight_pixel_unit_is_one_token() {
    let rule = Rule {
        name: "spacing constants name the theme token",
        statement: "a `const ..PAD`, `..GAP` or `..MARGIN: f32` in crates/ui/src outside theme.rs \
                    is not written as `8.0`; it is `theme::MAX_PAD`",
        why: "the 8 px unit was typed in twenty files; it moves, or it does not, in one place",
    };
    let found = ui_outside(in_theme, is_spacing_copy);
    rule.ratchet(&found, FROZEN_SPACING_COPIES, true, "FROZEN_SPACING_COPIES");
}

#[test]
fn hover_is_read_through_the_kit() {
    let rule = Rule {
        name: "hover state of a button",
        statement: "outside crates/ui/src/kit/button.rs, production code matches no \
                    `Status::Hovered | Status::Pressed`; it calls `kit::button::hot` and builds \
                    its face from `kit::button::flat`",
        why: "fifteen copies of the same two lines had drifted: one listed `Hovered` only, so a \
              pressed row lost its highlight",
    };
    let found = ui_outside(
        |path| path == BUTTON_HOME,
        |line| line.contains("Status::Hovered |") || line.contains("| button::Status::Pressed"),
    );
    rule.ratchet(&found, FROZEN_HOVER_READS, true, "FROZEN_HOVER_READS");
}

#[test]
fn controls_with_a_kit_component_are_not_rebuilt_from_raw_widgets() {
    let rule = Rule {
        name: "kit controls",
        statement: "outside crates/ui/src/kit, production code in crates/ui/src calls no raw \
                    `checkbox(..)`, `text_input(..)` or `tooltip(..)` beyond the frozen lists; \
                    it uses `kit::input::check`, `input` or `field`, and `kit::tip::with_tip`",
        why: "each raw call carries its own padding, size and style closure; the kit's version \
              is the one the scene tests and the Black look are checked against. The frozen \
              entries are looks that differ from the kit's and wait for a design decision",
    };
    let in_kit = |path: &str| path.starts_with(KIT_HOME);
    for (name, frozen, table) in [
        ("checkbox", FROZEN_RAW_CHECKBOXES, "FROZEN_RAW_CHECKBOXES"),
        (
            "text_input",
            FROZEN_RAW_TEXT_INPUTS,
            "FROZEN_RAW_TEXT_INPUTS",
        ),
        ("tooltip", FROZEN_RAW_TOOLTIPS, "FROZEN_RAW_TOOLTIPS"),
    ] {
        let found = ui_outside(in_kit, |line| calls_widget(line, name));
        rule.ratchet(&found, frozen, true, table);
    }
}

fn exported_names(lib: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in lib.lines().filter(|l| l.starts_with("pub ")) {
        let item = line.trim_end_matches(['{', ';']).trim();
        if let Some(path) = item.strip_prefix("pub use ") {
            match path.split_once('{') {
                Some((_, list)) => names.extend(
                    list.trim_end_matches('}')
                        .split(',')
                        .map(|n| n.rsplit(" as ").next().unwrap_or(n).trim().to_owned())
                        .filter(|n| !n.is_empty()),
                ),
                None => names.push(
                    path.rsplit(" as ")
                        .next()
                        .and_then(|n| n.rsplit("::").next())
                        .unwrap_or(path)
                        .to_owned(),
                ),
            }
        } else if let Some(name) = item
            .split_whitespace()
            .skip(1)
            .filter(|w| !matches!(*w, "async" | "unsafe" | "extern"))
            .nth(1)
        {
            names.push(
                name.split(['(', '<', ':'])
                    .next()
                    .unwrap_or(name)
                    .to_owned(),
            );
        }
    }
    names
}

#[test]
fn mono_ui_exports_only_what_the_binary_needs() {
    let rule = Rule {
        name: "mono-ui public surface",
        statement: "crates/ui/src/lib.rs has `pub` items for exactly the names in UI_EXPORTS; \
                    every module is private",
        why: "a public module makes every `pub` item beneath it part of the crate's API, so \
              nothing there can be narrowed or found unused; the binary needs two names and \
              tests live inside the crate",
    };
    let found: BTreeSet<String> = exported_names(&read(UI_LIB)).into_iter().collect();
    let allowed: BTreeSet<String> = UI_EXPORTS.iter().map(|n| (*n).to_owned()).collect();
    let mut problems = Vec::new();
    for extra in found.difference(&allowed) {
        problems.push(format!(
            "  {UI_LIB} exports `{extra}`, which is not in UI_EXPORTS"
        ));
    }
    for missing in allowed.difference(&found) {
        problems.push(format!(
            "  UI_EXPORTS names `{missing}`, which {UI_LIB} does not export"
        ));
    }
    rule.check(&problems);
}

#[test]
fn the_export_check_sees_modules_items_and_lists() {
    let lib = "mod hidden;\npub mod repo {\n    pub use x::y;\n}\npub use app::run;\n\
               pub use a::{B, c as D};\npub(crate) mod inner;\npub fn go() {}\npub struct S;\n";
    assert_eq!(exported_names(lib), ["repo", "run", "B", "D", "go", "S"]);
}

fn is_module(item: &str) -> bool {
    item.split_once("mod ")
        .is_some_and(|(before, _)| before.split_whitespace().all(|w| w.starts_with("pub")))
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The `#[cfg(test)]` attributes on items other than modules: a test module is wholly test code,
/// and what sits inside one is not counted.
fn test_gated_items(text: &str) -> usize {
    let lines: Vec<&str> = text.lines().collect();
    let (mut found, mut at) = (0, 0);
    while at < lines.len() {
        if lines[at].trim() != "#[cfg(test)]" {
            at += 1;
            continue;
        }
        let indent = indent_of(lines[at]);
        let mut item = at + 1;
        while lines
            .get(item)
            .is_some_and(|l| l.trim_start().starts_with("#["))
        {
            item += 1;
        }
        let head = lines.get(item).map_or("", |l| l.trim());
        if !is_module(head) {
            found += 1;
            at = item;
        } else if head.ends_with('{') {
            at = (item + 1..lines.len())
                .find(|&i| indent_of(lines[i]) == indent && lines[i].trim_start().starts_with('}'))
                .unwrap_or(lines.len());
        } else {
            at = item;
        }
        at += 1;
    }
    found
}

#[test]
fn production_code_is_gated_for_tests_only_where_frozen() {
    let rule = Rule {
        name: "no code that only tests reach",
        statement: "production source files carry `#[cfg(test)]` only on the items counted in                     FROZEN_TEST_GATES (test modules are not items)",
        why: "an item gated for tests is code the product cannot reach: either a test accessor,               or a feature that lost its last caller and is kept alive by its own tests. Decide:               delete the item with its tests, or wire it into the product. A test helper that               belongs to tests goes in a tests file or `testing.rs`",
    };
    let found: BTreeMap<String, usize> = production_sources()
        .into_iter()
        .map(|(path, text)| (path, test_gated_items(&text)))
        .filter(|(_, n)| *n > 0)
        .collect();
    rule.ratchet(&found, FROZEN_TEST_GATES, true, "FROZEN_TEST_GATES");
}

#[test]
fn the_test_gate_check_counts_items_and_skips_test_modules() {
    let text = "#[cfg(test)]\nuse a::b;\nstruct S {\n    #[cfg(test)]\n    f: u8,\n}\n\
                #[cfg(test)]\n#[allow(dead_code)]\npub(crate) fn g() {}\n\
                #[cfg(test)]\nmod tests {\n    #[cfg(test)]\n    fn t() {}\n}\n\
                #[cfg(test)]\npub(crate) mod fixtures;\n\
                impl S {\n    #[cfg(test)]\n    fn h(&self) {}\n}\n";
    assert_eq!(test_gated_items(text), 4);
    assert_eq!(test_gated_items("fn f() {}\n"), 0);
}
