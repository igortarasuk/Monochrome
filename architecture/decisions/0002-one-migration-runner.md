# 2. One migration runner for every SQLite database

## Context

Four databases had four ways to reach their schema. The core store climbed a `user_version` ladder
in `BEGIN IMMEDIATE` steps and refused a newer file; the audit store had its own ladder with no
refusal; the sync server database, its tenant logs and the sync queue ran `CREATE ... IF NOT EXISTS`
plus a hand-written column check on every open, with no version and no transaction.

## Decision

`mono_core::store::migration::Ladder` is the only way a database reaches its schema: a name, the
version its first step stamps, and the ordered steps (SQL text, or a function for a step SQL cannot
express). `apply` reads `user_version`, refuses a newer file or one below the base by name, and runs
each missing step with its version stamp in one immediate transaction, re-reading the version inside
it so concurrent openers in other processes skip what another one did.

Databases that existed without a version adopt one with a first step that is their old idempotent
schema, so a field file at version 0 runs it as a no-op and is stamped 1. Opening a connection
(file mode, journal mode, foreign keys, busy timeout) stays with each store.

## Consequences

A schema change is a new step appended to the database's ladder, never an edit of an old one. Every
database now refuses a file written by a newer build. The sync stores take a write lock once, on the
first open after the upgrade; later opens read one pragma.
