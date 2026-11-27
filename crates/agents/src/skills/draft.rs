use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use mono_core::domain::{
    MergeRequestState, Repo, Skill, SkillId, SkillSource, Stage, Workstream, WorkstreamId,
};
use mono_core::redact::redact_text;
use mono_core::store::skill_review::{self, Proposal};
use mono_core::store::{Store, repos, sessions, skills, tasks, workstreams};
use mono_git::run::Git;

use super::materialise::valid_name;
use super::review::head_blobs;
use super::{Error, Result};
use crate::harness::SessionEvent;
use crate::harness::transcript::{Replayed, replay};

const TIMEOUT: Duration = Duration::from_secs(30);
const MERGES: &str = "--max-count=500";
const MAX_SOURCES: usize = 50;
const MESSAGES: usize = 3;
const MESSAGE_CHARS: usize = 600;
const TRANSCRIPT_CAP: u64 = 32 << 20;
const NAME_CHARS: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Commit {
    pub(crate) subject: String,
    pub(crate) files: Vec<String>,
}

pub(crate) fn parse_log(out: &str) -> Vec<Commit> {
    out.split('\u{1e}')
        .filter(|r| !r.is_empty())
        .map(|r| {
            let mut lines = r.lines();
            let subject = lines.next().unwrap_or_default().trim().to_owned();
            let files = lines.filter(|l| !l.is_empty()).map(str::to_owned).collect();
            Commit { subject, files }
        })
        .collect()
}

