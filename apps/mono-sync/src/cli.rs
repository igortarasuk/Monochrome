use std::net::SocketAddr;
use std::path::PathBuf;

use mono_sync::cli::{self as device, Flags};
use time::{Duration, OffsetDateTime};

use crate::server::{self, Config, State};

pub const INVITE_HOURS: i64 = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Serve(Config),
    Invite {
        data: PathBuf,
        user: String,
        tenant: Option<String>,
        hours: i64,
    },
    Team {
        data: PathBuf,
        id: String,
        name: String,
        admin: String,
    },
    Revoke {
        data: PathBuf,
        device: String,
    },
    Devices {
        data: PathBuf,
    },
    Ca {
        data: PathBuf,
    },
    Allow {
        data: PathBuf,
        add: Vec<String>,
        remove: Vec<String>,
    },
    Device(device::Command),
}

const USAGE: &str = "usage: mono-sync serve --data DIR --listen ADDR --host NAME...
       mono-sync invite --data DIR --user USER [--tenant TENANT] [--hours N]
       mono-sync team --data DIR --id TENANT --name NAME --admin USER
       mono-sync revoke --data DIR --device DEVICE
       mono-sync devices --data DIR
       mono-sync ca --data DIR
       mono-sync allow --data DIR [--add NET]... [--remove NET]...
       mono-sync join --dir DIR --server HOST:PORT --name HOST --ca FILE --code CODE --actor ACTOR --label PROFILE_NAME [--profile CONFIG_DIR]
       mono-sync client --dir DIR [--db MONOCHROME_DB] [--tick SECONDS]
       mono-sync client-stop --dir DIR
       mono-sync status --dir DIR
       mono-sync tenant-invite --dir DIR --tenant TENANT --user USER [--hours N]
       mono-sync members --dir DIR --tenant TENANT
       mono-sync tenant-join --dir DIR --code CODE
       mono-sync tenant-revoke --dir DIR --tenant TENANT (--user USER | --device DEVICE)";

pub fn parse(args: &[String]) -> Result<Command, String> {
    let (verb, rest) = args.split_first().ok_or_else(|| USAGE.to_owned())?;
    let f = Flags::parse(rest, USAGE)?;
    if let Some(cmd) = device::parse(verb, &f) {
        return cmd.map(Command::Device);
    }
    let data = || f.need("data").map(PathBuf::from);
    Ok(match verb.as_str() {
        "serve" => {
            let listen: SocketAddr = f
                .need("listen")?
                .parse()
                .map_err(|_| format!("--listen is HOST:PORT\n{USAGE}"))?;
            let hosts = f.all("host");
            if hosts.is_empty() {
                return Err(format!("--host is required\n{USAGE}"));
            }
            Command::Serve(Config {
                data: data()?,
                listen,
                hosts,
            })
        }
        "invite" => Command::Invite {
            data: data()?,
            user: f.need("user")?,
            tenant: f.one("tenant"),
            hours: f
                .one("hours")
                .map(|h| {
                    h.parse::<i64>()
                        .map_err(|_| "--hours is a number".to_owned())
                })
                .transpose()?
                .unwrap_or(INVITE_HOURS),
        },
        "team" => Command::Team {
            data: data()?,
            id: f.need("id")?,
            name: f.need("name")?,
            admin: f.need("admin")?,
        },
        "revoke" => Command::Revoke {
            data: data()?,
            device: f.need("device")?,
        },
        "devices" => Command::Devices { data: data()? },
        "ca" => Command::Ca { data: data()? },
        "allow" => Command::Allow {
            data: data()?,
            add: f.all("add"),
            remove: f.all("remove"),
        },
        other => return Err(format!("unknown command {other}\n{USAGE}")),
    })
}

pub fn new_code() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn admin(cmd: &Command, now: OffsetDateTime) -> anyhow::Result<String> {
    let open = |d: &PathBuf| State::open(d, now);
    Ok(match cmd {
        Command::Serve(_) | Command::Device(_) => anyhow::bail!("not an admin command"),
        Command::Invite {
            data,
            user,
            tenant,
            hours,
        } => {
            let code = new_code();
            let s = open(data)?;
            s.directory().invite(
                &code,
                user,
                tenant.as_deref(),
                now + Duration::hours(*hours),
            )?;
            code
        }
        Command::Team {
            data,
            id,
            name,
            admin,
        } => {
            open(data)?.directory().create_team(id, name, admin)?;
            format!("team {id} created")
        }
        Command::Revoke { data, device } => {
            if open(data)?.directory().revoke(device, now)? {
                format!("device {device} revoked")
            } else {
                anyhow::bail!("no live device {device}")
            }
        }
        Command::Devices { data } => open(data)?
            .directory()
            .devices()?
            .iter()
            .map(|d| {
                let state = if d.revoked { "revoked" } else { "live" };
                format!("{} {} {} {state}", d.id, d.user, d.actor)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Command::Ca { data } => open(data)?.ca().pem().to_owned(),
        Command::Allow { data, add, remove } => {
            let s = open(data)?;
            let dir = s.directory();
            for n in add {
                dir.allow_add(
                    &crate::allow::Net::parse(n).map_err(anyhow::Error::msg)?,
                    now,
                )?;
            }
            for n in remove {
                dir.allow_remove(&crate::allow::Net::parse(n).map_err(anyhow::Error::msg)?)?;
            }
            let nets = dir.allow_list()?;
            if nets.is_empty() {
                "no IP allow list: every address may connect".to_owned()
            } else {
                nets.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
    })
}

pub async fn serve(cfg: Config) -> anyhow::Result<()> {
    let running = server::start(cfg).await?;
    tracing::info!(addr = %running.addr, "mono-sync listening");
    tokio::signal::ctrl_c().await?;
    running.stop().await;
    Ok(())
}

#[cfg(test)]
mod tests;
