use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};

use mono_agents::audit::{AuditStore, Detail, Filters, Hit, Traffic};
use mono_agents::policy::Gatekeeper;
use mono_core::domain::RepoId;
use mono_core::redact::{Ctx, Rule, RuleError, Rules, check_one, validate};
use mono_core::settings::{
    Scope, SessionAudit, Setting, Settings, pin_to_project, project_key, rules_for, stored_rules,
    stored_rules_marked, write_shrinking,
};
use mono_git::parse::log::Commit;
use mono_git::read;
use mono_git::run::Git;
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use super::model::Traced;
use super::model::{CommitLine, Facts, Query, READ, Target, WhyLink};
use super::rules::{Listed, Mark, Tested};
use super::shape::{Block, RuleHit, Section, answer, argv, argv_line, free_id, hits_in, host_of};
use super::trace;
use crate::views::repo::jobs::{git_from, open_settings_at};

pub(super) const NO_ARCHIVE: &str = "the audit archive is not open";
pub(super) const VAULT_LOCKED: &str = "; vault locked: known values not re-masked";
const LOG_DEPTH: usize = 500;

pub(super) fn remask_archive(
    store: Option<&AuditStore>,
    db: Option<&Path>,
    gate: Option<&Gatekeeper>,
) -> Result<String, String> {
    let store = store.ok_or(NO_ARCHIVE)?;
    let vault = gate.and_then(Gatekeeper::vault);
    let values = match &vault {
        Some(v) => v.values_for_remask().map_err(mono_core::err::text)?,
        None => Vec::new(),
    };
    let done = store.remask(values.clone()).map_err(mono_core::err::text)?;
    let mut said = format!(
        "Re-masked {} of {} payloads, {} subjects",
        done.changed, done.payloads, done.subjects
    );
    if let Some((db, dir)) = db.and_then(|d| Some((d, d.parent()?))) {
        let left = |e: String| format!("{said}; transcripts left alone: {e}");
        let store = mono_core::store::Store::open(db).map_err(|e| left(e.to_string()))?;
        let running: Vec<_> = mono_core::store::sessions::running(store.conn())
            .map_err(|e| left(e.to_string()))?
            .into_iter()
            .map(|s| s.id)
            .collect();
        let kept = remask_stored(&store, &values).map_err(left)?;
        let t = mono_agents::harness::remask_transcripts(dir, &running, &values)
            .map_err(mono_core::err::text)?;
        let _ = write!(
            said,
            "; {kept}; {} of {} transcripts ({} running left alone)",
            t.changed, t.files, t.skipped
        );
        if t.failed > 0 {
            let _ = write!(said, "; {} could not be re-masked, see the log", t.failed);
        }
    }
    if gate.is_some() && vault.is_none() {
        said.push_str(VAULT_LOCKED);
    }
    Ok(said)
}

pub(super) fn remask_stored(
    store: &mono_core::store::Store,
    values: &[mono_core::redact::Named],
) -> Result<String, String> {
    use mono_core::redact::{Rules, builtin_rules};
    let own = Rules::compile(&builtin_rules(), values).map_err(|e| e.to_string())?;
    let (n, m) =
        mono_core::store::notes::remask_all(store.conn(), &own).map_err(|e| e.to_string())?;
    Ok(format!("{n} notes, {m} memory records"))
}

pub(super) fn query(
    store: Option<&AuditStore>,
    q: &Query,
    after: Option<i64>,
    now: OffsetDateTime,
    offset: UtcOffset,
) -> Result<Vec<Hit>, String> {
    let store = store.ok_or(NO_ARCHIVE)?;
    let mut f = q.filters(now, offset);
    f.after = after;
    let read = match &q.path {
        Some(path) => store.explain(path, &f),
        None => store.search(&q.text, &f),
    };
    read.map_err(mono_core::err::text)
}

