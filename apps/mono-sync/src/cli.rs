use std::net::SocketAddr;
use std::path::PathBuf;

use time::{Duration, OffsetDateTime};

use crate::proto::Target;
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
    Join {
        dir: PathBuf,
        server: String,
        name: String,
        ca: PathBuf,
        code: String,
        actor: String,
        profile: Option<String>,
        label: String,
    },
    Client {
        dir: PathBuf,
        db: Option<PathBuf>,
        tick: u64,
    },
    Stop {
        dir: PathBuf,
    },
    Status {
        dir: PathBuf,
    },
    TenantInvite {
        dir: PathBuf,
        tenant: String,
        user: String,
        hours: u64,
    },
    Members {
        dir: PathBuf,
        tenant: String,
    },
    TenantJoin {
        dir: PathBuf,
        code: String,
    },
    TenantRevoke {
        dir: PathBuf,
        tenant: String,
        target: Target,
    },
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

struct Flags(Vec<(String, String)>);

impl Flags {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut out = Vec::new();
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let name = flag
                .strip_prefix("--")
                .ok_or_else(|| format!("unexpected {flag}\n{USAGE}"))?;
            let value = it
                .next()
                .ok_or_else(|| format!("--{name} needs a value\n{USAGE}"))?;
            out.push((name.to_owned(), value.clone()));
        }
        Ok(Self(out))
    }

    fn all(&self, name: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect()
    }

    fn one(&self, name: &str) -> Option<String> {
        self.all(name).pop()
    }

    fn need(&self, name: &str) -> Result<String, String> {
        self.one(name)
            .ok_or_else(|| format!("--{name} is required\n{USAGE}"))
    }
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let (verb, rest) = args.split_first().ok_or_else(|| USAGE.to_owned())?;
    let f = Flags::parse(rest)?;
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
        "join" => Command::Join {
            dir: f.need("dir")?.into(),
            server: f.need("server")?,
            name: f.need("name")?,
            ca: f.need("ca")?.into(),
            code: f.need("code")?,
            actor: f.need("actor")?,
            profile: f.one("profile"),
            label: f.need("label")?,
        },
        "client" => Command::Client {
            dir: f.need("dir")?.into(),
            db: f.one("db").map(PathBuf::from),
            tick: f
                .one("tick")
                .map(|t| {
                    t.parse::<u64>()
                        .map_err(|_| "--tick is a number of seconds".to_owned())
                })
                .transpose()?
                .unwrap_or(5),
        },
        "client-stop" => Command::Stop {
            dir: f.need("dir")?.into(),
        },
        "status" => Command::Status {
            dir: f.need("dir")?.into(),
        },
        "tenant-invite" => Command::TenantInvite {
            dir: f.need("dir")?.into(),
            tenant: f.need("tenant")?,
            user: f.need("user")?,
            hours: f
                .one("hours")
                .map(|h| {
                    h.parse::<u64>()
                        .map_err(|_| "--hours is a number".to_owned())
                })
                .transpose()?
                .unwrap_or(0),
        },
        "members" => Command::Members {
            dir: f.need("dir")?.into(),
            tenant: f.need("tenant")?,
        },
        "tenant-join" => Command::TenantJoin {
            dir: f.need("dir")?.into(),
            code: f.need("code")?,
        },
        "tenant-revoke" => Command::TenantRevoke {
            dir: f.need("dir")?.into(),
            tenant: f.need("tenant")?,
            target: match (f.one("user"), f.one("device")) {
                (Some(u), None) => Target::User(u),
                (None, Some(d)) => Target::Device(d),
                _ => return Err(format!("give one of --user or --device\n{USAGE}")),
            },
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
        Command::Serve(_)
        | Command::Join { .. }
        | Command::Client { .. }
        | Command::TenantInvite { .. }
        | Command::Members { .. }
        | Command::TenantJoin { .. }
        | Command::TenantRevoke { .. } => anyhow::bail!("not an admin command"),
        Command::Stop { dir } => {
            if crate::daemon::stop(dir)? {
                "stop asked".to_owned()
            } else {
                "no sync client runs there".to_owned()
            }
        }
        Command::Status { dir } => {
            let st = crate::queue::Queue::open(dir)?.status()?;
            serde_json::to_string_pretty(&st)?
        }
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

pub async fn join(cmd: &Command) -> anyhow::Result<String> {
    let Command::Join {
        dir,
        server,
        name,
        ca,
        code,
        actor,
        profile,
        label,
    } = cmd
    else {
        anyhow::bail!("not a join command")
    };
    let ep = crate::client::Endpoint {
        addr: server.clone(),
        name: name.clone(),
        ca_pem: std::fs::read_to_string(ca)?,
    };
    let id = crate::client::enroll(&ep, code, (actor, label)).await?;
    crate::daemon::save(dir, &ep, &id, profile.as_deref())?;
    Ok(format!("joined as device {} of {}", id.device, id.user))
}

pub async fn tenant(cmd: &Command) -> anyhow::Result<String> {
    let text = match cmd {
        Command::TenantInvite {
            dir,
            tenant,
            user,
            hours,
        } => {
            let got = crate::tenant::invite(dir, tenant, user, *hours).await?;
            format!(
                "{}\ncode for {} to join {}, valid until {}",
                got.code, got.user, got.tenant, got.expires_at
            )
        }
        Command::Members { dir, tenant } => {
            serde_json::to_string_pretty(&crate::tenant::members(dir, tenant).await?)?
        }
        Command::TenantJoin { dir, code } => {
            let got = crate::tenant::join(dir, code).await?;
            format!("joined {}", got.tenant)
        }
        Command::TenantRevoke {
            dir,
            tenant,
            target,
        } => {
            let got = crate::tenant::revoke(dir, tenant, target.clone()).await?;
            if got.changed {
                format!("revoked in {}", got.tenant)
            } else {
                format!("nothing to revoke in {}", got.tenant)
            }
        }
        _ => anyhow::bail!("not a tenant command"),
    };
    Ok(text)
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
