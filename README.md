# Monochrome

A native desktop workspace for running [Claude Code](https://claude.com/claude-code) agents next to
your repositories: git history and diffs, terminals, agent sessions, tasks, secrets and an audit trail
in one window. Written in Rust with [iced](https://iced.rs).

> **Status: preview (0.x).** Monochrome is used daily by its author but has not had a stable release.
> Settings, the database layout and the sync protocol can change between minor versions.

![Monochrome](docs/assets/session.png)

Documentation and screenshots: **https://igortarasuk.github.io/Monochrome/**

## Features

- **Repositories**: commit graph, staged and unstaged diffs with word-level highlights, file explorer,
  a built-in editor with tree-sitter highlighting, search and replace across a project, stashes,
  worktrees, and GitHub / GitLab merge request and CI status.
- **Agent sessions**: start and follow Claude Code sessions in a real terminal (alacritty) or as a
  readable transcript. Queue prompts, interrupt a turn, answer questions, and see usage limits.
  Every session works on its own branch.
- **Profiles**: several Claude Code config directories (for example, work and personal) side by side.
  Each profile keeps its own projects, sessions, git identity and secrets.
- **Secrets vault**: an encrypted vault backed by the OS keyring. Agents get secrets as environment
  variables or headers through a helper. Secret values are masked in transcripts, pastes and the audit log.
- **Audit**: a local proxy records what agents send to the API and which tools they run, with
  redaction applied before anything is stored.
- **Memory and skills**: per-project memory that agents read and write through MCP tools, plus shared
  skills.
- **Planning**: a task board, a cycle calendar and optional Linear integration.
- **Notifications**: native banners, sounds and a Dock or launcher badge when an agent needs you.
- **Team sync** (optional): `mono-sync` is a small self-hosted server with mutual TLS that shares
  records and skills between devices and team members.

## Install

Download an archive for your platform from
[Releases](https://github.com/igortarasuk/Monochrome/releases):

| Platform | Archive |
| --- | --- |
| macOS, Apple silicon | `monochrome-<version>-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `monochrome-<version>-x86_64-apple-darwin.tar.gz` |
| Linux, x86_64 | `monochrome-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux, ARM64 | `monochrome-<version>-aarch64-unknown-linux-gnu.tar.gz` |

Each archive has a `.sha256` file next to it.

### macOS

The archive holds `Monochrome.app` and the `mono-sync` binary. The app is not signed or notarized
yet, so remove the quarantine flag after you unpack it:

```sh
tar -xzf monochrome-*-apple-darwin.tar.gz
xattr -dr com.apple.quarantine Monochrome.app
mv Monochrome.app /Applications/
```

### Linux

The archive holds the `monochrome` and `mono-sync` binaries, a `.desktop` file and an icon. It needs
Wayland or X11, a Vulkan or OpenGL driver, and glibc 2.35 or newer (Ubuntu 22.04, Debian 12,
Fedora 36 or later).

```sh
tar -xzf monochrome-*-linux-gnu.tar.gz
install -Dm755 monochrome-*/monochrome ~/.local/bin/monochrome
install -Dm755 monochrome-*/mono-sync ~/.local/bin/mono-sync
```

### Requirements

- `git` on `PATH`.
- [Claude Code](https://docs.claude.com/en/docs/claude-code) installed and signed in, for agent sessions.
- Optional: `gh` or `glab` for merge requests and CI, and a Linear API key for the task board.

## Usage

```sh
monochrome                  # open the app
monochrome ~/src/project    # open the app with a project added
```

Press `Ctrl+Shift+P` (`Cmd+Shift+P` on macOS) to open the command palette, which lists every action.

## Build from source

You need Rust 1.90 or newer (`rustup` picks the toolchain from `Cargo.toml`).

```sh
cargo build --release -p monochrome -p mono-sync
./target/release/monochrome
```

On Linux, install a C toolchain and `pkg-config` first (`sudo apt install build-essential pkg-config`
on Debian or Ubuntu).

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace      # or: cargo test --workspace
```

The workspace:

| Crate | What it holds |
| --- | --- |
| `crates/core` | Domain types, SQLite store, settings, editor model, redaction, syntax highlighting |
| `crates/git` | Git command runner, parsers, repository snapshots, search, worktrees |
| `crates/agents` | Claude Code harness, MCP server, proxy, vault, memory, forge and Linear clients |
| `crates/ui` | The iced application |
| `apps/monochrome` | The desktop binary and its helper subcommands |
| `apps/mono-sync` | The optional sync server and client |

See [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request.

## Non-Latin text

Monochrome handles any UTF-8 text, legacy single-byte encodings, wide (CJK) characters and
non-Latin keyboard layouts. The interface itself is English only for now.

## License

[MIT](LICENSE). Bundled fonts and icons keep their own licenses, which are listed in
`crates/ui/assets/*/LICENSE` and `crates/ui/assets/fonts/OFL-*.txt`.