pub(super) fn live(
    store: Option<&AuditStore>,
    q: &Query,
    after: i64,
    now: OffsetDateTime,
    offset: UtcOffset,
) -> Result<Vec<Hit>, String> {
    let store = store.ok_or(NO_ARCHIVE)?;
    let mut f = q.filters(now, offset);
    f.ascending = true;
    let page = usize::try_from(f.limit.unwrap_or(READ)).unwrap_or(usize::MAX);
    let mut out: Vec<Hit> = Vec::new();
    let mut from = after;
    loop {
        f.after = Some(from);
        let read = match &q.path {
            Some(path) => store.explain(path, &f),
            None => store.search(&q.text, &f),
        };
        let hits = read.map_err(mono_core::err::text)?;
        let short = hits.len() < page;
        from = hits.last().map_or(from, |h| h.id);
        out.extend(hits);
        if short {
            break;
        }
    }
    out.reverse();
    Ok(out)
}

pub(super) fn detail(store: Option<&AuditStore>, id: i64) -> Result<Option<Detail>, String> {
    store
        .ok_or(NO_ARCHIVE)?
        .detail(id)
        .map_err(mono_core::err::text)
}

pub(super) fn commit(
    db: Option<&Path>,
    root: &Path,
    path: Option<&str>,
    at: &str,
) -> Result<Option<CommitLine>, String> {
    let at = OffsetDateTime::parse(at, &Rfc3339).map_err(mono_core::err::text)?;
    let settings = db.and_then(open_settings_at);
    let git = git_from(settings.as_ref()).map_err(|e| e.detail)?;
    commit_with(&git, root, path, at)
}

pub(super) fn commit_with(
    git: &Git,
    root: &Path,
    path: Option<&str>,
    at: OffsetDateTime,
) -> Result<Option<CommitLine>, String> {
    let log = match path {
        Some(p) => read::log_path(git, root, p, LOG_DEPTH),
        None => read::log(git, root, LOG_DEPTH),
    };
    let log = log.map_err(mono_core::err::text)?;
    Ok(after(&log, at).map(|c| CommitLine {
        of_file: path.is_some(),
        ..c
    }))
}

pub(super) fn after(log: &[Commit], at: OffsetDateTime) -> Option<CommitLine> {
    log.iter()
        .filter(|c| c.time > at)
        .min_by_key(|c| c.time)
        .map(|c| CommitLine {
            id: c.id.clone(),
            subject: c.subject.clone(),
            of_file: false,
        })
}

fn json_of(store: &AuditStore, id: i64) -> Result<Value, String> {
    let text = store.payload(id).map_err(mono_core::err::text)?;
    Ok(text
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null))
}

pub(super) fn facts(store: Option<&AuditStore>, id: i64) -> Result<Facts, String> {
    let store = store.ok_or(NO_ARCHIVE)?;
    let d = store
        .detail(id)
        .map_err(mono_core::err::text)?
        .ok_or("the event is gone")?;
    match Section::of(&d.hit.kind) {
        Section::Gateway => gateway(store, &d),
        _ => command(store, &d),
    }
}

fn gateway(store: &AuditStore, d: &Detail) -> Result<Facts, String> {
    let hit = &d.hit;
    let anchor = match hit.kind.as_str() {
        "redaction" => hit.parent.unwrap_or(hit.id),
        _ => hit.id,
    };
    let Some(x) = store.exchange(anchor).map_err(mono_core::err::text)? else {
        let parent = store.detail(anchor).map_err(mono_core::err::text)?;
        return command(store, parent.as_ref().unwrap_or(d));
    };
    let rq = json_of(store, x.request.hit.id)?;
    let rs = match &x.response {
        Some(r) => json_of(store, r.hit.id)?,
        None => Value::Null,
    };
    let sent_hits = hits_in(&rq);
    let sent = match rq["body"].as_str() {
        Some(body) => Block::json(body, &sent_hits),
        None if rq.is_null() => Block::default(),
        None => Block::json(&rq.to_string(), &[]),
    };
    let a = answer(&rs);
    let mut log = sent_hits;
    let said = |h: &RuleHit| RuleHit {
        part: "response".into(),
        ..h.clone()
    };
    log.extend(a.thinking_hits.iter().chain(&a.hits).map(said));
    Ok(Facts {
        section: Section::Gateway,
        changed: sent.changed(),
        top: Block::plain(&a.thinking, &a.thinking_hits),
        sent,
        answer: Block::plain(&a.text, &a.hits),
        log,
        why: None,
        tools: a.tools,
        docs: Arc::default(),
    }
    .shaped())
}

