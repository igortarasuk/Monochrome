use hyper::StatusCode;
use mono_sync::proto::{
    self, InviteAsk, Invited, JoinAsk, Joined, Members, RevokeAsk, Revoked, Target, TenantAsk,
    personal,
};
use time::{Duration, OffsetDateTime};

use super::{Refuse, Reply, State, from_store, json, member, refuse};
use crate::store::Device;

fn mine(d: &Device, tenant: &str) -> bool {
    tenant == personal(&d.user)
}

fn team_admin(state: &State, d: &Device, tenant: &str) -> Result<(), Refuse> {
    member(state, d, tenant)?;
    let kind = state.dir.tenant_kind(tenant).map_err(|e| from_store(&e))?;
    let admin = state
        .dir
        .is_admin(tenant, &d.user)
        .map_err(|e| from_store(&e))?;
    if kind.as_deref() != Some("team") || !admin {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "only an admin of this team may do that",
        ));
    }
    Ok(())
}

fn hours(asked: u64) -> Result<Duration, Refuse> {
    let h = if asked == 0 {
        proto::INVITE_HOURS_DEFAULT
    } else {
        asked
    };
    if h > proto::INVITE_HOURS_MAX {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            "an invite lives at most a week",
        ));
    }
    Ok(Duration::hours(i64::try_from(h).unwrap_or(24)))
}

pub(super) fn invite(state: &State, d: &Device, ask: &InviteAsk) -> Result<Reply, Refuse> {
    let now = OffsetDateTime::now_utc();
    let expires = now + hours(ask.hours)?;
    let tenant = if mine(d, &ask.tenant) {
        if ask.user != d.user {
            return Err(refuse(
                StatusCode::FORBIDDEN,
                "your own tenant takes only your own devices",
            ));
        }
        None
    } else {
        team_admin(state, d, &ask.tenant)?;
        Some(ask.tenant.as_str())
    };
    if ask.user.trim().is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "the user is empty"));
    }
    let code = crate::cli::new_code();
    state
        .dir
        .invite_by(&code, (&ask.user, tenant), Some(&d.user), expires)
        .map_err(|e| from_store(&e))?;
    Ok(json(
        StatusCode::OK,
        &Invited {
            code,
            user: ask.user.clone(),
            tenant: ask.tenant.clone(),
            expires_at: super::stamp(expires),
        },
    ))
}

pub(super) fn members(state: &State, d: &Device, ask: &TenantAsk) -> Result<Reply, Refuse> {
    member(state, d, &ask.tenant)?;
    let dir = &state.dir;
    let kind = dir
        .tenant_kind(&ask.tenant)
        .map_err(|e| from_store(&e))?
        .unwrap_or_default();
    let members = dir.members(&ask.tenant).map_err(|e| from_store(&e))?;
    Ok(json(
        StatusCode::OK,
        &Members {
            tenant: ask.tenant.clone(),
            kind,
            members,
        },
    ))
}

pub(super) fn join(state: &State, d: &Device, ask: &JoinAsk) -> Result<Reply, Refuse> {
    let now = OffsetDateTime::now_utc();
    let tenant = state
        .dir
        .join(&ask.code, &d.user, now)
        .map_err(|e| from_store(&e))?;
    let tenants = state.dir.tenants_for(d).map_err(|e| from_store(&e))?;
    Ok(json(StatusCode::OK, &Joined { tenant, tenants }))
}

pub(super) fn revoke(state: &State, d: &Device, ask: &RevokeAsk) -> Result<Reply, Refuse> {
    let now = OffsetDateTime::now_utc();
    let dir = &state.dir;
    let changed = if mine(d, &ask.tenant) {
        let Target::Device(id) = &ask.target else {
            return Err(refuse(
                StatusCode::BAD_REQUEST,
                "your own tenant has only your devices to revoke",
            ));
        };
        let owned = dir
            .device(id)
            .map_err(|e| from_store(&e))?
            .is_some_and(|other| other.user == d.user);
        if !owned {
            return Err(refuse(StatusCode::FORBIDDEN, "the device is not yours"));
        }
        dir.revoke(id, now).map_err(|e| from_store(&e))?
    } else {
        team_admin(state, d, &ask.tenant)?;
        dir.remove(&ask.tenant, &ask.target, now)
            .map_err(|e| from_store(&e))?
    };
    Ok(json(
        StatusCode::OK,
        &Revoked {
            tenant: ask.tenant.clone(),
            target: ask.target.clone(),
            changed,
        },
    ))
}
