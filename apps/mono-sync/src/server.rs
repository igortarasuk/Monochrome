use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use rustls::RootCertStore;
use rustls::server::WebPkiClientVerifier;
use serde::Serialize;
use serde::de::DeserializeOwned;
use time::OffsetDateTime;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use crate::pki::{self, Ca};
use crate::proto::{
    self, Enroll, Enrolled, InviteAsk, JoinAsk, LeaseAsk, Leased, Pull, Pulled, Push, Pushed,
    Reason, Refusal, RevokeAsk, TenantAsk, Whoami,
};
use crate::store::{Device, Directory, Lease, LeaseError, SqliteLogs, StoreError, TenantLog};

pub const DIRECTORY: &str = "server.db";
pub const TENANTS: &str = "tenants";
const CA_NAME: &str = "Monochrome sync CA";
const HANDSHAKE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub data: PathBuf,
    pub listen: SocketAddr,
    pub hosts: Vec<String>,
}

pub struct State {
    ca: Ca,
    dir: Directory,
    logs: Box<dyn TenantLog>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("State")
    }
}

impl State {
    pub fn open(data: &std::path::Path, now: OffsetDateTime) -> anyhow::Result<Self> {
        Self::open_for(data, &[], now)
    }

    pub fn open_for(
        data: &std::path::Path,
        hosts: &[String],
        now: OffsetDateTime,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            ca: Ca::open_or_create_for(data, (CA_NAME, hosts), now)?,
            dir: Directory::open(&data.join(DIRECTORY))?,
            logs: Box::new(SqliteLogs::new(&data.join(TENANTS))?),
        })
    }

    pub fn directory(&self) -> &Directory {
        &self.dir
    }

    pub fn ca(&self) -> &Ca {
        &self.ca
    }
}

#[derive(Debug)]
pub struct Running {
    pub addr: SocketAddr,
    pub ca_pem: String,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl Running {
    pub async fn stop(mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        let _ = (&mut self.task).await;
    }
}

pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn tls(state: &State, hosts: &[String], now: OffsetDateTime) -> anyhow::Result<TlsAcceptor> {
    let leaf = state.ca.server(hosts, now)?;
    let mut roots = RootCertStore::empty();
    for c in pki::certs(state.ca.pem())? {
        roots.add(c)?;
    }
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
        .allow_unauthenticated()
        .build()?;
    let mut chain = pki::certs(&leaf.cert_pem)?;
    chain.extend(pki::certs(state.ca.pem())?);
    let config = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, pki::key(&leaf.key_pem)?)?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

pub async fn start(cfg: Config) -> anyhow::Result<Running> {
    let now = OffsetDateTime::now_utc();
    let state = Arc::new(State::open_for(&cfg.data, &cfg.hosts, now)?);
    let acceptor = tls(&state, &cfg.hosts, now)?;
    let listener = TcpListener::bind(cfg.listen).await?;
    let addr = listener.local_addr()?;
    let ca_pem = state.ca.pem().to_owned();
    let gate = crate::allow::Gate::new(&state.dir);
    let (stop, mut stopped) = oneshot::channel();
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                accepted = listener.accept() => {
                    let Ok((tcp, peer)) = accepted else { continue };
                    if !gate.admits(&state.dir, peer.ip()) {
                        tracing::warn!(addr = %peer.ip(), "refused by the IP allow list");
                        drop(tcp);
                        continue;
                    }
                    tokio::spawn(serve(acceptor.clone(), state.clone(), tcp));
                }
            }
        }
    });
    Ok(Running {
        addr,
        ca_pem,
        stop: Some(stop),
        task,
    })
}

