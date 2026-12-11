use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(10);
const ATTEMPTS: u32 = 3;
const BACKOFF: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    fn scrub(&self, text: &str) -> String {
        if self.0.is_empty() {
            return text.to_owned();
        }
        text.replace(&self.0, "[redacted]")
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("linear rejected the api key")]
    Unauthorized,
    #[error("linear graphql error: {}", .0.join("; "))]
    Graphql(Vec<String>),
    #[error("linear answered http {0}")]
    Http(u16),
    #[error("linear request failed: {0}")]
    Transport(String),
    #[error("linear endpoint must be https")]
    InsecureEndpoint,
    #[error("linear reply not understood: {0}")]
    Decode(String),
    #[error("linear refused the change")]
    Rejected,
    #[error("{0}")]
    Invalid(&'static str),
}

pub struct Client {
    endpoint: String,
    key: Secret,
    agent: ureq::Agent,
    sleep: fn(Duration),
}

impl Client {
    pub fn new(endpoint: String, key: Secret) -> Result<Self, Error> {
        if !allowed_endpoint(&endpoint) {
            return Err(Error::InsecureEndpoint);
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(TIMEOUT))
            .timeout_recv_response(Some(TIMEOUT))
            .timeout_recv_body(Some(TIMEOUT))
            .build();
        Ok(Self {
            endpoint,
            key,
            agent: config.into(),
            sleep: std::thread::sleep,
        })
    }

    #[must_use]
    pub fn with_sleep(mut self, sleep: fn(Duration)) -> Self {
        self.sleep = sleep;
        self
    }

    pub fn query<T: DeserializeOwned>(&self, query: &str, variables: Value) -> Result<T, Error> {
        self.run(query, variables, true)
    }

    pub fn mutate<T: DeserializeOwned>(&self, query: &str, variables: Value) -> Result<T, Error> {
        self.run(query, variables, false)
    }

    fn run<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
        retry_server_errors: bool,
    ) -> Result<T, Error> {
        let mut envelope = serde_json::Map::new();
        envelope.insert("query".into(), query.into());
        envelope.insert("variables".into(), variables);
        let body = Value::Object(envelope).to_string();
        let mut wait = BACKOFF;
        for _ in 1..ATTEMPTS {
            let (status, text) = self.post(&body)?;
            if !retryable(status, &text, retry_server_errors) {
                return decode(status, &text).map_err(|e| self.scrub_error(e));
            }
            (self.sleep)(wait);
            wait *= 2;
        }
        let (status, text) = self.post(&body)?;
        decode(status, &text).map_err(|e| self.scrub_error(e))
    }

    fn scrub_error(&self, error: Error) -> Error {
        match error {
            Error::Graphql(messages) => {
                Error::Graphql(messages.iter().map(|m| self.key.scrub(m)).collect())
            }
            Error::Decode(m) => Error::Decode(self.key.scrub(&m)),
            other => other,
        }
    }

    fn post(&self, body: &str) -> Result<(u16, String), Error> {
        let mut reply = self
            .agent
            .post(&self.endpoint)
            .header("authorization", &self.key.0)
            .header("content-type", "application/json")
            .send(body)
            .map_err(|e| Error::Transport(self.key.scrub(&e.to_string())))?;
        let status = reply.status().as_u16();
        let text = reply
            .body_mut()
            .read_to_string()
            .map_err(|e| Error::Transport(self.key.scrub(&e.to_string())))?;
        Ok((status, text))
    }
}

const SET_STATE: &str = "mutation($id: String!, $stateId: String!) { \
issueUpdate(id: $id, input: { stateId: $stateId }) { success issue { id identifier updatedAt \
state { id name type } } } }";

const ISSUE_TAIL: &str = "{ success issue { id identifier updatedAt dueDate \
labels { nodes { id name color } } } } }";

const SET_DUE: &str = "mutation($id: String!, $dueDate: TimelessDate) { \
issueUpdate(id: $id, input: { dueDate: $dueDate }) ";

const SET_LABELS: &str = "mutation($id: String!, $labelIds: [String!]!) { \
issueUpdate(id: $id, input: { labelIds: $labelIds }) ";

const CREATE_COMMENT: &str = "mutation($input: CommentCreateInput!) { \
commentCreate(input: $input) { success comment { id url } } }";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct StateRef {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Updated {
    pub id: String,
    pub identifier: String,
    #[serde(default, rename = "dueDate")]
    pub due_date: Option<String>,
    #[serde(default)]
    pub state: Option<StateRef>,
    #[serde(default, rename = "labels", deserialize_with = "label_ids")]
    pub label_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CommentRef {
    pub id: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Deserialize)]
struct Labeled {
    id: String,
}

#[derive(Deserialize)]
struct LabelNodes {
    nodes: Vec<Labeled>,
}

fn label_ids<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<LabelNodes>::deserialize(d)?
        .map(|l| l.nodes.into_iter().map(|n| n.id).collect())
        .unwrap_or_default())
}

