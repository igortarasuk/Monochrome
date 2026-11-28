use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::limit::{self, Caps, TooLarge};
use crate::parse::ParseError;
use crate::parse::branch::{self, Branch};
use crate::parse::cat_file::{Entry, parse_batch_check};
use crate::parse::diff::{Content, FileDiff, FileStatus, Hunk, Line, LineKind, parse_diff};
use crate::parse::log::{Commit, parse_log};
use crate::parse::numstat::{FileStat, parse_numstat};
use crate::partial::{self, Plan};
use crate::run::{Git, GitError, LOCAL};

pub const UNTRACKED_CAP: u64 = limit::FILE;
const LOG_FORMAT: &str = "--format=%H%x00%P%x00%an%x00%aI%x00%s%x00%D";

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error(transparent)]
    TooLarge(#[from] TooLarge),
    #[error("cannot read {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, ReadError>;

pub const CONTEXT: usize = 3;
pub(crate) const CONTEXT_ARG: &str = "-U3";

pub(crate) const DIFF_OPTS: [&str; 6] = [
    "--no-color",
    "--no-ext-diff",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "-M",
    CONTEXT_ARG,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RefScope {
    #[default]
    Head,
    Standard,
    All,
}

fn ref_args(scope: RefScope) -> &'static [&'static str] {
    match scope {
        RefScope::Head => &["--ignore-missing", "HEAD"],
        RefScope::Standard => &[
            "--branches",
            "--remotes",
            "--tags",
            "--ignore-missing",
            "HEAD",
        ],
        RefScope::All => &[
            "--exclude=refs/stash",
            "--exclude=refs/notes/*",
            "--all",
            "--decorate-refs=refs/*",
            "--decorate-refs=HEAD",
        ],
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marked {
    pub commits: Vec<Commit>,
    pub upstream: Option<String>,
    pub upstream_only: std::collections::HashSet<String>,
}

fn upstream(git: &Git, repo: &Path) -> Option<String> {
    let argv = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--symbolic-full-name",
        "@{upstream}",
    ];
    let out = git.run(repo, &argv, LOCAL).ok()?;
    let name = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    name.starts_with("refs/").then_some(name)
}

pub fn log(git: &Git, repo: &Path, limit: usize) -> Result<Vec<Commit>> {
    log_in(git, repo, limit, RefScope::Standard)
}

pub fn log_in(git: &Git, repo: &Path, limit: usize, scope: RefScope) -> Result<Vec<Commit>> {
    Ok(log_marked(git, repo, limit, scope)?.commits)
}

pub fn log_marked(git: &Git, repo: &Path, limit: usize, scope: RefScope) -> Result<Marked> {
    let n = format!("-n{limit}");
    let up = (scope == RefScope::Head)
        .then(|| upstream(git, repo))
        .flatten();
    let mut argv = vec![
        "--no-optional-locks",
        "log",
        "--topo-order",
        "-z",
        LOG_FORMAT,
        "--decorate=short",
        &n,
    ];
    argv.extend(ref_args(scope));
    argv.extend(up.as_deref());
    let out = git.run(repo, &argv, LOCAL)?;
    let commits = parse_log(&out.stdout)?;
    let mut upstream_only = std::collections::HashSet::new();
    if let Some(up) = &up {
        let argv = ["rev-list", "--ignore-missing", &n, up, "--not", "HEAD"];
        let out = git.run(repo, &argv, LOCAL)?;
        let text = String::from_utf8_lossy(&out.stdout);
        upstream_only.extend(text.lines().map(str::to_owned));
    }
    Ok(Marked {
        commits,
        upstream: up,
        upstream_only,
    })
}

pub fn log_path(git: &Git, repo: &Path, path: &str, limit: usize) -> Result<Vec<Commit>> {
    log_path_in(git, repo, path, limit, RefScope::Standard)
}

pub fn log_path_in(
    git: &Git,
    repo: &Path,
    path: &str,
    limit: usize,
    scope: RefScope,
) -> Result<Vec<Commit>> {
    let n = format!("-n{limit}");
    let mut argv = vec![
        "--no-optional-locks",
        "log",
        "--topo-order",
        "-z",
        LOG_FORMAT,
        "--decorate=short",
        &n,
    ];
    argv.extend(ref_args(scope));
    argv.extend(["--", path]);
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(parse_log(&out.stdout)?)
}

pub fn user_name(git: &Git, repo: &Path) -> Option<String> {
    let out = git
        .run_any(repo, &["config", "--get", "user.name"], LOCAL, None)
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!name.is_empty()).then_some(name)
}

pub fn remotes(git: &Git, repo: &Path) -> Result<Vec<String>> {
    let out = git.run(repo, &["remote"], LOCAL)?;
    Ok(parse_remotes(&out.stdout))
}

pub fn parse_remotes(input: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(input)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn diff_path(git: &Git, repo: &Path, path: &str, staged: bool) -> Result<Vec<FileDiff>> {
    diff_path_within(git, repo, path, staged, Caps::STANDARD)
}

/// A diff over the cap is the file itself marked too large, so one path shows what a path
/// among many does.
pub(crate) fn diff_path_within(
    git: &Git,
    repo: &Path,
    path: &str,
    staged: bool,
    caps: Caps,
) -> Result<Vec<FileDiff>> {
    let global = [
        "-c",
        "core.quotePath=false",
        "--no-optional-locks",
        "--literal-pathspecs",
        "diff",
    ];
    let cached: &[&str] = if staged { &["--cached"] } else { &[] };
    let mut argv = global.to_vec();
    argv.extend(DIFF_OPTS);
    argv.extend(cached);
    argv.extend(["--", path]);
    match limit::run::<ReadError>(git, repo, &argv, LOCAL, ("the diff", caps.diff)) {
        Ok(out) => Ok(parse_diff(&out.stdout)?),
        Err(ReadError::TooLarge(whole)) => {
            let list = [&global[..], &partial::list_options(), cached].concat();
            match partial::one_file((git, repo), &list, path, caps) {
                Some(file) => Ok(vec![file]),
                None => Err(whole.into()),
            }
        }
        Err(e) => Err(e),
    }
}

pub fn untracked_file(repo: &Path, path: &str) -> Result<FileDiff> {
    use std::io::Read;
    let full = repo.join(path);
    let io = |source| ReadError::Io {
        path: path.to_owned(),
        source,
    };
    let meta = std::fs::metadata(&full).map_err(io)?;
    if !meta.is_file() {
        return Err(io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        )));
    }
    let len = meta.len();
    let mut file = FileDiff {
        old_path: None,
        new_path: Some(path.to_owned()),
        status: FileStatus::Added,
        content: Content::Text,
        header: Vec::new(),
        hunks: Vec::new(),
    };
    let too_large = Content::TooLarge(Caps::STANDARD.file_outcome());
    if len > UNTRACKED_CAP {
        file.content = too_large;
        return Ok(file);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&full)
        .and_then(|f| f.take(UNTRACKED_CAP + 1).read_to_end(&mut bytes))
        .map_err(io)?;
    if bytes.len() as u64 > UNTRACKED_CAP {
        file.content = too_large;
        return Ok(file);
    }
    if bytes.contains(&0) {
        file.content = Content::Binary;
        return Ok(file);
    }
    let no_newline = bytes.last().is_some_and(|b| *b != b'\n');
    let body = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    let mut lines: Vec<Line> = if bytes.is_empty() {
        Vec::new()
    } else {
        body.split(|b| *b == b'\n')
            .map(|l| Line {
                kind: LineKind::Added,
                raw: l.to_vec(),
                no_newline: false,
            })
            .collect()
    };
    if let Some(last) = lines.last_mut() {
        last.no_newline = no_newline;
    }
    if !lines.is_empty() {
        file.hunks.push(Hunk {
            old_start: 0,
            old_lines: 0,
            new_start: 1,
            new_lines: u32::try_from(lines.len()).unwrap_or(u32::MAX),
            section: String::new(),
            lines,
        });
    }
    Ok(file)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDiff {
    pub commit: Commit,
    pub files: Vec<FileDiff>,
}

pub fn show_commit(git: &Git, repo: &Path, oid: &str) -> Result<CommitDiff> {
    show_commit_within(git, repo, oid, Caps::STANDARD)
}

pub(crate) fn show_commit_within(
    git: &Git,
    repo: &Path,
    oid: &str,
    caps: Caps,
) -> Result<CommitDiff> {
    if oid.is_empty() || oid.starts_with('-') || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ParseError::Invalid {
            what: "commit id",
            value: oid.to_owned(),
        }
        .into());
    }
    let heads: (&[&str], &[&str]) = (
        &[
            "show",
            LOG_FORMAT,
            "--decorate=short",
            "--diff-merges=first-parent",
        ],
        &[
            "diff-tree",
            "--root",
            "--no-commit-id",
            "-r",
            "--diff-merges=first-parent",
        ],
    );
    let plan = Plan::new(heads, &[oid], false);
    let partial::Fetched { stdout, order } =
        partial::fetch((git, repo), &plan, "the commit", caps)?;
    let mut shown = parse_show(&stdout)?;
    shown.files = order.apply(shown.files)?;
    Ok(shown)
}

