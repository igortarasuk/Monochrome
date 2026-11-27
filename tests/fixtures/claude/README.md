# Claude Code captures

The CLI updates itself, so every entry names the Claude Code version
that produced it; "unknown" where it was not recorded.

- `help.txt`: `claude --help`, Claude Code 2.1.309.
- `session.jsonl`: one `stream-json` session, ids replaced. Claude Code
  2.1.300 by its init line's `claude_code_version`; capture date
  unknown, added 2026-10-19.
- `init-commands.jsonl`: the `init` line of a session started in a
  checkout with a project command, plugins and skills, Claude Code
  2.1.309, captured 2026-10-26. Paths, ids and the names that came from
  the capturing user's own plugins and skills are replaced; the list's
  shape is the capture's: project commands, `plugin:name` ones and the
  harness's own (`model`, `clear`, `compact`) in one array.
- `image-message.jsonl`: an image pasted into a session, captured
  2026-10-26. The first line is the user message Monochrome writes (a
  16x16 PNG as a base64 block before the text); the rest is what Claude
  Code 2.1.309 printed for it: it saves the image under its session
  folder, reads it with the `Read` tool and answers "Red and white."
  Paths and ids are replaced and the thinking block is emptied.
- `control.jsonl`: what Claude Code 2.1.309 printed for the stream-json
  control requests in `control-requests.jsonl`, written to
  `claude -p --input-format stream-json --output-format stream-json
  --verbose --strict-mcp-config --mcp-config '{"mcpServers":{}}'` before
  any user message (so no model request was made), captured 2026-10-25
  over four runs. `control-requests.jsonl` is the driver's own input,
  written for that 2.1.309 capture. UUIDs are replaced with `id_000n`. The `get_settings`
  answers (`g0`, `g2`) are cut to `applied` and the `flagSettings` source:
  `effective` and the `userSettings` source held the capturing user's own
  settings. They show `apply_flag_settings {"effortLevel": ...}` changing
  the applied effort mid-session (`medium` before, `low` after).
- `permission-*.jsonl`: permission asks and modes, Claude Code 2.1.312,
  captured 2026-10-28 in a scratch `git init` project with one file,
  model `haiku`. Each `X.jsonl` is what the CLI printed; `X-stdin.jsonl`
  is what the capturing driver wrote to its stdin (user message, control
  requests, answers). Common argv: `-p --output-format stream-json
  --input-format stream-json --verbose --strict-mcp-config --mcp-config
  {"mcpServers":{}} --model=haiku`; the prompt of the ask runs is "Run
  `touch marker.txt` via the Bash tool, then reply with one word: done."
  - `permission-bypass-refused`: `--permission-mode=default`, only a
    `set_permission_mode bypassPermissions` request, no user message (no
    model request). The CLI refuses it with `error_code`
    `bypass_not_launched`.
  - `permission-denied`: `--permission-mode=default --max-turns 2`, no
    prompt tool. The CLI denies the call itself (`system/permission_denied`,
    an `is_error` tool result, `permission_decision.source: "config"`).
  - `permission-ask`: as `permission-denied` plus `--permission-prompt-tool
    stdio`. The CLI sends `control_request` `can_use_tool`; the driver
    answers `allow` with `updatedInput` echoing the input, and the call
    runs.
  - `permission-ask-deny`: as `permission-ask`, answered `deny` with
    `"Denied by the wrapper."`; the call does not run.
  - `permission-bypass-launch`: `--setting-sources project,local
    --permission-mode=bypassPermissions --max-turns 1`, then requests to
    `default` and back to `bypassPermissions` (both accepted), then the
    prompt "Reply with one word: ok."
  - `permission-auto-launch`: captured 2026-10-29, Claude Code 2.1.312,
    in an empty directory with stdin closed and the capturing user's own
    settings. Argv: `--model=haiku -p "Reply with the single word ok"
    --output-format stream-json --verbose --permission-mode=auto`. The
    CLI accepts `auto` and its init line reports `permissionMode: "auto"`.
    No stdin file. Besides the redactions below, its init line holds one
    `example` MCP server and one `mcp__example__tool` in place of the
    user's servers and their tools, and three extra working dirs
    `/home/acme/work/one` to `three`.
  Redactions: the project path is `/home/acme/project`, other home paths
  `/home/acme`, the config dir `/home/acme/.claude`, extra working dirs
  `/home/acme/work/one` and `/home/acme/work/two`, the messaging socket
  `/run/user/1000/cc-socks/0001.sock`. UUIDs are `id_000n` and
  `toolu_`/`msg_`/`req_` ids `<prefix>_000n`, one map per fixture shared
  by its stdout and stdin files, so a `request_id` matches across them.
  Thinking signatures are emptied; on the init line the capturing user's
  skills, plugins and agents are collapsed to `example-skill`,
  `example:skill` and one `example` plugin. Untouched lines are the CLI's
  bytes. Tool ids used as `wire_tool_inputs` keys are mapped too. The four
  `cc-plugin-*` plugins with `path: "builtin"` are kept: they ship with
  the CLI (same entries in the 2.1.309 `init-commands.jsonl` capture).
