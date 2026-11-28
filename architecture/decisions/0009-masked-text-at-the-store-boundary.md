# 9. Masked text at the store boundary

## Context

Secrets are never stored in clear: redaction rules (built-ins, the gitleaks catalogue, the
engineer's rules and vault values) mask text before it is persisted, and a rule or vault value
added later masks what is stored again. Masking was opt-in per store function. Notes and
infrastructure called `redact_text` inside the store, memory had its own `remask`, and the other
free-text columns were written as given, some masked by their callers and some by nobody:
`event.body` (masked by the transcript recorder), `secret_audit.argv` (masked word by word, so a
secret that follows its flag was stored), task titles and purposes, session titles, review
comments, skills and proposals, Mono souls and prompts, and every note, skill and memory record
imported from another device. From a store function nobody could tell whether the text was masked.
`remask_all` covered notes and memory only, so a vault value added later stayed in old events and
audit rows.

## Decision

`mono_core::redact::Redacted` is text that went through the rules. Only the redactor builds one,
and every way in names the surface the text is masked for (see "Two surfaces" below):
`Redacted::archive` and `Redacted::precise` (built-in rules), `Rules::mask(text, surface)` (the
engineer's rules and vault values), `Redacted::json(text, keys, surface)` for a JSON document and
`Redacted::argv` for a command line kept as a JSON list of words (an audit archive), plus
`flatten` and `under` (line breaks, home directory), which cannot unmask. One
named exception, `Redacted::from_archive`, wraps a line read back from the recorded transcript,
which only ever holds masked text. It implements `ToSql`, so a bound parameter of that type is the
only masked-text signal the store needs. The existing `redact::Masked` is unrelated: it hides a
secret from `Debug` in the UI's input fields and proves nothing about masking.

A writer binds a declared column in one of two ways, and nothing else:

- Its own parameter is the text (`events::NewEvent.body`, `notes::NewNote`, `notes::edit`,
  `notes::append`, `tasks::set_purpose`, `review_comments::edit`, `mono_runs::fail`,
  `memory::apply_pass`, `shares::InRecord.text`, `shares::import_note`) or the request struct exists
  only for the write: the parameter is a `Redacted`, and the compiler refuses a plain string.
  Callers mask once; a caller that holds the engineer's rules and vault values passes
  `rules.mask(..)`.
- The domain struct is also the row read back (`Task`, `Skill`, `InfraNode`, `Mono`, `Secret`,
  `SecretAudit`, `Session` origin, `mono_runs::Run`, `memory::Draft`, `planning::Entry`, review
  comments). Its fields stay `String`, because hundreds of call sites build and display them, and
  the store's binder wraps each declared field in `Redacted::archive` or `Redacted::precise`, as
  the registry declares. This path is not enforced by the compiler; a test is.

`store::remask` holds the registry of declared columns: table, columns, whether a column is plain
text, a JSON document (only the values under named keys are text, so ids and hashes beside them
survive) or an argv list, the surface its writers mask it for, and the full-text index to rebuild.
`remask::all` masks each column again with that surface, so a later re-mask cannot do what the
writer avoided. `remask::all` walks it with
`rowid` batches of 128 rows, one transaction per batch, so memory stays bounded by a batch and
other writers wait for a batch, not a table. It keeps what `remask_all` did for all tables: it turns
`secure_delete` on and restores the connection's setting, rebuilds `note_fts` and `memory_fts` after
a change so old tokens go, and truncates the WAL when anything changed. It returns `Remasked`, rows
changed per table, which the UI formats.

Tests are the anti-regression check:

- `every_text_column_is_masked_or_named_as_not_free_text` lists every `TEXT` column of the migrated
  schema and requires it to be in the registry, in `NOT_FREE_TEXT` with a word saying why (`key`,
  `enum`, `path`, `time`, `hash`, `label`, `launch`, `cipher`, `vault`, `config`), or in the frozen
  `NOT_YET` list, whose size is asserted and may only shrink. It also rejects a column named twice
  or one the schema lacks.
- `every_registered_column_is_written_masked_by_the_function_that_writes_it` has one probe per
  registered column that calls the real writers with a fake secret and reads the row back raw. It
  covers the binder path that the compiler does not.
- `masking_twice_is_masking_once` checks that masking is idempotent over the built-in rules on both
  surfaces, so a caller that already masked and a binder that masks again agree.
- `every_registered_column_declares_the_surface_its_readers_need` holds the precise columns to the
  `PRECISE` list, where each names the reader that needs its text whole, and refuses an argv list
  or a wire surface outside the archive.
- `a_precise_column_keeps_hashes_ids_and_names_and_masks_secrets_written_or_added_later` writes a
  64-hex transaction hash, a 40-hex sha, a uuid, a checksummed `0x` address, a pod name and a long
  snake_case identifier beside a fake provider key, a `TOKEN=` value and a vault value through every
  precise column's writer: the identifiers come back whole, the key and the value do not, and a
  re-mask with the vault value added removes the value and keeps the identifiers.
  `an_archive_column_still_masks_what_only_looks_like_a_secret` checks the other side.

Classification: titles, soul and prompts are free text; names that are unique keys or file stems
(`repo.name`, `skill.name`, `mono.name`, `infra_node.name`), branch names and paths are labels;
argv is free text; hashes, ids, times and enums are not text. `infra_tool.target` and `args` start
a process and cannot be masked without breaking it (`launch`); their secrets travel as vault names.

## Two surfaces

Round 4 masked every column with the built-in set used for transcripts, heuristics included. A
review found that this changed what the product does: a queued Mono prompt is the child session's
first message, so "investigate tx 0x<64 hex>" reached the agent as `****`; a Linear title with a
hash never compared equal with the masked stored title, so every pull counted it as updated and
restamped it (nothing pushes a stored title back to Linear, so Linear was not changed); a task's
branch name keeps only `[a-z0-9]` words, so two tasks that differed by a hash got the same branch
and the second `create_branch_for_task` failed with `BranchOwned`; "revert <sha>" in a review
comment arrived as "revert ****". The heuristics are right where a wrong mask costs nothing and
wrong where the text is acted on. So masking has two named surfaces, which are values of the
existing `redact::Surface` that `Ctx` already carried (`Wire`, `Archive`), not a second mechanism:

- `Surface::Archive` (`Ctx::archive()`): every built-in rule, heuristics included. For the
  transcript and event bodies, logs, the secret audit, notes and memory.
- `Surface::Precise` (`Ctx::precise()`): only what is certainly a secret: vault values and the
  engineer's rules where the caller holds them, and the built-in rules that match a credential
  format. For text the product executes, compares with outside data, turns into names, or shows
  back as the engineer's own words. The test of a column: would a wrong `****` change what the
  product does or what the engineer said? Then it is precise.

Rule by rule (built-in ids; "both" means the rule runs on both surfaces):

| Rule | Surface | Why |
|---|---|---|
| `vault`, memory of strong and vault matches | both | the value is known |
| engineer's `pattern`, `secret`, literal rules | both | the engineer named it |
| engineer's `entropy` rule | archive | the same guess as `long-word`; it masks hashes |
| `pk-block`, `aws-key`, `github`, `slack`, `api-key` (`sk-`), `jwt`, `teleport-id`, `telegram`, `netrc` | both | a fixed prefix, block or file layout |
| `url-userinfo` | both, precise: only `user:pass@` | a bare `git@host` user is not a secret |
| `auth-header` | both, precise reads values as the wire does | `Bearer $TOKEN` in a prompt is code |
| `pass-arg` (`--password x`, `sshpass -p`, `mysql -p`) | both | the flag names the secret |
| `assign` | both for keys that name a secret (`password`, `token`, `api_key` ...), read as on the wire; archive only for any key with a random-looking value; precise keeps a `0x` + 40 hex address | `token: 0x…` names an ERC-20 token, `id=<random>` is a guess |
| `long-word` | prefix words (`sk-`, `ghp_`, `eyJ`, `AKIA` ... of 16+) both; any 24+ word with a mixed 8+ part archive | the generic part is what masks hashes, uuids and pod names |
| `password-like` | archive | any long word of three character classes, a checksummed address too |
| `gitlab` (`gl…-` + 20) | archive | matches `global-config-…`; the gitleaks `glpat-`, `gldt-`, `glrt-` ... entries cover the tokens |
| `file-values` | both | only for a sensitive file's path, which no store write has |
| `allow-*` | both | they keep text whole |
| gitleaks entries without the keyword lead-in (`ghp_`, `glpat-`, `sk_live_`, `AIza`, `xoxb-`, private keys ...) | both | a credential format |
| gitleaks entries `keyword … = <value>` whose value starts with literal text (`key-`, `NRAK-`, `dnkey-`, `pk.`, `00`, `su`) | both | keyword, operator and prefix together |
| gitleaks entries `keyword … = <bare class>` (`generic-api-key`, `heroku-api-key` on a uuid, `discord-api-token` on 64 hex, `lob-api-key`, `sonar-api-token`; 83 of the 221 patterns, against 120 format entries and 18 prefixed keyword entries) | archive | "heroku app: <uuid>" fills them |
| any gitleaks match that is exactly 40 or 64 hex digits | archive | `sourcegraph-access-token` also accepts a bare 40-hex sha |

The gitleaks split is computed from each pattern when the catalogue loads (`gitleaks::anchored`),
so an updated catalogue sorts itself; `a_catalogue_entry_is_precise_only_when_its_secret_has_a_shape_of_its_own`
pins examples of each side.

Column by column (the reader decides):

| Column | Surface | Reader |
|---|---|---|
| `task.title` | precise | branch names (`branch_name::for_task`), agent context, Linear pull compare |
| `task.purpose` | precise | agent context |
| `session.title` | precise | shown and edited as the engineer's words |
| `review_comment.body` | precise | sent to the agent |
| `mono_run.prompt`, `mono_schedule.prompt` | precise | the child session's first message |
| `mono_run.error` | precise | shown to the engineer; names ids |
| `mono.soul` | precise | edited and saved again; also masked at the point of use, as before |
| `skill.body`, `skill_review.proposal` (`body`) | precise | edited, accepted and saved again; also masked at the point of use, as before |
| `planning_time_entries.note`, `secret.note` | precise | the engineer's words |
| `infra_node.location`, `access`, `check_cmd`, `logs`, `notes` | precise | agent context and `infra_get`; `check_cmd` is not run but is a command the engineer wrote |
| `event.body` | archive | the transcript |
| `secret_audit.argv`, `reason` | archive | the audit |
| `memory.text`, `memory_evidence.excerpt`, `memory_gc.removed` | archive | unchanged from before round 4 |
| `note.title`, `body`, `kind` | archive | unchanged from before round 4 |

The soul and skill bodies were already masked with the archive rules at the point of use
(`context::mono`, `skills::materialise`, `skills::plugin`) before round 4; that stays, because it
is not a regression and a change would need its own review; storing them precisely keeps the
engineer's text from being destroyed when it is edited and saved. Agent context now masks titles,
purposes, branch names, paths and review comment bodies precisely at the point of use too
(`context::one_line`), so the text the store keeps whole reaches the agent whole.

The Linear pull compares like with like: `tasks::as_stored` masks the task built from the remote
issue exactly as `tasks::insert` and `update` will, so a title with a hash compares equal and one
with a real credential, stored masked, also compares equal on the next pull. A title stored
over-masked by a development build is corrected from Linear on the first pull.

`mono_core::logging`: log lines (the log file, helper stderr) are an archive and keep every rule;
the one-line error a failed binary prints for its caller is operational output and is masked
precisely, so "no such session <uuid>" reaches the agent that ran the helper.

Text written between round 4 and this change by a development build may be over-masked. Masked
text cannot be unmasked and no release shipped with round 4, so there is no migration.

## Consequences

A new store function that persists free text takes a `Redacted` or goes through a binder, and a new
text column does not compile into a green test until it is declared. No text is masked twice on
purpose: callers whose only reason to mask was the store dropped it (memory tools); some callers
still mask for display or for the audit archive (the broker's per-word argv) and the store's
masking of the same text is a no-op by idempotence.

Frozen, not yet masked: the review comment copies of diff text (`hunk`, `anchor`,
`anchor_before`, `anchor_after`), which are compared with the live diff and need the same masking
on that side, and `share.body`, the sync envelope, whose text is masked before it is built and
whose rest is key material. The binder path for shared structs remains a convention backed by a
test, not by the compiler; making `Task` and the others carry `Redacted` fields would turn it into
a compile error and is a larger change to the UI.

`Settings::write` refuses `audit.rules`. The rule list changes only through `edit_rules` and
`edit_rules_marked`, which hold the lock around the read and the write; the unlocked writer is
private to `mono_core::settings`, so no other crate can reach it.
