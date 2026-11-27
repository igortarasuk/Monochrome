use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use mono_core::redact::{Named, needles};
use mono_core::store::secrets::VaultActor;
use mono_git::ops::{self, OpOutcome, OpRequest};
use serde_json::json;
use zeroize::Zeroizing;

use super::{AuditStore, Entry, Kind, Source};
use crate::harness::{Attachment, SessionEvent};
use crate::policy::Gatekeeper;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub session: Option<String>,
    pub repo: Option<String>,
    pub cwd: Option<String>,
}

impl Context {
    fn entry(&self, kind: Kind, subject: &str, outcome: &str, payload: Option<String>) -> Entry {
        let mut e = Entry::new(kind, "agent", subject, outcome).with_source(Source::Transcript);
        e.session.clone_from(&self.session);
        e.repo.clone_from(&self.repo);
        e.cwd.clone_from(&self.cwd);
        e.payload = payload;
        e
    }
}

pub(crate) fn session_entry(ev: &SessionEvent, ctx: &Context) -> Option<Entry> {
    Some(match ev.inner() {
        SessionEvent::Text { text } => ctx.entry(Kind::Text, "text", "allowed", Some(text.clone())),
        SessionEvent::Thinking { text } => {
            ctx.entry(Kind::Thinking, "thinking", "allowed", Some(text.clone()))
        }
        SessionEvent::ToolCall { name, input, .. } => {
            ctx.entry(Kind::ToolCall, name, "allowed", Some(input.to_string()))
        }
        SessionEvent::ToolResult {
            id,
            content,
            is_error,
        } => {
            let outcome = if *is_error { "error" } else { "allowed" };
            ctx.entry(Kind::ToolResult, id, outcome, Some(content.clone()))
        }
        SessionEvent::Diff { path, hunks } => {
            let lines: Vec<&str> = hunks
                .iter()
                .flat_map(|h| h.lines.iter().map(String::as_str))
                .collect();
            ctx.entry(Kind::FileWrite, path, "allowed", Some(lines.join("\n")))
        }
        SessionEvent::Started { .. }
        | SessionEvent::Delta { .. }
        | SessionEvent::Cost { .. }
        | SessionEvent::Context { .. }
        | SessionEvent::Usage(_)
        | SessionEvent::At { .. }
        | SessionEvent::Limits(_)
        | SessionEvent::PermissionAsked(_)
        | SessionEvent::PermissionAnswered { .. }
        | SessionEvent::Done { .. }
        | SessionEvent::Error { .. }
        | SessionEvent::Warning { .. }
        | SessionEvent::Child { .. }
        | SessionEvent::Task(_)
        | SessionEvent::Read => return None,
    })
}

#[derive(Debug)]
pub struct SessionAudit {
    store: Arc<AuditStore>,
    ctx: Context,
    calls: HashMap<String, i64>,
}

impl SessionAudit {
    pub fn new(store: Arc<AuditStore>, ctx: Context) -> Self {
        Self {
            store,
            ctx,
            calls: HashMap::new(),
        }
    }

    pub fn record(&mut self, ev: &SessionEvent) -> Option<i64> {
        let under = match ev {
            SessionEvent::Child { parent, .. } => self.calls.get(parent).copied(),
            _ => None,
        };
        let ev = ev.inner();
        let mut entry = session_entry(ev, &self.ctx)?;
        match ev {
            SessionEvent::ToolResult { id, .. } => entry.parent = self.calls.remove(id),
            SessionEvent::ToolCall { id, .. } => entry.tool_use_id = Some(id.clone()),
            _ => {}
        }
        entry.parent = entry.parent.or(under);
        let stored = self
            .store
            .append(entry)
            .map_err(|e| tracing::warn!("session event not archived: {e}"))
            .ok()?;
        if let SessionEvent::ToolCall { id, .. } = ev {
            self.calls.insert(id.clone(), stored);
        }
        Some(stored)
    }
}

pub fn engineer_op(
    repo: Option<&str>,
    cwd: &Path,
    req: &OpRequest,
    outcome: &Result<OpOutcome, ops::Error>,
) -> Entry {
    let mut argv = vec!["git".to_owned(), verb(req).to_owned()];
    argv.extend(detail(req));
    let subject = json!(argv).to_string();
    let (word, mut payload) = match outcome {
        Ok(OpOutcome::Done) => ("allowed", None),
        Ok(OpOutcome::Conflicted(c)) => ("allowed", Some(format!("{} conflicted paths", c.len()))),
        Ok(OpOutcome::Skipped(p)) => ("allowed", Some(format!("paths left alone: {}", p.len()))),
        Err(e @ (ops::Error::NotAllowed { .. } | ops::Error::ConfirmRequired)) => {
            ("denied", Some(e.to_string()))
        }
        Err(e) => ("error", Some(e.to_string())),
    };
    if let OpRequest::Commit { message } | OpRequest::Amend { message } = req {
        payload = Some(payload.map_or_else(|| message.clone(), |p| format!("{message}\n{p}")));
    }
    let mut e = Entry::new(Kind::Command, "engineer", &subject, word).with_source(Source::Engineer);
    e.repo = repo.map(str::to_owned);
    e.cwd = Some(cwd.display().to_string());
    e.payload = payload;
    e
}

