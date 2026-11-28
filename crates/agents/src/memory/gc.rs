use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mono_core::domain::SessionId;
use mono_core::memory::{Audience, Draft, Evidence, Kind, Link, Record, RecordId, Source};
use mono_core::redact::Rules;
use mono_core::store::events::{self as log, Event};
use mono_core::store::{Store, memory, sessions};
use mono_git::run::Git;
use serde::Deserialize;
use time::OffsetDateTime;
use tokio::sync::mpsc::error::TryRecvError;

use super::tools::{self, Note, Shown, ToolError};
use crate::harness::{Harness, Permission, Profile, Session, SessionEvent, SpawnSpec};

pub const KNOWN_MAX: usize = 60;
pub const LESSONS_MAX: usize = 12;
pub const WAIT: Duration = Duration::from_secs(300);
const KNOWN_TEXT_MAX: usize = 300;
const POLL: Duration = Duration::from_millis(200);
const EVENT: &str = "memory.gc";
const NO_TOOLS: &str = "the memory pass answers from the conversation, with no tools";

const ASK: &str = "Monochrome memory pass. Call no tool; answer with one JSON object and nothing else.

Look back over this whole session and write down what a later session in this project should know: how things are done here, what was decided and why, conventions agreed with the engineer, facts about the architecture or the infrastructure. Record knowledge, not history: no failures, commands or steps unless they teach a rule worth keeping.";

const SHAPE: &str = r#"Answer in this shape:
{"learned":[{"kind":"decision|gotcha|convention|note","text":"one or two plain sentences","files":["path relative to the project"],"replaces":2,"audience":"team|personal"}],"drop":[3]}
"audience" is team for project knowledge the team should share and personal for the engineer's own preferences, machine-local paths or setup, and anything about people; left out means team. "replaces" names a record above that the lesson updates or contradicts; leave it out otherwise. "drop" lists records this session proved wrong or obsolete. Leave out what the memory already holds; empty lists when nothing new was learned."#;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Answer {
    #[serde(default)]
    pub learned: Vec<Lesson>,
    #[serde(default)]
    pub drop: Vec<usize>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Lesson {
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub replaces: Option<usize>,
    #[serde(default)]
    pub audience: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pass {
    pub added: Vec<RecordId>,
    pub removed: usize,
    pub skipped: usize,
}

pub fn known(store: &Store, session: SessionId) -> Result<Vec<Record>, ToolError> {
    let conn = store.conn();
    let Some(repo) = sessions::repo_of(conn, session)? else {
        return Err(ToolError::Refused("the session has no project"));
    };
    let who = mono_core::store::profiles::Profiled::of_session(conn, session)?;
    let mut all: Vec<Record> = memory::list_as(conn, repo, &who)?
        .into_iter()
        .filter(|r| !r.stale)
        .collect();
    all.sort_by_key(|r| std::cmp::Reverse(r.id.clock));
    all.truncate(KNOWN_MAX);
    Ok(all)
}

pub fn prompt(known: &[Record]) -> String {
    let mut out = format!("{ASK}\n\n");
    if known.is_empty() {
        out.push_str("The project's memory is empty.\n\n");
    } else {
        out.push_str("The project's memory already holds:\n");
        for (i, r) in known.iter().enumerate() {
            let text: String = r.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let text: String = text.chars().take(KNOWN_TEXT_MAX).collect();
            let _ = writeln!(out, "[{}] {}: {text}", i + 1, r.kind.as_str());
        }
        out.push('\n');
    }
    out.push_str(SHAPE);
    out
}

pub fn parse(text: &str) -> Option<Answer> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok()
}

fn of(known: &[Record], n: usize) -> Option<&Record> {
    n.checked_sub(1).and_then(|i| known.get(i))
}

pub fn window(store: &Store, session: SessionId) -> Result<(bool, Vec<Event>), ToolError> {
    let conn = store.conn();
    let upto = log::upto(conn, session)?;
    let fresh = log::after(conn, session, upto.as_ref())?;
    Ok((upto.is_some(), fresh))
}

