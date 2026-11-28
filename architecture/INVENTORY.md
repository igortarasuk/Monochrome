# Inventory

Findings of the scan that feeds [TASKS.md](TASKS.md). An entry is struck from here when the batch
that removes it lands.

## Duplicate implementations

| Meaning | Where | Task |
| --- | --- | --- |
| key handling | the editor widget's key table and the app's `bindings()`; reconciled by `editor_takes` | 17 |
| ~~local time~~ | ~~a fixed `UtcOffset` threaded to ten call sites; `projects/jobs.rs` asks `date` instead~~ | removed: `mono_core::zone::LocalZone` (decision 0011); a rule checks no `UtcOffset` returns |
| atomic file replace | `core/editor/file.rs::write_atomic`, `git/search/replace.rs`, `mono-sync` `private_write` | open |

## Process-wide mutable state

| State | Where | Verdict |
| --- | --- | --- |
| ~~`WIRING`, `BUS`~~ | `ui/wiring.rs` | removed: values in `Config`, handed to the views; a test checks no locator returns |
| `SOURCES`, `OPENERS` | `core/store/secrets.rs` | registry keyed by database path; a write with no source installed falls back to plaintext (open) |
| `CLICKS`, `SHOWN`, `BADGE` | `ui/notify/*` | bridges from OS callbacks; legitimate, unbounded queue to cap |
| `OPEN` | `agents/harness/transcript.rs` | registry of open recorders, needed by remask; legitimate |
| `KEY` | `agents/broker/proof.rs` | per-process secret; legitimate |
| regex and grammar caches | `core/redact/*`, `core/syntax` | immutable after first use; legitimate |

## Technical choices that coexist

| Concern | Variants | Direction |
| --- | --- | --- |
| errors | `anyhow` (core, binary), `thiserror` (git, agents, sync), `Result<_, String>` (40 core, 74 agents, 296 ui) | typed inside a crate, text only where shown (task 8) |
| background work in the UI | `mono_ui::pool::Pool` is the one runner (decision 0004); `Pool::task_in` skips superseded jobs. Left: `publish_team` thread (task 7), dedicated threads for the terminal, notification listener and sound cue | keep; a new off-thread job goes through `Pool` |
| waiting for a child | polling `try_wait` with back-off in `core/process.rs`; blocking pool in the broker | keep; different needs |
| http | `ureq` (Linear, forge, embed), `hyper` (proxy, sync) | keep; blocking client calls vs servers |
| ~~time zone~~ | ~~fixed offset at boot; `date` subprocess~~ | removed: one `LocalZone` (decision 0011) |

## Deviations from the standards

| Rule | Deviation | Task |
| --- | --- | --- |
| crate edges | `ui -> sync` | 20 |
| errors keep their type | `ui/views/share.rs::shut_line` compares `Preview::team_denied` with `share::NOTE_MINE`; `agents/forge*` branch on git and CLI stderr (`No such remote`, `404 Not found`, `no pipeline`) | open |
| mono-ui public surface | `pub mod repo { diff, jobs, model }` exists only for `crates/ui/tests/repo_*.rs`; the binary needs `run` and `AgentWiring` only. Closing it means moving those tests into the crate and demoting ~1100 `pub` items | 7 |
| workspace lints apply everywhere | mono-git does not inherit them | 22 |

## UI design system

Scan of `crates/ui` (non-test code), round 5; the rule and what was unified are in
[decisions/0010](decisions/0010-design-tokens-and-the-kit.md).

| Concern | State |
| --- | --- |
| colours | defined only in `theme.rs`; 0 constructors or hex literals elsewhere (checked) |
| radii, font sizes | `Look` methods; 0 literals outside `theme.rs` (checked) |
| spacing | `theme::MAX_PAD` for the 8 px unit (checked for constants); 302 `padding` and 118 `spacing` numeric literals in layout code, values 2, 4, 6, 8, 12 with no scale |
| durations of animation | `theme::motion`; the other `Duration` constants are timeouts and polls |

Needs a design decision (each is frozen so it cannot grow):

| Where | Variants |
| --- | --- |
| raw `text_input` in `views/repo/{chrome,search_view,mr_view,explorer_view}.rs`, `views/projects/mod.rs` | compact inline field in iced's default style (size `mono`, padding [2, 6]) against `kit::input::field` (framed, `ctrl` high) |
| raw `checkbox` in `views/repo/branch_view.rs` (stash popover) | iced default style, `.size(l.ui)` against `kit::input::check` |
| raw `tooltip` in `views/projects/mod.rs` (3), `views/repo/branch_view.rs` (3), `views/repo/mr_view.rs` (1), `views/repo/explorer_view.rs` (1, own square `tip_box`) | padding 4 and default wrapping against `kit::tip` (padding [4, 8], no wrap); a two-line `detail` card; a square surface box |
| `button::text` link buttons (31 sites in views and app) | iced's text style (no hover fill) with per-site padding; no kit component |
| `views/session/view/rows.rs::work_button`, `views/repo/search_view.rs` toggle (`chip_on`/`hover_tint`) | their own hover tints |

