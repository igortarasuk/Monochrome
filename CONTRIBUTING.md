# Contributing

Thanks for your interest in Monochrome. Bug reports, ideas and pull requests are welcome.

## Before you start

- For anything larger than a small fix, open an issue first so we can agree on the approach.
- Security problems go through [SECURITY.md](SECURITY.md), not public issues.

## Setup

```sh
git clone https://github.com/igortarasuk/Monochrome.git
cd Monochrome
cargo build
```

Install [cargo-nextest](https://nexte.st) to run the suite the way CI does.

## Checks

Every pull request must pass:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
```

CI runs these on Linux and macOS, plus `cargo deny check`.

## Code style

- The workspace lints in `Cargo.toml` are strict on purpose: no `unwrap` outside tests, no `println!`,
  no dead code, and no `unsafe`.
- Code explains itself through names. Comments and doc comments are kept for the rare case where the
  reason cannot be read from the code.
- Tests live next to the code in a `tests.rs` module or under the crate's `tests/` directory. Shared
  fixtures live in `tests/fixtures/`, and each fixture folder has a README that says where its data
  came from. Fixtures must not contain real names, emails, hosts, tokens or customer data.
- All text in code, tests and the interface is English.

## Commits

Use a short scope prefix and a present-tense summary, for example:

```
ui: tab menu closes others or all
agents: index vectors once at app launch
```

Common scopes: `ui`, `core`, `git`, `agents`, `sync`, `build`, `docs`, `tests`.

Add a line to the `[Unreleased]` section of [CHANGELOG.md](CHANGELOG.md) for any change a user would
notice.

## Releases

Maintainers cut a release with `scripts/release.sh <version>`. The script bumps the version, moves the
`Unreleased` changelog entries under the new version and creates the `v<version>` tag. Pushing the tag
starts the release workflow, which builds every target and publishes a GitHub release with the
changelog entry as its notes.
