use std::sync::{Arc, PoisonError};
use std::time::Duration;

use serde_json::{Map, Value};

use super::super::proto::RpcError;
use super::caller::Caller;
use super::{State, blocking, field};
use crate::broker::{ApprovalSink, Decision, PostCard};
use crate::slack::{self, Client, Place};

#[derive(Clone)]
pub struct SlackAccess {
    pub endpoint: String,
    pub asks: Arc<dyn ApprovalSink>,
    pub timeout: Duration,
}

pub(crate) const REFUSED: &str = "the engineer refused the post";
pub(crate) const NO_ANSWER: &str = "no answer to the post request; nothing was posted";
pub(crate) const NOT_ASKED: &str =
    "the post request could not be shown to the engineer; nothing was posted";

fn access(state: &Arc<State>) -> Result<SlackAccess, RpcError> {
    state
        .slack
        .clone()
        .ok_or_else(|| RpcError::internal("slack is not wired in this app"))
}

fn refused(e: impl std::fmt::Display) -> RpcError {
    RpcError::refused(&e.to_string())
}

fn link_of(p: &Map<String, Value>) -> Result<Place, RpcError> {
    let link: String = field(p, "link")?;
    slack::parse_link(&link).map_err(|e| RpcError::invalid_params(&e.to_string()))
}

fn client(state: &Arc<State>, a: &SlackAccess) -> Result<Client, RpcError> {
    let token = {
        let store = state.store.lock().unwrap_or_else(PoisonError::into_inner);
        mono_core::store::secrets::value(store.conn(), slack::TOKEN_NAME)?
    };
    let token = token.filter(|t| !t.trim().is_empty());
    let token = token.ok_or_else(|| RpcError::refused(slack::NO_TOKEN))?;
    Client::new(&a.endpoint, &token).map_err(refused)
}

pub(super) async fn read(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let a = access(state)?;
    let place = link_of(p)?;
    let state = state.clone();
    blocking(move || {
        let c = client(&state, &a)?;
        serde_json::to_value(c.thread(&place).map_err(refused)?)
            .map_err(|e| RpcError::internal(&e.to_string()))
    })
    .await
}

pub(super) fn where_to(p: &Place) -> String {
    match p.root() {
        Some(t) => format!("channel {}, reply in the thread of {t}", p.channel),
        None => format!("channel {}, a new message", p.channel),
    }
}

pub(super) async fn post(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let a = access(state)?;
    let place = link_of(p)?;
    let text: String = field(p, "text")?;
    if text.trim().is_empty() {
        return Err(RpcError::invalid_params("the message is empty"));
    }
    let state = state.clone();
    blocking(move || {
        let c = client(&state, &a)?;
        let card = PostCard {
            service: "Slack".into(),
            place: where_to(&place),
            text: text.clone(),
            session: who.session(),
        };
        match a.asks.ask_post(&card, a.timeout) {
            Decision::Approved | Decision::ApprovedForSession => {}
            Decision::Refused => return Err(RpcError::refused(REFUSED)),
            Decision::TimedOut => return Err(RpcError::refused(NO_ANSWER)),
            Decision::Unavailable | Decision::Unshown | Decision::Closed | Decision::RunEnded => {
                return Err(RpcError::refused(NOT_ASKED));
            }
        }
        serde_json::to_value(c.post(&place, &text).map_err(refused)?)
            .map_err(|e| RpcError::internal(&e.to_string()))
    })
    .await
}

#[cfg(test)]
mod tests;