Kit functions with one caller (kept, each is a named variant): `shimmer`, `knob_still`,
`knob_at_in`, `primary_split`, `card_button`, `primary_icon`, `primary_refused`, `tool_refused`,
`chip_at`, `nav_item`, `launcher`, `icon_menu_on`, `mini_tool`, `three_line_row`, `secondary_at`.

## Environment

Scan of production code, round 5 ([decisions/0012](decisions/0012-environment-at-boot.md)). Before:
13 per-site `allow(disallowed_methods, "boot-time read")`, plus reads clippy does not name
(`current_exe`, `home_dir`, `temp_dir`, `args`, tracing's `from_default_env`). After: the boot reads
in two files and 4 frozen reads (`FROZEN_ENVIRONMENT_READS`). Process: G = GUI, H = helper
subcommand, D = sync daemon, S = sync server and admin commands. "Boot" = in the function that
builds `Environment` at the top of `main`.

| Variable or value | Read now | Process | When | Was |
| --- | --- | --- | --- | --- |
| args | `monochrome/environment.rs` | G, H | boot | `main.rs` |
| `PATH`, `HOME`, `XDG_DATA_HOME`, `SHELL`, executable | `monochrome/environment.rs` | G, H | boot; then `login_path::import` replaces `PATH` | `main.rs` (x6), `ui/views/repo/mod.rs` `LaunchEnv` (each repository opened), `ui` settings, calendar, projects views (each built), `ui/views/settings/sync.rs` (button press) |
| `MONOCHROME_DB`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR` (macOS: `TMPDIR`) | `monochrome/environment.rs` | G, H | boot | `main.rs`, `private_tmp` |
| `MONOCHROME_SOCKET`, `MONOCHROME_SESSION`, `MONOCHROME_SESSION_TOKEN` | `monochrome/environment.rs` | H | boot | `main.rs` |
| `ANTHROPIC_BASE_URL` | `monochrome/environment.rs` | G | boot | `main.rs` |
| `MONOCHROME_REPO` | `monochrome/environment.rs` | G | boot | `ui/app/boot.rs::run` |
| `RUST_LOG` | `monochrome/environment.rs`, `mono-sync/main.rs` | G, H, D, S | boot | read inside `tracing_subscriber::from_default_env` in both binaries |
| `HOME`, `SSH_AUTH_SOCK`, args | `mono-sync/main.rs` | D, S | boot | the same |
| `PATH` (set) | `monochrome/login_path.rs` | G | boot, before threads | same (the one frozen `unsafe`) |
| `PATH` | `git/run.rs::Git::locate` | G (`git_from`, 7 UI job modules), D (3 functions) | any time | same; frozen, `Git::locate_in` takes a value |
| `TMPDIR` via `temp_dir` | `agents/broker/file.rs::base` | G | any time (a secret file when there is no runtime directory) | same; frozen |
| `TMPDIR` via `temp_dir` | `agents/linear/classify.rs` | G | any time (child working directory) | same; frozen |
| `HOME` via `home_dir` | `ui/notify/linux.rs::plasma_rc` | G (Linux) | any time (notification bridge thread) | same; frozen |

Child processes that inherit the environment: the sessions' pty (`harness/pty.rs`: `PATH` set,
`CLAUDE_CONFIG_DIR` removed, the rest inherited); `tool-exec` (exec with the inherited environment
plus the revealed values); the login-shell probe. The broker's child and the linters start from a
cleared or built environment (`env_clear`, `with_env`).

Variables the app sets for children, and where the name is defined:

| Name | Set in | Read in | Defined |
| --- | --- | --- | --- |
| `MONOCHROME_SOCKET` | `harness/claude.rs` | `monochrome` helpers | `rpc::proto::SOCKET_ENV` (was two literals) |
| `MONOCHROME_SESSION` | `harness/claude.rs` | `monochrome mcp` | `rpc::proto::SESSION_ENV` (was two literals) |
| `MONOCHROME_SESSION_TOKEN` | `harness/claude.rs` | helpers | `broker::proof::ENV` |
| `ANTHROPIC_BASE_URL` | `harness/claude.rs` (the proxy) | `monochrome` boot (the engineer's own) | `profiles::BASE_URL_ENV` (was two literals) |
| `CLAUDE_CONFIG_DIR` | claude, models, pty | none | `profiles::CONFIG_ENV` |
| `MONOCHROME_DB`, `MONOCHROME_REPO` | none (set by the engineer) | boot | `store::location::DB_ENV`, `environment::REPO_ENV`; the error text in `ui/views/projects/jobs.rs` still spells `MONOCHROME_DB` |
| `GIT_*`, `LC_ALL`, `NO_COLOR`, `GH_PROMPT_DISABLED`, `NO_PROMPT`, `GIT_TERMINAL_PROMPT` | git runner, forge, lint, claude spawn | git, `gh`, `glab`, linters | each once, at the one launcher that sets them |

## Settings keys

| Check | Result |
| --- | --- |
| key strings outside `core/settings` in production code | none for a `Setting`; `ui.*` layout keys (`ui/layout.rs`, `core/layout/splits.rs`), `memory.embed_host` and `memory.embed_model` (`store/vectors.rs`), `base_refresh_memo` (`session_checkout.rs`), Linear label rows (`linear/sync.rs`) are rows that are not a `Setting` |
| direct `store::settings::{get,set}_text` / `delete` in production code | 11 call sites in 5 files, all for the rows above; frozen by `settings_rows_are_reached_through_the_typed_api` |
| default duplicated in a consumer | `refresher::DEFAULT_SECS = 60` (fixed: it is `FORGE_REFRESH_DEFAULT`); the calendar and `git::settings` already use the core constants |
| validation duplicated in the UI | none: the settings page and the calendar target field call `Setting::parse` and read `Kind::Number { min, max }`; the one `parse::<u16>` in `settings/controls.rs` clamps to the same `min..=max` |
| tests writing a key by text | the two refresher tests now use `Settings::write`; about a dozen tests inject corrupt text under `audit.rules`, `agents.env`, `agents.profiles`, `lint.tflint`, `linear.endpoint` on purpose (a typed write would refuse it) |

Left: a typed way to store the `ui.*` layout rows, the embedding pair and the two memos as settings
(they need scopes and bounds of their own); a test helper that writes raw text by `Setting::name()`
for the corrupt-row tests (`name` is private).

## Logging

Production `tracing` calls (tests excluded), `let _ =` and `.ok()` as found, per crate:

| Crate | error | warn | info | debug | `let _ =` | `.ok()` | `unwrap_or_default()` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| core | 0 | 0 | 0 | 2 | 15 | 45 | 22 |
| git | 0 | 3 | 0 | 0 | 3 | 25 | 17 |
| agents | 4 | 46 | 6 | 5 | 98 | 113 | 78 |
| ui | 0 | 50 | 9 | 14 | 80 | 151 | 173 |
| monochrome | 0 | 23 | 13 | 0 | 8 | 9 | 3 |
| mono-sync | 0 | 11 | 2 | 1 | 22 | 30 | 28 |

No `trace`, no span, no `#[instrument]`, no bare `warn!` import. Convention: README "By review".
Fields are per call (`path`, `repo`, `dir`, `branch`, `project`); the session is in the text of a few
agent calls only.

Sinks: the GUI's file and stderr layers and the helpers go through `mono_core::logging::lines`
(masked); the `mono-sync` binary built its own `fmt().with_writer(stderr)` (unmasked: fixed). A
returned `Err` from `main` and a panic message were printed by the runtime unmasked (fixed:
`logging::fatal`, `logging::panics_to_log`). The mask is the built-in rule set (`redact_text`): it
does not know the engineer's rules or the vault values.

`let _ =` and `.ok()` that hid a real failure and are now logged: env-row and vault rollback after
a refused secret (`secrets.rs`), the composer secret's session rule (`policy`), the fork's permission
refusal (`memory/gc.rs`), the conversation id and session outcome lines (`harness/mod.rs`,
`session/agent.rs`), the mono session's audit row, the sync queue's directory and database
permissions, the transaction rollback (`store/codec.rs`). Left as they are (benign or fail-safe):
channel sends, `kill` and `wait`, `write!` into strings, `remove_file` of a temp file, model
`apply` results in the UI, `open_worktrees(..).unwrap_or_default()` in `session_checkout` (a store
error reads as "no open worktree" and is not logged), `.ok()` on store reads in the UI jobs that
show "nothing" for an unreadable store (`views/repo/jobs.rs`, `usage_view.rs`, `memory/jobs.rs`).
