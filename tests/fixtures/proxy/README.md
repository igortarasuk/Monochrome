Egress proxy fixtures, captured 2026-10-23 from Claude Code 2.1.309.

One `claude -p` run (one Bash call, one Read call, then text) behind a
throwaway logging forwarder; the forwarder is deleted.

- `messages-first.json`, `messages-tools.json`: the two `POST
  /v1/messages?beta=true` bodies, byte for byte as sent, compact JSON.
- `sse-tools.bin`, `sse-text.bin`: the two streamed responses after
  gzip decoding (the upstream answered `content-encoding: gzip`).
- `headers.txt`: request and response header names only, no values.
- `../hooks/post_bash.json`: the PostToolUse input for the Bash call.

Real values were replaced before saving (the `device_id` by a
synthetic 64-hex digest of the real shape, 2026-10-25): ids by zero UUIDs and
`acme-…`/`…Acme…` placeholders, paths by `/srv/acme/widget` and
`/home/dev`, the e-mail by `dev (at) example.com`, `@` by `(at)`; the
user's CLAUDE.md reminder by a two-line placeholder. The split Read
path in `sse-tools.bin` was rejoined, replaced and re-split.
