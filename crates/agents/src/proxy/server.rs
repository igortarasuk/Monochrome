use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::{HeaderMap, Method, Request, Response, StatusCode, Uri, header};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde_json::json;
use sha2::Digest as _;
use tokio::sync::mpsc;

use super::record::{self, Got, Sent, Who};
use super::rewrite::{self, BodyHit};
use super::{BODY_MAX, LiveRules, Setup, Timeouts, current};
use crate::audit::AuditStore;
use crate::audit::store::TRAFFIC_MAX;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const HEADER_READ: std::time::Duration = std::time::Duration::from_secs(30);
pub(crate) type Body = BoxBody<Bytes, BoxError>;

const HOP: [&str; 7] = [
    "connection",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

#[derive(Default)]
struct Prev {
    digests: Vec<[u8; 32]>,
    event: Option<i64>,
}

pub(crate) struct State {
    session: String,
    repo: Option<String>,
    upstream: String,
    rules: LiveRules,
    archive: Option<Arc<AuditStore>>,
    timeouts: Timeouts,
    client: Client<HttpsConnector<HttpConnector>, Body>,
    prev: Mutex<Prev>,
    prefix: String,
    pub(crate) requests: Arc<AtomicU64>,
    pub(crate) tees: Arc<Mutex<tokio::task::JoinSet<()>>>,
}

impl State {
    pub(crate) fn new(
        setup: Setup,
        archive: Option<Arc<AuditStore>>,
        timeouts: Timeouts,
        prefix: String,
    ) -> Result<Self, String> {
        plain_only_to_loopback(&setup.upstream)?;
        let mut http = HttpConnector::new();
        http.set_connect_timeout(Some(timeouts.connect));
        http.enforce_http(false);
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_webpki_roots()
            .https_or_http()
            .enable_http1()
            .wrap_connector(http);
        let client = Client::builder(TokioExecutor::new()).build(https);
        target(&setup.upstream, "/")?;
        Ok(Self {
            session: setup.session,
            repo: setup.repo,
            upstream: setup.upstream,
            rules: setup.rules,
            archive,
            timeouts,
            client,
            prev: Mutex::new(Prev::default()),
            prefix,
            requests: Arc::default(),
            tees: Arc::default(),
        })
    }

    fn who(&self) -> Who<'_> {
        Who {
            session: &self.session,
            repo: self.repo.as_deref(),
        }
    }
}

fn plain_only_to_loopback(upstream: &str) -> Result<(), String> {
    match upstream.strip_prefix("http://") {
        Some(rest) if !mono_core::settings::loopback(rest.split('/').next().unwrap_or("")) => {
            Err("plain http upstream only on this machine; use https".into())
        }
        _ => Ok(()),
    }
}

pub(crate) fn target(upstream: &str, path_query: &str) -> Result<Uri, String> {
    format!("{}{path_query}", upstream.trim_end_matches('/'))
        .parse()
        .map_err(|_| "the upstream setting is not a usable URL".to_owned())
}

pub(crate) async fn serve(listener: std::net::TcpListener, state: Arc<State>, alive: Arc<()>) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("proxy listener not started: {:?}", e.kind());
            return;
        }
    };
    let held = (listener, alive);
    let mut conns = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            accepted = held.0.accept() => match accepted {
                Ok((sock, _)) => {
                    let st = state.clone();
                    conns.spawn(async move {
                        let svc = hyper::service::service_fn(move |req| {
                            let st = st.clone();
                            async move { Ok::<_, Infallible>(handle(st, req).await) }
                        });
                        let _ = hyper::server::conn::http1::Builder::new()
                            .timer(hyper_util::rt::TokioTimer::new())
                            .header_read_timeout(HEADER_READ)
                            .serve_connection(TokioIo::new(sock), svc)
                            .await;
                    });
                }
                Err(e) => {
                    tracing::warn!("proxy accept failed: {:?}", e.kind());
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            },
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
}

fn error(status: StatusCode, kind: &str, message: &str) -> Response<Body> {
    let body = json!({"type": "error", "error": {"type": kind, "message": message}}).to_string();
    let mut r = Response::new(full(Bytes::from(body)));
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    r
}