pub fn engineer_stash(
    repo: Option<&str>,
    cwd: &Path,
    verb: &str,
    message: Option<&str>,
    error: Option<&str>,
) -> Entry {
    let mut argv = vec!["git".to_owned(), "stash".to_owned(), verb.to_owned()];
    argv.extend(message.and_then(|m| m.lines().next()).map(str::to_owned));
    let word = if error.is_some() { "error" } else { "allowed" };
    let mut e = Entry::new(Kind::Command, "engineer", &json!(argv).to_string(), word)
        .with_source(Source::Engineer);
    e.repo = repo.map(str::to_owned);
    e.cwd = Some(cwd.display().to_string());
    e.payload = error.map(str::to_owned);
    e
}

pub fn engineer_git(repo: Option<&str>, cwd: &Path, argv: &[String], error: Option<&str>) -> Entry {
    let word = if error.is_some() { "error" } else { "allowed" };
    let mut e = Entry::new(Kind::Command, "engineer", &json!(argv).to_string(), word)
        .with_source(Source::Engineer);
    e.repo = repo.map(str::to_owned);
    e.cwd = Some(cwd.display().to_string());
    e.payload = error.map(str::to_owned);
    e
}

pub fn runs_git(req: &OpRequest) -> bool {
    !matches!(req, OpRequest::ResolveConflicts)
}

fn verb(req: &OpRequest) -> &'static str {
    match req {
        OpRequest::Commit { .. } => "commit",
        OpRequest::Stage { .. } => "add",
        OpRequest::Unstage { .. } => "reset",
        OpRequest::Discard { .. } | OpRequest::DiscardAll { .. } => "restore",
        OpRequest::Amend { .. } => "commit --amend",
        OpRequest::StagePatch { .. } => "apply --cached",
        OpRequest::UnstagePatch { .. } => "apply --cached --reverse",
        OpRequest::DeleteMergedBranch { .. } => "branch -d",
        OpRequest::Push { .. } => "push",
        OpRequest::Pull { .. } => "pull",
        OpRequest::Fetch => "fetch",
        OpRequest::CreateBranchForTask { .. } => "switch -c",
        OpRequest::SwitchBranch { .. } => "switch",
        OpRequest::Checkout { .. } => "checkout",
        OpRequest::RebaseContinue => "rebase --continue",
        OpRequest::RebaseSkip => "rebase --skip",
        OpRequest::RebaseAbort => "rebase --abort",
        OpRequest::MergeContinue => "merge --continue",
        OpRequest::MergeAbort => "merge --abort",
        OpRequest::AmAbort => "am --abort",
        OpRequest::CherryPickContinue => "cherry-pick --continue",
        OpRequest::CherryPickAbort => "cherry-pick --abort",
        OpRequest::RevertContinue => "revert --continue",
        OpRequest::RevertAbort => "revert --abort",
        OpRequest::BisectReset => "bisect reset",
        OpRequest::ResolveConflicts => "status",
        OpRequest::FastForward { .. } => "merge --ff-only",
        OpRequest::CherryPick { .. } => "cherry-pick",
    }
}

fn detail(req: &OpRequest) -> Option<String> {
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    match req {
        OpRequest::Commit { message } | OpRequest::Amend { message } => {
            let line = message.lines().next().unwrap_or_default();
            Some(line.chars().take(72).collect())
        }
        OpRequest::Stage { paths }
        | OpRequest::Unstage { paths }
        | OpRequest::Discard { paths }
        | OpRequest::DiscardAll { paths } => Some(count(paths.len(), "path")),
        OpRequest::StagePatch { .. } | OpRequest::UnstagePatch { .. } => Some("1 hunk".into()),
        OpRequest::DeleteMergedBranch { name, .. }
        | OpRequest::CreateBranchForTask { name, .. }
        | OpRequest::SwitchBranch { name } => Some(name.clone()),
        OpRequest::Push { remote, .. } => Some(remote.clone()),
        OpRequest::Pull { remote } => remote.clone(),
        OpRequest::Checkout { target } => Some(target.clone()),
        OpRequest::FastForward { to } => Some(to.chars().take(12).collect()),
        OpRequest::CherryPick { oids } => Some(count(oids.len(), "commit")),
        _ => None,
    }
}

pub fn as_sent(gate: &Gatekeeper, session: Option<&str>, text: &str) -> String {
    let (mut values, added) = session.map(|s| gate.values_of(s)).unwrap_or_default();
    if values.is_empty() {
        values = vault_values(gate);
    }
    values.extend(added);
    named_values(text, &values)
}

