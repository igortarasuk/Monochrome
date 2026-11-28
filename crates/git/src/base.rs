use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mono_core::redact::redact_text;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::ops::check_rev;
use crate::parse::branch::parse_origin_head;
use crate::read::branch_remote;
use crate::run::{Git, GitError, LOCAL};
use crate::sync::{exists, is_ancestor};
use crate::worktree::Worktree;

const FETCH: Duration = Duration::from_secs(20);

pub const BACKOFF: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memo {
    #[serde(default)]
    pub failed: BTreeMap<String, i64>,
    #[serde(default)]
    pub no_remote_noted: bool,
}

impl Memo {
    pub fn backed_off(&self, remote: &str, now: OffsetDateTime) -> Option<OffsetDateTime> {
        let at = OffsetDateTime::from_unix_timestamp(*self.failed.get(remote)?).ok()?;
        let since = now - at;
        (since >= time::Duration::ZERO && since < BACKOFF).then(|| at.to_offset(now.offset()))
    }
}

fn not_fetched(remote: &str, at: OffsetDateTime) -> String {
    let utc = if at.offset().is_utc() { " UTC" } else { "" };
    format!(
        "not fetched: {remote} failed at {:02}:{:02}{utc}",
        at.hour(),
        at.minute()
    )
}

fn with_skip(mut out: Refresh, base: &str, skip: &str) -> Refresh {
    let from = out.from.strip_prefix("refs/remotes/").unwrap_or(&out.from);
    let (text, muted) = match out.notice.take() {
        Some(n) => (format!("{skip}; {}", n.text), n.muted),
        None if from == base => (format!("{skip}; branched from local {base}"), true),
        None => (format!("{skip}; branched from {from}"), true),
    };
    let text = redact_text(&text);
    out.notice = Some(Notice { text, muted });
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub ok: bool,
    pub outcome: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refresh {
    pub from: String,
    pub notice: Option<Notice>,
    pub steps: Vec<Ran>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Out<'a> {
    Nowhere,
    Main,
    Elsewhere(&'a Path),
}

struct Run<'a> {
    git: &'a Git,
    project: &'a Path,
    steps: Vec<Ran>,
}

impl Run<'_> {
    fn step(&mut self, argv: &[&str], timeout: Duration, done: &str) -> Result<String, GitError> {
        let r = self.git.run(self.project, argv, timeout);
        let outcome = match &r {
            Ok(_) => done.to_owned(),
            Err(e) => format!("failed: {}", redact_text(&e.to_string())),
        };
        self.steps.push(Ran {
            argv: argv.iter().map(|a| (*a).to_owned()).collect(),
            cwd: self.project.to_owned(),
            ok: r.is_ok(),
            outcome,
        });
        r.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
    }

    fn read(&self, argv: &[&str]) -> Option<String> {
        let out = self.git.run(self.project, argv, LOCAL).ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn ancestor(&self, a: &str, b: &str) -> Option<bool> {
        is_ancestor(self.git, self.project, a, b).ok()
    }

    fn done(self, from: &str, notice: Option<Notice>) -> Refresh {
        Refresh {
            from: from.to_owned(),
            notice: notice.map(|n| Notice {
                text: redact_text(&n.text),
                muted: n.muted,
            }),
            steps: self.steps,
        }
    }
}

pub fn choose_remote(own: Option<&str>, default: Option<&str>) -> String {
    own.or(default).unwrap_or("origin").to_owned()
}

pub fn guess_default(git: &Git, project: &Path) -> String {
    let r = Run {
        git,
        project,
        steps: Vec::new(),
    };
    let remote = remote_of(&r, "");
    let named = remote.and_then(|remote| origin_head(git, project, &remote));
    named.unwrap_or_else(|| "main".to_owned())
}

pub fn origin_head(git: &Git, project: &Path, remote: &str) -> Option<String> {
    let head = format!("refs/remotes/{remote}/HEAD");
    let out = git
        .run(project, &["symbolic-ref", "--short", &head], LOCAL)
        .ok()?;
    parse_origin_head(&String::from_utf8_lossy(&out.stdout), remote)
}

pub fn remote_for(git: &Git, project: &Path, base: &str) -> Option<String> {
    let r = Run {
        git,
        project,
        steps: Vec::new(),
    };
    remote_of(&r, base)
}

/// The ref to compare `base` against: its remote-tracking branch when `remote` has one, else the
/// local branch.
pub fn compare_ref(git: &Git, project: &Path, remote: Option<&str>, base: &str) -> String {
    match remote {
        Some(r) if exists(git, project, &format!("refs/remotes/{r}/{base}")) => {
            format!("{r}/{base}")
        }
        _ => base.to_owned(),
    }
}

fn remote_of(r: &Run<'_>, base: &str) -> Option<String> {
    if let Some(name) = branch_remote(r.git, r.project, base)
        && check_rev(&name).is_ok()
    {
        return Some(name);
    }
    let all = r.read(&["remote"]).unwrap_or_default();
    let names: Vec<&str> = all.lines().map(str::trim).collect();
    if names.contains(&"origin") {
        return Some("origin".to_owned());
    }
    match names.as_slice() {
        [one] if check_rev(one).is_ok() => Some((*one).to_owned()),
        _ => None,
    }
}

fn checked_out<'a>(listed: &'a [Worktree], project: &Path, base: &str) -> Out<'a> {
    let using = listed
        .iter()
        .filter(|w| w.prunable.is_none() && w.branch.as_deref() == Some(base));
    let mut out = Out::Nowhere;
    for w in using {
        let main = w.path == project || project.canonicalize().is_ok_and(|p| p == w.path);
        out = if main {
            Out::Main
        } else {
            Out::Elsewhere(&w.path)
        };
    }
    out
}

