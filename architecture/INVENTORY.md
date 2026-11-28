# Inventory

Findings of the scan that feeds [TASKS.md](TASKS.md). An entry is struck from here when the batch
that removes it lands.

## Duplicate implementations

| Meaning | Where | Task |
| --- | --- | --- |
| key handling | the editor widget's key table and the app's `bindings()`; reconciled by `editor_takes` | 17 |
| page plumbing | ten pages wired by hand in `app.rs` (`*_shown`, `OpenPage`, `page()`, `set_look`, bus fan-out) | 17 |
| local time | a fixed `UtcOffset` threaded to ten call sites; `projects/jobs.rs` asks `date` instead | 11 |
| atomic file replace | `core/editor/file.rs::write_atomic`, `git/search/replace.rs`, `mono-sync` `private_write` | open |

## Process-wide mutable state

| State | Where | Verdict |
| --- | --- | --- |
| `WIRING`, `BUS` | `ui/wiring.rs` | service locator; becomes values in `Config` (task 9) |
| `SOURCES`, `OPENERS` | `core/store/secrets.rs` | registry keyed by database path; a write with no source installed falls back to plaintext (open) |
| `CLICKS`, `SHOWN`, `BADGE` | `ui/notify/*` | bridges from OS callbacks; legitimate, unbounded queue to cap |
| `OPEN` | `agents/harness/transcript.rs` | registry of open recorders, needed by remask; legitimate |
| `KEY` | `agents/broker/proof.rs` | per-process secret; legitimate |
| regex and grammar caches | `core/redact/*`, `core/syntax` | immutable after first use; legitimate |

## Technical choices that coexist

| Concern | Variants | Direction |
| --- | --- | --- |
| errors | `anyhow` (core, binary), `thiserror` (git, agents, sync), `Result<_, String>` (40 core, 74 agents, 296 ui) | typed inside a crate, text only where shown (task 8) |
| background work in the UI | `mono_ui::pool::Pool` is the one runner (decision 0004); `Pool::task_in` skips superseded jobs. Left: `publish_team` thread (task 7), dedicated threads for the terminal, notification listener and sound cue | keep; a new off-thread job goes through `Pool` |
| waiting for a child | polling `try_wait` with back-off in `git/run.rs`; blocking pool in the broker | keep; different needs |
| http | `ureq` (Linear, forge, embed), `hyper` (proxy, sync) | keep; blocking client calls vs servers |
| time zone | fixed offset at boot; `date` subprocess | one `LocalZone` (task 11) |

## Deviations from the standards

| Rule | Deviation | Task |
| --- | --- | --- |
| crate edges | `ui -> sync`, `sync -> agents` | 19, 20 |
| errors keep their type | `ui/views/share.rs::shut_line` compares `Preview::team_denied` with `share::NOTE_MINE`; `agents/forge*` branch on git and CLI stderr (`No such remote`, `404 Not found`, `no pipeline`) | open |
| one owner per database | the daemon and the GUI both backfill events into the core store | open |
| redaction at one choke point | masking is called per store function; `remask_all` covers notes and memory only | 21 |
| modules stay small | `app.rs` (3.2k), `repo/mod.rs` (2.6k non-test), `session/model.rs` (2.3k), `settings/mod.rs` (1.7k) | 17, 18 |
| git only through mono-git | 25 raw runner calls in mono-agents, one in mono-sync, one in `ui/views/repo/diff_view/slow.rs` | 23 |
| mono-ui public surface | `pub mod repo { diff, jobs, model }` exists only for `crates/ui/tests/repo_*.rs`; the binary needs `run` and `AgentWiring` only. Closing it means moving those tests into the crate and demoting ~1100 `pub` items | 7 |
| workspace lints apply everywhere | mono-git does not inherit them | 22 |
