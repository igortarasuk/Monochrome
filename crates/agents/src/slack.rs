use std::collections::HashMap;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

pub const DEFAULT_ENDPOINT: &str = "https://slack.com/api";
pub const TOKEN_NAME: &str = "slack-user-token";
pub const NO_TOKEN: &str =
    "add your Slack user token (xoxp-…) to Secrets under the name slack-user-token";
const TIMEOUT: Duration = Duration::from_secs(10);
const THREAD_MAX: &str = "200";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("not a Slack message or channel link: {0}")]
    Link(String),
    #[error("slack endpoint must be https")]
    InsecureEndpoint,
    #[error("slack refused: {0}")]
    Refused(String),
    #[error("slack is rate limiting; retry after {0} s")]
    Limited(u64),
    #[error("slack answered http {0}")]
    Http(u16),
    #[error("slack request failed: {0}")]
    Transport(String),
    #[error("slack reply not understood: {0}")]
    Decode(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub channel: String,
    pub message: Option<String>,
    pub thread: Option<String>,
}

impl Place {
    pub fn root(&self) -> Option<&str> {
        self.thread.as_deref().or(self.message.as_deref())
    }
}

pub fn parse_link(link: &str) -> Result<Place, Error> {
    let bad = || Error::Link(link.to_owned());
    let rest = link.trim().strip_prefix("https://").ok_or_else(bad)?;
    let (host, path) = rest.split_once('/').ok_or_else(bad)?;
    if !host.ends_with(".slack.com") {
        return Err(bad());
    }
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let mut parts = path.trim_end_matches('/').split('/');
    if parts.next() != Some("archives") {
        return Err(bad());
    }
    let channel = parts.next().filter(|c| is_id(c)).ok_or_else(bad)?;
    let message = match parts.next() {
        None => None,
        Some(p) => Some(stamp(p.strip_prefix('p').ok_or_else(bad)?).ok_or_else(bad)?),
    };
    if parts.next().is_some() {
        return Err(bad());
    }
    let thread = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("thread_ts="))
        .map(|t| plain_ts(t).ok_or_else(bad))
        .transpose()?;
    Ok(Place {
        channel: channel.to_owned(),
        message,
        thread,
    })
}

fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn stamp(digits: &str) -> Option<String> {
    let ok = digits.len() > 6 && digits.chars().all(|c| c.is_ascii_digit());
    ok.then(|| {
        let (secs, micros) = digits.split_at(digits.len() - 6);
        format!("{secs}.{micros}")
    })
}

fn plain_ts(t: &str) -> Option<String> {
    let (secs, micros) = t.split_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    (digits(secs) && digits(micros)).then(|| t.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Message {
    pub author: String,
    pub ts: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Thread {
    pub channel: String,
    pub messages: Vec<Message>,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Posted {
    pub channel: String,
    pub ts: String,
    pub thread: Option<String>,
}

pub struct Client {
    endpoint: String,
    token: String,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(endpoint: &str, token: &str) -> Result<Self, Error> {
        if !crate::linear::client::allowed_endpoint(endpoint) {
            return Err(Error::InsecureEndpoint);
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(TIMEOUT))
            .timeout_recv_response(Some(TIMEOUT))
            .timeout_recv_body(Some(TIMEOUT))
            .build();
        Ok(Self {
            endpoint: endpoint.trim_end_matches('/').to_owned(),
            token: token.trim().to_owned(),
            agent: config.into(),
        })
    }

    fn scrub(&self, text: &str) -> String {
        if self.token.is_empty() {
            return text.to_owned();
        }
        text.replace(&self.token, "[redacted]")
    }

    fn call(&self, method: &str, form: &[(&str, &str)]) -> Result<Value, Error> {
        let url = format!("{}/{method}", self.endpoint);
        let mut reply = self
            .agent
            .post(&url)
            .header("authorization", &format!("Bearer {}", self.token))
            .send_form(form.iter().copied())
            .map_err(|e| Error::Transport(self.scrub(&e.to_string())))?;
        let status = reply.status().as_u16();
        let wait = reply
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok());
        let text = reply
            .body_mut()
            .read_to_string()
            .map_err(|e| Error::Transport(self.scrub(&e.to_string())))?;
        if status == 429 {
            return Err(Error::Limited(wait.unwrap_or(30)));
        }
        if status != 200 {
            return Err(Error::Http(status));
        }
        let v: Value =
            serde_json::from_str(&text).map_err(|e| Error::Decode(self.scrub(&e.to_string())))?;
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(v);
        }
        let why = v.get("error").and_then(Value::as_str).unwrap_or("unknown");
        Err(Error::Refused(self.scrub(why)))
    }

    pub fn thread(&self, p: &Place) -> Result<Thread, Error> {
        let Some(root) = p.root() else {
            return Err(Error::Link("a channel link has no thread to read".into()));
        };
        let form = [
            ("channel", p.channel.as_str()),
            ("ts", root),
            ("limit", THREAD_MAX),
        ];
        let v = self.call("conversations.replies", &form)?;
        let rows = v
            .get("messages")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Decode("no messages".into()))?;
        let mut names: HashMap<String, String> = HashMap::new();
        let mut messages = Vec::with_capacity(rows.len());
        for row in rows {
            let text = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or_default();
            let user = text("user");
            let author = if user.is_empty() {
                text("username").to_owned()
            } else {
                if !names.contains_key(user) {
                    let name = self.name_of(user).unwrap_or_else(|| user.to_owned());
                    names.insert(user.to_owned(), name);
                }
                names[user].clone()
            };
            messages.push(Message {
                author,
                ts: text("ts").to_owned(),
                text: text("text").to_owned(),
            });
        }
        let more = v.get("has_more").and_then(Value::as_bool).unwrap_or(false);
        Ok(Thread {
            channel: p.channel.clone(),
            messages,
            more,
        })
    }

    fn name_of(&self, user: &str) -> Option<String> {
        let v = self.call("users.info", &[("user", user)]).ok()?;
        let u = v.get("user")?;
        let profile = u.get("profile");
        let pick = |v: Option<&Value>, k: &str| {
            v.and_then(|v| v.get(k))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        pick(profile, "display_name")
            .or_else(|| pick(profile, "real_name"))
            .or_else(|| pick(Some(u), "name"))
    }

    pub fn post(&self, p: &Place, text: &str) -> Result<Posted, Error> {
        let root = p.root();
        let mut form = vec![("channel", p.channel.as_str()), ("text", text)];
        if let Some(t) = root {
            form.push(("thread_ts", t));
        }
        let v = self.call("chat.postMessage", &form)?;
        let ts = v.get("ts").and_then(Value::as_str).unwrap_or_default();
        Ok(Posted {
            channel: p.channel.clone(),
            ts: ts.to_owned(),
            thread: root.map(str::to_owned),
        })
    }
}

#[cfg(test)]
mod tests;