async fn serve(acceptor: TlsAcceptor, state: Arc<State>, tcp: tokio::net::TcpStream) {
    let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE_WAIT, acceptor.accept(tcp)).await else {
        return;
    };
    let device = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .and_then(pki::common_name);
    let svc = service_fn(move |req| {
        let (state, device) = (state.clone(), device.clone());
        async move { Ok::<_, std::convert::Infallible>(handle(state, device, req).await) }
    });
    let _ = http1::Builder::new()
        .serve_connection(TokioIo::new(tls), svc)
        .await;
}

type Reply = Response<Full<Bytes>>;

#[derive(Debug)]
struct Refuse {
    status: StatusCode,
    why: String,
    reason: Option<Reason>,
}

impl Refuse {
    fn reply(self) -> Reply {
        json(
            self.status,
            &Refusal {
                error: self.why,
                reason: self.reason,
            },
        )
    }
}

fn json(status: StatusCode, body: &impl Serialize) -> Reply {
    let bytes = serde_json::to_vec(body).unwrap_or_default();
    let mut r = Response::new(Full::new(Bytes::from(bytes)));
    *r.status_mut() = status;
    r.headers_mut().insert(
        hyper::header::CONTENT_TYPE,
        hyper::header::HeaderValue::from_static("application/json"),
    );
    r
}

fn refuse(status: StatusCode, why: &str) -> Refuse {
    Refuse {
        status,
        why: why.to_owned(),
        reason: None,
    }
}

fn from_store(e: &StoreError) -> Refuse {
    match e {
        StoreError::Refused(why) => refuse(StatusCode::FORBIDDEN, why),
        StoreError::Declined(reason) => Refuse {
            reason: Some(*reason),
            ..refuse(StatusCode::FORBIDDEN, reason.text())
        },
        other => {
            tracing::warn!("sync store failed: {other}");
            refuse(StatusCode::INTERNAL_SERVER_ERROR, "the server store failed")
        }
    }
}

async fn body<T: DeserializeOwned>(req: Request<Incoming>) -> Result<T, Refuse> {
    let got = Limited::new(req.into_body(), proto::BODY_MAX)
        .collect()
        .await
        .map_err(|_| refuse(StatusCode::PAYLOAD_TOO_LARGE, "the body is too large"))?;
    serde_json::from_slice(&got.to_bytes())
        .map_err(|_| refuse(StatusCode::BAD_REQUEST, "the body is not the expected JSON"))
}

type Job = Box<dyn FnOnce(&State) -> Result<Reply, Refuse> + Send>;

async fn blocking(state: Arc<State>, f: Job) -> Result<Reply, Refuse> {
    tokio::task::spawn_blocking(move || f(&state))
        .await
        .unwrap_or_else(|_| {
            Err(refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the handler failed",
            ))
        })
}

async fn handle(state: Arc<State>, device: Option<String>, req: Request<Incoming>) -> Reply {
    route(state, device, req)
        .await
        .unwrap_or_else(Refuse::reply)
}