pub(crate) fn parse_parents(out: &str) -> Vec<Vec<String>> {
    out.lines()
        .map(|l| {
            l.split(' ')
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .collect()
}

pub(crate) fn slug(branch: &str) -> String {
    let mut out = String::new();
    for c in branch.chars().flat_map(char::to_lowercase) {
        let keep = c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
        let c = if keep { c } else { '-' };
        if !(c == '-' && out.ends_with('-')) {
            out.push(c);
        }
    }
    let s: String = out
        .trim_matches(['-', '.'])
        .chars()
        .take(NAME_CHARS)
        .collect();
    let s = s.trim_end_matches(['-', '.']).to_owned();
    if valid_name(&s) { s } else { "skill".into() }
}

fn free_name(store: &Store, repo: &Repo, base: &str) -> Result<String> {
    let mut name = base.to_owned();
    let mut n = 1;
    while skills::get_by_name(store.conn(), Some(repo.id), &name)?.is_some() {
        n += 1;
        name = format!("{base}-{n}");
    }
    Ok(name)
}

fn commit_of(git: &Git, cwd: &Path, spec: &str) -> Result<Option<String>> {
    let spec = format!("{spec}^{{commit}}");
    let out = git.run_any(cwd, &["rev-parse", "--verify", "-q", &spec], TIMEOUT, None)?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Ok((out.status.success() && !id.is_empty()).then_some(id))
}

fn resolve(git: &Git, cwd: &Path, branch: &str) -> Result<Option<String>> {
    for spec in [
        format!("refs/heads/{branch}"),
        format!("refs/remotes/origin/{branch}"),
    ] {
        if let Some(id) = commit_of(git, cwd, &spec)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn range(git: &Git, repo: &Repo, tip: &str) -> Result<Vec<String>> {
    let cwd = repo.path.as_path();
    let Some(base) = resolve(git, cwd, &repo.default_branch)? else {
        return Ok(vec!["-n".into(), "1".into(), tip.to_owned()]);
    };
    let argv = [
        "rev-list",
        "--first-parent",
        "--merges",
        "--parents",
        MERGES,
        &base,
    ];
    let out = git.run(cwd, &argv, TIMEOUT)?;
    let merges = parse_parents(&String::from_utf8_lossy(&out.stdout));
    if let Some(m) = merges.iter().find(|m| m.iter().skip(2).any(|p| p == tip)) {
        return Ok(vec![format!("{}..{tip}", m[1])]);
    }
    let out = git.run_any(cwd, &["merge-base", &base, tip], TIMEOUT, None)?;
    let fork = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if out.status.success() && !fork.is_empty() && fork != tip {
        return Ok(vec![format!("{fork}..{tip}")]);
    }
    Ok(vec!["-n".into(), "1".into(), tip.to_owned()])
}

pub(crate) fn commits(git: &Git, repo: &Repo, branch: &str) -> Result<Vec<Commit>> {
    let Some(tip) = resolve(git, &repo.path, branch)? else {
        return Err(Error::Refused("the branch is gone; nothing to read"));
    };
    let mut argv: Vec<String> = [
        "-c",
        "core.quotePath=false",
        "log",
        "--no-merges",
        "--reverse",
        "--format=%x1e%s",
        "--name-only",
    ]
    .map(str::to_owned)
    .to_vec();
    argv.extend(range(git, repo, &tip)?);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let out = git.run(&repo.path, &argv, TIMEOUT)?;
    Ok(parse_log(&String::from_utf8_lossy(&out.stdout)))
}

pub(crate) fn last_messages(
    store: &Store,
    store_dir: Option<&Path>,
    ws: WorkstreamId,
) -> Vec<String> {
    let Some(dir) = store_dir else {
        return Vec::new();
    };
    let mut all = sessions::for_workstream(store.conn(), ws).unwrap_or_default();
    all.sort_by_key(|s| std::cmp::Reverse(s.started_at));
    for s in all {
        let Ok(lines) = replay(dir, &s.transcript_path, TRANSCRIPT_CAP) else {
            continue;
        };
        let texts: Vec<String> = lines
            .into_iter()
            .filter_map(|r| match r {
                Replayed::Event(SessionEvent::Text { text }) if !text.trim().is_empty() => {
                    Some(text)
                }
                _ => None,
            })
            .collect();
        if !texts.is_empty() {
            let from = texts.len().saturating_sub(MESSAGES);
            return texts[from..].to_vec();
        }
    }
    Vec::new()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sources {
    pub(crate) title: String,
    pub(crate) repo: String,
    pub(crate) branch: String,
    pub(crate) commits: Vec<Commit>,
    pub(crate) files: Vec<String>,
    pub(crate) messages: Vec<String>,
}

pub(crate) fn render(s: &Sources) -> String {
    let mut out = format!("# {}\n\n## When to use\n\n", one_line(&s.title));
    let shown: Vec<String> = s.files.iter().take(3).map(|f| format!("`{f}`")).collect();
    let what = if shown.is_empty() {
        format!("the code of {}", s.repo)
    } else {
        shown.join(", ")
    };
    let _ = writeln!(
        out,
        "When a change touches {what}. Learned from branch `{}` in {}.",
        s.branch, s.repo
    );
    out.push_str("\n## Steps\n\n");
    for (ix, c) in s.commits.iter().enumerate() {
        let _ = writeln!(out, "{}. {}", ix + 1, one_line(&c.subject));
    }
    if s.commits.is_empty() {
        out.push_str("No commits found.\n");
    }
    out.push_str("\n## Files\n\n");
    for f in &s.files {
        let _ = writeln!(out, "- `{f}`");
    }
    if s.files.is_empty() {
        out.push_str("None at HEAD.\n");
    }
    if !s.messages.is_empty() {
        out.push_str("\n## From the session\n");
        for m in &s.messages {
            out.push('\n');
            let cut: String = redact_text(m.trim()).chars().take(MESSAGE_CHARS).collect();
            for line in cut.lines() {
                let _ = writeln!(out, "> {line}");
            }
        }
    }
    out
}

fn one_line(s: &str) -> String {
    redact_text(s).replace(['\n', '\r'], " ")
}

pub(crate) fn build(
    git: &Git,
    store: &Store,
    store_dir: Option<&Path>,
    ws: &Workstream,
) -> Result<(Repo, String, Vec<SkillSource>)> {
    let mr = ws.merge_request.as_ref().map(|m| m.state);
    if ws.stage < Stage::Merged && mr != Some(MergeRequestState::Merged) {
        return Err(Error::Refused("the workstream has not merged"));
    }
    let Some(repo) = repos::get(store.conn(), ws.repo)? else {
        return Err(Error::Refused("the project is gone"));
    };
    let commits = commits(git, &repo, &ws.branch)?;
    let mut seen = HashSet::new();
    let touched: Vec<String> = commits
        .iter()
        .flat_map(|c| &c.files)
        .filter(|f| seen.insert(f.as_str()))
        .cloned()
        .collect();
    let probe = Skill {
        id: SkillId::new(),
        repo: Some(repo.id),
        name: String::new(),
        body: String::new(),
        sources: touched
            .iter()
            .map(|p| SkillSource {
                repo: repo.id,
                path: p.clone(),
                blob: String::new(),
            })
            .collect(),
        stale: false,
    };
    let head = head_blobs(git, &repo, std::slice::from_ref(&probe))?;
    let sources: Vec<SkillSource> = touched
        .iter()
        .filter_map(|p| {
            let blob = head.get(p)?.clone()?;
            Some(SkillSource {
                repo: repo.id,
                path: p.clone(),
                blob,
            })
        })
        .take(MAX_SOURCES)
        .collect();
    let title = tasks::get(store.conn(), ws.task)?.map_or_else(|| ws.branch.clone(), |t| t.title);
    let src = Sources {
        title,
        repo: repo.name.clone(),
        branch: ws.branch.clone(),
        commits,
        files: sources.iter().map(|s| s.path.clone()).collect(),
        messages: last_messages(store, store_dir, ws.id),
    };
    Ok((repo, render(&src), sources))
}

pub fn make_skill(
    git: &Git,
    store: &Store,
    store_dir: Option<&Path>,
    ws: WorkstreamId,
) -> Result<SkillId> {
    let Some(w) = workstreams::get(store.conn(), ws)? else {
        return Err(Error::Refused("the workstream is gone"));
    };
    let (repo, body, sources) = build(git, store, store_dir, &w)?;
    let skill = Skill {
        id: SkillId::new(),
        repo: Some(repo.id),
        name: free_name(store, &repo, &slug(&w.branch))?,
        body,
        sources,
        stale: false,
    };
    skill_review::insert_draft(store.conn(), &skill, Some(ws))?;
    Ok(skill.id)
}

pub fn regenerate(git: &Git, store: &Store, store_dir: Option<&Path>, id: SkillId) -> Result<()> {
    let review = skill_review::get(store.conn(), id)?;
    let mut ws = None;
    for w in &review.workstreams {
        if let Some(found) = workstreams::get(store.conn(), *w)? {
            ws = Some(found);
            break;
        }
    }
    let Some(ws) = ws else {
        return Err(Error::Refused("the skill has no source workstream"));
    };
    let (_, body, sources) = build(git, store, store_dir, &ws)?;
    if !skill_review::propose(store.conn(), id, &Proposal { body, sources })? {
        return Err(Error::Refused("the skill is gone"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
