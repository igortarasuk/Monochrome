# 5. One page-host contract (accepted)

## Context

`app.rs` held the shell and ten pages (board, calendar, search, audit, skills, memory, notes,
secrets, monos, infra) in 3,170 lines. Each page was wired by hand into the same places: a
`*_shown` helper, `OpenPage` (a match with a different recipe per page), `page()`, `set_look`,
`profile_pages`, the bus fan-out, the escape ladder in `CloseOverlay`, the key ladder in
`on_chord`, the repository-independent overlays in `view`, and per-page method families
(`audit_apply`, `audit_model`, `audit_projects`, `search_apply`, `search_known`, `notes_apply`,
`monos_apply` ...). `Message` carried a variant per page and `App` a field per page. Adding a page
meant finding all of them; forgetting one compiled.

The wiring had no common shape on paper, but the hook table (every call the shell made on a page)
shows one: look change, open, profile change, bus event, tab closed, stage change (in front or not,
overlay up), quit, keys, escape, overlay layer, subscription, message handling, view. Pages differ
in which hooks they use and in what they ask of the shell (open settings, show a project, start a
session), not in the hooks.

## Decision

`crate::pages` holds the contract and the only list of pages.

- `trait Host`: `type Msg`, `const COVERS`, `build`, `look`, `page` (the view), `handle` and
  `opened` are required; `profile`, `bus`, `closed`, `stage`, `quit`, `chord`, `escape`, `layer`
  and `listen` default to doing nothing. A page implements it in its own `views/<page>/mod.rs`
  as a thin adapter over the page's existing API.
- Hooks that can do work return `Step<Msg>`: an iced `Task` in the page's own message type plus
  `Vec<Ask>`. `Ask` is what a page requests of the shell because the shell owns the other side:
  `Jump`, `SkillMade`, `SendToAgent`, `Planner`, `StartMono`, `MonoRows`, `Session`, `Sessions`,
  `ShowProject`, `ShowFile`, `Copy`, `Settings`. The shell executes them in `app/asks.rs`. The
  page-owned message variants that used to be intercepted in `dispatch` (`board::Msg::Jump`,
  `calendar::Msg::SendToAgent`, `memory::Msg::OpenSync`, `monos::page::Msg::Start` ...) turn into
  an `Ask` inside the page's `handle`.
- Hooks that only choose a message are pure and return `Option<Msg>` (`chord`, `escape`), so the
  shell stays the one place that runs updates.
- `Roster` is the read-only view of the project list the hooks get (`list`, `selected`,
  `searchable`, `generation`); `Stage { was, now, covered }` is a page's standing after one
  message; `Keys` is a chord with its capture status and whether an overlay is up.
- `registry!` in `pages.rs` is the single list: `Variant field: View`. It generates `pages::Msg`
  (one variant per page, typed), the `Pages` struct (one field per page) and the fan-out methods
  the shell calls (`look`, `opened`, `profile`, `bus`, `stage`, `quit`, `chord`, `escape`,
  `layer`, `listen`, `handle`, `page`, `covers`, `closed`). `App` holds `pages: Pages` and
  `open: Vec<Page>`; its `Message` has one `Page(pages::Msg)` variant instead of ten.
- `Message::Quick` and the settings overlay are not pages (no tab); they stay as named overlays.

Named exceptions the shell keeps, each because one page needs it:

- `Action::Board` / `Action::Calendar` (palette availability and perform) call those two views.
- `search_stamp` reruns a global search when a project's snapshot generation moved while the
  search page is in front; it compares the stamp before and after the message, including the
  case where the page stopped being in front, as the old code did.
- `spread_leases` sets `memory.log_locked` from the sync status.
- `open_mono` calls `monos.select`, `mono_run` calls `monos.run`, and the boot path opens the
  monos catalogue directly.
- `Ask::MonoRows` copies the monos list into the rail after each monos message.

Which pages cover the workspace (`COVERS`: board, calendar, search, audit, secrets) is a property
of the page, kept as it was. Skills, memory, notes, monos and infra do not hide the repository's
overlays or take its keys; this is old behaviour, now one line per page instead of a helper.

`app.rs` becomes the shell's state and routing core (`App`, `Message`, `update`, `reconcile`,
`subscription`: 320 lines). The rest moved by responsibility:

| Module | Responsibility |
| --- | --- |
| `boot` | `Config`, `App::boot`, iced settings, `run` |
| `dispatch` | the message switch; each arm names its handler |
| `actions` | `perform(Action)`: palette, overlays, pages, panes, groups |
| `chords` | key events to chords, the priority ladder of `on_chord` |
| `asks` | executing `Ask`s and the flows between pages and projects |
| `repos` | opening, stopping and guarding project views; messages from them; view settings that fan out to every project |
| `rail` | messages from the project rail; the working list |
| `settings` | messages from the settings overlay |
| `profile` | the window profile, the profile bar, spreading profile and sync state |
| `quit` | dirty files, the quit dialog, orderly exit |
| `refreshers` | merge request, pipeline and diagnostics refreshers and their watches |
| `window` | splitters, saved widths, drag events |
| `bus` | the bus subscription, fan-out of bus events, approvals |
| `strip` | the tab strip: items, reveal, menu, page tabs (existing file, extended) |
| `view` | `App::view`, main pane, status bar |

## Consequences

To add a page:

1. Add the variant to `Page` in `pages.rs` (name; the `tabs::page_glyph` match then fails to
   compile until it gets an icon).
2. Implement `Host` for the view in `views/<page>/mod.rs`; hooks it does not need are left out.
3. Add one line to `registry!` in `pages.rs`. The compiler rejects a `Page` without a line.

The shell does not change. The order in which hooks run over pages is the order of `registry!`
(calendar before board, so a switch between them sends the same two tasks in the same order as
before).

Costs: each page has an adapter of 15 to 60 lines that mostly delegates to its own methods,
because the pages' own tests call those methods and keep them. `Ask` is a closed enum the shell
matches on; a page that needs a new kind of help adds a variant and its arm in `asks.rs`.
`Page::about`, `PageEvents` and the "bus events" placeholder were unreachable once every page had
a view and were deleted. `tabs::page_glyph` and the optional chord in `keymap.rs` are still
per-page matches outside the contract.

Not done: the global reconciliations run after every message are unchanged (`shelve_rail`,
`spread_profile`, `sync_alerts`, `sync_place`, `spread_leases`, the profile check, the tab hover
check, `strip_signature`). They are cheap and read state from several owners, so a dirty flag
would be a second source of truth; the page-specific ones (`secrets.release`, calendar visibility,
board blur) moved into `Host::stage`, which the shell calls once per message for every page.
`App` still has about 55 fields; the four width and profile write gates are the next candidates
for one `Saved { seq, gate }` value.
