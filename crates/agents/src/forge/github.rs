use std::path::Path;
use std::sync::Arc;

use mono_core::domain::{MergeRequest, MergeRequestState};
use serde::Deserialize;
use serde_json::Value;

use mono_git::run::{Git, redact};

use super::mode::ModeSource;
use super::{Error, QUERY, Runner, pick};

#[derive(Deserialize)]
struct Item {
    number: u64,
    url: String,
    state: String,
    #[serde(default, rename = "reviewDecision")]
    review_decision: String,
    #[serde(default, rename = "headRefName")]
    head_ref_name: Option<String>,
}

pub(crate) fn list_argv(branch: &str) -> Vec<String> {
    vec![
        "pr".into(),
        "list".into(),
        format!("--head={branch}"),
        "--state=all".into(),
        "--limit=20".into(),
        "--json=number,url,state,reviewDecision,headRefName".into(),
    ]
}

pub(crate) fn slug_of(url: &str) -> Option<String> {
    let url = url.trim();
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url.split_once(':')?.1,
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && !s.contains('/')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (ok(owner) && ok(repo)).then(|| format!("{owner}/{repo}"))
}

pub(crate) fn path_segment(name: &str) -> String {
    use std::fmt::Write as _;
    name.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

pub(crate) fn repo_argv(slug: &str) -> Vec<String> {
    vec!["api".into(), format!("repos/{slug}")]
}

pub(crate) fn protection_argv(slug: &str, default: &str) -> Vec<String> {
    vec![
        "api".into(),
        format!("repos/{slug}/branches/{}/protection", path_segment(default)),
    ]
}

pub(crate) fn can_push(body: &[u8]) -> Result<bool, Error> {
    let v: Value = serde_json::from_slice(body).map_err(|e| parse_err(e.to_string()))?;
    v["permissions"]["push"]
        .as_bool()
        .ok_or_else(|| parse_err("no permissions.push in the repository"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Protection {
    Unprotected,
    Protected,
    Unreadable,
}

pub(crate) fn protection_of(read: Result<Vec<u8>, Error>) -> Protection {
    match read {
        Ok(_) => Protection::Protected,
        Err(Error::Tool { message, .. }) if message.contains("Branch not protected") => {
            Protection::Unprotected
        }
        Err(_) => Protection::Unreadable,
    }
}

pub struct GithubSource {
    runner: Arc<dyn Runner>,
    git: Git,
}

impl GithubSource {
    pub fn new(runner: Arc<dyn Runner>, git: Git) -> Self {
        Self { runner, git }
    }
}

impl ModeSource for GithubSource {
    fn can_push_default(&self, repo: &Path, default: &str) -> Option<bool> {
        let remote = super::forge_remote(&self.git, repo, default);
        let url = self
            .git
            .run(repo, &["remote", "get-url", &remote], QUERY)
            .ok()?;
        let slug = slug_of(&String::from_utf8_lossy(&url.stdout))?;
        let body = self.runner.run(repo, &repo_argv(&slug), QUERY).ok()?;
        if !can_push(&body).ok()? {
            return Some(false);
        }
        match protection_of(
            self.runner
                .run(repo, &protection_argv(&slug, default), QUERY),
        ) {
            Protection::Unprotected => Some(true),
            Protection::Protected | Protection::Unreadable => None,
        }
    }
}

pub(crate) fn create_argv(branch: &str, base: &str, title: &str, body: &str) -> Vec<String> {
    vec![
        "pr".into(),
        "create".into(),
        format!("--head={branch}"),
        format!("--base={base}"),
        format!("--title={title}"),
        format!("--body={body}"),
    ]
}

pub(crate) fn state_of(state: &str, review: &str) -> Option<MergeRequestState> {
    match (state, review) {
        ("OPEN", "APPROVED") => Some(MergeRequestState::Approved),
        ("OPEN", _) => Some(MergeRequestState::Open),
        ("MERGED", _) => Some(MergeRequestState::Merged),
        ("CLOSED", _) => Some(MergeRequestState::Closed),
        _ => None,
    }
}

fn parse_err(message: impl Into<String>) -> Error {
    Error::Parse {
        tool: "gh",
        message: redact(&message.into()),
    }
}

pub(crate) fn parse_list(json: &[u8], branch: &str) -> Result<Option<MergeRequest>, Error> {
    let value: Value = serde_json::from_slice(json).map_err(|e| parse_err(e.to_string()))?;
    let items = match value {
        Value::Array(a) => a,
        one @ Value::Object(_) => vec![one],
        _ => return Err(parse_err("expected a list or an object")),
    };
    let mut found = Vec::new();
    for (i, v) in items.into_iter().enumerate() {
        let item: Item =
            serde_json::from_value(v).map_err(|e| parse_err(format!("item {i}: {e}")))?;
        if item.head_ref_name.as_deref().is_some_and(|b| b != branch) {
            continue;
        }
        let state = state_of(&item.state, &item.review_decision)
            .ok_or_else(|| parse_err(format!("item {i}: unknown state {:?}", item.state)))?;
        found.push(MergeRequest {
            url: item.url,
            number: item.number,
            state,
        });
    }
    Ok(pick(found))
}

pub(crate) fn mr_for_branch(
    runner: &dyn Runner,
    repo: &Path,
    branch: &str,
) -> Result<Option<MergeRequest>, Error> {
    parse_list(&runner.run(repo, &list_argv(branch), QUERY)?, branch)
}

#[cfg(test)]
mod tests;