fn causes(fresh: &[Event]) -> Vec<Evidence> {
    let said: Vec<&Event> = fresh
        .iter()
        .filter(|e| e.kind == crate::harness::delta::MESSAGE)
        .collect();
    let picked = if said.is_empty() {
        fresh.last().into_iter().collect()
    } else {
        said
    };
    picked
        .into_iter()
        .map(|e| Evidence {
            event: e.id.to_string(),
            excerpt: String::new(),
        })
        .collect()
}

fn removable(r: &Record) -> bool {
    !r.pinned && r.source != Source::Engineer
}

pub fn apply(
    git: &Git,
    store: &Store,
    session: SessionId,
    rules: &Rules,
    (known, answer): (&[Record], &Answer),
    now: OffsetDateTime,
) -> Result<Pass, ToolError> {
    let mut pass = Pass::default();
    let (_, fresh) = window(store, session)?;
    let cause = causes(&fresh);
    let mut drafts = Vec::new();
    let mut said = Vec::new();
    let mut gone: Vec<RecordId> = Vec::new();
    let mut repo = None;
    for l in answer.learned.iter().take(LESSONS_MAX) {
        let note = Note {
            kind: l.kind.clone(),
            text: l.text.clone(),
            paths: l.files.clone(),
            audience: l.audience.as_deref().and_then(Audience::parse),
        };
        let Ok(c) = tools::check_note(store, Some(session), &note) else {
            pass.skipped += 1;
            continue;
        };
        repo = Some(c.repo());
        let blobs = tools::hash_note(git, &c).unwrap_or_default();
        let mut d = tools::draft(&c, &blobs, EVENT, rules, Source::Reducer);
        d.evidence.extend(cause.iter().cloned());
        if let Some(old) = l
            .replaces
            .and_then(|n| of(known, n))
            .filter(|r| r.source != Source::Engineer)
        {
            d.parent = Some(old.id.clone());
            gone.push(old.id.clone());
        }
        drafts.push(d);
        said.push(note.audience);
    }
    let dropped = answer.drop.iter().filter_map(|&n| of(known, n));
    for r in dropped.filter(|r| removable(r)) {
        let pinned = memory::get(store.conn(), &r.id)?.is_some_and(|now| now.pinned);
        if !pinned {
            gone.push(r.id.clone());
        }
    }
    gone.sort();
    gone.dedup();
    let Some(repo) = repo.or(sessions::repo_of(store.conn(), session)?) else {
        return Err(ToolError::Refused("the session has no project"));
    };
    let mark = |store: &Store| match fresh.last() {
        Some(e) => log::set_upto(store.conn(), session, &e.id),
        None => Ok(()),
    };
    if drafts.is_empty() && gone.is_empty() {
        mark(store)?;
        return Ok(pass);
    }
    let removed: Vec<Shown> = known
        .iter()
        .filter(|r| gone.contains(&r.id))
        .map(Shown::from)
        .collect();
    let removed_json = serde_json::to_string(&removed).unwrap_or_default();
    pass.added = memory::apply_pass(
        store.conn(),
        repo,
        session,
        now,
        (&drafts, &gone),
        &removed_json,
    )?;
    for (id, said) in pass.added.iter().zip(&said) {
        let kept = memory::audience(store.conn(), id)?;
        let to = said.unwrap_or(match kept {
            Some(Audience::Personal) => Audience::Personal,
            _ => Audience::Team,
        });
        memory::set_audience(store.conn(), id, to)?;
    }
    pass.removed = gone.len();
    mark(store)?;
    Ok(pass)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Gone {
    #[serde(default)]
    pub id: String,
    pub kind: Kind,
    pub text: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    pub source: Source,
}

pub fn gone(pass: &memory::Pass) -> Vec<Gone> {
    serde_json::from_str(&pass.removed).unwrap_or_default()
}

pub fn undo(
    store: &Store,
    repo: mono_core::domain::RepoId,
    pass: &memory::Pass,
    now: OffsetDateTime,
) -> Result<bool, ToolError> {
    let back = gone(pass);
    let drafts: Vec<Draft> = back
        .iter()
        .map(|g| Draft {
            id: RecordId {
                actor: String::new(),
                clock: 0,
            },
            parent: None,
            session: pass.session,
            kind: g.kind,
            source: g.source,
            text: g.text.clone(),
            links: g
                .paths
                .iter()
                .map(|p| Link {
                    path: p.clone(),
                    blob: None,
                })
                .collect(),
            evidence: Vec::new(),
        })
        .collect();
    let pins: Vec<bool> = back.iter().map(|g| g.pinned).collect();
    Ok(memory::undo_pass(
        store.conn(),
        repo,
        pass,
        now,
        (&drafts, &pins),
    )?)
}

pub fn run(session: &mut Session, prompt: &str, wait: Duration) -> Result<String, String> {
    session
        .send(prompt)
        .map_err(|e| format!("cannot ask the fork: {:?}", e.kind()))?;
    let deadline = Instant::now() + wait;
    loop {
        match session.events().try_recv() {
            Ok(SessionEvent::Done {
                success: true,
                text,
            }) => return Ok(text),
            Ok(SessionEvent::Done { success: false, .. }) => {
                return Err("the fork ended its turn with an error".into());
            }
            Ok(SessionEvent::PermissionAsked(ask)) => {
                let no = Permission::Deny {
                    message: NO_TOOLS.into(),
                };
                let _ = session.answer_permission(&ask.request_id, &no);
            }
            Ok(_) => {}
            Err(TryRecvError::Empty) if Instant::now() >= deadline => {
                session.kill();
                return Err("the fork did not answer in time".into());
            }
            Err(TryRecvError::Empty) => std::thread::sleep(POLL),
            Err(TryRecvError::Disconnected) => return Err("the fork ended early".into()),
        }
    }
}

pub const LEARN_MODE: &str = "plan";

pub trait StoreAccess {
    fn with(&self, f: &mut dyn FnMut(&Store)) -> bool;
}

pub struct PassSpec<'a> {
    pub harness: &'a dyn Harness,
    pub git: &'a Git,
    pub cwd: &'a Path,
    pub project: &'a Path,
    pub session: SessionId,
    pub conversation: String,
    pub model: Option<String>,
    pub profile: Option<Profile>,
    pub mcp_config: PathBuf,
    pub path_env: &'a OsStr,
    pub rules: &'a Rules,
}