fn stored_hit(h: &Hit) -> Option<RuleHit> {
    let v: Value = serde_json::from_str(h.excerpt.as_deref()?).ok()?;
    let mut hit = RuleHit::of(&v)?;
    hit.excerpt.clone_from(&h.subject);
    Some(hit)
}

fn children(store: &AuditStore, parent: i64, kind: &str) -> Result<Vec<Hit>, String> {
    let f = Filters {
        parent: Some(parent),
        kinds: vec![kind.to_owned()],
        limit: Some(READ),
        ascending: true,
        ..Filters::default()
    };
    store.search("", &f).map_err(mono_core::err::text)
}

fn output_of(store: &AuditStore, hit: &Hit) -> Result<Option<i64>, String> {
    if let Some(own) = children(store, hit.id, "output")?.first() {
        return Ok(Some(own.id));
    }
    let Some(call) = hit.tool_use_id.clone() else {
        return Ok(None);
    };
    let f = Filters {
        tool_use_id: Some(call),
        kinds: vec!["output".to_owned()],
        limit: Some(1),
        ascending: true,
        ..Filters::default()
    };
    let found = store.search("", &f).map_err(mono_core::err::text)?;
    Ok(found.first().map(|h| h.id))
}

fn command(store: &AuditStore, d: &Detail) -> Result<Facts, String> {
    let hit = &d.hit;
    let is_output = hit.kind == "output";
    let output = if is_output {
        Some(hit.id)
    } else {
        output_of(store, hit)?
    };
    let decision = match (is_output, hit.parent) {
        (true, Some(p)) => store.detail(p).map_err(mono_core::err::text)?,
        (true, None) => None,
        (false, _) => Some(d.clone()),
    };
    let hits: Vec<RuleHit> = match output {
        Some(o) => children(store, o, "redaction")?
            .iter()
            .filter_map(stored_hit)
            .collect(),
        None => Vec::new(),
    };
    let out = match output {
        Some(o) => store
            .payload(o)
            .map_err(mono_core::err::text)?
            .unwrap_or_default(),
        None => String::new(),
    };
    let asked = decision.as_ref().map_or(hit.id, |d| d.hit.id);
    let why = store.why(asked).map_err(mono_core::err::text)?;
    let top = why.as_ref().map(|w| {
        let mut t = w.text.join("\n\n");
        if !t.is_empty() {
            t.push_str("\n\n");
        }
        let _ = write!(t, "{} {}", w.tool, w.input);
        t
    });
    let answer = Block::plain(&out, &hits);
    Ok(Facts {
        section: Section::Command,
        top: Block::plain(&top.unwrap_or_default(), &[]),
        sent: Block::plain(&call_text(decision.as_ref().unwrap_or(d)), &[]),
        changed: answer.changed(),
        answer,
        log: hits,
        why: why.map(|w| WhyLink {
            response: w.response,
            inferred: w.inferred,
        }),
        tools: Vec::new(),
        docs: Arc::default(),
    }
    .shaped())
}

fn call_text(d: &Detail) -> String {
    let h = &d.hit;
    let mut t = argv(&h.subject).map_or_else(|| h.subject.clone(), |a| argv_line(&a));
    if let Some(cwd) = &h.cwd {
        t.push_str("\ncwd ");
        t.push_str(cwd);
    }
    if let Some(rule) = &h.policy_rule {
        t.push_str("\nrule ");
        t.push_str(rule);
    }
    if let Some(p) = &d.payload {
        t.push('\n');
        t.push_str(p);
    }
    t
}

pub(super) fn traffic(store: Option<&AuditStore>, session: &str) -> Result<Traffic, String> {
    store
        .ok_or(NO_ARCHIVE)?
        .traffic(session)
        .map_err(mono_core::err::text)
}

