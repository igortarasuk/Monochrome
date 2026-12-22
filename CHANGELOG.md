# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html). While the version is `0.x`,
a minor release can contain breaking changes.

## [Unreleased]

### Added

- The log names every sudden move of a list: from where, to where, and what asked for it.
- Settings → Sync can unlink a profile: the service stops, the server revokes the device, and its key
  and queue are removed. Sessions, memory and notes stay.

### Fixed

- An agent writing in another open project no longer scrolls the transcript on screen.

## [0.3.0] - 2026-12-21

### Added

- Settings → General offers four themes: Graphite (new default), Soft black, Stone and Black, and a
  separate Editor colours choice: Muted (new default) or Vivid. Graphite is a neutral grey without
  the brown tint, Soft black softens the glare of black; a theme chosen before stays chosen.
- Ctrl+Insert copies in the composer and the new-session prompt; Shift+Insert pastes in the
  new-session prompt too.
- Dictation in the message box: hold the microphone button or Ctrl+Space to record, release to
  insert the text; Esc cancels. Speech is turned into text by a whisper.cpp server; Settings offers
  models to download. Recording uses `pw-record`.
- Agents search the project's code with `code_search` (names, words, and meaning when an embedding
  model is set), see callers and callees with `code_calls`, and leave notes on code blocks with
  `code_note`; a note ranks its block first in later searches.
- govulncheck findings in the problems list: every vulnerability the code calls, at its call site,
  with the version that fixes it. It runs through `go`; nothing else to install.

### Changed

- Closing the tab of a working agent hides it instead of stopping it; the agent keeps running and
  its tab comes back when opened from the list. An idle agent's tab closes as before.
- The working list in the sidebar shows as soon as one session works, not two; a long title ends in
  an ellipsis and keeps the project name in view.

### Fixed

- A mono, the Sprint planner included, starts under the window's profile; it took the first profile
  in Settings → Agents and could run under another account.
- Notices above the transcript no longer reset its scroll.
- A selection dragged past the transcript edge scrolls it.
- Searching sessions reads long transcripts quickly: a line is masked only when it holds the query,
  so a 4 MB transcript takes well under a second instead of a minute.

## [0.2.0] - 2026-12-14

### Added

- Sessions can be renamed, archived and deleted from a right press on their row. Delete asks first,
  names the work that would be lost, and removes the row, the transcript and the worktree; an open
  tab cannot be deleted and a working session cannot be archived. Deleting a project can take its
  sessions with it.
- Agents can read a Slack thread from a message link and post into a thread or a channel; every post
  shows the exact text and where it goes, and is sent only after Allow.
- Shift+Insert pastes in the composer, the editor and the terminal, like Ctrl+V.
- Closing the window keeps Monochrome running in the tray (the menu bar on macOS, the
  StatusNotifierItem tray on Linux), so agents, shells and background refreshes go on. The tray
  menu reopens the window or quits. The icon shows when agents work and when one waits for an
  answer; while the window is closed, a small window offers Allow and Deny for a permission request
  and Open for a question. Question cards have an Open button in the window's own cards too. On
  macOS the app leaves the Dock and the app switcher while its window is closed. On a desktop
  without a tray, closing the window quits as before.

### Changed

- Starting Monochrome again shows the running window, also one closed to the tray, instead of
  opening a second app.
- A message goes out at once while the branch check runs beside it.
- The agent's answer fills the transcript width, and table cells wrap inside their column instead
  of being cut.
- Agents prove their session to the app for every tool call that names it (secrets, memory, notes,
  reports, skills, Mono sessions, infra and Linear tools); a session id alone is no longer enough.
- A database written by a newer Monochrome is refused instead of opened: the main and audit
  databases, and in `mono-sync` the server database, tenant logs and queue.
- `mono-sync`: an actor name stays with the person who enrolled it first, and a team admin's code
  cannot reuse it for someone else.
- Replace all is refused when the search stopped at its match cap, and rewrites only files with
  shown matches.
- In the editor on macOS, Cmd+Alt+F opens Replace only; Fetch stays on the palette and toolbar.

### Fixed

- The sprint planner accepts a parent created in the cycle that has no subtasks yet, and its own
  estimate no longer counts toward its day; Calendar → Plan week accepts it as well.
- Monochrome started from inside an agent session no longer sends its own traffic through that
  session's proxy.
- Secrets in task and session titles, prompts, review comments, skills and infrastructure notes
  are masked again where only the dropped heuristics used to catch them: `--private-key 0x…` and
  other secret flags followed by a space, keys such as `SIGNING_KEY`, `VALIDATOR_KEY`, `MNEMONIC`,
  `AccountKey` or `secret_id`, a BIP-39 mnemonic under such a name, `password: …` in the middle of
  a line, and PGP private key blocks; hashes, ids, addresses and `cache_key`-style names stay whole.
- Two tasks whose titles differ only by a long token (a 64-hex transaction hash, a UUID, a long
  identifier) no longer get the same branch name: an over-long word is cut to its head instead of
  dropped, and a name that had to cut the title ends in a short digest of it. Names of titles that
  fit in 60 characters are unchanged; a task whose title was cut gets a new proposed name.
