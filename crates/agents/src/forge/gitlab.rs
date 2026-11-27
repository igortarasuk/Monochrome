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
    iid: u64,
    state: String,
    web_url: String,
    source_branch: Option<String>,
}

pub(crate) fn list_argv(branch: &str) -> Vec<String> {
    vec![
        "mr".into(),
        "list".into(),
        format!("--source-branch={branch}"),
        "--all".into(),
        "--output=json".into(),
        "--per-page=20".into(),
    ]
}

pub(crate) fn create_argv(branch: &str, base: &str, title: &str, body: &str) -> Vec<String> {
    vec![
        "mr".into(),
        "create".into(),
        format!("--source-branch={branch}"),
        format!("--target-branch={base}"),
        format!("--title={title}"),
        format!("--description={body}"),
        "--yes".into(),
    ]
}

pub(crate) fn state_of(state: &str) -> Option<MergeRequestState> {
    match state {
        "opened" | "locked" => Some(MergeRequestState::Open),
        "merged" => Some(MergeRequestState::Merged),
        "closed" => Some(MergeRequestState::Closed),
        _ => None,
    }
}

pub(crate) fn approvals_argv(iid: u64) -> Vec<String> {
    vec![
        "api".into(),
        format!("projects/:id/merge_requests/{iid}/approvals"),
    ]
}

pub(crate) fn has_approver(json: &[u8]) -> Result<bool, Error> {
    let v: Value = serde_json::from_slice(json).map_err(|e| parse_err(e.to_string()))?;
    let list = v
        .get("approved_by")
        .and_then(Value::as_array)
        .ok_or_else(|| parse_err("no approved_by list"))?;
    Ok(!list.is_empty())
}

pub(crate) fn resolve(
    runner: &dyn Runner,
    repo: &Path,
    mut mr: MergeRequest,
) -> Result<MergeRequest, Error> {
    if mr.state == MergeRequestState::Open
        && has_approver(&runner.run(repo, &approvals_argv(mr.number), QUERY)?)?
    {
        mr.state = MergeRequestState::Approved;
    }
    Ok(mr)
}

pub(crate) fn project_path(url: &str) -> Option<String> {
    let url = url.trim();
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url.split_once(':')?.1,
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').collect();
    let ok = |s: &&str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (parts.len() >= 2 && parts.iter().all(ok)).then(|| parts.join("%2F"))
}

pub(crate) fn project_argv(path: &str) -> Vec<String> {
    vec!["api".into(), format!("projects/{path}")]
}

pub(crate) fn protection_argv(path: &str, default: &str) -> Vec<String> {
    let seg = super::github::path_segment(default);
    vec![
        "api".into(),
        format!("projects/{path}/protected_branches/{seg}"),
    ]
}

pub(crate) fn access_of(body: &[u8]) -> Result<Option<u64>, Error> {
    let v: Value = serde_json::from_slice(body).map_err(|e| parse_err(e.to_string()))?;
    let perms = v
        .get("permissions")
        .ok_or_else(|| parse_err("no permissions"))?;
    let level = |key: &str| perms[key]["access_level"].as_u64();
    Ok(level("project_access").max(level("group_access")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PushLevel {
    pub level: u64,
    pub scoped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Protection {
    Unprotected,
    Protected(Vec<PushLevel>),
    Unreadable,
}

pub(crate) fn protection_of(read: Result<Vec<u8>, Error>) -> Protection {
    match read {
        Ok(body) => {
            let Ok(v) = serde_json::from_slice::<Value>(&body) else {
                return Protection::Unreadable;
            };
            let Some(levels) = v["push_access_levels"].as_array() else {
                return Protection::Unreadable;
            };
            let parsed: Option<Vec<PushLevel>> = levels
                .iter()
                .map(|l| {
                    Some(PushLevel {
                        level: l["access_level"].as_u64()?,
                        scoped: ["user_id", "group_id", "deploy_key_id"]
                            .iter()
                            .any(|k| !l[*k].is_null()),
                    })
                })
                .collect();
            parsed.map_or(Protection::Unreadable, Protection::Protected)
        }
        Err(Error::Tool { message, .. }) if message.contains("404 Not found") => {
            Protection::Unprotected
        }
        Err(_) => Protection::Unreadable,
    }
}

pub(crate) fn may_push(access: u64, protection: &Protection) -> Option<bool> {
    match protection {
        Protection::Unprotected => Some(access >= 30),
        Protection::Unreadable => None,
        Protection::Protected(levels) => {
            if levels
                .iter()
                .any(|l| !l.scoped && l.level > 0 && access >= l.level)
            {
                Some(true)
            } else if levels.iter().any(|l| l.scoped) {
                None
            } else {
                Some(false)
            }
        }
    }
}

pub struct GitlabSource {
    runner: Arc<dyn Runner>,
    git: Git,
}

impl GitlabSource {
    pub fn new(runner: Arc<dyn Runner>, git: Git) -> Self {
        Self { runner, git }
    }
}

impl ModeSource for GitlabSource {
    fn can_push_default(&self, repo: &Path, default: &str) -> Option<bool> {
        let remote = super::forge_remote(&self.git, repo, default);
        let url = self
            .git
            .run(repo, &["remote", "get-url", &remote], QUERY)
            .ok()?;
        let path = project_path(&String::from_utf8_lossy(&url.stdout))?;
        let body = self.runner.run(repo, &project_argv(&path), QUERY).ok()?;
        let access = access_of(&body).ok()??;
        may_push(
            access,
            &protection_of(
                self.runner
                    .run(repo, &protection_argv(&path, default), QUERY),
            ),
        )
    }
}

fn parse_err(message: impl Into<String>) -> Error {
    Error::Parse {
        tool: "glab",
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
        if item.source_branch.as_deref().is_some_and(|b| b != branch) {
            continue;
        }
        let state = state_of(&item.state)
            .ok_or_else(|| parse_err(format!("item {i}: unknown state {:?}", item.state)))?;
        found.push(MergeRequest {
            url: item.web_url,
            number: item.iid,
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
    let found = parse_list(&runner.run(repo, &list_argv(branch), QUERY)?, branch)?;
    found.map(|mr| resolve(runner, repo, mr)).transpose()
}

#[cfg(test)]
mod tests;
