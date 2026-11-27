Memory pass fixtures, captured 2026-11-08 from a real run of
`crates/agents/tests/live_memory_pass.rs` (Claude Code, model haiku,
through the gateway).

- `gc-pass-haiku.txt`: the fork's whole answer to `gc::prompt` with an
  empty memory, after one session message stating "we always use ripgrep
  here"; byte for byte. It holds no ids, paths or secrets, so nothing was
  replaced.
