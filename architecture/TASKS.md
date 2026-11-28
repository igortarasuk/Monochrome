# Task pool

Ordered by value over risk. A task leaves this file when its batch lands; the outcome goes to
PROGRESS.md.

## Ready

| # | Task | Size | Area |
| --- | --- | --- | --- |
| 9 | `wiring.rs` statics become values passed through `Config` | M | ui |
| 11 | `LocalZone` replaces the fixed `UtcOffset` read at boot | M | core, ui |
| 12 | Diff and show readers get an output cap and a "too large" outcome | M | git, ui |
| 13 | Session driver writes to the agent's stdin from a writer thread (deadlock on large sends while streaming) | M | agents |
| 14 | Session proof on the remaining rpc routes that take a session (`session.start` first) | M | agents |
| 15 | Clean open buffers of ignored files are re-checked against disk on each snapshot | S | ui |
| 16 | Refresher key includes the git binary | S | ui |
| 20 | mono-sync splits into a client library and the server along the line in decision 0006. It removes no dependency from the GUI (the client needs the same TLS and PKI crates); the gain is compile time and coupling only | L | sync, ui |
| 21 | One redaction choke point for store writes; `remask_all` covers every table that holds text | M | core |
| 26 | `crates/ui/build.rs` runs git to stamp the version; decide whether the rule covers build scripts | S | build |
| 27 | `share::NOTE_MINE` is compared as text in `ui/views/share.rs::shut_line`: `Preview::team_denied` becomes a typed field in mono-sync. (Forge stderr matches in `agents/forge*` read external tool output and stay.) | S | sync, ui |
| 28 | `mono_ui::repo` is public only for two integration test files (`tests/repo_jobs.rs`, `tests/repo_mr.rs`); they move into the crate and the re-export goes | M | ui |
| 29 | `wiring::publish_team` spawns a bare thread; it joins the pool when the wiring statics go (with 9) | S | ui |
| 30 | `Settings::write(AuditRules)` is a public path that skips the rules write lock taken by `edit_rules` | S | core |
| 31 | Cooperative stop flag for long pool jobs (decision 0004 describes the hook) | S | ui |
| 32 | Three copies of "is this an executable on PATH" (`agents/forge::find_in`, `git/run::is_executable`, `ui/views/repo/editor::is_executable`) become one in `mono_core::process` | S | core, git, agents, ui |
| 33 | `App` still has about 55 fields; the four sequence/gate pairs for saved widths and the window profile become one value | S | ui |
| 34 | `lint::GitRunner` runs linters, not git: rename, now that it wraps a `Program` | S | agents, ui |
| 35 | Items left `pub(crate)` by the splits (`transcript::layout::wrap`, row constants) are narrowed | S | ui |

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
| Pages that cover the workspace | Board, Calendar, Search, Audit and Secrets hide the workspace and take its keys; Skills, Memory, Notes, Monos and Infra do not. Deliberate, or should all pages behave the same? |
