use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const ENROLL: &str = "/v1/enroll";
pub const PUSH: &str = "/v1/push";
pub const PULL: &str = "/v1/pull";
pub const WHOAMI: &str = "/v1/whoami";
pub const LEASE_ACQUIRE: &str = "/v1/lease/acquire";
pub const LEASE_RENEW: &str = "/v1/lease/renew";
pub const LEASE_RELEASE: &str = "/v1/lease/release";
pub const LEASE_STATE: &str = "/v1/lease/state";
pub const TENANT_INVITE: &str = "/v1/tenant/invite";
pub const TENANT_MEMBERS: &str = "/v1/tenant/members";
pub const TENANT_JOIN: &str = "/v1/tenant/join";
pub const TENANT_REVOKE: &str = "/v1/tenant/revoke";
pub const INVITE_HOURS_DEFAULT: u64 = 24;
pub const INVITE_HOURS_MAX: u64 = 168;
pub const TTL_MIN: u64 = 1;
pub const TTL_MAX: u64 = 3600;
pub const TTL_DEFAULT: u64 = 60;
pub const BODY_MAX: usize = 8 * 1024 * 1024;
pub const PULL_MAX: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enroll {
    pub code: String,
    pub actor: String,
    pub csr_pem: String,
    #[serde(default)]
    pub profile: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enrolled {
    pub device: String,
    pub user: String,
    pub cert_pem: String,
    pub ca_pem: String,
    pub tenants: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub actor: String,
    pub clock: u64,
    pub kind: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fence {
    pub session: String,
    pub fencing: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Push {
    pub tenant: String,
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fence: Option<Fence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseAsk {
    pub tenant: String,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fencing: Option<u64>,
    #[serde(default)]
    pub ttl_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leased {
    pub device: String,
    pub fencing: u64,
    pub expires_at: String,
    pub live: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pushed {
    pub stored: usize,
    pub known: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pull {
    pub tenant: String,
    #[serde(default)]
    pub after: BTreeMap<String, u64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pulled {
    pub rows: Vec<Row>,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Whoami {
    pub device: String,
    pub user: String,
    pub tenants: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

/// Machine-readable cause of a refusal that a client acts on. Old servers do not send it and old
/// clients ignore it (`Refusal` does not deny unknown fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    OtherProfile,
    BadActor,
    OtherActor,
    /// A reason a newer server sent that this client does not know.
    #[serde(other)]
    Unknown,
}

impl Reason {
    pub const fn text(self) -> &'static str {
        match self {
            Self::OtherProfile => "the join code is for another profile",
            Self::BadActor => "the actor is not a valid name",
            Self::OtherActor => "this actor belongs to another user",
            Self::Unknown => "the request was refused",
        }
    }

    /// Compatibility: servers older than the `reason` field send only the text; this is the one
    /// place that recognises it.
    pub fn from_legacy_text(text: &str) -> Option<Self> {
        [Self::OtherProfile, Self::BadActor, Self::OtherActor]
            .into_iter()
            .find(|r| r.text() == text)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InviteAsk {
    pub tenant: String,
    pub user: String,
    #[serde(default)]
    pub hours: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invited {
    pub code: String,
    pub user: String,
    pub tenant: String,
    pub expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TenantAsk {
    pub tenant: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Members {
    pub tenant: String,
    pub kind: String,
    pub members: Vec<Member>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinAsk {
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Joined {
    pub tenant: String,
    pub tenants: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevokeAsk {
    pub tenant: String,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revoked {
    pub tenant: String,
    pub target: Target,
    pub changed: bool,
}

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

pub fn personal(user: &str) -> String {
    format!("personal:{user}")
}
