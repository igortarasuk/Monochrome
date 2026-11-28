# Task pool

Ordered by value over risk. A task leaves this file when its batch lands; the outcome goes to
PROGRESS.md.

## Ready

| # | Task | Size | Area |
| --- | --- | --- | --- |
| 15 | Clean open buffers of ignored files are re-checked against disk on each snapshot | S | ui |
| 16 | Refresher key includes the git binary | S | ui |
| 20 | mono-sync splits into a client library and the server along the line in decision 0006. It removes no dependency from the GUI (the client needs the same TLS and PKI crates); the gain is compile time and coupling only | L | sync, ui |
| 27 | `share::NOTE_MINE` is compared as text in `ui/views/share.rs::shut_line`: `Preview::team_denied` becomes a typed field in mono-sync. (Forge stderr matches in `agents/forge*` read external tool output and stay.) | S | sync, ui |
| 28 | `mono_ui::repo` is public only for two integration test files (`tests/repo_jobs.rs`, `tests/repo_mr.rs`); they move into the crate and the re-export goes | M | ui |
| 31 | Cooperative stop flag for long pool jobs (decision 0004 describes the hook) | S | ui |
| 35 | Items left `pub(crate)` by the splits (`transcript::layout::wrap`, row constants) are narrowed | S | ui |
| 37 | One oversized file hides the whole diff: mark only that file as too large (`FileDiff.too_large`, sizes from `cat-file --batch-check`) and show the rest | M | git, ui |
| 39 | Four review comment columns (`hunk`, `anchor*`) are stored unmasked because they are compared with live diff text; mask both sides | M | core, ui |
| 41 | `Git::locate` reads `PATH` below the binaries: pass `Launch` to the seven UI `git_from` callers and `PATH` in mono-sync's `Options` (three functions; ten test constructions), then `Git::locate` is test-support only and `FROZEN_ENVIRONMENT_READS` loses its first entry | M | git, ui, sync |
| 42 | Settings rows that are not a `Setting` (`ui.*` layout, embedding host and model, two memos) get typed accessors with their own bounds and scope, so `FROZEN_SETTINGS_ROWS` empties; a test helper writes a corrupt row by `Setting::name()` | M | core, ui, agents |
| 43 | Log lines are not filterable by session or repository: one span per session (and per repository job) instead of each call formatting its own field; the log mask also learns the engineer's rules and vault values | M | agents, ui |
| 44 | `broker/file.rs::base`, `linear/classify.rs` and `notify/linux.rs` read `TMPDIR`/`HOME` themselves: pass the directory from the boot `Environment` | S | agents, ui |
| 45 | The log mask uses the built-in rules only; it learns the engineer's rules and vault values (with 43) | M | core, agents |
| 46 | `App` field count (about 50) and the per-message reconciliations in `App::update` | M | ui |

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
| Spacing scale | 302 `padding` and 118 `spacing` literals use 2, 4, 6, 8 and 12 with no named scale. Introduce one? |
| Raw controls | Five compact inline text inputs, one checkbox and eight tooltips are built from raw iced widgets with their own look (frozen in the rules). Move each to the kit component, or name each as a kit variant? |
| Pressed menu item | The profile bar's menu item now keeps its highlight while pressed, like every other row. Revert if the old look was intended. |
| System zone change | The time zone rules are read at boot; changing the system zone (travel) needs a restart. Re-read on a timer or on wake? |