async fn route(
    state: Arc<State>,
    device: Option<String>,
    req: Request<Incoming>,
) -> Result<Reply, Refuse> {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let who = device;
    match (method, path.as_str()) {
        (Method::POST, proto::ENROLL) => {
            let e: Enroll = body(req).await?;
            blocking(state, Box::new(move |s| enroll(s, &e))).await
        }
        (Method::GET, proto::WHOAMI) => {
            blocking(
                state,
                Box::new(move |s| whoami(s, &authed(s, who.as_deref())?)),
            )
            .await
        }
        (Method::POST, proto::PUSH) => {
            let p: Push = body(req).await?;
            blocking(
                state,
                Box::new(move |s| push(s, &authed(s, who.as_deref())?, &p)),
            )
            .await
        }
        (
            Method::POST,
            path @ (proto::LEASE_ACQUIRE
            | proto::LEASE_RENEW
            | proto::LEASE_RELEASE
            | proto::LEASE_STATE),
        ) => {
            let ask: LeaseAsk = body(req).await?;
            let path = path.to_owned();
            blocking(
                state,
                Box::new(move |s| lease(s, &authed(s, who.as_deref())?, &path, &ask)),
            )
            .await
        }
        (Method::POST, proto::PULL) => {
            let p: Pull = body(req).await?;
            blocking(
                state,
                Box::new(move |s| pull(s, &authed(s, who.as_deref())?, &p)),
            )
            .await
        }
        (Method::POST, proto::TENANT_INVITE) => {
            let a: InviteAsk = body(req).await?;
            blocking(
                state,
                Box::new(move |s| admin::invite(s, &authed(s, who.as_deref())?, &a)),
            )
            .await
        }
        (Method::POST, proto::TENANT_MEMBERS) => {
            let a: TenantAsk = body(req).await?;
            blocking(
                state,
                Box::new(move |s| admin::members(s, &authed(s, who.as_deref())?, &a)),
            )
            .await
        }
        (Method::POST, proto::TENANT_JOIN) => {
            let a: JoinAsk = body(req).await?;
            blocking(
                state,
                Box::new(move |s| admin::join(s, &authed(s, who.as_deref())?, &a)),
            )
            .await
        }
        (Method::POST, proto::TENANT_REVOKE) => {
            let a: RevokeAsk = body(req).await?;
            blocking(
                state,
                Box::new(move |s| admin::revoke(s, &authed(s, who.as_deref())?, &a)),
            )
            .await
        }
        _ => Err(refuse(StatusCode::NOT_FOUND, "no such route")),
    }
}

fn authed(state: &State, device: Option<&str>) -> Result<Device, Refuse> {
    let id = device
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "a device certificate is required"))?;
    match state.dir.device(id) {
        Ok(Some(d)) if !d.revoked => Ok(d),
        Ok(Some(_)) => Err(refuse(StatusCode::FORBIDDEN, "the device is revoked")),
        Ok(None) => Err(refuse(StatusCode::FORBIDDEN, "the device is not enrolled")),
        Err(e) => Err(from_store(&e)),
    }
}

fn enroll(state: &State, e: &Enroll) -> Result<Reply, Refuse> {
    let now = OffsetDateTime::now_utc();
    pki::check_request(&e.csr_pem).map_err(|_| {
        refuse(
            StatusCode::BAD_REQUEST,
            "the certificate request is not valid",
        )
    })?;
    let device = state
        .dir
        .enroll(&e.code, (&e.actor, &e.profile), now)
        .map_err(|err| from_store(&err))?;
    let cert_pem = state
        .ca
        .sign_device(&e.csr_pem, &device.id, now)
        .map_err(|err| {
            tracing::warn!("device certificate not signed: {err}");
            refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the certificate was not signed",
            )
        })?;
    let tenants = state
        .dir
        .tenants_of(&device.user)
        .map_err(|err| from_store(&err))?;
    Ok(json(
        StatusCode::OK,
        &Enrolled {
            device: device.id,
            user: device.user,
            cert_pem,
            ca_pem: state.ca.pem().to_owned(),
            tenants,
        },
    ))
}

fn whoami(state: &State, d: &Device) -> Result<Reply, Refuse> {
    let tenants = state.dir.tenants_for(d).map_err(|e| from_store(&e))?;
    Ok(json(
        StatusCode::OK,
        &Whoami {
            device: d.id.clone(),
            user: d.user.clone(),
            tenants,
        },
    ))
}

fn member(state: &State, d: &Device, tenant: &str) -> Result<(), Refuse> {
    match state.dir.allowed(tenant, d) {
        Ok(true) => Ok(()),
        Ok(false) => Err(refuse(
            StatusCode::FORBIDDEN,
            "the device's user is not in this tenant",
        )),
        Err(e) => Err(from_store(&e)),
    }
}

