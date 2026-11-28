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
| 6 | Round 3, one commit (the runner change renamed test fixture calls in every crate): `mono_core::process` is the one process runner and `Git` is the git policy on top, with its raw methods `pub(crate)` (decision 0003, the textual raw-git rule is replaced by the compiler, a new rule freezes the six legitimate direct spawns); the `sync -> agents` crate edge is gone (decision 0006: transcript path, identity, memory pass decoding and event backfill moved to the crates that own them, audit through `mono_core::audit::Trail`), 58 crates leave the daemon's dependency tree; one page-host contract (`pages::Host`, `registry!`, decision 0005) replaces the hand wiring of ten pages and `app.rs` goes from 3170 to 322 lines; `RepoView::effect` is a table over seven area modules that take a narrow `Jobs` value; the session and settings views are split by responsibility and per-tab view state is one struct, which fixes state leaking after a tab closes. The file size ratchet has two frozen files left (`core/editor/model.rs`, `ui/widgets/editor.rs`), down from ten | `91ef6c8` | fmt, clippy -D warnings, `cargo check --workspace`, full test run |
| 7 | Round 4: stored text is masked at the store boundary (`redact::Redacted`, decision 0009) and one registry drives re-masking of 28 columns in 18 tables, checked against the schema by a test; seventeen writers that stored raw text are fixed. Every rpc route that names a session goes through one verifier that hands handlers a `Caller` (decision 0008); agent writes carry their session. Input to the agent goes through a writer thread, which removes a deadlock on large sends (decision 0007). The UI has no service locator: wiring and bus are values, and a rule freezes the remaining statics. Git readers have output caps and one too-large outcome (`mono_git::limit`). One "executable on PATH" lookup in `core::process` replaces five. Fixes from the independent review of rounds 2 and 3 | pending commit | fmt, clippy -D warnings, `cargo check --workspace`, 6446 tests passed; harness and timing tests repeated 8 times without a failure |
| 8 | Round 5: `core::zone::LocalZone` replaces the fixed offset read at boot at every site (times across a daylight-saving change were an hour off) and the second implementation through the `date` program is deleted (decision 0011). The environment is read once per binary into a value that is passed down; names shared with child processes are defined once (decision 0012). Every log sink masks its lines: the sync daemon, errors returned from `main` and panic messages did not. Design system: fifteen copies of the flat button face, eight checkbox recipes, five outlined cards and eleven fills collapse into kit functions; twenty-six local 8 px constants into one token (decision 0010). Twelve new architecture rules (colours, radii, sizes, scrolls, kit controls, hover, environment, settings rows, log sinks, log fields, local time, build scripts). `delete_branch`, the `audience` parameter and two load-sensitive tests fixed; MCP tool schemas are checked against the rpc table | pending commit | fmt, clippy -D warnings, `cargo check --workspace`, full test run |
| 9 | Round 6: masking has two named surfaces (decision 0009 amended): archive text keeps every rule, operational text (task and session titles, review comments, mono prompts, skill bodies, infra fields) is masked precisely, by vault values, the engineer's rules and credential formats only; this repairs three regressions of round 4 found by the second independent review (a mono prompt executed with its hashes masked, a Linear pull that never settled, branch names that collided). An oversized file is marked on its own and the rest of the diff is shown (`git::partial`, `FileDiff.content`); the prompt patch keeps its head again. `mono-ui` exports `run` and `AgentWiring` only (a rule checks `lib.rs`); the two integration test files moved into the crate, about 1000 `pub` items narrowed by the compiler's `unreachable_pub` and a second `pub(crate)` pass over the session and settings views, and the dead code that `pub` was hiding is gated to tests or deleted. `Preview::team_denied` is a typed `TeamDenied`. The forge refreshers restart when the git binary changes; open clean buffers of ignored files are re-checked on each snapshot. Task 46 analysed: no per-message reconciliation can be gated safely, nothing changed | pending commit | fmt, clippy -D warnings, `cargo check --workspace`, full test run |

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
- An independent read of rounds 2 and 3 against the code before them found the runner, the page
  contract, the session split and the sync edge equivalent, and three unintended changes from round 2,
  fixed in round 4: `tree_clean` went through the snapshot code and judged every subdirectory dirty
  (now `read::is_clean`, the old `status --porcelain`), and a failing `merge-base` aborted a skill
  draft instead of falling back to the tip commit. Recorded, not reverted: local git calls that waited
  10 s now wait the crate-wide 30 s.
- The second independent read (rounds 4 and 5) confirmed the session proof, the writer thread, the
  wiring, the zone, the boot environment and the kit styles, and found that masking at the store
  boundary applied the archive heuristics to text the product executes and compares. Rounds 4 and 5
  carry that regression in history; round 6 fixes it. No release shipped in between, so text
  over-masked by a development build is not migrated.
- A mechanical visibility pass over one crate (about 800 items) keeps that crate uncompilable for
  everyone else while it runs: such a pass gets a round of its own.