pub fn ask_fork(spec: &PassSpec<'_>, prompt: &str) -> Result<String, String> {
    let mut fork = spec
        .harness
        .spawn(SpawnSpec {
            cwd: spec.cwd,
            project: spec.project,
            model: spec.model.clone(),
            resume: Some(spec.conversation.clone()),
            fork: true,
            throwaway: true,
            mode: Some(LEARN_MODE.to_owned()),
            effort: None,
            profile: spec.profile.clone(),
            mcp_config: spec.mcp_config.clone(),
            path_env: spec.path_env,
            recorder: None,
            branch: None,
            allow: Vec::new(),
            system: None,
            plugins: Vec::new(),
        })
        .map_err(mono_core::err::text)?;
    let said = run(&mut fork, prompt, WAIT);
    fork.kill();
    said
}

pub fn pass(spec: &PassSpec<'_>, store: &dyn StoreAccess) -> Result<Pass, String> {
    const CLOSED: &str = "the store is not open";
    let mut known = None;
    if !store.with(&mut |s| known = Some(self::known(s, spec.session))) {
        return Err(CLOSED.into());
    }
    let known = known.ok_or(CLOSED)?.map_err(|e| e.to_string())?;
    let mut seen = None;
    if !store.with(&mut |s| seen = Some(window(s, spec.session))) {
        return Err(CLOSED.into());
    }
    let (marked, fresh) = seen.ok_or(CLOSED)?.map_err(|e| e.to_string())?;
    if marked && fresh.is_empty() {
        return Ok(Pass::default());
    }
    let said = ask_fork(spec, &prompt(&known));
    let answer = parse(&said?).ok_or("the fork answered no memory JSON")?;
    let now = OffsetDateTime::now_utc();
    let mut applied = None;
    if !store.with(&mut |s| {
        applied = Some(apply(
            spec.git,
            s,
            spec.session,
            spec.rules,
            (&known, &answer),
            now,
        ));
    }) {
        return Err(CLOSED.into());
    }
    applied.ok_or(CLOSED)?.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