pub(super) fn trace(store: Option<&AuditStore>, session: &str) -> Traced {
    let store = store.ok_or(NO_ARCHIVE)?;
    let session = if session.is_empty() {
        store
            .latest_session()
            .map_err(mono_core::err::text)?
            .ok_or("no session in the archive yet")?
    } else {
        session.to_owned()
    };
    let rows = store.trace(&session).map_err(mono_core::err::text)?;
    Ok((session, trace::build(&rows)))
}

const PICKS: usize = 200;

pub(super) fn sessions_seen(
    store: Option<&AuditStore>,
    db: Option<&Path>,
    offset: UtcOffset,
) -> Result<Vec<super::model::SessionPick>, String> {
    let store = store.ok_or(NO_ARCHIVE)?;
    let seen = store.recent_sessions(PICKS).map_err(mono_core::err::text)?;
    let settings = settings_at(db).ok();
    let mut out = Vec::with_capacity(seen.len());
    for (id, at) in seen {
        let named = settings.as_ref().and_then(|s| {
            let sid = mono_core::domain::SessionId::parse(&id)?;
            s.with_store(|st| mono_core::store::sessions::named(st.conn(), sid))
                .ok()
                .flatten()
        });
        let when = OffsetDateTime::parse(&at, &Rfc3339).ok().map(|t| {
            let t = t.to_offset(offset);
            format!("{:02}:{:02}", t.hour(), t.minute())
        });
        out.push(super::model::SessionPick::new(
            &id,
            named.as_ref(),
            when.as_deref(),
        ));
    }
    Ok(out)
}

fn settings_at(db: Option<&Path>) -> Result<Settings, String> {
    db.and_then(open_settings_at)
        .ok_or_else(|| "the settings are not open".to_owned())
}

pub(super) fn upstream(db: Option<&Path>) -> Option<String> {
    let settings = settings_at(db).ok()?;
    let audit = SessionAudit::load(&settings, &Scope::Global).ok()?;
    host_of(&audit.upstream)
}

pub(super) fn preview(rule: &Rule, texts: &[Arc<str>]) -> Result<usize, String> {
    check_one(rule).map_err(|e| e.reason)?;
    let rules = Rules::compile(std::slice::from_ref(rule), &[]).map_err(mono_core::err::text)?;
    Ok(texts
        .iter()
        .map(|t| rules.apply(t, &Ctx::wire()).hits.len())
        .sum())
}

pub(super) fn save_rule(
    db: Option<&Path>,
    gate: Option<&Gatekeeper>,
    target: &Target,
    mut rule: Rule,
) -> Result<String, String> {
    check_one(&rule).map_err(|e| e.reason)?;
    let base = rule.action.as_str();
    let place = match target {
        Target::Session(session) => {
            let gate = gate.ok_or("no session gatekeeper runs in this window")?;
            let mut last = String::new();
            for n in 1..=SESSION_IDS {
                rule.id = format!("{base}-session-{n}");
                match gate.add_session_rule(session, rule.clone()) {
                    Ok(()) => return Ok(format!("Saved as {} for this session", rule.id)),
                    Err(e) if e.contains("used already") => last = e,
                    Err(e) => return Err(e),
                }
            }
            return Err(last);
        }
        Target::Repo(id) => {
            pin_to_project(&mut rule, *id);
            "this project"
        }
        Target::Global => {
            rule.project = None;
            "every project"
        }
    };
    let settings = settings_at(db)?;
    let _one = RULES_WRITE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut rules = stored_rules(&settings).map_err(mono_core::err::text)?;
    let taken: Vec<&str> = rules.iter().map(|r| r.id.as_str()).collect();
    rule.id = free_id(&taken, base);
    let id = rule.id.clone();
    rules.insert(0, rule);
    write_rules(&settings, &rules)?;
    Ok(format!(
        "Saved as {id} for {place}; sessions started now use it"
    ))
}

static RULES_WRITE: Mutex<()> = Mutex::new(());