fn full(bytes: Bytes) -> Body {
    Full::new(bytes).map_err(|never| match never {}).boxed()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

pub(crate) const UNPARSED: &str = "unparsed";

enum Plan {
    Send { body: Bytes, event: Option<i64> },
    Refuse(Response<Body>),
}

fn prepare(
    st: &State,
    method: &str,
    path: &str,
    heads: Vec<(String, String)>,
    bytes: &Bytes,
) -> Plan {
    let rules = current(&st.rules);
    let w = rewrite::apply(bytes, &rules, st.repo.as_deref());
    let who = st.who();
    let archive = st.archive.as_deref();
    if w.unparsed {
        let sent = Sent {
            method,
            path,
            headers: heads,
            body: None,
            hits: &[],
            omitted: None,
            size: bytes.len(),
            outcome: "denied",
            rule: Some(UNPARSED),
            thinking_unmasked: 0,
            parts: None,
        };
        record::request(archive, &who, &sent);
        let msg = "Monochrome refused a request body it could not read as JSON";
        return Plan::Refuse(error(StatusCode::BAD_REQUEST, "invalid_request_error", msg));
    }
    if let Some((rule, excerpt)) = &w.denied {
        let sent = Sent {
            method,
            path,
            headers: heads,
            body: None,
            hits: &w.hits,
            omitted: None,
            size: bytes.len(),
            outcome: "denied",
            rule: Some(rule),
            thinking_unmasked: w.thinking_unmasked,
            parts: None,
        };
        let id = record::request(archive, &who, &sent);
        record::hits(archive, &who, id, &w.hits);
        let msg = format!("Monochrome refused this request: rule {rule} matched \"{excerpt}\"");
        return Plan::Refuse(error(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            &msg,
        ));
    }
    let body: Bytes = w.body.clone().map_or_else(|| bytes.clone(), Bytes::from);
    let digests: Vec<[u8; 32]> = w
        .messages
        .iter()
        .map(|(s, e)| sha2::Sha256::digest(&w.stored[*s..*e]).into())
        .collect();
    let (stored, kept, omitted) = {
        let prev = st.prev.lock().unwrap_or_else(PoisonError::into_inner);
        omit(&w.stored, &w.messages, &w.hits, &prev, &digests)
    };
    let text = String::from_utf8_lossy(&stored);
    let sent = Sent {
        method,
        path,
        headers: heads,
        body: Some(&text),
        hits: &kept,
        omitted,
        size: body.len(),
        outcome: "allowed",
        rule: None,
        thinking_unmasked: w.thinking_unmasked,
        parts: super::parts::of(&w.stored),
    };
    let event = record::request(archive, &who, &sent);
    record::hits(archive, &who, event, &kept);
    *st.prev.lock().unwrap_or_else(PoisonError::into_inner) = Prev { digests, event };
    Plan::Send { body, event }
}

fn omit(
    body: &[u8],
    messages: &[(usize, usize)],
    hits: &[BodyHit],
    prev: &Prev,
    digests: &[[u8; 32]],
) -> (Vec<u8>, Vec<BodyHit>, Option<(usize, i64)>) {
    let same = digests
        .iter()
        .zip(&prev.digests)
        .take_while(|(a, b)| a == b)
        .count();
    let (Some(previous), true) = (prev.event, same > 0) else {
        return (body.to_vec(), hits.to_vec(), None);
    };
    let from = messages[0].0;
    let to = messages.get(same).map_or(messages[same - 1].1, |m| m.0);
    let mut stored = body[..from].to_vec();
    stored.extend_from_slice(&body[to..]);
    let cut = to - from;
    let kept = hits
        .iter()
        .filter(|h| h.hit.start < from || h.hit.start >= to)
        .map(|h| {
            let mut h = h.clone();
            if h.hit.start >= to {
                h.hit.start -= cut;
            }
            h
        })
        .collect();
    (stored, kept, Some((same, previous)))
}

fn forward_headers(from: &HeaderMap, to: &mut HeaderMap, length: Option<usize>) {
    for (k, v) in from {
        let name = k.as_str();
        if name == "host" || HOP.contains(&name) {
            continue;
        }
        if length.is_some() && k == header::CONTENT_LENGTH {
            continue;
        }
        to.append(k.clone(), v.clone());
    }
    if let Some(n) = length {
        to.insert(header::CONTENT_LENGTH, header::HeaderValue::from(n));
    }
}

async fn handle(st: Arc<State>, req: Request<Incoming>) -> Response<Body> {
    let (parts, body) = req.into_parts();
    let asked = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    let Some(path) = asked
        .strip_prefix(st.prefix.as_str())
        .filter(|rest| rest.starts_with('/'))
        .map(str::to_owned)
    else {
        return error(StatusCode::NOT_FOUND, "not_found_error", "not found");
    };
    st.requests.fetch_add(1, Ordering::SeqCst);
    let api_path = path.split('?').next().unwrap_or_default();
    let method = parts.method.to_string();
    let heads = record::headers(&parts.headers);
    let Ok(uri) = target(&st.upstream, &path) else {
        return error(
            StatusCode::BAD_GATEWAY,
            "api_error",
            "Monochrome proxy: bad upstream",
        );
    };
    let messages = parts.method == Method::POST
        && (api_path == "/v1/messages" || api_path.starts_with("/v1/messages/"));
    let (out, length, event) = if messages {
        let bytes = match Limited::new(body, BODY_MAX).collect().await {
            Ok(c) => c.to_bytes(),
            Err(e) if e.is::<http_body_util::LengthLimitError>() => {
                return refuse_large(&st, &method, &path, heads).await;
            }
            Err(_) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request_error",
                    "body not read",
                );
            }
        };
        let st2 = st.clone();
        let (m, p) = (method.clone(), path.clone());
        let plan = blocking(move || prepare(&st2, &m, &p, heads, &bytes)).await;
        match plan {
            Some(Plan::Send { body, event }) => {
                let n = body.len();
                (full(body), Some(n), event)
            }
            Some(Plan::Refuse(r)) => return r,
            None => {
                return error(
                    StatusCode::BAD_GATEWAY,
                    "api_error",
                    "Monochrome proxy failed",
                );
            }
        }
    } else {
        let st2 = st.clone();
        let (m, p) = (method.clone(), path.clone());
        let size = parts
            .headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()?.parse().ok())
            .unwrap_or(0);
        let event = blocking(move || {
            let sent = Sent {
                method: &m,
                path: &p,
                headers: heads,
                body: None,
                hits: &[],
                omitted: None,
                size,
                outcome: "allowed",
                rule: None,
                thinking_unmasked: 0,
                parts: None,
            };
            record::request(st2.archive.as_deref(), &st2.who(), &sent)
        })
        .await
        .flatten();
        (
            body.map_err(|e| Box::new(e) as BoxError).boxed(),
            None,
            event,
        )
    };
    let mut up = Request::new(out);
    *up.method_mut() = parts.method.clone();
    *up.uri_mut() = uri;
    forward_headers(&parts.headers, up.headers_mut(), length);
    let answer = tokio::time::timeout(st.timeouts.idle, st.client.request(up)).await;
    let resp = match answer {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return upstream_down(&st, event, &upstream_error(&e)).await,
        Err(_) => return upstream_down(&st, event, "no answer within the idle timeout").await,
    };
    stream_back(st, event, resp)
}

