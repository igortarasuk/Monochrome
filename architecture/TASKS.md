# Task pool

Ordered by value over risk. A task leaves this file when its batch lands; the outcome goes to
PROGRESS.md.

## Ready

| # | Task | Size | Area |
| --- | --- | --- | --- |
| 7 | `store_path`, the Linear client factory and team publishing leave mono-ui for the crate that owns the concept | M | ui, core, agents |
| 8 | Typed errors at the job boundary where the UI matches on error text (`settings/sync.rs` and `OTHER_PROFILE`) | S | ui, sync |
| 9 | `wiring.rs` statics become values passed through `Config` | M | ui |
| 10 | `off_ui` goes through the pool; jobs get a cancellation handle | M | ui |
| 11 | `LocalZone` replaces the fixed `UtcOffset` read at boot | M | core, ui |
| 12 | Diff and show readers get an output cap and a "too large" outcome | M | git, ui |
| 13 | Session driver writes to the agent's stdin from a writer thread (deadlock on large sends while streaming) | M | agents |
| 14 | Session proof on the remaining rpc routes that take a session (`session.start` first) | M | agents |
| 15 | Clean open buffers of ignored files are re-checked against disk on each snapshot | S | ui |
| 16 | Refresher key includes the git binary | S | ui |
| 17 | Page plumbing in `app.rs` behind one page-host contract | L | ui |
| 18 | `RepoView::effect` split by area, as `jobs/` already is | L | ui |
| 19 | The sync daemon stops depending on mono-agents (transcript path, shadow identity, backfill move down; audit sink trait) | L | sync, agents, core |
| 20 | mono-ui depends on a sync client library, not on the server | L | sync, ui |
| 21 | One redaction choke point for store writes; `remask_all` covers every table that holds text | M | core |
| 22 | mono-git and monochrome inherit the workspace lints (`[lints] workspace = true`); the clippy errors this surfaces are fixed | M | git, build |
| 23 | Raw `Git::run*` calls in mono-agents (26 in 17 files, `session_branch.rs` first) become typed mono-git functions; the runner turns `pub(crate)` | L | agents, git |
| 24 | Non-git programs stop going through the git runner (`spawn_detached` for open, sound, editor; linters; `linear/classify`): one process runner below mono-git | M | core, git, agents, ui |
| 25 | SQL outside the stores (`vault/api.rs`, `memory/tools.rs`, `mono-sync/share.rs`) moves behind store functions | S | agents, sync |
| 26 | `crates/ui/build.rs` runs git to stamp the version; decide whether the rule covers build scripts | S | build |

## Needs confirmation

Product or protocol decisions. Nothing here is started without an answer.

| Topic | Question |
| --- | --- |
| `RunOnly` secrets | A cardless run under a network-capable binary can send the value off the machine. Card for such binaries, per-secret binary allowlist, or document `RunOnly` as hidden from output only? |
| Team import | A team row for a project the receiver never bound is accepted today (three tests assert it). Require a local binding? |
| Sync pull | Pull by server sequence removes the remaining ordering gaps and the tenant stall, but changes the wire protocol. |
| Exact `=` version pins | 22 pins block patch updates; keep only the ones with a known break? |
| Replace all | A two-step confirmation with a count of matches and files. |
| Cmd+Alt+F on macOS | The editor owns it (Replace); Fetch has no key while the editor is focused. |
| Linters | They run repository-controlled configuration with the app's environment. Scrub the environment, sandbox, or opt-in per repository? |
| Stale git locks | Remove a stale `index.lock` after a killed command, or leave it to the user? |
