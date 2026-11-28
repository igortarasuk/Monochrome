# Architecture

What the code base is today, what it should be, and the rules that keep it there. The companion
files are [PROGRESS.md](PROGRESS.md) (what has been done), [TASKS.md](TASKS.md) (what is left) and
[decisions/](decisions) (why).

## Product

Monochrome is a desktop app for driving AI coding agents over git repositories: a repository view
(graph, diffs, explorer, editor, search), agent sessions with a secret broker and an audit proxy,
project memory and skills served to agents over MCP, planning (board, calendar, Linear), and an
optional self-hosted sync server.

## Crates

```
mono-core    domain types, the SQLite store, settings, redaction, the editor engine, the process
             runner (`process`: every child process the app starts, git included)
   ^
mono-git     the only place that runs git (git environment and argv on top of `process`);
             parsing of its output; repository watching
   ^
mono-agents  agent harness (pty, stream parsing), rpc and MCP servers, broker, vault, policy,
   ^         audit store, proxy, memory, forge and Linear clients
mono-ui      the iced application: shell, pages, views, widgets
   ^
monochrome   the binary: boot, wiring, and the helper subcommands agents call back into

mono-sync    sync client, daemon and server (library + binary)
```

Allowed dependency edges, lowest first: `core <- git <- agents <- ui <- monochrome`.

Known debt, tracked in TASKS.md and frozen by the architecture tests so it cannot grow:

- `mono-ui -> mono-sync`: the settings page calls the daemon, tenant and control modules directly,
  so the GUI builds the server code. The heavy crates (rustls, rcgen, x509-parser, ssh-key) are
  needed by the client half too; see [decisions/0006](decisions/0006-sync-below-agents.md).

`mono-sync` depends on `mono-core` and `mono-git` only. It records audit rows through
`mono_core::audit::Trail`, which the GUI's `AuditStore` implements
([decisions/0006](decisions/0006-sync-below-agents.md)).

## Processes

| Process | Role |
| --- | --- |
| `monochrome` (GUI) | owns the rpc socket, the proxy, the broker and the audit writer |
| `monochrome mcp` / `tool-exec` / `task` ... | helpers started by agents; talk to the GUI over the socket |
| agent child (Claude Code) | runs in a pty; reaches the app only through the helpers and the proxy |
| `mono-sync` daemon | one per profile; pushes and pulls rows, renews leases |
| `mono-sync serve` | the self-hosted server |

## Threads and messaging

- iced main thread: `App::update` and `App::view`. Nothing blocking runs here.
- UI pool (tokio, 2 workers): blocking jobs through `Pool::run`; results come back as messages.
- rpc runtime (1 worker) and proxy runtime (2 workers), owned by the binary.
- Dedicated threads: audit writer, vector indexer, retention, process pipe readers.
- `mono_core::events::Bus`: bounded broadcast, capacity 1024; the UI resyncs on `Lagged`.
- Generation numbers on repository snapshots; late results are dropped by generation.

## State ownership

| State | Owner | Notes |
| --- | --- | --- |
| `monochrome.db` | `mono_core::store::Store` | WAL; GUI, helpers and the sync daemon open it |
| settings | `mono_core::settings::Settings` | rows in the core store |
| secret values | `mono_agents::vault` | encrypted file; key in the OS keyring |
| `audit.db` | `mono_agents::audit::AuditStore` | one writer thread, bounded queue |
| sync server db, tenant logs | `mono_sync::store` | server side only |
| sync queue | `mono_sync::queue::Queue` | one per profile |
| session transcripts | written by the agent CLI, recorded by `harness::transcript` | JSONL per session |
| repository snapshot | `mono_git::repo` | published on watcher events |
| view state | each view's model in `mono-ui` | updated only through messages |

## Threat model of the secret broker

The broker keeps secret values out of what the model sees: the transcript, the agent's context and
the traffic to the model provider. A `RunOnly` secret can be used by a command and is never shown
to the agent. What a command does with the value on the network is outside the broker's scope: it
cannot tell a real request from one the agent was tricked into, so it does not ask for a card when
a system binary such as `curl` runs with a `RunOnly` or `Allow` secret. Decided on 2026-11-28.

## Standards

These are enforced by the workspace lints, `clippy.toml`, `deny.toml` and the architecture tests in
`tests/architecture` (crate `mono-architecture`, `tests/rules.rs`; rule tables and frozen debt are at
the top of the file; run with `cargo nextest run -p mono-architecture`). A rule that is not checked
by a machine is listed under "By review".

Checked:

- No `unsafe`, `unwrap`, `todo`, `dbg`, `println` outside tests: workspace lints (clippy). The
  architecture tests add that every member inherits them (`[lints] workspace = true`; `monochrome` is
  frozen debt) and that production code does not `allow` them (one frozen
  `allow(unsafe_code)`, the boot-time `set_var` in `login_path.rs`).
- The environment is read once at boot and injected: clippy `disallowed_methods` for
  `std::env::var` and `var_os`, and test `the_environment_is_read_only_in_the_boot_modules` for the
  rest (`args`, `current_exe`, `home_dir`, `temp_dir`, `set_var`, a tracing `from_default_env`):
  production code reads it only in the boot modules, which build the binary's `Environment`; four
  reads are frozen and may only shrink. Names of variables that cross a process boundary are
  constants beside their protocol ([decisions/0012](decisions/0012-environment-at-boot.md)).
- Settings are read and written through `mono_core::settings::Settings`: test
  `settings_rows_are_reached_through_the_typed_api` (no `store::settings::{get_text, set_text,
  delete}` in production code outside the settings modules; rows that are not a `Setting` are
  frozen per file). A consumer takes its default from the settings definition
  (`refresher::DEFAULT_SECS` is `FORGE_REFRESH_DEFAULT`).
- Every log line is masked (the archive surface; the one-line error `fatal` prints for the caller
  of a helper is masked precisely, so the ids it names survive): `mono_core::logging` is the one
  place that builds a log writer (`lines`, `init_stderr`, `fatal`, `panics_to_log`), and test
  `log_sinks_are_built_only_where_every_line_is_masked` allows `tracing_subscriber` and
  `with_writer` only there and in `apps/monochrome/src/logfile.rs`, whose writers must take
  `lines(..)`. Test `log_calls_carry_no_field_named_like_a_secret` rejects a `tracing` call with a
  `token`, `secret`, `password`, `passphrase`, `mnemonic`, `api_key` or `proof` field.
- Build scripts are outside `git_runs_only_through_mono_git` (it scans `src/`): `crates/ui/build.rs`
  reads the checkout's own HEAD at build time on a developer or CI machine, where mono-git's
  scrubbing and caps for untrusted repositories do not apply and which it could not depend on
  without building mono-git for the host. Test `build_scripts_are_the_known_one` makes a second
  build script a conscious decision.
- Nothing blocks on the tokio runtime outside `main`: clippy `disallowed_methods` for
  `Handle::block_on` and `Runtime::block_on`.
- Crate dependency edges are limited to the list above plus the frozen debt: test
  `crate_edges_are_the_allowed_ones`.
- git runs only through `mono_git`: `deny.toml` bans `git2`; test `git_runs_only_through_mono_git`
  (no `Command::new` of a git binary outside `crates/git`); `Git::run`, `run_any` and `run_stdin`
  are `pub(crate)`, so a caller outside mono-git asks a typed mono-git function. Test fixtures set
  up repositories with `Git::raw`, which exists only with mono-git's `test-support` feature,
  enabled in `[dev-dependencies]` ([decisions/0003](decisions/0003-one-process-runner-below-mono-git.md)).
- Child processes start through `mono_core::process` (`Program`, `spawn_detached`): test
  `processes_start_through_the_process_module` (no `Command::new` in production code outside
  `crates/core/src/process.rs`; six spawns that need `exec`, a pty, a cleared environment, the
  login shell or a daemon start are frozen per file).
- SQL lives only in the store modules that own a database: tests
  `sql_calls_stay_in_the_stores_that_own_a_database` and
  `the_sql_driver_stays_in_the_stores_that_own_a_database` (homes: `core/store`, `agents/audit`,
  `mono-sync` store and queue; nothing is frozen). `core/settings` may name the driver type because
  its functions take the core store's connection, but it may not run SQL (`DRIVER_HOMES`). One
  transaction helper, `mono_core::store::atomic`, for every database access that needs one. The
  sync queue's driver error is `queue::Error`.
- No production source file over 1500 lines (inline test modules not counted); larger files are
  frozen at their size and may only shrink: test `source_files_stay_under_the_line_budget`.
- The UI has no service locator: test `the_ui_keeps_no_process_wide_state_but_the_frozen_list` (no
  `static` holding a lock, once-cell, lazy value or atomic and no `thread_local!` in `crates/ui/src`
  production code outside `FROZEN_UI_STATE`, which names a reason per file: the OS notification
  callbacks, immutable constants built once, and render caches). The shell owns `AgentWiring` and
  the `Bus` and hands each view the part it uses; tests build their own with `testing::wired`.
