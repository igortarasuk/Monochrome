use std::fmt::Write as _;

use mono_core::domain::{
    CommentPart, CommentSide, InfraKind, Repo, RepoId, Skill, Task, TaskSource, Workstream,
    WorkstreamId,
};
use mono_core::redact::Redacted;
use mono_core::store::profiles::Profiled;
use mono_core::store::{Store, infra, repos, skill_review, skills, tasks, workstreams};
use mono_git::state::{HeadState, Op, Snapshot};
use serde::Serialize;

pub mod mono;
pub mod ops;

const CAP: usize = 4_000;
const SUMMARY_MAX: usize = 100;
const NAME_MAX: usize = 60;
const ANCHOR_MAX: usize = 120;
const NONE: &str = "none";

const LISTS: [usize; 2] = [1, 2];

const HOUSE_RULES: [&str; 5] = [
    "commit subjects are short and imperative, with no body",
    "no attribution lines or generated-by footers in commits or merge requests",
    "no model or provider names in code, they come from settings",
    "never push; the engineer pushes",
    "secrets stay in the vault: use one through the monochrome secret_run tool, never paste or print it",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Store(#[from] mono_core::store::Error),
    #[error("{0} not found in the store")]
    Missing(&'static str),
}

type Result<T> = std::result::Result<T, Error>;

pub fn build(store: &Store, workstream: WorkstreamId, snapshot: &Snapshot) -> Result<String> {
    build_in(store, workstream, snapshot, None)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    pub worktree: std::path::PathBuf,
    pub branch: Option<String>,
    pub base: Option<String>,
    pub main: std::path::PathBuf,
}

pub fn build_in(
    store: &Store,
    workstream: WorkstreamId,
    snapshot: &Snapshot,
    checkout: Option<&Checkout>,
) -> Result<String> {
    build_in_as(
        store,
        workstream,
        snapshot,
        checkout,
        (&Profiled::Any, Skills::Listed),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skills {
    Listed,
    Native,
}

pub const NATIVE_SKILLS: &str = "## Skills\n\
- listed natively by the `monochrome` plugin; its Skill tool loads a body, `skill_list` and `skill_get` search them";

pub fn build_in_as(
    store: &Store,
    workstream: WorkstreamId,
    snapshot: &Snapshot,
    checkout: Option<&Checkout>,
    (who, skills): (&Profiled, Skills),
) -> Result<String> {
    let conn = store.conn();
    let ws = workstreams::get(conn, workstream)?.ok_or(Error::Missing("workstream"))?;
    let task = tasks::get(conn, ws.task)?.ok_or(Error::Missing("task"))?;
    let repo = repos::get(conn, ws.repo)?.ok_or(Error::Missing("repo"))?;
    let mut blocks = vec![
        task_block(store, &task, &ws)?,
        match skills {
            Skills::Listed => skills_block_as(store, &repo, who)?,
            Skills::Native => NATIVE_SKILLS.to_owned(),
        },
        infra_block(store, &repo)?,
        match checkout {
            Some(c) => worktree_block(&repo, snapshot, c),
            None => git_block(&repo, snapshot),
        },
        rules_block(),
    ];
    let mut lists = LISTS.to_vec();
    let query = format!("{} {}", task.title, task.purpose);
    let recalled = match crate::memory::deliver::opening_as(store, repo.id, who, &query) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!("memory recall failed: {e}");
            String::new()
        }
    };
    if !recalled.is_empty() {
        lists.push(blocks.len());
        blocks.push(recalled);
    }
    Ok(fit(&blocks, &lists, CAP))
}

fn fit(blocks: &[String], lists: &[usize], cap: usize) -> String {
    let lines: Vec<Vec<&str>> = blocks.iter().map(|b| b.lines().collect()).collect();
    let mut kept: Vec<usize> = lines.iter().map(Vec::len).collect();
    loop {
        let out = render(&lines, &kept);
        let total = out.chars().count();
        if total <= cap {
            return out;
        }
        let mut order: Vec<usize> = lists
            .iter()
            .copied()
            .filter(|&i| i < lines.len() && kept[i] > 2)
            .collect();
        order.sort_by_key(|&i| std::cmp::Reverse((kept[i], i)));
        let Some(&victim) = order.first() else {
            return out;
        };
        let floor = order.get(1).map_or(2, |&i| kept[i].max(2));
        let mut overflow = total - cap;
        let mut dropped = 0;
        while kept[victim] > 2 && (dropped == 0 || (kept[victim] > floor && overflow > 0)) {
            kept[victim] -= 1;
            overflow = overflow.saturating_sub(lines[victim][kept[victim]].chars().count() + 1);
            dropped += 1;
        }
    }
}

fn render(lines: &[Vec<&str>], kept: &[usize]) -> String {
    let mut parts = Vec::with_capacity(lines.len());
    for (block, &n) in lines.iter().zip(kept) {
        let mut text = block[..n].join("\n");
        if n < block.len() {
            let _ = write!(text, "\n… and {} more", block.len() - n);
        }
        parts.push(text);
    }
    parts.join("\n\n")
}

fn one_line(text: &str) -> String {
    precise(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn precise(text: &str) -> String {
    Redacted::precise(text).into_string()
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", head.trim_end())
}

fn defang(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|l| {
            if l.trim_start().starts_with('#') {
                format!("\\{}", l.trim_start())
            } else {
                l.to_owned()
            }
        })
        .collect();
    lines.join("\n")
}

fn tag<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::from("unknown"),
    }
}

fn task_block(store: &Store, task: &Task, ws: &Workstream) -> Result<String> {
    let conn = store.conn();
    let mut out = String::from("## Task\n");
    let id = match &task.source {
        TaskSource::Linear { identifier, .. } => format!("{} ", one_line(identifier)),
        TaskSource::Local => String::new(),
    };
    let _ = writeln!(
        out,
        "**{id}{}** (stage: {})",
        one_line(&task.title),
        tag(&task.stage)
    );
    let purpose = defang(&precise(task.purpose.trim()));
    let _ = writeln!(
        out,
        "Purpose: {}",
        if purpose.is_empty() { NONE } else { &purpose }
    );
    let mut chain: Vec<String> = tasks::ancestors(conn, task.id)?
        .iter()
        .map(|t| one_line(&t.title))
        .collect();
    chain.reverse();
    let _ = writeln!(
        out,
        "- parent chain: {}",
        if chain.is_empty() {
            NONE.into()
        } else {
            chain.join(" > ")
        }
    );
    let _ = writeln!(
        out,
        "- this workstream: branch {}, stage {}",
        one_line(&ws.branch),
        tag(&ws.stage)
    );
    out.push_str("- sibling workstreams in other repos:");
    let mut any = false;
    for other in workstreams::for_task(conn, task.id)? {
        if other.id == ws.id {
            continue;
        }
        any = true;
        let name = repos::get(conn, other.repo)?.map_or_else(|| "unknown".into(), |r| r.name);
        let _ = write!(
            out,
            "\n  - {} on {}: {}{}",
            one_line(&name),
            one_line(&other.branch),
            tag(&other.stage),
            other.merge_request.map_or_else(String::new, |m| format!(
                " (MR #{} {})",
                m.number,
                tag(&m.state)
            ))
        );
    }
    if !any {
        out.push_str(" none");
    }
    Ok(out)
}

pub(crate) fn summary(body: &str) -> String {
    let mut in_front = false;
    for (i, line) in body.lines().enumerate() {
        let line = line.trim();
        if i == 0 && line == "---" {
            in_front = true;
            continue;
        }
        if in_front {
            if line == "---" {
                in_front = false;
            } else if let Some(d) = line.strip_prefix("description:") {
                return one_line(d.trim().trim_matches(['"', '\'']));
            }
            continue;
        }
        if !line.is_empty() && !line.starts_with('#') {
            return one_line(line);
        }
    }
    String::new()
}

fn entry(name: &str, description: &str) -> String {
    let name = clip(&one_line(name), NAME_MAX);
    let description = clip(description, SUMMARY_MAX);
    if description.is_empty() {
        format!("- {name}")
    } else {
        format!("- {name}: {description}")
    }
}

#[cfg(test)]
fn skills_block(store: &Store, repo: &Repo) -> Result<String> {
    skills_block_as(store, repo, &Profiled::Any)
}

fn skills_block_as(store: &Store, repo: &Repo, who: &Profiled) -> Result<String> {
    let held = skill_review::proposed(store.conn())?;
    let mut found: Vec<Skill> = skills::list_as(store.conn(), who)?
        .into_iter()
        .filter(|s| !s.stale && !held.contains(&s.id))
        .filter(|s| s.repo.is_none_or(|r| r == repo.id))
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = String::from("## Skills (bodies on demand through `skill.get`)");
    for s in &found {
        out.push('\n');
        out.push_str(&entry(&s.name, &summary(&s.body)));
    }
    if found.is_empty() {
        out.push('\n');
        out.push_str(NONE);
    }
    Ok(out)
}

fn infra_block(store: &Store, repo: &Repo) -> Result<String> {
    let all = infra::list(store.conn())?;
    let repos = repos::list(store.conn())?;
    let path = repo.path.to_string_lossy();
    let by_name = repos.iter().filter(|r| r.name == repo.name).count() == 1;
    let own: Vec<_> = all
        .iter()
        .filter(|n| n.kind == InfraKind::Repo)
        .filter(|n| {
            n.location == path
                || (by_name
                    && n.name == repo.name
                    && !repos.iter().any(|r| r.path.to_string_lossy() == n.location))
        })
        .map(|n| n.id)
        .collect();
    let mut linked: Vec<_> = all
        .iter()
        .filter(|n| {
            own.iter().any(|o| n.links.contains(o))
                || all
                    .iter()
                    .any(|o| own.contains(&o.id) && o.links.contains(&n.id))
        })
        .filter(|n| !own.contains(&n.id))
        .collect();
    linked.sort_by(|a, b| (&a.name, a.id.0).cmp(&(&b.name, b.id.0)));
    let mut out = String::from("## Infra linked to this repo");
    for n in &linked {
        out.push('\n');
        let place = one_line(&n.location);
        out.push_str(&entry(
            &n.name,
            &if place.is_empty() {
                tag(&n.kind)
            } else {
                format!("{}, {place}", tag(&n.kind))
            },
        ));
    }
    if linked.is_empty() {
        out.push('\n');
        out.push_str(NONE);
    }
    Ok(out)
}

fn head_line(head: &HeadState) -> String {
    match head {
        HeadState::OnBranch { name } => format!("on branch {}", one_line(name)),
        HeadState::Detached { commit } => format!("detached at {}", sha(commit)),
        HeadState::Rebasing {
            onto, step, total, ..
        } => match (step, total) {
            (Some(s), Some(t)) => format!("rebasing onto {} (step {s} of {t})", one_line(onto)),
            _ => format!("rebasing onto {}", one_line(onto)),
        },
        HeadState::Applying => "applying a mailbox".into(),
        HeadState::Merging { into } => format!("merging into {}", one_line(into)),
        HeadState::CherryPicking => "cherry-picking".into(),
        HeadState::Reverting => "reverting".into(),
        HeadState::Sequencing { .. } => "a cherry-pick or revert sequence is stopped".into(),
        HeadState::Bisecting => "bisecting".into(),
        HeadState::NoRepo => "no git repository here".into(),
    }
}

fn sha(commit: &str) -> String {
    let c = commit.trim();
    if !c.is_empty() && c.chars().all(|ch| ch.is_ascii_hexdigit()) {
        c.to_owned()
    } else {
        one_line(c)
    }
}

fn changes_line(s: &Snapshot) -> String {
    let counts = [
        (s.conflicted.len(), "conflicted"),
        (s.staged.len(), "staged"),
        (s.unstaged.len(), "unstaged"),
        (s.untracked.len(), "untracked"),
    ];
    let parts: Vec<String> = counts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
    if parts.is_empty() {
        "clean".into()
    } else {
        parts.join(", ")
    }
}

fn checkout_lines(c: &Checkout, engineer: &HeadState) -> String {
    let at = one_line(&c.worktree.display().to_string());
    let on = match (&c.branch, &c.base) {
        (Some(b), _) => format!("on branch {}", one_line(b)),
        (None, Some(b)) => format!("detached at the tip of {}", one_line(b)),
        (None, None) => "detached".to_owned(),
    };
    let main = one_line(&c.main.display().to_string());
    format!(
        "- checkout: own worktree {at}, {on}\n\
         - the engineer's checkout: {main}, {}; leave it alone\n",
        head_line(engineer)
    )
}

pub const MEMORY_HINT: &str = "## Memory tools\n\
- before work this project may have met already, search it with the monochrome `memory_search` tool, passing the files involved\n\
- write a decision, a convention or a lesson worth keeping with `note_write`\n\
- project knowledge (how this project does things, decisions, how its APIs are called, its structure, errors and their fixes) goes to Monochrome through `note_write`; it is kept in Monochrome's database, never in your own memory or in files\n\
- your own memory is for what holds about the engineer across projects; never write one fact to both\n\
- before writing either, check `memory_search`: what the project memory already holds is not written again\n\
- query `memory_search` with a few distinctive keywords and the files involved, not a whole sentence; an empty answer means nothing is recorded about it yet\n\
- when the engineer mentions a highlighted or reported problem, `lint_report` lists Monochrome's linter findings with the tool and rule that raised each\n\
- before saying a function, type or behaviour exists or not, and before writing a helper, search with `code_search` (meaning and exact names), read the file it points to, and cite file:line in the conclusion\n\
- before changing a function, and to follow logic across files, ask `code_calls` who calls it and what it calls\n\
- after you change a function, and once you have worked out what an unclear block does, record it with `code_note`: what the block is for, its logic, what changed and why; code_search ranks these notes first";

pub fn project_blocks(store: &Store, repo: RepoId) -> Result<String> {
    project_blocks_as(store, repo, (&Profiled::Any, Skills::Listed))
}

pub fn project_blocks_as(
    store: &Store,
    repo: RepoId,
    (who, listed): (&Profiled, Skills),
) -> Result<String> {
    let repo = repos::get(store.conn(), repo)?.ok_or(Error::Missing("repo"))?;
    let mut blocks = Vec::new();
    let mut lists = Vec::new();
    let skills = skills_block_as(store, &repo, who)?;
    if listed == Skills::Listed && !skills.ends_with(&format!("\n{NONE}")) {
        lists.push(blocks.len());
        blocks.push(skills);
    }
    match memory_rules_as(store, repo.id, who) {
        Ok(text) if !text.is_empty() => {
            lists.push(blocks.len());
            blocks.push(text);
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("memory rules not read: {e}"),
    }
    blocks.push(MEMORY_HINT.to_owned());
    Ok(fit(&blocks, &lists, CAP))
}

pub const RULES_HEADING: &str = "## Project rules (from memory)";

pub fn memory_rules(store: &Store, repo: RepoId) -> Result<String> {
    memory_rules_as(store, repo, &Profiled::Any)
}

pub fn memory_rules_as(store: &Store, repo: RepoId, who: &Profiled) -> Result<String> {
    use mono_core::memory::Kind;
    let conn = store.conn();
    let mut picked: Vec<_> = mono_core::store::memory::list_as(conn, repo, who)?
        .into_iter()
        .filter(|r| !r.stale && (r.pinned || matches!(r.kind, Kind::Convention | Kind::Gotcha)))
        .collect();
    picked.sort_by_key(|r| (std::cmp::Reverse(r.pinned), std::cmp::Reverse(r.id.clock)));
    let (text, shown) = crate::memory::deliver::render(RULES_HEADING, &picked, CAP);
    mono_core::store::memory::bump_uses(conn, &shown)?;
    Ok(text)
}

pub fn checkout_block(c: &Checkout, engineer: &HeadState) -> String {
    format!("## Checkout\n{}", checkout_lines(c, engineer))
        .trim_end()
        .to_owned()
}

fn worktree_block(repo: &Repo, s: &Snapshot, c: &Checkout) -> String {
    let mut out = String::from("## Git state\n");
    out.push_str(&checkout_lines(c, &s.head));
    let default = one_line(&repo.default_branch);
    if repo.allow_direct_commits {
        let _ = write!(out, "- default branch: {default} (direct commits allowed)");
    } else {
        let _ = write!(
            out,
            "- default branch: {default} (read-only here, work on a task branch)"
        );
    }
    out
}

fn git_block(repo: &Repo, s: &Snapshot) -> String {
    let on_default =
        matches!(&s.head, HeadState::OnBranch { name } if *name == repo.default_branch);
    let default = one_line(&repo.default_branch);
    let mut out = String::from("## Git state\n");
    let _ = writeln!(out, "- head: {}", head_line(&s.head));
    let default_line = if repo.allow_direct_commits {
        format!("- default branch: {default} (direct commits allowed)\n")
    } else {
        format!("- default branch: {default} (read-only here, work on a task branch)\n")
    };
    out.push_str(&default_line);
    let upstream_line = match (&s.upstream, s.upstream_gone) {
        (Some(up), true) => format!("- upstream: {} (gone from the remote)\n", one_line(up)),
        (Some(up), false) => format!(
            "- upstream: {}, ahead {}, behind {}\n",
            one_line(up),
            s.ahead,
            s.behind
        ),
        (None, _) => "- upstream: none\n".into(),
    };
    out.push_str(&upstream_line);
    let ops: Vec<String> = s
        .allowed(on_default, repo.allow_direct_commits)
        .iter()
        .map(|op: &Op| tag(op))
        .collect();
    let _ = writeln!(
        out,
        "- allowed operations: {}",
        if ops.is_empty() {
            NONE.into()
        } else {
            ops.join(", ")
        }
    );
    let _ = write!(out, "- changes: {}", changes_line(s));
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentLine {
    pub id: i64,
    pub path: String,
    pub side: CommentSide,
    pub line: u32,
    pub part: CommentPart,
    pub anchor: String,
    pub body: String,
}

pub fn review_comments_block(comments: &[CommentLine]) -> String {
    let mut sorted: Vec<&CommentLine> = comments.iter().collect();
    sorted.sort_by(|a, b| {
        let key = |c: &CommentLine| (c.path.clone(), c.side, c.line, c.id);
        key(a).cmp(&key(b))
    });
    let mut out = String::from("## Review comments");
    for c in sorted {
        let (side, part) = (c.side.word(), c.part.word());
        let _ = write!(out, "\n- {}:{} ({side}, {part})", one_line(&c.path), c.line);
        let _ = write!(out, "\n  > {}", clip(&one_line(&c.anchor), ANCHOR_MAX));
        for line in defang(&precise(c.body.trim_end())).lines() {
            if line.trim().is_empty() {
                out.push('\n');
            } else {
                let _ = write!(out, "\n  {}", line.trim_end());
            }
        }
    }
    out
}

fn rules_block() -> String {
    let mut out = String::from("## House rules");
    for rule in HOUSE_RULES {
        out.push_str("\n- ");
        out.push_str(rule);
    }
    out
}

#[cfg(test)]
mod tests;