- A tab strip with more tabs than fit no longer jitters left and right after a tab opens.
- Times are shown in the offset they had at that moment, not today's: a summer audit event no
  longer appears an hour off in winter, and "today", "7 days", the calendar day and "mute until
  tomorrow" follow the daylight saving switch, also in a session that stays open across one. The
  log file's day rotates at local midnight on both sides of a switch.
- A large message sent while the agent streams no longer freezes the session, and the session can
  be ended while the message is still being delivered.
- Infrastructure nodes and stage notes written by an agent are recorded as the agent's and its
  session's, not the engineer's.
- Toggle Comment on an empty `<!-- -->` or `{# #}` line no longer crashes.
- Text typed while a branch check runs is kept, and the message goes out as it was submitted.
- Stopping and re-sending while a session resumes no longer loses the second message.
- Cut and paste in the explorer takes open tabs and unsaved edits to the new path.
- Shortcuts with modifiers no longer both type into the editor and run an app action.
- A merge request or pipeline refresher that failed to start is retried.
- The merge request and pipeline refreshers restart when the git binary changes in Settings, and
  use the new one.
- An open tab of an ignored file (`.env`, build output, a log) shows the new text when an agent or a
  build rewrites it, not only after the file shows up in the changes.
- A diff, commit or blame over 32 MiB (16 MiB for blame) is no longer read whole into memory: the diff view says "diff too large to display" and the review names the limit. When one file is the cause, only that file is marked "file too large to display (over 8 MiB)" and every other file, the commit card and the review still show; an untracked file over 8 MiB gets the same mark instead of passing for binary.
- Closing an agent tab drops everything the session view kept for it: a late start error no longer
  brings back its composer, and a pasted image or branch check that arrives after the close is ignored.
- A copied secret is wiped from the clipboard on quit.
- App-internal secrets cannot be run or revealed by agents, and a run without a card executes the
  binary that was checked.
- Secret files left by a crash are removed at the next start.
- A permission request too large to read is denied instead of leaving the agent waiting.
- Memory clean-up never replaces a record written by the engineer.
- Retiring a shadow directory keeps a skill whose name is already taken as a note.
- Re-masking continues past an unreadable transcript and no longer loses lines of open sessions.
- A git command that times out is asked to stop first, so it can remove its lock files.
- URLs with `@` in the query are no longer mangled by masking.
- `mono-sync`: only the sharer can retract a share; a teammate cannot overwrite another member's
  shared skill or record; log sync recovers after sleep; calls to a stalled server time out; rows
  reach the server in order; store files are private to the user.
- Text stored without masking is masked now. Task titles and purposes (Linear sync, agents and the
  board), session titles, infrastructure locations, access notes and check commands, secret notes,
  time-entry notes, review comments, Mono souls, queued Mono prompts and their errors, skills and
  skill proposals lose credentials in a known format (provider keys, private keys, passwords in
  URLs, `Authorization` values, `password=` and `--token` values) and vault values, while the
  hashes, ids, addresses and names in them stay whole, so a Mono prompt, a task's branch name, a
  review comment and a Linear title still say what the engineer wrote. Notes, memory records and
  the transcript are masked with every rule, as before, including those imported from another
  device or from a shadow directory. A secret that follows its flag in a recorded command line
  (`deploy --token ...`) is masked in the secret audit.
- The error a helper subcommand prints when it fails keeps the session ids and hashes it names;
  credentials in it are still masked.
- Adding a rule or a vault value re-masks every table that holds free text (events, the secret
  audit, tasks, infrastructure, skills, Mono prompts and the rest), not only notes and memory.
- The redaction rule list can only be changed through the locked rule editor; a plain settings
  write is refused.
- In the calendar, the day columns of the sprint board no longer jump between two layouts when a
  column is on the edge of needing its scroll bar, and cards with a parent no longer clip a line
  of their title.

## [0.1.0] - 2026-11-27

First public preview.

### Added

- Repository view: commit graph, diffs with word-level highlights, file explorer, editor with
  tree-sitter highlighting, project-wide search and replace, stashes and worktrees.
- GitHub and GitLab merge requests and a live CI view.
- Claude Code sessions in a terminal or as a transcript, with a prompt queue, interrupt, usage
  limits and a branch per session.
- Profiles for several Claude Code config directories, each with its own projects, sessions, git
  identity and secrets.
- Encrypted secrets vault backed by the OS keyring, with masking in transcripts, pastes and logs.
- Local audit proxy that records agent API traffic and tool calls after redaction.
- Project memory and skills exposed to agents through MCP tools.
- Task board, cycle calendar and Linear integration.
- Native notifications with sounds and a badge on macOS and Linux.
- `mono-sync`, an optional self-hosted sync server with mutual TLS.
- Release builds for Linux (x86_64, ARM64) and macOS (Apple silicon, Intel).

[Unreleased]: https://github.com/igortarasuk/Monochrome/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/igortarasuk/Monochrome/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/igortarasuk/Monochrome/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/igortarasuk/Monochrome/releases/tag/v0.1.0