fn first_line(e: &GitError) -> String {
    let text = match e {
        GitError::Failed { stderr, .. } => stderr.clone(),
        other => other.to_string(),
    };
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    redact_text(line.trim())
}

fn muted(text: String) -> Notice {
    Notice { text, muted: true }
}

fn warn(text: String) -> Notice {
    Notice { text, muted: false }
}

pub fn refresh_with(
    git: &Git,
    project: &Path,
    base: &str,
    listed: &[Worktree],
    main_busy: Option<&str>,
    memo: &mut Memo,
    now: OffsetDateTime,
) -> Refresh {
    let mut r = Run {
        git,
        project,
        steps: Vec::new(),
    };
    if check_rev(base).is_err() || base.contains("@{") {
        return r.done(base, Some(warn(format!("{base:?} is not a branch name"))));
    }
    let local = |why: String| format!("{why}; branched from local {base}");
    let Some(remote) = remote_of(&r, base) else {
        if std::mem::replace(&mut memo.no_remote_noted, true) {
            return r.done(base, None);
        }
        return r.done(
            base,
            Some(muted(local(format!("no remote to refresh {base} from")))),
        );
    };
    let skip = memo
        .backed_off(&remote, now)
        .map(|at| not_fetched(&remote, at));
    if skip.is_none() {
        let fetched = r.step(&["fetch", "--no-tags", &remote, base], FETCH, "fetched");
        if fetched.is_err() {
            memo.failed.insert(remote.clone(), now.unix_timestamp());
        } else {
            memo.failed.remove(&remote);
        }
        match fetched {
            Ok(_) => {}
            Err(GitError::Timeout { .. }) => {
                let why = "fetch timed out; run git fetch yourself";
                return unfetched(r, base, &remote, why, muted);
            }
            Err(e) => {
                let why = format!("fetch of {remote}/{base} failed: {}", first_line(&e));
                return unfetched(r, base, &remote, &why, warn);
            }
        }
    }
    let out = from_tracking(r, base, &remote, listed, main_busy);
    match skip {
        Some(note) => with_skip(out, base, &note),
        None => out,
    }
}

