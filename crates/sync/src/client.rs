use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use rustls::RootCertStore;
use rustls::pki_types::ServerName;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::pki::{self, PkiError};
use crate::proto::{
    self, Enroll, Enrolled, Fence, InviteAsk, Invited, JoinAsk, Joined, LeaseAsk, Leased, Members,
    Pull, Pulled, Push, Pushed, Reason, Refusal, RevokeAsk, Revoked, Row, TenantAsk, Whoami,
};

pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("the server refused ({status}): {why}")]
    Refused {
        status: u16,
        why: String,
        reason: Option<Reason>,
    },
    #[error("tls: {0}")]
    Tls(#[from] rustls::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("http: {0}")]
    Http(#[from] hyper::Error),
    #[error("{0}")]
    Pki(#[from] PkiError),
    #[error("{0}")]
    Bad(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub addr: String,
    pub name: String,
    pub ca_pem: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    pub device: String,
    pub user: String,
    pub actor: String,
    pub key_pem: String,
    pub cert_pem: String,
    pub tenants: Vec<String>,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("device", &self.device)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

fn roots(ca_pem: &str) -> Result<RootCertStore, ClientError> {
    let mut roots = RootCertStore::empty();
    for c in pki::certs(ca_pem)? {
        roots.add(c)?;
    }
    Ok(roots)
}

pub fn anonymous(ep: &Endpoint) -> Result<rustls::ClientConfig, ClientError> {
    Ok(rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots(&ep.ca_pem)?)
        .with_no_client_auth())
}

fn signed(ep: &Endpoint, id: &Identity) -> Result<rustls::ClientConfig, ClientError> {
    Ok(rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots(&ep.ca_pem)?)
        .with_client_auth_cert(pki::certs(&id.cert_pem)?, pki::key(&id.key_pem)?)?)
}

pub const CONNECT_WAIT: Duration = Duration::from_secs(10);
pub const CALL_WAIT: Duration = Duration::from_secs(60);

fn timed_out(what: &str) -> ClientError {
    ClientError::Io(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        format!("the server did not answer the {what} in time"),
    ))
}

async fn call<T: DeserializeOwned>(
    (config, wait): (Arc<rustls::ClientConfig>, Wait),
    ep: &Endpoint,
    (method, path): (Method, &str),
    body: Option<Vec<u8>>,
) -> Result<T, ClientError> {
    tokio::time::timeout(wait.call, exchange(config, wait, ep, (method, path), body))
        .await
        .map_err(|_| timed_out("request"))?
}

async fn exchange<T: DeserializeOwned>(
    config: Arc<rustls::ClientConfig>,
    wait: Wait,
    ep: &Endpoint,
    (method, path): (Method, &str),
    body: Option<Vec<u8>>,
) -> Result<T, ClientError> {
    let name = ServerName::try_from(ep.name.clone())
        .map_err(|_| ClientError::Bad(format!("{} is not a server name", ep.name)))?;
    let tls = tokio::time::timeout(wait.connect, async {
        let tcp = TcpStream::connect(&ep.addr).await?;
        TlsConnector::from(config).connect(name, tcp).await
    })
    .await
    .map_err(|_| timed_out("connection"))??;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await?;
    tokio::spawn(conn);
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(hyper::header::HOST, ep.name.as_str())
        .header(hyper::header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body.unwrap_or_default())))
        .map_err(|e| ClientError::Bad(e.to_string()))?;
    let resp = sender.send_request(req).await?;
    let status = resp.status();
    let got = Limited::new(resp.into_body(), proto::BODY_MAX)
        .collect()
        .await
        .map_err(|e| ClientError::Bad(e.to_string()))?
        .to_bytes();
    if status != StatusCode::OK {
        return Err(refused(status.as_u16(), &got));
    }
    serde_json::from_slice(&got).map_err(|e| ClientError::Bad(e.to_string()))
}

fn refused(status: u16, body: &[u8]) -> ClientError {
    let (why, reason) = serde_json::from_slice::<Refusal>(body).map_or_else(
        |_| (String::from_utf8_lossy(body).into_owned(), None),
        |r| (r.error, r.reason),
    );
    let reason = reason.or_else(|| Reason::from_legacy_text(&why));
    ClientError::Refused {
        status,
        why,
        reason,
    }
}

impl ClientError {
    pub const fn reason(&self) -> Option<Reason> {
        match self {
            Self::Refused { reason, .. } => *reason,
            _ => None,
        }
    }
}

