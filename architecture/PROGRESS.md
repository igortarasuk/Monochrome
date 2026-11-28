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
| 1 | `wrap::reveal` carries the session proof; the copy in `broker::proof` is deleted | pending commit | full gate |
| 2 | One migration runner (`mono_core::store::migration::Ladder`) for the main, audit, sync server, tenant log and queue databases; four hand-written schemes deleted; old sync files proven to open unchanged | pending commit | full gate |
| 3 | mono-git: one `is_ancestor`, `delete_branch`, timeout set and failed-exit error; module cycles `ops <-> base` and `sync -> ops` removed. Every git read the UI built by hand is a typed mono-git function; the UI copies are deleted | pending commit | full gate |
| 4 | `tests/architecture`: nine rules (crate edges, git and SQL ownership, file size budget, lint inheritance) with frozen debt that can only shrink; CI gains an MSRV job and weekly advisories | pending commit | full gate; the CI jobs themselves have not run |

## Notes

- Round 1 showed that the "126 SQL calls in the UI" of the first review were typed store functions and
  test code: the UI has no raw SQL.
- mono-git and monochrome do not inherit the workspace lints (task 22).
- The raw git runner is used far more in mono-agents than in the UI (task 23).