fn unfetched(
    r: Run<'_>,
    base: &str,
    remote: &str,
    why: &str,
    tone: fn(String) -> Notice,
) -> Refresh {
    let has = |name: &str| {
        let rev = format!("{name}^{{commit}}");
        r.read(&["rev-parse", "--verify", "--quiet", &rev])
            .is_some()
    };
    let tracking = format!("refs/remotes/{remote}/{base}");
    if !has(&format!("refs/heads/{base}")) && has(&tracking) {
        let text = format!("{why}; branched from {remote}/{base}");
        return r.done(&tracking, Some(tone(text)));
    }
    r.done(
        base,
        Some(tone(format!("{why}; branched from local {base}"))),
    )
}

fn from_tracking(
    mut r: Run<'_>,
    base: &str,
    remote: &str,
    listed: &[Worktree],
    main_busy: Option<&str>,
) -> Refresh {
    let project = r.project;
    let local = |why: String| format!("{why}; branched from local {base}");
    let tracking = format!("refs/remotes/{remote}/{base}");
    let short = format!("{remote}/{base}");
    let commit = |name: &str| format!("{name}^{{commit}}");
    let theirs = r.read(&["rev-parse", "--verify", "--quiet", &commit(&tracking)]);
    let Some(theirs) = theirs else {
        return r.done(
            base,
            Some(warn(local(format!("{short} is not a remote-tracking ref")))),
        );
    };
    let head = format!("refs/heads/{base}");
    let ours = r.read(&["rev-parse", "--verify", "--quiet", &commit(&head)]);
    let Some(ours) = ours else {
        return r.done(&tracking, None);
    };
    if ours == theirs {
        return r.done(base, None);
    }
    let remote_ref = |why: String| format!("{why}; branched from {short}");
    match (r.ancestor(&ours, &theirs), r.ancestor(&theirs, &ours)) {
        (Some(true), _) => {}
        (_, Some(true)) => {
            let why = format!("{base} has commits {short} lacks");
            return r.done(base, Some(muted(local(why))));
        }
        (Some(false), Some(false)) => {
            let why = format!("{base} has diverged from {short}");
            return r.done(&tracking, Some(muted(remote_ref(why))));
        }
        _ => {
            let why = format!("{base} could not be compared with {short}");
            return r.done(&tracking, Some(warn(remote_ref(why))));
        }
    }
    let behind = format!("{base} is behind {short}");
    match checked_out(listed, project, base) {
        Out::Nowhere => {
            let spec = format!("{tracking}:{head}");
            let argv = ["fetch", "--no-tags", ".", &spec];
            match r.step(&argv, LOCAL, "fast-forwarded") {
                Ok(_) => r.done(base, None),
                Err(_) => r.done(
                    &tracking,
                    Some(warn(remote_ref(format!("{behind}, not moved")))),
                ),
            }
        }
        Out::Main => match main_refusal(&r, base, main_busy) {
            Some(why) => r.done(
                &tracking,
                Some(warn(remote_ref(format!("{behind} and {why}")))),
            ),
            None => match r.step(&["merge", "--ff-only", &theirs], LOCAL, "fast-forwarded") {
                Ok(_) => r.done(base, None),
                Err(_) => r.done(
                    &tracking,
                    Some(warn(remote_ref(format!("{behind}, merge refused")))),
                ),
            },
        },
        Out::Elsewhere(at) => {
            let why = format!("{behind}, checked out in {}", at.display());
            r.done(&tracking, Some(muted(remote_ref(why))))
        }
    }
}

fn main_refusal(r: &Run<'_>, base: &str, busy: Option<&str>) -> Option<String> {
    if let Some(why) = busy {
        return Some(why.to_owned());
    }
    let on = r.read(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
    if on.as_deref() != Some(base) {
        return Some(format!("the main checkout left {base}"));
    }
    let argv = ["status", "--porcelain", "--untracked-files=no"];
    match r.git.run(r.project, &argv, LOCAL) {
        Ok(out) if out.stdout.iter().all(u8::is_ascii_whitespace) => None,
        Ok(_) => Some("the main checkout has changes".to_owned()),
        Err(_) => Some("the main checkout's status could not be read".to_owned()),
    }
}

#[cfg(test)]
mod tests;
