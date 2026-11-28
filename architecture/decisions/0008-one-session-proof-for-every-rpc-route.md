# 8. One session proof for every rpc route that names a session

## Context

The secret routes accepted a `session` claim only with that session's token (an HMAC of the session
id under a per-process key, given to the agent as `MONOCHROME_SESSION_TOKEN`), checked in
`secret_caller`. Every other route that takes `session` (memory, notes, reports, skills, Mono
sessions, infra tools, Linear) read it from the params as claimed: any same-user process on the
socket could write notes as another session, start sessions from another Mono or read another
run's result. `task.stage` notes and `infra.upsert` were stamped `Author::Engineer` even when an
agent made them.

## Decision

The dispatcher verifies the claim once for every request, before the route runs:
`rpc::server::caller::verify` takes `session` and `token` out of the params and returns a
`Caller`. A route takes a session when its parameter table in `proto::METHODS` lists `session`; for
such a route `token` is accepted too, and nowhere else.

- No claim: a `Caller` without a session, the engineer's CLI helpers (`monochrome task`, `infra`,
  `git`, `quick`, an `mcp` started without a session). Each route answers as it did before.
- A claim with the right token: a `Caller` with that session.
- A claim with a missing, foreign or malformed token: `refused: the session is not proven ...`,
  the same text whether the session exists or not, and the route does not run. The token is
  compared by `hmac::verify_slice` (constant time), held in `Zeroizing` and never logged.

`Caller` has a private field and only `verify` builds it (tests add `Caller::ENGINEER` and
`caller::proven` under `cfg(test)`). Handlers take a `Caller`, and the params they get no longer
hold `session` or `token`; `field` refuses both names. A new route can only learn the session from
its `Caller`. The test `every_route_that_takes_a_session_is_in_the_proof_table` fails when a route
gains `session` without an entry in the proof table, and the table test runs every entry with a
missing token, another session's token, a token for another id and garbage (refused, nothing
written, nothing asked, nothing on the bus), the right token, and no session.

`task.stage` and `infra.upsert` take an optional session now. With a proven session the provenance
is `Author::Agent { harness, model }` from the session row and `session: Some(id)`; without one it
stays `Author::Engineer`. Nothing reads `Provenance::author` to grant anything: the stage rules
read only the note text, and the infra node stores it. Memory records written over rpc are
`notes::Source::Agent` with or without a session, so the memory clean-up's protection of
`Source::Engineer` records is unaffected.

The `monochrome mcp` shim adds its own `session` and token, and drops any the model sent, in one
place (`McpServer::as_session`, called by every forward) for exactly the methods that take a session.

## Consequences

The token raises the bar; it is not isolation. A same-user process can read another process's
environment on some platforms (`/proc/<pid>/environ` on Linux, `ps eww` on macOS for the user's own
processes), and with it the token. Tokens are per GUI process: a second GUI instance mints other
tokens, and sessions started by one are not proven to the other's socket.

Helpers and the GUI ship in one binary and the helper is started by path from the running GUI
(`current_exe` in the MCP config, `MONOCHROME_SOCKET` or `$XDG_RUNTIME_DIR/monochrome.sock` for the
socket), so there is no old-helper/new-server mix to support. A binary replaced on disk while an
older GUI runs could start a newer helper against the older server: it would send `token` on routes
the older server does not know it for, and those calls are refused as unknown parameters.
