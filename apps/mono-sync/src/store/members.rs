use rusqlite::{Connection, OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{Device, Directory, Result, StoreError, spendable, stamp};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberDevice {
    pub id: String,
    pub actor: String,
    pub revoked: bool,
    pub banned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub user: String,
    pub admin: bool,
    pub devices: Vec<MemberDevice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    User(String),
    Device(String),
}

fn kind_in(c: &Connection, tenant: &str) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT kind FROM tenant WHERE id = ?1",
        params![tenant],
        |r| r.get(0),
    )
    .optional()?)
}

fn team(c: &Connection, tenant: &str) -> Result<()> {
    match kind_in(c, tenant)?.as_deref() {
        Some("team") => Ok(()),
        Some(_) => Err(StoreError::Refused(
            "a personal tenant has no members to manage",
        )),
        None => Err(StoreError::Refused("no such tenant")),
    }
}

fn devices_of(c: &Connection, tenant: &str, user: &str) -> Result<Vec<MemberDevice>> {
    let mut stmt = c.prepare(
        "SELECT d.id, d.actor, d.revoked_at IS NOT NULL, b.device IS NOT NULL FROM device d \
         LEFT JOIN tenant_ban b ON b.tenant = ?1 AND b.device = d.id \
         WHERE d.user = ?2 ORDER BY d.enrolled_at, d.id",
    )?;
    let rows = stmt.query_map(params![tenant, user], |r| {
        Ok(MemberDevice {
            id: r.get(0)?,
            actor: r.get(1)?,
            revoked: r.get(2)?,
            banned: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Directory {
    pub fn tenant_kind(&self, tenant: &str) -> Result<Option<String>> {
        kind_in(&self.conn(), tenant)
    }

    pub fn is_admin(&self, tenant: &str, user: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT admin FROM member WHERE tenant = ?1 AND user = ?2",
                params![tenant, user],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    pub fn join(&self, code: &str, user: &str, now: OffsetDateTime) -> Result<String> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let invite = spendable(&tx, code, now)?;
        if invite.user != user {
            return Err(StoreError::Refused("the join code is for another user"));
        }
        let tenant = invite.tenant.ok_or(StoreError::Refused(
            "the join code adds a device, not a team",
        ))?;
        tx.execute(
            "UPDATE invite SET used_at = ?2 WHERE code_hash = ?1",
            params![super::hash(code), stamp(now)],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO member (tenant, user) VALUES (?1, ?2)",
            params![tenant, user],
        )?;
        tx.commit()?;
        Ok(tenant)
    }

    pub fn members(&self, tenant: &str) -> Result<Vec<Member>> {
        let c = self.conn();
        let mut stmt =
            c.prepare("SELECT user, admin FROM member WHERE tenant = ?1 ORDER BY user")?;
        let users = stmt
            .query_map(params![tenant], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        users
            .into_iter()
            .map(|(user, admin)| {
                Ok(Member {
                    devices: devices_of(&c, tenant, &user)?,
                    user,
                    admin,
                })
            })
            .collect()
    }

    pub fn remove(&self, tenant: &str, target: &Target, now: OffsetDateTime) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        team(&tx, tenant)?;
        let n = match target {
            Target::User(user) => {
                let admins: i64 = tx.query_row(
                    "SELECT count(*) FROM member WHERE tenant = ?1 AND admin = 1 AND user != ?2",
                    params![tenant, user],
                    |r| r.get(0),
                )?;
                if admins == 0 {
                    return Err(StoreError::Refused("a team keeps at least one admin"));
                }
                tx.execute(
                    "DELETE FROM invite WHERE tenant = ?1 AND user = ?2 AND used_at IS NULL",
                    params![tenant, user],
                )?;
                tx.execute(
                    "DELETE FROM member WHERE tenant = ?1 AND user = ?2",
                    params![tenant, user],
                )?
            }
            Target::Device(device) => {
                let owner: Option<String> = tx
                    .query_row(
                        "SELECT m.user FROM device d JOIN member m \
                         ON m.user = d.user AND m.tenant = ?1 WHERE d.id = ?2",
                        params![tenant, device],
                        |r| r.get(0),
                    )
                    .optional()?;
                owner.ok_or(StoreError::Refused("the device is not in this team"))?;
                tx.execute(
                    "INSERT OR IGNORE INTO tenant_ban (tenant, device, at) VALUES (?1, ?2, ?3)",
                    params![tenant, device, stamp(now)],
                )?
            }
        };
        tx.commit()?;
        Ok(n > 0)
    }

    pub fn allowed(&self, tenant: &str, device: &Device) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM member m WHERE m.tenant = ?1 AND m.user = ?2 AND NOT EXISTS \
                 (SELECT 1 FROM tenant_ban b WHERE b.tenant = ?1 AND b.device = ?3)",
                params![tenant, device.user, device.id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn tenants_for(&self, device: &Device) -> Result<Vec<String>> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT m.tenant FROM member m WHERE m.user = ?1 AND NOT EXISTS \
             (SELECT 1 FROM tenant_ban b WHERE b.tenant = m.tenant AND b.device = ?2) \
             ORDER BY m.tenant",
        )?;
        let rows = stmt.query_map(params![device.user, device.id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests;
