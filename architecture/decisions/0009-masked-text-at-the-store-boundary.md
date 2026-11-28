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

`mono_core::redact::Redacted` is text that went through the rules. Only the redactor builds one:
`Redacted::new` (built-in rules), `Rules::mask` (the engineer's rules and vault values),
`Redacted::json` and `Redacted::argv` for a JSON document and for a command line kept as a JSON
list of words, plus `flatten` and `under` (line breaks, home directory), which cannot unmask. One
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
  the store's binder wraps each declared field in `Redacted::new`. This path is not enforced by
  the compiler; a test is.

`store::remask` holds the registry of declared columns: table, columns, whether a column is plain
text, a JSON document (only the values under named keys are text, so ids and hashes beside them
survive) or an argv list, and the full-text index to rebuild. `remask::all` walks it with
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
- `masking_twice_is_masking_once` checks that masking is idempotent over the built-in rules, so a
  caller that already masked and a binder that masks again agree.

Classification: titles, soul and prompts are free text; names that are unique keys or file stems
(`repo.name`, `skill.name`, `mono.name`, `infra_node.name`), branch names and paths are labels;
argv is free text; hashes, ids, times and enums are not text. `infra_tool.target` and `args` start
a process and cannot be masked without breaking it (`launch`); their secrets travel as vault names.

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