- Free text reaches the store only as masked text, and a text column cannot be added without
  saying so: the store binds every declared column through `mono_core::redact::Redacted`
  (constructible only by the redaction rules, for a named surface: `archive` for text that is only
  kept, `precise` for text the product executes, compares or shows as the engineer's words, which
  masks credential formats and vault values but not the heuristics that also match hashes and
  ids), `store::remask::all` re-masks the same registry in bounded batches with each column's own
  surface, test `every_text_column_is_masked_or_named_as_not_free_text` compares the registry with
  the schema, and test `every_registered_column_declares_the_surface_its_readers_need` holds the
  precise columns to a named list ([decisions/0009](decisions/0009-masked-text-at-the-store-boundary.md)).
- Local time has one owner: `mono_core::zone::LocalZone` answers the UTC offset per instant, is
  built once at boot, and replaces every carried `UtcOffset` and the `date` subprocess. Test
  `local_time_comes_only_from_the_zone` (no host local-offset call and no `UtcOffset` but
  `UtcOffset::UTC` in production code outside `core/src/zone.rs`; nothing is frozen)
  ([decisions/0011](decisions/0011-one-local-zone.md)).
- The redaction rule list is written only through `edit_rules` and `edit_rules_marked` (the lock
  around read and write); `Settings::write` refuses it and the unlocked writer is private to
  `mono_core::settings`: test `the_rule_list_is_written_only_through_the_locked_editors`.
- The UI's design layer has one source per decision: colours are built only in the theme, radii
  and font sizes come from `Look`, every scroller is a `kit::scroll`, the 8 px unit is
  `theme::MAX_PAD`, a button's hover state is `kit::button::hot`, and a raw `checkbox`,
  `text_input` or `tooltip` in a view is frozen debt that can only shrink: tests
  `colours_are_built_only_in_the_theme`, `radii_and_font_sizes_come_from_the_look`,
  `every_scroll_comes_from_the_kit`, `the_eight_pixel_unit_is_one_token`,
  `hover_is_read_through_the_kit` and
  `controls_with_a_kit_component_are_not_rebuilt_from_raw_widgets`
  ([decisions/0010](decisions/0010-design-tokens-and-the-kit.md)).
- `mono-ui` exports what the binary needs and nothing else: test
  `mono_ui_exports_only_what_the_binary_needs` (the `pub` items of `crates/ui/src/lib.rs` are
  `run` and `AgentWiring`, table `UI_EXPORTS`; every module is private, so `unreachable_pub` checks
  each `pub` item below it). Integration tests that need the crate's insides live in the crate.
- The declared `rust-version` is built in CI (`msrv` job, version read from `Cargo.toml`; test
  `the_msrv_job_reads_the_declared_rust_version`), and advisories are checked weekly (`advisories`
  job on a schedule).

By review:

- Logging convention (`tracing`; the GUI writes `monochrome.log` daily and stderr at `warn`, the
  helpers and `mono-sync` write masked lines to stderr). Levels: `error` is a broken invariant of
  the app's own configuration that weakens a guarantee (the built-in redaction rules do not
  compile; four sites); `warn` is an operation that failed or a feature that degraded while the app
  goes on (a store write, a spawn, a refresh, an archive row not written), worded
  `<thing> not <done>: {error}`; `info` is a boot milestone, a recovery or an expected absence (no
  task store, a stale socket replaced); `debug` is for diagnosing a view's job. Fields: `path`,
  `dir`, `repo` and `branch` are named fields where the call has them; there are no spans, and the
  session is named by the call that has it, so a log line is not filterable by session. Never log
  a secret value, a token, a session proof, an environment value, a command line or response body
  from the broker or the proxy; the writer masks the shapes the built-in rules know, not the
  engineer's own rules or vault values, so a value that must not leave is not handed to a log call.
  Swallowing an error with `let _ =` is for channel sends to a closed receiver, `kill`/`wait` of a
  child already gone and `write!` into a `String`; a failed store, file, vault or audit write is
  logged once at `warn` where it is swallowed.
- One implementation per meaning. Before adding a helper, search for the existing one.
- A module hides its complexity; pass-through layers are removed, not added.
- When a standard replaces an older way, every caller moves and the old way is deleted in the same
  batch.
- Errors keep their type inside a crate and become text only where they are shown. Code never
  branches on error text: a refusal a client acts on travels as a typed reason
  (`mono_sync::proto::Reason`, sent beside the text and ignored by old clients); the one place that
  still reads the old text is `Reason::from_legacy_text`, for servers that predate the field.
