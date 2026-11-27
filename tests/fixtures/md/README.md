# Monochrome

A workbench for a software engineer who works with agents across many
repositories. Native Rust, GPU rendered through iced, no webview, no
animation.

It owns the state the engineer and the agents both need: repositories as
explicit state machines, a task tree that spans repos and mirrors Linear,
an infrastructure registry with provenance, a secret broker, an audit
archive with a policy sandbox around every session, and skills that know
when they are stale. The UI renders that state; an MCP server hands the
same state to any agent.

```
scripts/check.sh quick
cargo run -p monochrome
```

Working documents, plans and rules live outside the repository history.
