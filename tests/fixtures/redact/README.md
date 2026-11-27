# Redaction samples

Generic, hand-written samples shaped like the files an agent may print;
no value here was ever real.

- `dotenv.env`, `netrc`, `config.yml`: typical secret files.
- `key.pem.txt`: a fake key body; the armour reads `ACME TEST KEY` and the
  tests swap it for a private-key label, so scanners see no key here.
- `curl-v.txt`: real `curl -v` stderr (curl 8.22) against a throwaway
  local server, one Bearer and one Basic request; fake credentials.
- `ansible-vault-view-error.txt`: real ansible stderr from an agent
  session (2026-10-25) when no vault password is given; the path was
  replaced. Its `Origin: <path>` line is not a secret.
- `rust-symbols.txt`: real `nm` output (rustc v0 mangling) of the debug
  test binary of `mono-core` (`cargo nextest run -p mono-core --no-run`,
  `target/debug/deps/mono_core-<hash>`), 8 symbols of 70 to 116 chars; no
  secret in it. Command:
  `nm <binary> | awk '{print $3}' | grep -E '^_R' | awk 'length($0)>=40 && length($0)<=120' | awk 'NR%40==1' | head -8`
- `home-path-record.txt`: the gotcha the memory pass wrote in the live
  run of 2026-11-08 (`crates/agents/tests/live_memory_pass.rs`, macOS,
  through the gateway), rebuilt from its quote in that day's handover:
  the run's store stayed on the macOS machine. The user name is replaced
  with `acme`; the absolute home path, the dash-encoded project folder
  and the relative `Users/acme` form are as Claude Code writes them.
