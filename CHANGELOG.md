# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html). While the version is `0.x`,
a minor release can contain breaking changes.

## [Unreleased]

## [0.1.0] - 2026-11-27

First public preview.

### Added

- Repository view: commit graph, diffs with word-level highlights, file explorer, editor with
  tree-sitter highlighting, project-wide search and replace, stashes and worktrees.
- GitHub and GitLab merge requests and a live CI view.
- Claude Code sessions in a terminal or as a transcript, with a prompt queue, interrupt, usage
  limits and a branch per session.
- Profiles for several Claude Code config directories, each with its own projects, sessions, git
  identity and secrets.
- Encrypted secrets vault backed by the OS keyring, with masking in transcripts, pastes and logs.
- Local audit proxy that records agent API traffic and tool calls after redaction.
- Project memory and skills exposed to agents through MCP tools.
- Task board, cycle calendar and Linear integration.
- Native notifications with sounds and a badge on macOS and Linux.
- `mono-sync`, an optional self-hosted sync server with mutual TLS.
- Release builds for Linux (x86_64, ARM64) and macOS (Apple silicon, Intel).

[Unreleased]: https://github.com/igortarasuk/Monochrome/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/igortarasuk/Monochrome/releases/tag/v0.1.0
