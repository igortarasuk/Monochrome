# Task pool

Ordered by value over risk. A task leaves this file when its batch lands; the outcome goes to
PROGRESS.md.

## Ready

| # | Task | Size | Area |
| --- | --- | --- | --- |
| 11 | `LocalZone` replaces the fixed `UtcOffset` read at boot | M | core, ui |
| 15 | Clean open buffers of ignored files are re-checked against disk on each snapshot | S | ui |
| 16 | Refresher key includes the git binary | S | ui |
| 20 | mono-sync splits into a client library and the server along the line in decision 0006. It removes no dependency from the GUI (the client needs the same TLS and PKI crates); the gain is compile time and coupling only | L | sync, ui |
| 26 | `crates/ui/build.rs` runs git to stamp the version; decide whether the rule covers build scripts | S | build |
| 27 | `share::NOTE_MINE` is compared as text in `ui/views/share.rs::shut_line`: `Preview::team_denied` becomes a typed field in mono-sync. (Forge stderr matches in `agents/forge*` read external tool output and stay.) | S | sync, ui |
| 28 | `mono_ui::repo` is public only for two integration test files (`tests/repo_jobs.rs`, `tests/repo_mr.rs`); they move into the crate and the re-export goes | M | ui |
| 31 | Cooperative stop flag for long pool jobs (decision 0004 describes the hook) | S | ui |
| 34 | `lint::GitRunner` runs linters, not git: rename, now that it wraps a `Program` | S | agents, ui |
| 35 | Items left `pub(crate)` by the splits (`transcript::layout::wrap`, row constants) are narrowed | S | ui |
| 36 | `ops::delete_branch` reports failure when the ref is gone but removing the `branch.<name>` config section timed out; the second step should not decide the outcome | S | git |
| 37 | One oversized file hides the whole diff: mark only that file as too large (`FileDiff.too_large`, sizes from `cat-file --batch-check`) and show the rest | M | git, ui |
| 38 | `skill.propose` and `note.write` read an `audience` parameter the rpc protocol table does not declare, so a model that passes it gets "unknown parameter" | S | agents |
| 39 | Four review comment columns (`hunk`, `anchor*`) are stored unmasked because they are compared with live diff text; mask both sides | M | core, ui |
| 40 | Two timing tests fail under load (`a_timeout_kills_the_whole_process_group`, `a_grandchild_holding_the_terminal_does_not_hold_the_session_open`): bounds tied to wall time | S | agents |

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
| Re-mask after update | Text stored unmasked before this change (task titles, skill bodies, imported notes and others) is masked only when the engineer runs re-mask in Audit. Run it once automatically after the update? |
