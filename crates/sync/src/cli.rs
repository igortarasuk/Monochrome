use std::path::PathBuf;

use crate::proto::Target;

/// The verbs a device runs; the server's verbs and the binary's usage text live with the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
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

pub struct Flags {
    pairs: Vec<(String, String)>,
    usage: &'static str,
}

impl Flags {
    pub fn parse(args: &[String], usage: &'static str) -> Result<Self, String> {
        let mut pairs = Vec::new();
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let name = flag
                .strip_prefix("--")
                .ok_or_else(|| format!("unexpected {flag}\n{usage}"))?;
            let value = it
                .next()
                .ok_or_else(|| format!("--{name} needs a value\n{usage}"))?;
            pairs.push((name.to_owned(), value.clone()));
        }
        Ok(Self { pairs, usage })
    }

    pub fn all(&self, name: &str) -> Vec<String> {
        self.pairs
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect()
    }

    pub fn one(&self, name: &str) -> Option<String> {
        self.all(name).pop()
    }

    pub fn need(&self, name: &str) -> Result<String, String> {
        self.one(name)
            .ok_or_else(|| format!("--{name} is required\n{}", self.usage))
    }
}

/// `None` when `verb` is not a device verb.
pub fn parse(verb: &str, f: &Flags) -> Option<Result<Command, String>> {
    device(verb, f).transpose()
}

fn device(verb: &str, f: &Flags) -> Result<Option<Command>, String> {
    Ok(Some(match verb {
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
                _ => return Err(format!("give one of --user or --device\n{}", f.usage)),
            },
        },
        _ => return Ok(None),
    }))
}

/// `client-stop` and `status`: the verbs that read the local queue only.
pub fn local(cmd: &Command) -> anyhow::Result<String> {
    Ok(match cmd {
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
        _ => anyhow::bail!("not a local command"),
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

#[cfg(test)]
mod tests;