const SESSION_IDS: usize = 64;

pub(super) const STALE: &str =
    "The rules changed since this page read them; read again, then change them";

fn write_rules(settings: &Settings, rules: &[Rule]) -> Result<(), String> {
    let text = serde_json::to_string(rules).map_err(mono_core::err::text)?;
    let parsed = Setting::AuditRules.parse(&text)?;
    settings
        .write(&Scope::Global, Setting::AuditRules, &parsed)
        .map_err(mono_core::err::text)
}

fn scope_of(scope: Option<RepoId>) -> Scope {
    scope.map_or(Scope::Global, Scope::Repo)
}

pub(super) fn load_rules(db: Option<&Path>, scope: Option<RepoId>) -> Result<Listed, String> {
    let settings = settings_at(db)?;
    let (all, faults) = stored_rules_marked(&settings).map_err(mono_core::err::text)?;
    let own = scope.is_some_and(|id| {
        let key = Some(project_key(id));
        all.iter().any(|r| r.project == key)
    });
    Ok(Listed {
        rules: rules_for(&all, &scope_of(scope)),
        own,
        faults: marks(&all, faults),
    })
}

pub(super) fn marks(all: &[Rule], faults: Vec<(usize, RuleError)>) -> Vec<Mark> {
    faults
        .into_iter()
        .filter_map(|(ix, error)| {
            let rule = all.get(ix)?.clone();
            let nth = all[..ix].iter().filter(|r| **r == rule).count();
            Some(Mark { rule, nth, error })
        })
        .collect()
}

pub(super) fn merged(
    all: &[Rule],
    scope: Option<RepoId>,
    view: &[Rule],
) -> Result<Vec<Rule>, String> {
    let shared: Vec<Rule> = all
        .iter()
        .filter(|r| r.project.is_none())
        .cloned()
        .collect();
    let Some(id) = scope else {
        if view.iter().any(|r| r.project.is_some()) {
            return Err("a project's rule is changed in that project".into());
        }
        let mut out: Vec<Rule> = all
            .iter()
            .filter(|r| r.project.is_some())
            .cloned()
            .collect();
        out.extend_from_slice(view);
        return Ok(out);
    };
    let key = Some(project_key(id));
    let n = view.iter().take_while(|r| r.project == key).count();
    if view[n..] != shared[..] {
        return Err("only this project's rules change here".into());
    }
    let mut out = view[..n].to_vec();
    out.extend(
        all.iter()
            .filter(|r| r.project.is_some() && r.project != key)
            .cloned(),
    );
    out.extend(shared);
    Ok(out)
}

pub(super) fn save_rules(
    db: Option<&Path>,
    scope: Option<RepoId>,
    base: &[Rule],
    rules: &[Rule],
) -> Result<Listed, String> {
    let settings = settings_at(db)?;
    let _one = RULES_WRITE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (all, refused) = stored_rules_marked(&settings).map_err(mono_core::err::text)?;
    if rules_for(&all, &scope_of(scope)) != base {
        return Err(STALE.into());
    }
    let out = merged(&all, scope, rules)?;
    if refused.is_empty() {
        validate(&out).map_err(mono_core::err::text)?;
        write_rules(&settings, &out)?;
    } else {
        write_shrinking(&settings, &out).map_err(mono_core::err::text)?;
    }
    load_rules(db, scope)
}

pub(super) fn test_rules(rules: &[Rule], text: &str) -> Result<Tested, String> {
    let compiled = Rules::compile(rules, &[]).map_err(mono_core::err::text)?;
    let out = compiled.apply(text, &Ctx::wire());
    let hits = out
        .hits
        .iter()
        .map(|h| RuleHit {
            rule: h.rule.clone(),
            action: h.action.as_str().to_owned(),
            start: h.start,
            len: h.len,
            class: h.class,
            part: "test".into(),
            tool_use_id: None,
            excerpt: String::new(),
        })
        .collect();
    Ok(Tested {
        text: out.text,
        hits,
        denied: out.denied,
    })
}

#[cfg(test)]
mod tests;