fn upstream_error(e: &hyper_util::client::legacy::Error) -> String {
    if e.is_connect() {
        "cannot connect to the upstream".into()
    } else {
        "the upstream connection failed".into()
    }
}

async fn upstream_down(st: &Arc<State>, event: Option<i64>, why: &str) -> Response<Body> {
    let st2 = st.clone();
    let w = why.to_owned();
    blocking(move || record::failure(st2.archive.as_deref(), &st2.who(), event, &w)).await;
    error(
        StatusCode::BAD_GATEWAY,
        "api_error",
        &format!("Monochrome proxy: {why}"),
    )
}

async fn refuse_large(
    st: &Arc<State>,
    method: &str,
    path: &str,
    heads: Vec<(String, String)>,
) -> Response<Body> {
    let st2 = st.clone();
    let (m, p) = (method.to_owned(), path.to_owned());
    blocking(move || {
        let sent = Sent {
            method: &m,
            path: &p,
            headers: heads,
            body: None,
            hits: &[],
            omitted: None,
            size: BODY_MAX,
            outcome: "denied",
            rule: Some("body-limit"),
            thinking_unmasked: 0,
            parts: None,
        };
        record::request(st2.archive.as_deref(), &st2.who(), &sent)
    })
    .await;
    error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "request_too_large",
        "Monochrome refused a request body above 64 MiB",
    )
}

fn stream_back(st: Arc<State>, event: Option<i64>, resp: Response<Incoming>) -> Response<Body> {
    let (parts, mut body) = resp.into_parts();
    let (tx, rx) = mpsc::channel::<Result<Frame<Bytes>, BoxError>>(32);
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let mut got = Got {
        status: parts.status.as_u16(),
        headers: record::headers(&parts.headers),
        encoding: header("content-encoding"),
        request_id: header("request-id"),
        kept: Vec::new(),
        total: 0,
        failed: None,
    };
    let idle = st.timeouts.idle;
    let tees = st.tees.clone();
    let tee = async move {
        loop {
            match tokio::time::timeout(idle, body.frame()).await {
                Ok(None) => break,
                Ok(Some(Ok(frame))) => {
                    if let Some(d) = frame.data_ref() {
                        got.total += u64::try_from(d.len()).unwrap_or(0);
                        let room = TRAFFIC_MAX.saturating_sub(got.kept.len());
                        got.kept.extend_from_slice(&d[..d.len().min(room)]);
                    }
                    if tx.send(Ok(frame)).await.is_err() {
                        got.failed = Some("the harness closed the stream".into());
                        break;
                    }
                }
                Ok(Some(Err(e))) => {
                    got.failed = Some("the upstream stream broke".into());
                    let _ = tx.send(Err(Box::new(e))).await;
                    break;
                }
                Err(_) => {
                    got.failed = Some("no bytes within the idle timeout".into());
                    let _ = tx.send(Err("upstream idle".into())).await;
                    break;
                }
            }
        }
        drop(tx);
        blocking(move || {
            let rules = current(&st.rules);
            record::response(st.archive.as_deref(), &st.who(), event, got, &rules)
        })
        .await;
    };
    {
        let mut set = tees.lock().unwrap_or_else(PoisonError::into_inner);
        while set.try_join_next().is_some() {}
        set.spawn(tee);
    }
    Response::from_parts(parts, Chan(rx).boxed())
}

struct Chan(mpsc::Receiver<Result<Frame<Bytes>, BoxError>>);

impl hyper::body::Body for Chan {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        self.0.poll_recv(cx)
    }
}

#[cfg(test)]
mod tests;
