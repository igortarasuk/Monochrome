use std::io::Write as _;

use mono_sync::cli::{self, Command};
use mono_sync::daemon;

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

#[allow(
    clippy::disallowed_methods,
    reason = "the binary's main blocks on its runtime and reads HOME once"
)]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = cli::parse(&args).map_err(anyhow::Error::msg)?;
    let out = match &cmd {
        Command::Serve(cfg) => return cli::serve(cfg.clone()).await,
        Command::Client { dir, db, tick } => {
            let opts = daemon::Options {
                tick: std::time::Duration::from_secs((*tick).max(1)),
                monochrome_db: db.clone(),
                home: std::env::var("HOME").ok(),
                agent: std::env::var_os("SSH_AUTH_SOCK").map(std::path::PathBuf::from),
                ssh_dir: std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".ssh")),
                ..daemon::Options::default()
            };
            return Ok(daemon::run(dir, &opts, stopped()).await?);
        }
        Command::Join { .. } => cli::join(&cmd).await?,
        Command::TenantInvite { .. }
        | Command::Members { .. }
        | Command::TenantJoin { .. }
        | Command::TenantRevoke { .. } => cli::tenant(&cmd).await?,
        _ => cli::admin(&cmd, time::OffsetDateTime::now_utc())?,
    };
    writeln!(std::io::stdout().lock(), "{out}")?;
    Ok(())
}