pub fn parse_show(input: &[u8]) -> Result<CommitDiff> {
    let nl = input
        .iter()
        .position(|b| *b == b'\n')
        .unwrap_or(input.len());
    let mut header = input[..nl].to_vec();
    header.push(0);
    let commit = parse_log(&header)?
        .into_iter()
        .next()
        .ok_or(ParseError::Truncated {
            what: "show header",
        })?;
    let files = parse_diff(input.get(nl + 1..).unwrap_or_default())?;
    Ok(CommitDiff { commit, files })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitHeader {
    pub email: String,
    pub subject: String,
    pub body: Vec<String>,
}

pub fn commit_header(git: &Git, repo: &Path, oid: &str) -> Result<CommitHeader> {
    check_oid_prefix(oid)?;
    let argv = [
        "--no-optional-locks",
        "show",
        "-s",
        "--format=%ae%x00%B",
        oid,
        "--",
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    parse_commit_header(&out.stdout)
}

pub fn parse_commit_header(input: &[u8]) -> Result<CommitHeader> {
    let nul = input
        .iter()
        .position(|b| *b == 0)
        .ok_or(ParseError::Truncated {
            what: "commit header",
        })?;
    let email = String::from_utf8_lossy(&input[..nul]).trim().to_owned();
    let (subject, body) = split_message(&String::from_utf8_lossy(&input[nul + 1..]));
    Ok(CommitHeader {
        email,
        subject,
        body,
    })
}

fn split_message(message: &str) -> (String, Vec<String>) {
    let mut lines = message.lines().peekable();
    let mut subject = Vec::new();
    while let Some(l) = lines.next_if(|l| !l.trim().is_empty()) {
        subject.push(l.trim());
    }
    let subject = subject.join(" ");
    let mut body: Vec<String> = lines
        .skip_while(|l| l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    while body.last().is_some_and(|l| l.trim().is_empty()) {
        body.pop();
    }
    (subject, body)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitFile {
    pub path: String,
    pub old_path: Option<String>,
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub kind: FileStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetail {
    pub id: String,
    pub author: String,
    pub mail: String,
    pub date: time::OffsetDateTime,
    pub subject: String,
    pub body: Vec<String>,
    pub files: Vec<CommitFile>,
}

const DETAIL_FORMAT: &str = "--format=%H%x00%an%x00%ae%x00%aI%x00%B%x00";

pub(crate) fn is_full_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn is_rev(rev: &str) -> bool {
    !rev.is_empty() && !rev.starts_with('-') && !rev.contains('\0')
}

fn check_oid_prefix(oid: &str) -> Result<()> {
    if oid.is_empty() || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ParseError::Invalid {
            what: "commit id",
            value: oid.to_owned(),
        }
        .into());
    }
    Ok(())
}

pub fn commit_detail(git: &Git, repo: &Path, oid: &str) -> Result<CommitDetail> {
    check_oid_prefix(oid)?;
    let argv = [
        "-c",
        "core.quotePath=false",
        "--no-optional-locks",
        "show",
        "-z",
        DETAIL_FORMAT,
        "--raw",
        "--numstat",
        "-M",
        "--no-abbrev",
        "--no-color",
        "--diff-merges=first-parent",
        oid,
        "--",
    ];
    let out = limit::run::<ReadError>(git, repo, &argv, LOCAL, ("the commit", limit::DIFF))?;
    parse_commit_detail(&out.stdout)
}

pub fn parse_commit_detail(input: &[u8]) -> Result<CommitDetail> {
    let mut rest = input;
    let mut field = || -> Result<&[u8]> {
        let nul = rest
            .iter()
            .position(|b| *b == 0)
            .ok_or(ParseError::Truncated {
                what: "commit detail",
            })?;
        let f = &rest[..nul];
        rest = &rest[nul + 1..];
        Ok(f)
    };
    let id = String::from_utf8_lossy(field()?).into_owned();
    let author = String::from_utf8_lossy(field()?).into_owned();
    let mail = String::from_utf8_lossy(field()?).into_owned();
    let when = String::from_utf8_lossy(field()?).into_owned();
    let (subject, body) = split_message(&String::from_utf8_lossy(field()?));
    let date = time::OffsetDateTime::parse(&when, &time::format_description::well_known::Rfc3339)
        .map_err(|_| ParseError::Invalid {
        what: "commit date",
        value: when,
    })?;
    let rest = rest.strip_prefix(b"\0").unwrap_or(rest);
    let rest = rest.strip_prefix(b"\n").unwrap_or(rest);
    let (kinds, stats) = raw_records(rest)?;
    let files = crate::parse::numstat::parse_numstat(stats)?
        .into_iter()
        .map(|s| CommitFile {
            kind: kinds
                .iter()
                .find(|(p, _)| *p == s.path)
                .map_or(FileStatus::Modified, |(_, k)| *k),
            path: s.path,
            old_path: s.old_path,
            added: s.added,
            removed: s.deleted,
        })
        .collect();
    Ok(CommitDetail {
        id,
        author,
        mail,
        date,
        subject,
        body,
        files,
    })
}

type Kinds = Vec<(String, FileStatus)>;

fn raw_records(mut input: &[u8]) -> Result<(Kinds, &[u8])> {
    let truncated = || ParseError::Truncated { what: "raw record" };
    let mut out = Vec::new();
    while input.starts_with(b":") {
        let mut parts = input.splitn(3, |b| *b == 0);
        let (Some(meta), Some(first), Some(after)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(truncated().into());
        };
        let status = text_of(meta.rsplit(|b| *b == b' ').next().unwrap_or_default());
        let score = || status.get(1..).and_then(|n| n.parse().ok());
        let (kind, two) = match status.chars().next() {
            Some('A') => (FileStatus::Added, false),
            Some('D') => (FileStatus::Deleted, false),
            Some('M' | 'T') => (FileStatus::Modified, false),
            Some('R') => (
                FileStatus::Renamed {
                    similarity: score(),
                },
                true,
            ),
            Some('C') => (
                FileStatus::Copied {
                    similarity: score(),
                },
                true,
            ),
            _ => {
                return Err(ParseError::Unknown {
                    what: "raw status",
                    value: status,
                }
                .into());
            }
        };
        input = after;
        let path = if two {
            let nul = input.iter().position(|b| *b == 0).ok_or_else(truncated)?;
            let new = text_of(&input[..nul]);
            input = &input[nul + 1..];
            new
        } else {
            text_of(first)
        };
        out.push((path, kind));
    }
    Ok((out, input))
}

fn text_of(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branches {
    pub list: Vec<Branch>,
    pub default: Option<String>,
    pub merged: Vec<String>,
}

impl Branches {
    pub fn is_merged(&self, name: &str) -> Option<bool> {
        self.default
            .as_ref()
            .map(|_| self.merged.iter().any(|m| m == name))
    }
}

pub fn guess_default(names: &[&str]) -> Option<String> {
    ["main", "master", "trunk"]
        .into_iter()
        .find(|d| names.contains(d))
        .map(str::to_owned)
}

pub fn branches(git: &Git, repo: &Path, default: Option<&str>) -> Result<Branches> {
    let list = list_refs(git, repo, "refs/heads")?;
    let names: Vec<&str> = list.iter().map(|b| b.name.as_str()).collect();
    let default = match default {
        Some(d) if names.contains(&d) => Some(d.to_owned()),
        Some(_) => None,
        None => guess_default(&names),
    };
    let merged = match &default {
        Some(d) => merged_into(git, repo, d)?,
        None => Vec::new(),
    };
    Ok(Branches {
        list,
        default,
        merged,
    })
}

fn list_refs(git: &Git, repo: &Path, prefix: &str) -> Result<Vec<Branch>> {
    let fmt = format!("--format={}", branch::FORMAT);
    let argv = [
        "--no-optional-locks",
        "for-each-ref",
        &fmt,
        "--sort=refname",
        prefix,
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(branch::parse_branches(&out.stdout)?)
}

pub fn remote_branches(git: &Git, repo: &Path) -> Result<Vec<Branch>> {
    list_refs(git, repo, "refs/remotes")
}

pub fn toplevel(git: &Git, dir: &Path) -> std::result::Result<PathBuf, GitError> {
    let out = git.run(dir, &["rev-parse", "--show-toplevel"], LOCAL)?;
    Ok(PathBuf::from(OsStr::from_bytes(
        out.stdout.trim_ascii_end(),
    )))
}

pub fn current_branch(git: &Git, repo: &Path) -> Option<String> {
    let out = git
        .run(repo, &["symbolic-ref", "--short", "-q", "HEAD"], LOCAL)
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!name.is_empty()).then_some(name)
}

pub fn is_clean(git: &Git, cwd: &Path) -> bool {
    git.run(cwd, &["status", "--porcelain"], LOCAL)
        .is_ok_and(|o| o.stdout.iter().all(u8::is_ascii_whitespace))
}

pub fn branch_remote(git: &Git, repo: &Path, branch: &str) -> Option<String> {
    let key = format!("branch.{branch}.remote");
    let out = git.run(repo, &["config", "--get", &key], LOCAL).ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!name.is_empty() && name != ".").then_some(name)
}

pub fn remote_url(git: &Git, repo: &Path, remote: &str) -> std::result::Result<String, GitError> {
    let out = git.run(repo, &["remote", "get-url", remote], LOCAL)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn reflog(git: &Git, repo: &Path, rev: &str) -> std::result::Result<Vec<String>, GitError> {
    let out = git.run(repo, &["reflog", "show", "--format=%H", rev], LOCAL)?;
    Ok(non_empty_lines(&out.stdout))
}

pub fn root_commits(git: &Git, repo: &Path) -> std::result::Result<Vec<String>, GitError> {
    let out = git.run(repo, &["rev-list", "--max-parents=0", "HEAD"], LOCAL)?;
    Ok(non_empty_lines(&out.stdout))
}

fn non_empty_lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn head_tips(git: &Git, repo: &Path) -> std::result::Result<Vec<(String, String)>, GitError> {
    let argv = [
        "for-each-ref",
        "--format=%(refname:short) %(objectname)",
        "refs/heads",
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(name, oid)| (name.to_owned(), oid.to_owned()))
        .collect())
}

const HASH_LIMIT: usize = limit::REPLY;

pub fn hash_files(
    git: &Git,
    repo: &Path,
    rel: &[&str],
) -> std::result::Result<Vec<String>, GitError> {
    hash_files_within(git, repo, rel, LOCAL, HASH_LIMIT)
}

fn hash_files_within(
    git: &Git,
    repo: &Path,
    rel: &[&str],
    timeout: Duration,
    limit: usize,
) -> std::result::Result<Vec<String>, GitError> {
    let input = rel.iter().fold(String::new(), |mut s, p| {
        s.push_str(&repo.join(p).to_string_lossy());
        s.push('\n');
        s
    });
    let argv = ["hash-object", "--stdin-paths"];
    let out = git.run_stdin(repo, &argv, input.as_bytes(), timeout, Some(limit))?;
    if !out.status.success() {
        return Err(crate::run::failure(&out, &argv));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

pub fn blobs_at_head(
    git: &Git,
    repo: &Path,
    paths: &[&str],
) -> std::result::Result<Vec<Entry>, GitError> {
    blobs_at_head_within(git, repo, paths, LOCAL, HASH_LIMIT)
}

fn blobs_at_head_within(
    git: &Git,
    repo: &Path,
    paths: &[&str],
    timeout: Duration,
    limit: usize,
) -> std::result::Result<Vec<Entry>, GitError> {
    let sendable: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|p| !p.contains(['\n', '\r']))
        .collect();
    if sendable.is_empty() {
        return Ok(vec![Entry::Missing; paths.len()]);
    }
    let mut input = String::new();
    for p in &sendable {
        input.push_str("HEAD:");
        input.push_str(p);
        input.push('\n');
    }
    let argv = ["cat-file", "--batch-check"];
    let out = git.run_stdin(repo, &argv, input.as_bytes(), timeout, Some(limit))?;
    if !out.status.success() {
        return Err(crate::run::failure(&out, &argv));
    }
    let mut parsed = parse_batch_check(&String::from_utf8_lossy(&out.stdout)).into_iter();
    Ok(paths
        .iter()
        .map(|p| {
            if p.contains(['\n', '\r']) {
                Entry::Missing
            } else {
                parsed.next().unwrap_or(Entry::Missing)
            }
        })
        .collect())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StagedText {
    pub stat: String,
    pub patch: String,
}

pub fn staged_text(git: &Git, repo: &Path) -> StagedText {
    let stat = text_or_empty(git, repo, &["diff", "--cached", "--stat", "--", "."]);
    let argv = ["diff", "--cached", "--no-ext-diff", "--", "."];
    let patch = patch_text(git, repo, &argv, &stat);
    StagedText { stat, patch }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RangeText {
    pub subjects: String,
    pub stat: String,
    pub patch: String,
}

pub fn range_text(git: &Git, repo: &Path, base_ref: &str) -> RangeText {
    let span = format!("{base_ref}...HEAD");
    let since = format!("{base_ref}..HEAD");
    let stat = text_or_empty(git, repo, &["diff", "--stat", &span]);
    let patch = patch_text(git, repo, &["diff", "--no-ext-diff", &span], &stat);
    RangeText {
        subjects: text_or_empty(git, repo, &["log", "--format=%s", &since]),
        stat,
        patch,
    }
}

/// The patch, or a one-line note in its place when it is over [`limit::DIFF`] or could not be
/// read, so the reader of the text can tell a skipped patch from an empty one. The caller keeps
/// the head it needs.
fn patch_text(git: &Git, repo: &Path, argv: &[&str], stat: &str) -> String {
    match limit::run::<ReadError>(git, repo, argv, LOCAL, ("the patch", limit::DIFF)) {
        Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
        Err(ReadError::TooLarge(t)) => format!("[patch left out: over {}]", t.limit_text()),
        Err(_) if stat.trim().is_empty() => String::new(),
        Err(e) => format!("[patch unavailable: {e}]"),
    }
}

fn text_or_empty(git: &Git, repo: &Path, argv: &[&str]) -> String {
    git.run(repo, argv, LOCAL)
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

pub fn info_exclude(git: &Git, repo: &Path) -> Result<PathBuf> {
    let out = git.run(repo, &["rev-parse", "--git-path", "info/exclude"], LOCAL)?;
    let text = String::from_utf8(out.stdout).map_err(|e| ParseError::Invalid {
        what: "exclude path",
        value: String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })?;
    let path = text.trim_end_matches(['\n', '\r']);
    if path.is_empty() {
        return Err(ParseError::Truncated {
            what: "exclude path",
        }
        .into());
    }
    Ok(repo.join(path))
}

pub fn hash_object(git: &Git, repo: &Path, rel: &str) -> Result<String> {
    let argv = ["--no-optional-locks", "hash-object", "--", rel];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn commit_message(git: &Git, repo: &Path, oid: &str) -> Result<String> {
    if !is_full_oid(oid) {
        return Err(ParseError::Invalid {
            what: "commit id",
            value: oid.to_owned(),
        }
        .into());
    }
    let argv = ["--no-optional-locks", "show", "-s", "--format=%B", oid];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Blob {
    Missing,
    TooLarge,
    Bytes(Vec<u8>),
}

pub fn blob(git: &Git, repo: &Path, spec: &str, cap: u64) -> Result<Blob> {
    let argv = ["--no-optional-locks", "cat-file", "-s", spec];
    let size = match git.run(repo, &argv, LOCAL) {
        Ok(out) => crate::parse::text(&out.stdout),
        Err(GitError::Failed { .. }) => return Ok(Blob::Missing),
        Err(e) => return Err(e.into()),
    };
    let size: u64 = size.trim().parse().map_err(|_| ParseError::Invalid {
        what: "blob size",
        value: size.clone(),
    })?;
    if size > cap {
        return Ok(Blob::TooLarge);
    }
    let argv = ["--no-optional-locks", "cat-file", "blob", spec];
    Ok(Blob::Bytes(git.run(repo, &argv, LOCAL)?.stdout))
}

pub fn numstat(git: &Git, dir: &Path, base: &str) -> Result<Vec<FileStat>> {
    let argv = ["--no-optional-locks", "diff", "--numstat", "-z", base, "--"];
    let out = git.run(dir, &argv, LOCAL)?;
    Ok(parse_numstat(&out.stdout)?)
}

pub fn untracked(git: &Git, dir: &Path) -> Result<Vec<PathBuf>> {
    let argv = [
        "--no-optional-locks",
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
    ];
    let out = git.run(dir, &argv, LOCAL)?;
    Ok(out
        .stdout
        .split(|b| *b == 0)
        .filter(|n| !n.is_empty())
        .map(|n| PathBuf::from(OsStr::from_bytes(n)))
        .filter(|rel| !crate::worktree::is_worktree_path(rel))
        .collect())
}

pub fn merged_into(git: &Git, repo: &Path, target: &str) -> Result<Vec<String>> {
    if target.is_empty() || target.starts_with('-') {
        return Err(ParseError::Invalid {
            what: "branch name",
            value: target.to_owned(),
        }
        .into());
    }
    let merged = format!("--merged=refs/heads/{target}");
    let out = git.run(
        repo,
        &[
            "--no-optional-locks",
            "for-each-ref",
            "--format=%(refname)",
            &merged,
            "refs/heads",
        ],
        LOCAL,
    )?;
    Ok(branch::parse_names(&out.stdout))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub dir: bool,
    pub ignored: bool,
    pub lossy: bool,
}

const IGNORE_BATCH: usize = 2048;
const IGNORE_BATCH_BYTES: usize = 128 * 1024;

pub fn list_dir(git: &Git, repo: &Path, rel: &str) -> Result<Vec<DirEntry>> {
    let io = |source| ReadError::Io {
        path: rel.to_owned(),
        source,
    };
    let inside = Path::new(rel)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !inside {
        return Err(ParseError::Invalid {
            what: "directory",
            value: rel.to_owned(),
        }
        .into());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(repo.join(rel)).map_err(io)? {
        let entry = entry.map_err(io)?;
        let (name, lossy) = match entry.file_name().into_string() {
            Ok(n) => (n, false),
            Err(raw) => (raw.to_string_lossy().into_owned(), true),
        };
        if name == ".git" || crate::worktree::is_worktree_path(&Path::new(rel).join(&name)) {
            continue;
        }
        let dir = entry.file_type().map_err(io)?.is_dir();
        out.push(DirEntry {
            name,
            dir,
            ignored: false,
            lossy,
        });
    }
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
    let (cwd, inner) = working_tree_of(repo, rel);
    if !has_repo(&cwd) {
        return Ok(out);
    }
    let prefix = if inner.is_empty() {
        "./".to_owned()
    } else {
        format!("./{inner}/")
    };
    let query: Vec<(usize, String)> = out
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.lossy && !needs_quoting(&e.name))
        .map(|(ix, e)| {
            let slash = if e.dir { "/" } else { "" };
            (ix, format!("{prefix}{}{slash}", e.name))
        })
        .collect();
    for batch in batches(&query) {
        let mut argv = vec!["-c", "core.quotePath=false", "check-ignore", "--"];
        argv.extend(batch.iter().map(|(_, p)| p.as_str()));
        let ignored = match git.run(&cwd, &argv, LOCAL) {
            Ok(o) => parse_ignored(&o.stdout),
            Err(GitError::Failed { code: Some(1), .. }) => continue,
            Err(e) => return Err(e.into()),
        };
        for (ix, path) in batch {
            out[*ix].ignored = ignored.contains(path.as_str());
        }
    }
    Ok(out)
}

pub fn ignore_rules(
    git: &Git,
    repo: &Path,
    rel: &str,
    names: &[(String, bool)],
) -> Result<Vec<(String, crate::parse::ignore::IgnoreRule)>> {
    let inside = Path::new(rel)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !inside {
        return Err(ParseError::Invalid {
            what: "directory",
            value: rel.to_owned(),
        }
        .into());
    }
    let (cwd, inner) = working_tree_of(repo, rel);
    if !has_repo(&cwd) {
        return Ok(Vec::new());
    }
    let prefix = if inner.is_empty() {
        "./".to_owned()
    } else {
        format!("./{inner}/")
    };
    let query: Vec<(usize, String)> = names
        .iter()
        .enumerate()
        .filter(|(_, (n, _))| !needs_quoting(n))
        .map(|(ix, (n, dir))| (ix, format!("{prefix}{n}{}", if *dir { "/" } else { "" })))
        .collect();
    let mut out = Vec::new();
    for batch in batches(&query) {
        let mut argv = vec!["-c", "core.quotePath=false", "check-ignore", "-v", "--"];
        argv.extend(batch.iter().map(|(_, p)| p.as_str()));
        let stdout = match git.run(&cwd, &argv, LOCAL) {
            Ok(o) => o.stdout,
            Err(GitError::Failed { code: Some(1), .. }) => continue,
            Err(e) => return Err(e.into()),
        };
        for rule in crate::parse::ignore::parse_check_ignore_v(&stdout) {
            if rule.negated {
                continue;
            }
            if let Some((ix, _)) = batch.iter().find(|(_, p)| *p == rule.path) {
                out.push((names[*ix].0.clone(), rule));
            }
        }
    }
    Ok(out)
}

fn has_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
}

pub fn repo_above(dir: &Path) -> bool {
    dir.ancestors().any(has_repo)
}

fn working_tree_of(repo: &Path, rel: &str) -> (std::path::PathBuf, String) {
    let rel = rel.trim_end_matches('/');
    let mut inner = rel;
    loop {
        let dir = repo.join(inner);
        if inner.is_empty() || dir.join(".git").exists() {
            let rest = rel[inner.len()..].trim_start_matches('/');
            return (dir, rest.to_owned());
        }
        inner = inner.rfind('/').map_or("", |ix| &inner[..ix]);
    }
}

fn batches(query: &[(usize, String)]) -> Vec<&[(usize, String)]> {
    let mut out = Vec::new();
    let (mut start, mut bytes) = (0, 0);
    for (ix, (_, p)) in query.iter().enumerate() {
        let full = ix - start == IGNORE_BATCH || bytes + p.len() + 1 > IGNORE_BATCH_BYTES;
        if full && ix > start {
            out.push(&query[start..ix]);
            start = ix;
            bytes = 0;
        }
        bytes += p.len() + 1;
    }
    if start < query.len() {
        out.push(&query[start..]);
    }
    out
}

fn needs_quoting(name: &str) -> bool {
    name.chars()
        .any(|c| c.is_control() || c == '"' || c == '\\')
}

pub(crate) fn parse_ignored(stdout: &[u8]) -> std::collections::HashSet<String> {
    stdout
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty() && !l.starts_with(b"\""))
        .map(|l| String::from_utf8_lossy(l).into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    fn script(dir: &Path, body: &str) -> Git {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-git");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Git::new(path)
    }

    const CAP: usize = 1 << 20;
    const WAIT: Duration = Duration::from_secs(20);

    #[test]
    fn a_hung_git_times_out_and_a_chatty_one_hits_the_cap() {
        let d = tempfile::tempdir().unwrap();
        let hung = script(d.path(), "exec /bin/sleep 30");
        let e = blobs_at_head_within(&hung, d.path(), &["a"], Duration::from_millis(200), CAP);
        assert!(matches!(e, Err(GitError::Timeout { .. })));
        let chatty = script(d.path(), "head -c 100000 /dev/zero");
        let e = blobs_at_head_within(&chatty, d.path(), &["a"], WAIT, 1000);
        assert!(matches!(e, Err(GitError::OutputLimit { .. })));
        let failing = script(d.path(), "echo fatal >&2; exit 3");
        let e = blobs_at_head_within(&failing, d.path(), &["a"], WAIT, CAP);
        assert!(matches!(e, Err(GitError::Failed { code: Some(3), .. })));
        let missing = Git::new("/nonexistent/git".into());
        let e = blobs_at_head_within(&missing, d.path(), &["a"], WAIT, CAP);
        assert!(matches!(e, Err(GitError::Io { .. })));
        let e = hash_files_within(&failing, d.path(), &["a"], WAIT, CAP);
        assert!(matches!(e, Err(GitError::Failed { code: Some(3), .. })));
    }

    #[test]
    fn input_and_output_beyond_the_pipe_buffer_do_not_deadlock() {
        let d = tempfile::tempdir().unwrap();
        let echo = script(d.path(), "cat >/dev/null; yes 'abc blob 1' | head -n 4000");
        let names: Vec<String> = (0..4000)
            .map(|i| format!("dir/missing-file-{i}.md"))
            .collect();
        let paths: Vec<&str> = names.iter().map(String::as_str).collect();
        let got = blobs_at_head_within(&echo, d.path(), &paths, WAIT, CAP).unwrap();
        assert_eq!(got.len(), 4000);
    }

    #[test]
    fn remote_names_come_one_per_line() {
        let names = parse_remotes(&crate::parse::fixture("remote.txt"));
        assert_eq!(names, ["acme/fork", "origin"]);
        assert!(parse_remotes(b"").is_empty());
    }

    use super::*;

    const FOREIGN: &str = "refs/tool/checkpoints/11111111-1111-1111-1111-111111111111/\
        22222222-2222-2222-2222-222222222222/after";

    #[test]
    fn the_standard_scope_names_no_foreign_ref_and_never_all() {
        let args = ref_args(RefScope::Standard);
        assert!(!args.contains(&"--all"));
        assert_eq!(
            args,
            [
                "--branches",
                "--remotes",
                "--tags",
                "--ignore-missing",
                "HEAD"
            ]
        );
    }

    #[test]
    fn the_all_scope_keeps_stash_and_notes_out() {
        let args = ref_args(RefScope::All);
        assert!(args.contains(&"--exclude=refs/stash"));
        assert!(args.contains(&"--exclude=refs/notes/*"));
        assert!(args.contains(&"--all"));
    }

    #[test]
    fn a_foreign_ref_is_in_the_ref_list_but_only_the_all_log_labels_it() {
        let refs =
            String::from_utf8(crate::parse::fixture("refs/for-each-ref-foreign.txt")).unwrap();
        let standard = |r: &&str| {
            ["refs/heads/", "refs/remotes/", "refs/tags/"]
                .iter()
                .any(|p| r.starts_with(p))
        };
        let foreign: Vec<&str> = refs.lines().filter(|r| !standard(r)).collect();
        assert_eq!(foreign, [FOREIGN]);
        let all = parse_log(&crate::parse::fixture("refs/log-all-foreign.txt")).unwrap();
        let plain = parse_log(&crate::parse::fixture("refs/log-standard-foreign.txt")).unwrap();
        assert_eq!(all.len(), plain.len() + 1);
        assert_eq!(all[0].refs, [FOREIGN]);
        assert!(plain.iter().all(|c| !c.refs.iter().any(|r| r == FOREIGN)));
        assert!(plain.iter().all(|c| c.id != all[0].id));
    }

    #[test]
    fn the_context_option_says_the_context_constant() {
        assert_eq!(CONTEXT_ARG, format!("-U{CONTEXT}"));
        assert!(DIFF_OPTS.contains(&CONTEXT_ARG));
    }

    #[test]
    fn a_commit_header_splits_email_subject_and_body() {
        let h = parse_commit_header(&crate::parse::fixture("show/header-body.txt")).unwrap();
        assert_eq!(h.email, "dev@example.com");
        assert_eq!(h.subject, "Add the letters file for ENG-1");
        assert_eq!(
            h.body.first().map(String::as_str),
            Some("The body explains why: the mirror diff needs a")
        );
        assert_eq!(h.body.len(), 6);
        assert_eq!(h.body[3], "    code sample");
        assert_eq!(h.body.last().map(String::as_str), Some("Refs: ENG-1"));
        let s = parse_commit_header(&crate::parse::fixture("show/header-subject.txt")).unwrap();
        assert_eq!((s.subject.as_str(), s.body.len()), ("Subject only", 0));
        assert!(parse_commit_header(b"no nul").is_err());
        let p = parse_commit_header(&crate::parse::fixture("show/header-paragraph.txt")).unwrap();
        assert_eq!(p.subject, "Wrap the subject of ENG-1 over two lines");
        assert_eq!(p.body, ["Then the body."]);
    }

    #[test]
    fn a_commit_detail_has_its_header_body_and_three_files() {
        let d = parse_commit_detail(&crate::parse::fixture("show-numstat.txt")).unwrap();
        assert_eq!(d.id, "a185d5cdc5a74ebb60c733eff753bc93233c5f5c");
        assert_eq!(
            (d.author.as_str(), d.mail.as_str()),
            ("Alice Example", "alice@example.com")
        );
        assert_eq!(d.date.offset().whole_hours(), 3);
        assert_eq!(d.subject, "Print the acme greeting for ENG-1");
        assert_eq!(d.body.len(), 5);
        assert_eq!(d.body[1], "- main prints it now");
        assert_eq!(d.body.last().map(String::as_str), Some("Refs: ENG-1"));
        let file = |path: &str, old: Option<&str>, counts: (u32, u32), kind| CommitFile {
            path: path.into(),
            old_path: old.map(str::to_owned),
            added: Some(counts.0),
            removed: Some(counts.1),
            kind,
        };
        let renamed = FileStatus::Renamed {
            similarity: Some(85),
        };
        assert_eq!(
            d.files,
            [
                file("docs/guide.md", Some("docs/old-name.md"), (1, 0), renamed),
                file("notes.txt", None, (0, 1), FileStatus::Deleted),
                file("src/main.rs", None, (3, 1), FileStatus::Modified),
            ]
        );
    }

    #[test]
    fn a_commit_detail_refuses_a_cut_header_and_an_unknown_status() {
        let raw = crate::parse::fixture("show-numstat.txt");
        assert!(parse_commit_detail(&raw[..60]).is_err());
        let at = raw.windows(4).position(|w| w == b" R08").unwrap();
        let mut bad = raw;
        bad[at + 1] = b'X';
        assert!(matches!(
            parse_commit_detail(&bad),
            Err(ReadError::Parse(ParseError::Unknown { .. }))
        ));
        let git = Git::locate().unwrap();
        let e = commit_detail(&git, Path::new("/nonexistent"), "-x").unwrap_err();
        assert!(matches!(e, ReadError::Parse(_)), "{e}");
    }

    #[test]
    fn a_commit_detail_refuses_a_bad_date_and_a_cut_raw_record() {
        let raw = crate::parse::fixture("show-numstat.txt");
        let at = raw.windows(5).position(|w| w == b"+03:0").unwrap();
        let mut bad = raw.clone();
        bad[at] = b'?';
        assert!(matches!(
            parse_commit_detail(&bad),
            Err(ReadError::Parse(ParseError::Invalid {
                what: "commit date",
                ..
            }))
        ));
        let at = raw.windows(2).position(|w| w == b"\0:").unwrap();
        assert!(matches!(
            parse_commit_detail(&raw[..at + 12]),
            Err(ReadError::Parse(ParseError::Truncated {
                what: "raw record"
            }))
        ));
    }

    #[test]
    fn a_commit_header_refuses_a_non_hex_id_before_running() {
        let git = Git::locate().unwrap();
        let e = commit_header(&git, Path::new("/nonexistent"), "-x").unwrap_err();
        assert!(matches!(e, ReadError::Parse(_)), "{e}");
    }

    #[test]
    fn check_ignore_output_is_one_path_per_line() {
        let got = parse_ignored(&crate::parse::fixture("check-ignore.txt"));
        let want: std::collections::HashSet<String> = [
            "./target/",
            "./a.log",
            "./build/",
            "./target/debug/x",
            "./sp ace.log",
            "./ůńí.log",
            "./:(icase)x.log",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(got, want);
        assert!(parse_ignored(b"").is_empty());
    }

    #[test]
    fn batches_cap_count_and_bytes() {
        let q = |n: usize, len: usize| -> Vec<(usize, String)> {
            (0..n).map(|i| (i, "x".repeat(len))).collect()
        };
        let sizes = |v: &[(usize, String)]| batches(v).iter().map(|b| b.len()).collect::<Vec<_>>();
        assert!(batches(&[]).is_empty());
        assert_eq!(sizes(&q(5000, 1)), [2048, 2048, 904]);
        assert_eq!(sizes(&q(300, 1000)), [130, 130, 40]);
        assert_eq!(sizes(&q(2, 200_000)), [1, 1]);
    }

    #[test]
    fn the_innermost_working_tree_answers() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("mod/deep/er")).unwrap();
        std::fs::write(d.path().join("mod/.git"), "gitdir: x").unwrap();
        let (cwd, rest) = working_tree_of(d.path(), "mod/deep/er");
        assert_eq!((cwd, rest.as_str()), (d.path().join("mod"), "deep/er"));
        let (cwd, rest) = working_tree_of(d.path(), "mod");
        assert_eq!((cwd, rest.as_str()), (d.path().join("mod"), ""));
        let (cwd, rest) = working_tree_of(d.path(), "");
        assert_eq!((cwd, rest.as_str()), (d.path().to_owned(), ""));
        std::fs::create_dir(d.path().join("plain")).unwrap();
        let (cwd, rest) = working_tree_of(d.path(), "plain");
        assert_eq!((cwd, rest.as_str()), (d.path().to_owned(), "plain"));
    }

    #[test]
    fn quoted_names_are_known() {
        assert!(needs_quoting("quo\"te"));
        assert!(needs_quoting("tab\there"));
        assert!(needs_quoting("back\\slash"));
        assert!(!needs_quoting("ůńí.log"));
        assert!(!needs_quoting("sp ace"));
    }

    #[test]
    fn show_fixture_parses_header_and_patch() {
        let d = parse_show(&crate::parse::fixture("diff/show.txt")).unwrap();
        assert_eq!(d.commit.subject, "Change things");
        assert_eq!(d.commit.refs, ["HEAD -> main"]);
        assert_eq!(d.commit.parents.len(), 1);
        assert_eq!(d.files.len(), 7);
    }

    #[test]
    fn default_guess_order() {
        assert_eq!(guess_default(&["x", "master", "main"]), Some("main".into()));
        assert_eq!(guess_default(&["trunk"]), Some("trunk".into()));
        assert_eq!(guess_default(&["x"]), None);
    }

    #[test]
    fn untracked_file_is_all_added() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("n.txt"), "a\nþ").unwrap();
        let f = untracked_file(d.path(), "n.txt").unwrap();
        assert_eq!(f.status, FileStatus::Added);
        let lines = &f.hunks[0].lines;
        assert_eq!(lines.len(), 2);
        assert!(lines[1].no_newline && !lines[0].no_newline);
        std::fs::write(d.path().join("b.bin"), b"a\0b").unwrap();
        assert_eq!(
            untracked_file(d.path(), "b.bin").unwrap().content,
            Content::Binary
        );
        std::fs::write(d.path().join("e"), "").unwrap();
        assert!(untracked_file(d.path(), "e").unwrap().hunks.is_empty());
    }

    #[test]
    fn only_regular_files_are_read_and_never_past_the_cap() {
        let d = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/dev/zero", d.path().join("zero")).unwrap();
        let _sock = std::os::unix::net::UnixListener::bind(d.path().join("sock")).unwrap();
        for name in ["zero", "sock"] {
            let e = untracked_file(d.path(), name).unwrap_err();
            assert!(e.to_string().contains("not a regular file"), "{name}: {e}");
        }
        std::fs::write(d.path().join("t.txt"), "x\n").unwrap();
        std::os::unix::fs::symlink("t.txt", d.path().join("link")).unwrap();
        assert_eq!(untracked_file(d.path(), "link").unwrap().hunks.len(), 1);
    }
}
