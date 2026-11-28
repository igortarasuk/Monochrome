# 12. The environment is read at boot, once, and handed down

## Context

The house rule (`clippy.toml`) says the environment is read once at boot and injected. What
enforced it was `disallowed_methods` for `std::env::var` and `var_os`, silenced by a per-site
`#[allow(.., reason = "boot-time read")]`. Thirteen production sites carried one, and they were
not at boot: the settings page, the calendar, the projects rail and each `RepoView` read `PATH`
when they were built (a repository opens at any time), `RepoView` also read `HOME`, `SHELL`,
`XDG_DATA_HOME` and the executable path into a private `LaunchEnv`, the forge runners and
`Git::locate` read `PATH` in library code, the sync settings tab asked for `current_exe` when the
button was pressed, `ui::run` read `MONOCHROME_REPO`, and `monochrome`'s `main` made twenty reads
spread over its body (some after `login_path::import` had changed `PATH`, so the order mattered
and nothing said so). The sync binary read `HOME` twice and `SSH_AUTH_SOCK` in `main`, and
`tracing_subscriber`'s `from_default_env` read `RUST_LOG` inside both binaries' log setup, where
neither clippy nor a grep sees it. The names of the variables the app sets for an agent child were
string literals in `harness/claude.rs` and again in `main.rs`.

## Decision

Each binary reads its environment in one function and owns the result.

- `monochrome`: `apps/monochrome/src/environment.rs::read` builds `Environment` (arguments, the
  launch values below, the database path, the state and runtime directories, the three variables a
  helper receives from the app, the engineer's API endpoint, `MONOCHROME_REPO`, `RUST_LOG`). `main`
  calls it first and passes values on. `login_path::import` takes the shell and `PATH` from it and
  returns the merged `PATH`, which replaces the one in the value (it still exports it for the
  children: the one `set_var`, frozen).
- `mono_core::environment::Launch` is the part the lower crates receive: `PATH`, `HOME`,
  `XDG_DATA_HOME`, the shell, the executable. `Default` is empty, so a test that builds it never
  reaches the real `PATH`. It travels in `AgentWiring` (`with_launch`); `RepoView`, `SettingsView`
  (and through it the sync tab), the calendar, the projects rail and the forge runners take their
  `PATH` and executable from it. `LaunchEnv` and its reader are deleted.
- `mono-sync`: its `main` has its own small `Environment` (arguments, `HOME`, `SSH_AUTH_SOCK`,
  `RUST_LOG`), read in one function.
- Names that cross a process boundary are constants next to the protocol: `proto::SOCKET_ENV` and
  `proto::SESSION_ENV` (rpc protocol), `broker::proof::ENV` (session proof),
  `profiles::CONFIG_ENV` and `profiles::BASE_URL_ENV` (the agent CLI's variables the app sets),
  `store::location::DB_ENV`, `environment::REPO_ENV`, and `mono_sync::local::BINARY` for the daemon's
  executable name. Both sides use the constant.
- Logging setup takes `RUST_LOG` as a value (`mono_core::logging::filter`); nothing calls
  `from_default_env`.
- Enforcement: test `the_environment_is_read_only_in_the_boot_modules` fails on `env::var*`,
  `home_dir`, `current_exe`, `current_dir`, `temp_dir`, `args`, `set_var`, `remove_var` or a
  tracing `from_default_env` in production code outside `BOOT_MODULES`, with exact counts frozen
  for what could not be hoisted (`FROZEN_ENVIRONMENT_READS`, shrink-only). The per-site clippy
  allows are gone; the rule counts paths as well as calls.

## Consequences

Clippy still refuses `std::env::var`; the test now also covers the calls clippy does not name and
the allows that hid them. A new read goes in a boot module or fails a test. A view that needs a
launch value takes it from the wiring.

Left frozen, with the reason in the rule: `Git::locate` (the one `PATH` read below the binaries;
its callers are `git_from` in seven UI job modules and three mono-sync functions that have no
value to pass; `Git::locate_in` is the form that takes one), the secret file's fallback directory
(`broker/file.rs::base`), the classifier child's working directory (`linear/classify.rs`), and the
Plasma settings file in the Linux notification bridge, which runs on the bridge's own thread.
Tests that need the real `PATH` still read it themselves (test code is outside the rule).