fn stamp(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

fn leased(l: &Lease, now: OffsetDateTime) -> Leased {
    Leased {
        device: l.device.clone(),
        fencing: l.fencing,
        expires_at: stamp(l.expires_at),
        live: l.live(now),
    }
}

fn conflict(e: &LeaseError) -> Refuse {
    refuse(StatusCode::CONFLICT, &e.to_string())
}

fn lease(state: &State, d: &Device, path: &str, ask: &LeaseAsk) -> Result<Reply, Refuse> {
    member(state, d, &ask.tenant)?;
    let now = OffsetDateTime::now_utc();
    let secs = if ask.ttl_secs == 0 {
        proto::TTL_DEFAULT
    } else {
        ask.ttl_secs
    };
    let ttl = time::Duration::seconds(
        i64::try_from(secs.clamp(proto::TTL_MIN, proto::TTL_MAX)).unwrap_or(60),
    );
    let key = (ask.tenant.as_str(), ask.session.as_str());
    let fencing = || {
        ask.fencing
            .ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "the fencing number is required"))
    };
    let dir = &state.dir;
    let got = match path {
        proto::LEASE_ACQUIRE => dir.acquire(key, &d.id, now, ttl),
        proto::LEASE_RENEW => dir.renew(key, &d.id, fencing()?, (now, ttl)),
        proto::LEASE_RELEASE => dir.release(key, &d.id, fencing()?, now).map(|r| {
            r.and_then(|()| {
                dir.lease(key.0, key.1)
                    .ok()
                    .flatten()
                    .ok_or(LeaseError::Stale)
            })
        }),
        _ => {
            return match dir.lease(key.0, key.1).map_err(|e| from_store(&e))? {
                Some(l) => Ok(json(StatusCode::OK, &leased(&l, now))),
                None => Err(refuse(StatusCode::NOT_FOUND, "the session has no lease")),
            };
        }
    };
    match got.map_err(|e| from_store(&e))? {
        Ok(l) => Ok(json(StatusCode::OK, &leased(&l, now))),
        Err(e) => Err(conflict(&e)),
    }
}

fn push(state: &State, d: &Device, p: &Push) -> Result<Reply, Refuse> {
    member(state, d, &p.tenant)?;
    if let Some(f) = &p.fence {
        let now = OffsetDateTime::now_utc();
        let key = (p.tenant.as_str(), f.session.as_str());
        if let Err(e) = state
            .dir
            .check(key, &d.id, f.fencing, now)
            .map_err(|e| from_store(&e))?
        {
            return Err(conflict(&e));
        }
    }
    if p.rows.iter().any(|r| r.actor != d.actor) {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "a device pushes only its own actor's rows",
        ));
    }
    let stored = state
        .logs
        .append(&p.tenant, &d.id, &p.rows, OffsetDateTime::now_utc())
        .map_err(|e| from_store(&e))?;
    Ok(json(
        StatusCode::OK,
        &Pushed {
            stored,
            known: p.rows.len() - stored,
        },
    ))
}

fn pull(state: &State, d: &Device, p: &Pull) -> Result<Reply, Refuse> {
    member(state, d, &p.tenant)?;
    let limit = p.limit.unwrap_or(proto::PULL_MAX).clamp(1, proto::PULL_MAX);
    let (mut rows, mut more) = state
        .logs
        .since(&p.tenant, &p.after, limit)
        .map_err(|e| from_store(&e))?;
    let mut size = 0;
    let fits = rows.iter().position(|r| {
        size += serde_json::to_vec(r).map_or(0, |v| v.len());
        size > proto::BODY_MAX / 2
    });
    if let Some(at) = fits {
        rows.truncate(at.max(1));
        more = true;
    }
    for r in &mut rows {
        let by = r.origin.take().unwrap_or_default();
        let user = state.dir.device(&by).ok().flatten().map(|d| d.user);
        r.origin = Some(format!("{} · {by}", user.unwrap_or_default()));
    }
    Ok(json(StatusCode::OK, &Pulled { rows, more }))
}

mod admin;

#[cfg(test)]
mod tests;
