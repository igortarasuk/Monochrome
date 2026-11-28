# Progress

Branch `refactor/entropy`, cut from `9982b85`. Each batch is verified with the CI gate
(`cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo nextest run --workspace --locked --profile full`).

The unattended run cannot create commits (`git commit` is refused for the agent), so each batch is
staged and the maintainer commits it. The tree id from `git write-tree` identifies the batch until
then.

| # | Batch | Commit / tree | Gate |
| --- | --- | --- | --- |
| 0 | Review fixes (core, git, sync, agents, ui) and their changelog lines | `8fee0df` | fmt, clippy, 6357 tests passed on the same content in the main checkout |
| 1 | `wrap::reveal` carries the session proof; the copy in `broker::proof` is deleted | `fc2d404` | full gate |
| 2 | One migration runner (`mono_core::store::migration::Ladder`) for the main, audit, sync server, tenant log and queue databases; four hand-written schemes deleted; old sync files proven to open unchanged | `b3c7630` | full gate |
| 3 | mono-git: one `is_ancestor`, `delete_branch`, timeout set and failed-exit error; module cycles `ops <-> base` and `sync -> ops` removed. Every git read the UI built by hand is a typed mono-git function; the UI copies are deleted | `f96fcaa` | full gate |
| 4 | `tests/architecture`: nine rules (crate edges, git and SQL ownership, file size budget, lint inheritance) with frozen debt that can only shrink; CI gains an MSRV job and weekly advisories | `1735ecc` | full gate; the CI jobs themselves have not run |
| 5 | Round 2, one commit because the four work streams met in the same files: every git question asked by mono-agents and mono-sync is a typed mono-git function (17 new, raw calls outside the crate 37 -> 4, all four non-git); mono-git and monochrome inherit the workspace lints (two `unsafe` calls replaced); store path, Linear client factory, team publishing and the rules write lock live in the crates that own them; one job `Pool` with an injected test hook and generation lanes, `off_ui` deleted; sync refusals carry a typed reason with one legacy-text fallback; no SQL and no driver type outside the stores, one transaction helper (`store::atomic`) | `f30fdc2` | fmt, clippy -D warnings, 6407 tests passed |
| 6 | Round 3, one commit (the runner change renamed test fixture calls in every crate): `mono_core::process` is the one process runner and `Git` is the git policy on top, with its raw methods `pub(crate)` (decision 0003, the textual raw-git rule is replaced by the compiler, a new rule freezes the six legitimate direct spawns); the `sync -> agents` crate edge is gone (decision 0006: transcript path, identity, memory pass decoding and event backfill moved to the crates that own them, audit through `mono_core::audit::Trail`), 58 crates leave the daemon's dependency tree; one page-host contract (`pages::Host`, `registry!`, decision 0005) replaces the hand wiring of ten pages and `app.rs` goes from 3170 to 322 lines; `RepoView::effect` is a table over seven area modules that take a narrow `Jobs` value; the session and settings views are split by responsibility and per-tab view state is one struct, which fixes state leaking after a tab closes. The file size ratchet has two frozen files left (`core/editor/model.rs`, `ui/widgets/editor.rs`), down from ten | pending commit | fmt, clippy -D warnings, `cargo check --workspace`, full test run |

## Notes

- Round 1 showed that the "126 SQL calls in the UI" of the first review were typed store functions and
  test code: the UI has no raw SQL.
- mono-git and monochrome do not inherit the workspace lints (task 22).
- The raw git runner is used far more in mono-agents than in the UI (task 23).
- Round 2 raised three frozen file sizes by 41 lines in total; round 3 removed all three entries.
- Agents that share files cannot be committed separately: later rounds give each agent files nobody
  else touches.
- A full debug build of the worktree is about 30 GB; rounds build with `CARGO_INCREMENTAL=0` and
  without debug info.
- A rename that touches every crate's fixtures (round 3: `git.run` to `git.raw` in tests) makes the
  whole round one commit. Such renames go in a batch of their own, before the parallel work.
- CI builds with `--all-targets` merge dev-dependency features into libraries; the lint job now also
  runs `cargo check --workspace` so production code cannot use `mono-git/test-support`.