fn vault_values(gate: &Gatekeeper) -> Vec<Named> {
    let Some(vault) = gate.vault() else {
        return Vec::new();
    };
    vault.values_as(VaultActor::App).unwrap_or_else(|e| {
        tracing::warn!("vault values not read for the composer: {e}");
        Vec::new()
    })
}

fn lower_escapes(form: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::with_capacity(form.len()));
    let mut hex = 0;
    for c in form.chars() {
        if c == '%' {
            hex = 2;
            out.push(c);
        } else if hex > 0 {
            hex -= 1;
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    (out.as_str() != form).then_some(out)
}

pub(crate) fn named_values(text: &str, values: &[Named]) -> String {
    let mut forms: Vec<(Zeroizing<String>, &str)> = Vec::new();
    for (n, v) in values {
        for f in needles(v) {
            if let Some(lower) = lower_escapes(&f) {
                forms.push((lower, n.as_str()));
            }
            forms.push((f, n.as_str()));
        }
    }
    if forms.is_empty() {
        return text.to_owned();
    }
    forms.sort_by_key(|(f, _)| std::cmp::Reverse(f.len()));
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some((f, n)) = forms.iter().find(|(f, _)| rest.starts_with(f.as_str())) {
            out.push_str("${");
            out.push_str(n);
            out.push('}');
            rest = &rest[f.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

pub fn engineer_message(ctx: &Context, text: &str) -> Entry {
    engineer_message_with(ctx, text, &[])
}

pub fn engineer_message_with(ctx: &Context, text: &str, images: &[Attachment]) -> Entry {
    let what = if images.is_empty() {
        "message".to_owned()
    } else {
        let n = images.len();
        let plural = if n == 1 { "" } else { "s" };
        format!("message + {n} unmasked image{plural}")
    };
    let mut e = Entry::new(Kind::Text, "engineer", &what, "allowed").with_source(Source::Engineer);
    e.session.clone_from(&ctx.session);
    e.repo.clone_from(&ctx.repo);
    e.cwd.clone_from(&ctx.cwd);
    let marks: Vec<String> = images.iter().map(Attachment::mark).collect();
    e.payload = Some(if marks.is_empty() {
        text.to_owned()
    } else {
        format!("{}\n{text}", marks.join("\n"))
    });
    e
}

pub fn engineer_permission(
    ctx: &Context,
    allowed: bool,
    delivered: bool,
    tool: &str,
    summary: &str,
    input: &str,
) -> Entry {
    let word = if allowed { "allowed" } else { "denied" };
    let subject = format!("{word} {tool}: {summary}");
    let outcome = if delivered { word } else { "error" };
    let mut e =
        Entry::new(Kind::Policy, "engineer", &subject, outcome).with_source(Source::Engineer);
    e.session.clone_from(&ctx.session);
    e.repo.clone_from(&ctx.repo);
    e.cwd.clone_from(&ctx.cwd);
    e.payload = Some(if delivered {
        input.to_owned()
    } else {
        format!("not delivered to the harness\n{input}")
    });
    e
}

pub fn engineer_write(repo: Option<&str>, what: &str, subject: &str) -> Entry {
    let argv = json!(["monochrome", what, subject]).to_string();
    let mut e =
        Entry::new(Kind::Command, "engineer", &argv, "allowed").with_source(Source::Engineer);
    e.repo = repo.map(str::to_owned);
    e
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SecretUse<'a> {
    pub session: Option<&'a str>,
    pub repo: Option<&'a str>,
    pub cwd: Option<&'a Path>,
    pub secret: &'a str,
    pub action: &'a str,
    pub exit_code: Option<i32>,
    pub reason: Option<&'a str>,
    pub engineer: bool,
    pub shell: Option<&'a str>,
}

pub(crate) fn secret_use(u: SecretUse<'_>) -> Entry {
    let actor = if u.session.is_some() && !u.engineer {
        "agent"
    } else {
        "engineer"
    };
    let outcome = match (u.action, u.exit_code) {
        ("denied", _) => "denied".to_owned(),
        ("policy", _) => "allowed".to_owned(),
        (_, Some(code)) => format!("exit:{code}"),
        (_, None) if u.reason.is_some() => "error".to_owned(),
        _ => "allowed".to_owned(),
    };
    let mut e = Entry::new(Kind::SecretUse, actor, u.secret, &outcome).with_source(Source::Secret);
    e.session = u.session.map(str::to_owned);
    e.repo = u.repo.map(str::to_owned);
    e.cwd = u.cwd.map(|p| p.display().to_string());
    e.policy_rule = match (u.reason, u.shell) {
        (Some(r), shell) => Some(with_shell(format!("{}: {r}", u.action), shell)),
        (None, Some(shell)) => Some(format!("shell={shell}")),
        (None, None) => None,
    };
    e
}

pub(crate) fn with_shell(rule: String, shell: Option<&str>) -> String {
    match shell {
        Some(s) => format!("{rule}; shell={s}"),
        None => rule,
    }
}

#[cfg(test)]
mod tests;
