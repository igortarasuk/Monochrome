use std::io::Write as _;

use mono_sync::cli as device;
use mono_sync::daemon;
use mono_sync_server::cli::{self, Command};

async fn stopped() {
    use tokio::signal::unix::{SignalKind, signal};
    let Ok(mut term) = signal(SignalKind::terminate()) else {
        let _ = tokio::signal::ctrl_c().await;
        return;
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

/// The process environment, read once; nothing below `main` reads it.
struct Environment {
    args: Vec<String>,
    home: Option<std::ffi::OsString>,
    agent: Option<std::path::PathBuf>,
    path: Option<std::ffi::OsString>,
    rust_log: Option<String>,
}

#[allow(
    clippy::disallowed_methods,
    reason = "the boot read: the one place in this binary"
)]
fn read_environment() -> Environment {
    Environment {
        args: std::env::args().skip(1).collect(),
        home: std::env::var_os("HOME"),
        agent: std::env::var_os("SSH_AUTH_SOCK").map(std::path::PathBuf::from),
        path: std::env::var_os("PATH"),
        rust_log: std::env::var("RUST_LOG").ok(),
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => mono_core::logging::fatal(&e),
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the binary's main blocks on its runtime"
)]
#[tokio::main]
async fn run() -> anyhow::Result<()> {
    let env = read_environment();
    mono_core::logging::init_stderr(env.rust_log.as_deref(), "warn");
    let cmd = cli::parse(&env.args).map_err(anyhow::Error::msg)?;
    let out = match &cmd {
        Command::Serve(cfg) => return cli::serve(cfg.clone()).await,
        Command::Device(device::Command::Client { dir, db, tick }) => {
            let opts = daemon::Options {
                tick: std::time::Duration::from_secs((*tick).max(1)),
                monochrome_db: db.clone(),
                home: env.home.clone().and_then(|h| h.into_string().ok()),
                agent: env.agent.clone(),
                ssh_dir: env
                    .home
                    .as_ref()
                    .map(|h| std::path::PathBuf::from(h).join(".ssh")),
                path: env.path.clone(),
                ..daemon::Options::default()
            };
            return Ok(daemon::run(dir, &opts, stopped()).await?);
        }
        Command::Device(d @ device::Command::Join { .. }) => device::join(d).await?,
        Command::Device(
            d @ (device::Command::TenantInvite { .. }
            | device::Command::Members { .. }
            | device::Command::TenantJoin { .. }
            | device::Command::TenantRevoke { .. }),
        ) => device::tenant(d).await?,
        Command::Device(d) => device::local(d)?,
        _ => cli::admin(&cmd, time::OffsetDateTime::now_utc())?,
    };
    writeln!(std::io::stdout().lock(), "{out}")?;
    Ok(())
}
