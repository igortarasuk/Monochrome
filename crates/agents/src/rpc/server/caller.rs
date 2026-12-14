use mono_core::domain::SessionId;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::broker::proof;
use crate::rpc::proto::{Method, RpcError, SESSION, TOKEN};

pub(crate) const NOT_PROVEN: &str =
    "the session is not proven: a call that names a session must come from that session";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Caller {
    session: Option<SessionId>,
}

impl Caller {
    #[cfg(test)]
    pub(super) const ENGINEER: Self = Self { session: None };

    pub(super) fn session(self) -> Option<SessionId> {
        self.session
    }

    pub(super) fn span(self) -> tracing::Span {
        self.session.map_or_else(tracing::Span::none, |id| {
            mono_core::logging::session_span(id.0, None::<&str>)
        })
    }
}

#[cfg(test)]
pub(super) fn proven(method: &str, params: &mut Map<String, Value>) -> Caller {
    let claim = params.get(SESSION).and_then(Value::as_str);
    if let Some(p) = claim.and_then(proof::mint) {
        params.insert(TOKEN.into(), Value::String(p.expose().to_owned()));
    }
    let spec = crate::rpc::proto::method(method).expect("a known method");
    verify(spec, params).expect("a proven caller")
}

pub(super) fn verify(spec: &Method, params: &mut Map<String, Value>) -> Result<Caller, RpcError> {
    let token = match params.remove(TOKEN) {
        Some(Value::String(t)) => Some(Zeroizing::new(t)),
        _ => None,
    };
    let claim = params.remove(SESSION).filter(|v| !v.is_null());
    let Some(claim) = claim.filter(|_| spec.takes_session()) else {
        return Ok(Caller { session: None });
    };
    let session: SessionId = serde_json::from_value(claim)
        .map_err(|_| RpcError::invalid_params("parameter `session` has the wrong shape"))?;
    let proven = token
        .as_deref()
        .is_some_and(|t| proof::holds(&session.0.to_string(), t));
    if !proven {
        tracing::warn!(
            method = spec.name,
            "a call named a session it did not prove"
        );
        return Err(RpcError::refused(NOT_PROVEN));
    }
    Ok(Caller {
        session: Some(session),
    })
}