fn json(body: &impl Serialize) -> Result<Vec<u8>, ClientError> {
    serde_json::to_vec(body).map_err(|e| ClientError::Bad(e.to_string()))
}

pub async fn enroll(
    ep: &Endpoint,
    code: &str,
    (actor, profile): (&str, &str),
) -> Result<Identity, ClientError> {
    let request = pki::device_request()?;
    let ask = Enroll {
        code: code.to_owned(),
        actor: actor.to_owned(),
        csr_pem: request.csr_pem,
        profile: profile.to_owned(),
    };
    let config = Arc::new(anonymous(ep)?);
    let got: Enrolled = call(
        (config, Wait::default()),
        ep,
        (Method::POST, proto::ENROLL),
        Some(json(&ask)?),
    )
    .await?;
    Ok(Identity {
        device: got.device,
        user: got.user,
        actor: actor.to_owned(),
        key_pem: request.key_pem,
        cert_pem: got.cert_pem,
        tenants: got.tenants,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait {
    pub connect: Duration,
    pub call: Duration,
}

impl Default for Wait {
    fn default() -> Self {
        Self {
            connect: CONNECT_WAIT,
            call: CALL_WAIT,
        }
    }
}

#[derive(Clone)]
pub struct Client {
    ep: Endpoint,
    config: Arc<rustls::ClientConfig>,
    wait: Wait,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("ep", &self.ep)
            .finish_non_exhaustive()
    }
}

impl Client {
    pub fn new(ep: Endpoint, id: &Identity) -> Result<Self, ClientError> {
        let config = Arc::new(signed(&ep, id)?);
        Ok(Self {
            ep,
            config,
            wait: Wait::default(),
        })
    }

    pub fn anonymous(ep: Endpoint) -> Result<Self, ClientError> {
        let config = Arc::new(anonymous(&ep)?);
        Ok(Self {
            ep,
            config,
            wait: Wait::default(),
        })
    }

    #[must_use]
    pub fn waiting(self, wait: Wait) -> Self {
        Self { wait, ..self }
    }

    fn with(&self) -> (Arc<rustls::ClientConfig>, Wait) {
        (self.config.clone(), self.wait)
    }

    pub async fn whoami(&self) -> Result<Whoami, ClientError> {
        call(self.with(), &self.ep, (Method::GET, proto::WHOAMI), None).await
    }

    pub async fn push(&self, tenant: &str, rows: Vec<Row>) -> Result<Pushed, ClientError> {
        self.push_fenced(tenant, rows, None).await
    }

    pub async fn push_fenced(
        &self,
        tenant: &str,
        rows: Vec<Row>,
        fence: Option<Fence>,
    ) -> Result<Pushed, ClientError> {
        let p = Push {
            tenant: tenant.to_owned(),
            rows,
            fence,
        };
        call(
            self.with(),
            &self.ep,
            (Method::POST, proto::PUSH),
            Some(json(&p)?),
        )
        .await
    }

    pub async fn lease(&self, path: &'static str, ask: &LeaseAsk) -> Result<Leased, ClientError> {
        call(
            self.with(),
            &self.ep,
            (Method::POST, path),
            Some(json(ask)?),
        )
        .await
    }

    pub async fn pull(&self, p: &Pull) -> Result<Pulled, ClientError> {
        call(
            self.with(),
            &self.ep,
            (Method::POST, proto::PULL),
            Some(json(p)?),
        )
        .await
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &'static str,
        body: &impl Serialize,
    ) -> Result<T, ClientError> {
        call(
            self.with(),
            &self.ep,
            (Method::POST, path),
            Some(json(body)?),
        )
        .await
    }

    pub async fn invite(&self, ask: &InviteAsk) -> Result<Invited, ClientError> {
        self.post(proto::TENANT_INVITE, ask).await
    }

    pub async fn members(&self, tenant: &str) -> Result<Members, ClientError> {
        let ask = TenantAsk {
            tenant: tenant.to_owned(),
        };
        self.post(proto::TENANT_MEMBERS, &ask).await
    }

    pub async fn join(&self, code: &str) -> Result<Joined, ClientError> {
        let ask = JoinAsk {
            code: code.to_owned(),
        };
        self.post(proto::TENANT_JOIN, &ask).await
    }

    pub async fn revoke(&self, ask: &RevokeAsk) -> Result<Revoked, ClientError> {
        self.post(proto::TENANT_REVOKE, ask).await
    }
}

#[cfg(test)]
mod tests;
