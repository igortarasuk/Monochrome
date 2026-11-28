# 3. One process runner below mono-git (accepted)

## Context

`mono_git::run::Git` was the only way git ran, and it was also how the rest of the code ran other
programs: the lint runner (`lint/runner.rs`), the `claude` one-shots (`linear/classify.rs`,
`harness/watch.rs`, `harness/models.rs`, `harness/scan.rs`), the forge CLIs (`forge::ToolRunner`
for `gh` and `glab`) and the UI's `date` call all built a `Git::new(binary)` and called `run`,
`run_any` or `run_stdin`. `spawn_detached` (open, sound, editor) lived in the same module. So
`Git::run*` stayed `pub` and a textual rule (`raw_git_argv_stays_inside_mono_git`, four frozen
files, blind to a call split over lines) stood in for the compiler.

## Decision

`mono_core::process` is the one process runner. It knows nothing about git:

- `Program { binary, env set or removed, timeout cap }`, built with `new`, `with_env`,
  `without_env`, `with_timeout_cap`; `run` (non-zero exit is an error), `run_any` (any exit) and
  `run_stdin` return `Output { status, stdout, stderr }`.
- `Error`: `Io`, `Timeout`, `OutputLimit`, `Failed`, each naming the program (its file name) and
  the argv with URL credentials masked.
- Inside: process group, timeout with SIGTERM then SIGKILL after 500 ms, per-stream output cap,
  stdin fed from a thread, pipes drained with a grace so a grandchild cannot hold the call open.
- `spawn_detached(binary, args)` with its reaper thread.

`mono_git::run::Git` is the git policy on top: it builds a `Program` per call from its binary, the
git environment and the caller's overrides, and maps `process::Error` to `GitError` (same variants,
same text: "git [..] timed out after ..."). `Git::run`, `run_any` and `run_stdin` are `pub(crate)`.

The git environment (`GIT_TERMINAL_PROMPT=0`, `LC_ALL=C`, the inherited `GIT_DIR` family removed)
is one public function, `mono_git::run::git_environment(Program) -> Program`. The proposal said
the non-git callers do not want it; they do: `gh`, `glab`, `claude` and several linters run git
underneath, and a repository named by the parent's `GIT_DIR` or a credential prompt on the
terminal would break them the same way. They keep it, so their environment is unchanged.

Callers:

- lint: `GitRunner` (the production `ToolRun`) runs a `Program` from `lint::launcher`;
  `ToolRun` returns `process::Error`. `ToolRun` stays: it is the one test seam for running a tool
  (lint scan, models, auth status and the UI's lint tests replay through it).
- forge: `ToolRunner` holds a `Program`; `forge::describe` reads a `process::Error`.
  `forge::Runner` stays as the forge's seam (closures in tests).
- claude: `claude::one_shot` returns a `Program`; `linear::classify::Claude.runner` and
  `harness::watch::Check.runner` are `Program`s. `HelpRunner` builds its `Program` from the lint
  launcher. `claude::Sandbox.git` was never read and is deleted.
- UI: `spawn_detached` from `mono_core::process`; the `date` call is a `Program` with `LC_ALL=C`.

Test fixtures outside mono-git that set up repositories call `Git::raw` / `Git::raw_any`, which
exist only with mono-git's `test-support` feature. Every crate that needs them (mono-agents,
mono-ui, mono-sync, and mono-git itself for `crates/git/tests`) enables the feature in
`[dev-dependencies]`, so a build without test targets (`cargo build -p monochrome`, the release
build) does not have them. A distinct name is clearer than a `RawGit` trait method named `run`
(which would resolve, since rustc skips an inaccessible inherent method, but reads like the
private one).

The textual rule is deleted. `git_runs_only_through_mono_git` stays, and
`processes_start_through_the_process_module` forbids `Command::new` in production code outside
`crates/core/src/process.rs`, with six spawns frozen because they need what the runner does not
do: `exec` over the current process (`monochrome tool-exec`, `harness/clean.rs`), the pty
(`harness/pty.rs`), the broker child (cleared environment, `arg0`), the interactive login shell
read at boot (`login_path.rs`) and the sync daemon start.

## Consequences

A new non-git program is a `Program`; a new git question is a mono-git function. Error text of the
non-git callers now names the program instead of "git" (`claude ["auth", ...] timed out after
15s`, `local midnight: date [...] exited with ...`); git's own text is unchanged.

`clippy --all-targets` and `check --all-targets` unify dev-dependency features into the library
builds, so a production call of `Git::raw` compiles there and fails only in a build without test
targets (`cargo check --workspace`, the release build).

Left: `GitRunner` is named after what it used to wrap; the rename touches one line in
`ui/views/repo/mod.rs`. `forge::find_in`, `Git::is_executable` and `editor::is_executable` are
three copies of the PATH lookup.