#[derive(Deserialize)]
struct UpdateReply {
    #[serde(rename = "issueUpdate")]
    update: UpdatePayload,
}

#[derive(Deserialize)]
struct UpdatePayload {
    success: bool,
    issue: Option<Updated>,
}

#[derive(Deserialize)]
struct CommentReply {
    #[serde(rename = "commentCreate")]
    create: CommentPayload,
}

#[derive(Deserialize)]
struct CommentPayload {
    success: bool,
    comment: Option<CommentRef>,
}

pub fn valid_id(id: &str) -> bool {
    (1..=127).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn valid_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

fn check_id(id: &str) -> Result<(), Error> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(Error::Invalid("not a linear id"))
    }
}

pub fn updated(reply: &Value) -> Result<Updated, Error> {
    let data: UpdateReply =
        serde_json::from_value(reply.clone()).map_err(|e| Error::Decode(e.to_string()))?;
    match data.update.issue.filter(|_| data.update.success) {
        Some(issue) => Ok(issue),
        None => Err(Error::Rejected),
    }
}

pub fn comment_created(reply: &Value) -> Result<CommentRef, Error> {
    let data: CommentReply =
        serde_json::from_value(reply.clone()).map_err(|e| Error::Decode(e.to_string()))?;
    match data.create.comment.filter(|_| data.create.success) {
        Some(c) => Ok(c),
        None => Err(Error::Rejected),
    }
}

impl Client {
    fn update(&self, query: &str, variables: Value) -> Result<Updated, Error> {
        let reply: Value = self.mutate(query, variables)?;
        updated(&reply)
    }

    pub fn set_state(&self, id: &str, state_id: &str) -> Result<Updated, Error> {
        check_id(id)?;
        check_id(state_id)?;
        self.update(SET_STATE, json!({ "id": id, "stateId": state_id }))
    }

    pub fn set_due_date(&self, id: &str, due: Option<&str>) -> Result<Updated, Error> {
        check_id(id)?;
        if due.is_some_and(|d| !valid_date(d)) {
            return Err(Error::Invalid("a due date is YYYY-MM-DD"));
        }
        let query = format!("{SET_DUE}{ISSUE_TAIL}");
        self.update(&query, json!({ "id": id, "dueDate": due }))
    }

    pub fn set_labels(&self, id: &str, label_ids: &[String]) -> Result<Updated, Error> {
        check_id(id)?;
        if label_ids.is_empty() {
            return Err(Error::Invalid("Keep at least one label"));
        }
        for l in label_ids {
            check_id(l)?;
        }
        let query = format!("{SET_LABELS}{ISSUE_TAIL}");
        self.update(&query, json!({ "id": id, "labelIds": label_ids }))
    }

    pub fn create_comment(
        &self,
        id: &str,
        body: &str,
        parent: Option<&str>,
    ) -> Result<CommentRef, Error> {
        check_id(id)?;
        if body.trim().is_empty() {
            return Err(Error::Invalid("a comment cannot be empty"));
        }
        let mut input = json!({ "issueId": id, "body": body });
        if let Some(p) = parent {
            check_id(p)?;
            input["parentId"] = json!(p);
        }
        let reply: Value = self.mutate(CREATE_COMMENT, json!({ "input": input }))?;
        comment_created(&reply)
    }
}

pub(crate) fn allowed_endpoint(endpoint: &str) -> bool {
    if endpoint.starts_with("https://") {
        return true;
    }
    let Some(rest) = endpoint.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|host| {
        authority == *host
            || authority
                .strip_prefix(host)
                .is_some_and(|r| r.starts_with(':'))
    })
}

fn retryable(status: u16, text: &str, server_errors: bool) -> bool {
    status == 429 || (server_errors && status >= 500) || rate_limited(text)
}

fn rate_limited(text: &str) -> bool {
    let Ok(reply) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    reply
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errors| {
            errors
                .iter()
                .any(|e| e["extensions"]["code"] == "RATELIMITED")
        })
}

fn decode<T: DeserializeOwned>(status: u16, text: &str) -> Result<T, Error> {
    if status == 401 {
        return Err(Error::Unauthorized);
    }
    let reply: Value = serde_json::from_str(text).map_err(|_| {
        if (200..300).contains(&status) {
            Error::Decode("body is not json".into())
        } else {
            Error::Http(status)
        }
    })?;
    if let Some(errors) = reply.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        let messages = errors
            .iter()
            .map(|e| {
                e.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_owned()
            })
            .collect();
        return Err(Error::Graphql(messages));
    }
    if !(200..300).contains(&status) {
        return Err(Error::Http(status));
    }
    let data = reply
        .get("data")
        .filter(|d| !d.is_null())
        .cloned()
        .ok_or_else(|| Error::Decode("reply has no data".into()))?;
    serde_json::from_value(data).map_err(|e| Error::Decode(e.to_string()))
}

#[cfg(test)]
mod tests;
