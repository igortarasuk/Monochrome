# 1. Architecture rules are checked by tests

## Context

The crate graph and the "git only through mono-git" rule were kept by convention and by a ban list
in `deny.toml`. A review found raw git argv in the UI crate, SQL outside the store modules, and two
crate edges (`ui -> sync`, `sync -> agents`) that nobody had decided on.

## Decision

Rules that can be stated as "this text or this edge must not appear here" are tests in the
workspace, run by the normal test command. Existing violations that are not fixed yet are listed in
the test as frozen debt with a pointer to TASKS.md: the list may shrink, and the test fails when a
listed entry no longer occurs, so the list cannot rot.

## Consequences

A new crate edge or a new kind of cross-layer access is a visible diff to the rule file and needs a
decision record. Rules that need type information stay with clippy and the type system.
