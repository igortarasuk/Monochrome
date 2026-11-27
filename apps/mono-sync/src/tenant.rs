use std::path::Path;

use crate::client::{Client, ClientError};
use crate::daemon;
use crate::proto::{InviteAsk, Invited, Joined, Members, RevokeAsk, Revoked, Target};

#[derive(Debug, thiserror::Error)]
pub enum TenantError {
    #[error("this profile has not joined a sync server: {0}")]
    NotJoined(std::io::Error),
    #[error("{0}")]
    Client(#[from] ClientError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

fn client(dir: &Path) -> Result<Client, TenantError> {
    let (ep, id) = daemon::load(dir).map_err(TenantError::NotJoined)?;
    Ok(Client::new(ep, &id)?)
}

pub async fn invite(
    dir: &Path,
    tenant: &str,
    user: &str,
    hours: u64,
) -> Result<Invited, TenantError> {
    let ask = InviteAsk {
        tenant: tenant.to_owned(),
        user: user.to_owned(),
        hours,
    };
    Ok(client(dir)?.invite(&ask).await?)
}

pub async fn members(dir: &Path, tenant: &str) -> Result<Members, TenantError> {
    Ok(client(dir)?.members(tenant).await?)
}

pub async fn join(dir: &Path, code: &str) -> Result<Joined, TenantError> {
    let joined = client(dir)?.join(code).await?;
    daemon::remember_tenants(dir, &joined.tenants)?;
    Ok(joined)
}

pub async fn revoke(dir: &Path, tenant: &str, target: Target) -> Result<Revoked, TenantError> {
    let ask = RevokeAsk {
        tenant: tenant.to_owned(),
        target,
    };
    Ok(client(dir)?.revoke(&ask).await?)
}

#[cfg(test)]
mod tests;
