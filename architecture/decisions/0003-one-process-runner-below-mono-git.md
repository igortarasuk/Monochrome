# 3. One process runner below mono-git (proposed, not yet implemented)

## Context

`mono_git::run::Git` is the only way git runs, and it is also how the rest of the code runs other
programs: the lint runner (`lint/runner.rs`), the `claude` one-shots (`linear/classify.rs`,
`harness/watch.rs`, `harness/models.rs`, `harness/scan.rs`), the forge CLIs (`forge::ToolRunner`
for `gh` and `glab`) all build a `Git::new(binary)` and call `run`, `run_any` or `run_stdin`. They
take what the runner is good at (process group, timeout with TERM then KILL, output cap, piped
stdin, env overrides) together with git policy they do not want (`GIT_TERMINAL_PROMPT`, `LC_ALL=C`,
removal of `GIT_DIR` and friends, errors worded "git ... failed"). `spawn_detached` (open, sound,
editor) lives in the same module for the same reason.

Task 23 moved every git question out of the callers into typed mono-git functions. What is left of
the raw runner is only this non-git use, so `Git::run`, `run_any` and `run_stdin` stay `pub` and the
textual rule `raw_git_argv_stays_inside_mono_git` stays, frozen at the remaining files.

## Decision

Proposed: the process-running core of `run.rs` becomes a `process` module in `mono-core` with no git
knowledge: a `Process` (binary, env set and removed, timeout cap) with `run(cwd, argv, stdin,
timeout, limit) -> Output`, a `ProcessError` (not found, io, timeout, output limit, failed), and
`spawn_detached`. `mono_git::run::Git` keeps the git env and argv policy and is built on `Process`;
its error maps from `ProcessError`. The lint runner, the `claude` one-shots and the forge CLIs hold
a `Process`, not a `Git`. Then `Git::run*` become `pub(crate)`, the textual rule goes, and test
fixtures in other crates get one `test-support` entry point instead of the public runner.

## Consequences

Not implemented: `ClaudeConfig.git: Option<Git>`, the fake `Git::new("/bin/false")` fixtures and
the `GitError` variants matched by callers all change, which is a change of its own (task 24).
Until then the frozen list in `tests/architecture/tests/rules.rs` is the record of what still
borrows the git runner. The textual rule cannot see a call split over lines (`ToolRunner` is one).