- `ask-user-question.jsonl`: an `AskUserQuestion` ask, Claude Code 2.1.319
  (init `claude_code_version`), captured 2026-11-08 by the owner in an
  empty `git init` directory, model `haiku`, `--permission-mode=default
  --permission-prompt-tool stdio`; stdin was one user message asking the
  model to use the tool, no answer written (stopped at the ask). Four lines:
  init (the user's slash commands, skills, plugins and agents emptied; path
  `/home/acme/project`), the assistant `tool_use`, the `control_request`
  `can_use_tool` and a `rate_limit_event`. Ids mapped as above.
- `ask-user-question-answered.jsonl`: the same ask answered, Claude Code 2.1.319,
  captured 2026-11-08 by the owner (driver wrote `control_response` `allow`
  with `updatedInput` = the request's input plus `answers: {<question text>:
  "Red"}`). Eight lines: init (user's commands, skills, plugins, agents
  emptied; path `/home/acme/project`), `commands_changed` (commands emptied),
  the assistant `tool_use`, the `control_request`, a `rate_limit_event`, the
  `user` `tool_result` ("Your questions have been answered: ..."), the
  assistant's "Red" and the `result` (with `model_usage_since_last_result`).
  Ids mapped as above. The multiSelect shape is NOT captured.
- `subagents*.jsonl`: subagent streams, Claude Code 2.1.312, captured
  2026-10-28 with the same driver and scratch project as `permission-*`
  (`X-stdin.jsonl` is what the driver wrote). Argv: `-p --output-format
  stream-json --input-format stream-json --verbose --thinking-display
  summarized --permission-prompt-tool stdio --include-partial-messages
  --strict-mcp-config --mcp-config {"mcpServers":{}} --model=<model>
  --permission-mode=default --max-turns 4`. Prompt: "Launch two
  subagents in parallel with the Task tool, in one message: one runs
  `echo a1` then `echo a2` via Bash, the other runs `echo b1` via Bash;
  each reports its outputs. Keep everything minimal, then reply with the
  outputs."; the background run adds "Tell each subagent to think
  carefully about which command to run before each tool call."
  - `subagents`: model `haiku`, foreground children (the `Agent` tool,
    `run_in_background: false`); one `result`, cost 0.01265 USD.
  - `subagents-background`: model `sonnet`, which backgrounded both
    children on its own. The CLI runs three main-thread turns in one
    process: the first ends while the children run, then one follow-up
    turn per finished child (`origin.runId` = that task's `run_id`).
    Three `result` lines, `result_index` 0, 1, 2, `total_cost_usd`
    cumulative (0.28473 USD at the third). The driver closed stdin after
    the first `result`; the CLI went on until the follow-up turns were
    done and exited 0. Sonnet's prose was translated to English.
  Children's lines carry `parent_tool_use_id` (the `Agent` tool_use id),
  `agent_id`, `subagent_type` and `task_description`; children print no
  `stream_event` partials and no `result`. Redactions as for
  `permission-*`, plus `task_id`/`agent_id` as `task_000n` and `run_id`
  as `run_000n`, also inside strings (`output_file`, "agentId: ..."
  text); `output_file` keeps the `/tmp/claude-1000/` prefix with the
  project slug replaced by `-home-acme-project`.
- `two-turns.jsonl`: two engineer messages in one process, Claude Code
  2.1.314, captured 2026-10-30 in an empty directory with the capturing
  user's own settings. Argv: `--model=haiku --output-format stream-json
  --input-format stream-json --verbose --permission-mode=auto -p`. The
  driver wrote the user line "Reply with the single word one", then,
  after the first `result`, "Reply with the single word two", then
  closed stdin; no stdin file. Each turn prints its own `system/init`
  (same `session_id`); `total_cost_usd` is cumulative for the process,
  `model_usage_since_last_result` holds the turn's own cost,
  `duration_ms` and `num_turns` are per turn, `duration_api_ms`
  cumulative. Redactions as for `permission-auto-launch`; the second
  init's MCP list, which had grown by the account's connectors, keeps
  one fake entry per source and status: `example` (user) and
  `claude.ai Example`, `claude.ai Example Two` (claudeai).
- `memory-fix.jsonl`: a failing command fixed by two edits, Claude Code
  2.1.314, model `haiku`, captured 2026-11-01 in a scratch `git init`
  project (`calc.py` returning `a - b`, `fmt.py` returning `"n=" + n`,
  `check.py` asserting both). Argv: `-p <prompt> --output-format
  stream-json --verbose --model=haiku --setting-sources project,local
  --permission-mode=bypassPermissions --strict-mcp-config --mcp-config
  {"mcpServers":{}} --max-turns 12`, stdin closed. Prompt: run `python3
  check.py` exactly as written (it fails), fix `calc.py` and `fmt.py`
  with the Edit tool, run it again until it prints ok, and end with a
  line starting `Decision:`. The memory reducer's gotcha, co-change and
  decision rules are tested on it. Redactions as for `permission-*`
  (project `/home/acme/project`, home `/home/acme`, ids numbered,
  socket path, thinking signature emptied, init skills and slash
  commands collapsed to `example-skill`); every line is re-encoded as
  compact JSON by the redaction script, so no line is the CLI's bytes.
- `auth-status-signed-in.json`, `auth-status-signed-out.json`: `claude
  auth status --json`, Claude Code 2.1.319, captured 2026-11-09. Signed in:
  `CLAUDE_CONFIG_DIR` unset, exit 0. Signed out: `CLAUDE_CONFIG_DIR` set to
  an absolute directory with no login under its Keychain key, exit 1.
  Redactions: home `/Users/acme`, `email` `engineer@example.com`, `orgId`
  zeroed, `orgName` from the redacted email; re-encoded with two-space
  indent.
- `on-disk/session.jsonl` (a subfolder: not a stream-json capture, so outside SESSIONS): the on-disk session file Claude Code 2.1.312
  keeps under `<config>/projects/<encoded cwd>/<session>.jsonl`, taken
  2026-11-14 from a finished scratch session of the capturing user (28
  lines: queue operations, a user prompt, attachments, the api-request
  records, one assistant reply, cost state). Scrubbed by a script that
  keeps every key and every line's shape and replaces values: uuids by
  `00000000-0000-4000-8000-0000000000NN` (same id, same replacement, so
  `parentUuid` links hold), `msg_`/`req_` ids by `msg_0001`/`req_0001`,
  timestamps by a sequence from `2026-01-01T00:00:01.000Z`, `cwd` by
  `/home/acme/project`, `gitBranch` by `main`, hex digests by zeros,
  keys that were paths by `keyN`, and every other string (text, prompts,
  rendered context, e-mail, organisation and account) by `text`, except
  short enum words (`type`, `role`, `model`, `version` and the like).
