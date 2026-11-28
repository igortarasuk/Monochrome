# 6. mono-sync does not depend on mono-agents

## Context

`mono-sync` (the sync client library, the daemon and the self-hosted server, one binary) linked the
whole agents crate (pty harness, rmcp, keyring, proxy, ureq) for six narrow uses:

| Use | What it needs |
| --- | --- |
| `harness::transcript::transcript_path` | a path under the data folder |
| `shadow::identity`, `shadow::key` | git reads (origin url, root commit) and a hash |
| `memory::gc::gone` | JSON decoding of a column of the core store's memory pass |
| `harness::delta::backfill` | core store tables (`event`, `event_tail`, `session`) and the transcript file |
| `audit::AuditStore` in `share`, `share::team`, `teams` | appending one row per share, retract and team binding |

None of the first four knows anything about the harness. The audit use looked like the hard one: the
audit database is owned by mono-agents (one writer thread, its own file, a migration ladder, payload
links, remask, cache and sources). But no audit row is written in the daemon or server process:
the functions that take an audit handle (`share::share`, `retract`, `publish`, `publish_team`,
`set_skill_shared`, `teams::bind`) are library calls made by the GUI, which passes its own
`AuditStore`; the binary never opens `audit.db`, and its own call paths pass no handle.

## Decision

Each concept moves to the lowest crate that owns it; the old homes are deleted, with no re-export:

- `mono_core::store::sessions::{TRANSCRIPTS, transcript_path}`, next to the `session` table that
  stores the path.
- `mono_core::identity::{normal_url, key}` (pure) and `mono_git::identity::of` (reads git).
- `mono_core::store::memory::{Gone, Pass::gone}`, next to the `memory_gc` row it decodes.
- `mono_core::store::events::lines`: how a transcript line becomes an event (`shape`, `Causes`,
  `log_line`, `backfill`, the kind constants). The live writer thread (`harness::delta::EventLog`)
  stays in mono-agents and calls `log_line`.
- Audit: dependency inversion. `mono_core::audit::Trail` has one method, `engineer(subject,
  outcome)`; `AuditStore` implements it by appending the same row as before (`Kind::Audit`, actor
  `engineer`). mono-sync takes `Option<&dyn Trail>`. Moving the audit store into mono-core (option b)
  would drag its writer thread, payload links, remask and cache code down for a caller that only
  appends; queueing rows for the GUI (option c) would add a format and a reader for rows the GUI
  already writes itself.

The GUI and the daemon both back-fill events. That is not plain double work: the GUI's back-fill
covers users without sync; the daemon's runs before its first push, so a daemon started without a
fresh GUI boot (manual `mono-sync client`, or one started by the settings page) pushes complete
logs. Both now call the one core function; `events::append` keeps a line logged once.

## Consequences

`mono-sync` builds and tests without mono-agents (58 crates fewer in its normal dependency tree,
none of them pty, MCP, keyring or ureq). Its tests use a recording `Trail` and index vectors with the
core store functions directly. The `sync -> agents` edge is gone from `FROZEN_EDGES`.

A new audit row from below mono-agents is a new method on `Trail`, not a new dependency.

## mono-ui -> mono-sync (task 20, not implemented)

The GUI uses the client half of mono-sync: `cert` (inspect, import), `client` (`Endpoint`,
`Identity`, `ClientError`), `cli::join`, `control`, `daemon` (`ensure_running`, `load`, `save`),
`local`, `queue`, `tenant`, `share`, `proto` and three types of the server `store` (`Member`,
`MemberDevice`, `Target`, re-exported by `proto`); its tests also generate a CA with `pki::Ca`.

The client needs the heavy crates itself: hyper, rustls and tokio-rustls to talk to the server,
rcgen for the device certificate request at join (`pki::device_request`), x509-parser to inspect
certificates (`cert`), ssh-key, chacha20poly1305 and hkdf for log keys (`keys`, `logkey`). hyper's
server feature is unified with the agents proxy. A `server` cargo feature would therefore remove no
crate from `cargo tree -p mono-ui`, and it is not a pure Cargo change: `client` imports
`server::provider`, `proto` re-exports `store` types, and `cli` mixes `join` with `serve`.

Proposed split, if the server code should leave the GUI build: a client library (proto with the
member types moved in, client with the TLS provider, control, daemon, queue, local, tenant, keys,
logkey, logsync, share, teams, cert, the client half of pki) and a server crate or feature (server
and admin, store and members, allow, CA issuance and request checks, the `serve`, `invite`, `team`,
`revoke`, `devices`, `ca`, `allow` subcommands and the binary). The gain is compiled code and
coupling, not dependencies.
