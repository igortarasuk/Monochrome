use std::path::Path;

use crate::limit::Caps;
use crate::parse::diff::{FileDiff, parse_diff};
use crate::parse::log::{Commit, parse_log};
use crate::parse::work::{WorkCommit, parse_merge_parents, parse_work_log};
use crate::parse::{ParseError, text};
use crate::partial::{self, Fetched, Plan};
use crate::read::{ReadError, Result, is_rev};
use crate::run::{Git, LOCAL};

const RANGE_FORMAT: &str = "--format=%H%x00%P%x00%an%x00%aI%x00%s%x00%D%x00";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cherry {
    pub oid: String,
    pub applied: bool,
}

fn check(rev: &str) -> Result<()> {
    if !is_rev(rev) {
        return Err(ReadError::Parse(ParseError::Invalid {
            what: "revision",
            value: rev.to_owned(),
        }));
    }
    Ok(())
}

pub fn resolve(git: &Git, repo: &Path, rev: &str) -> Result<Option<String>> {
    check(rev)?;
    let argv = ["rev-parse", "-q", "--verify", rev];
    let out = git.run_any(repo, &argv, LOCAL, None)?;
    if !out.status.success() {
        return Ok(None);
    }
    Ok(Some(text(out.stdout.trim_ascii())))
}

pub fn exists(git: &Git, repo: &Path, rev: &str) -> bool {
    resolve(git, repo, rev).is_ok_and(|found| found.is_some())
}

pub fn branch_tip(git: &Git, repo: &Path, branch: &str) -> Option<String> {
    resolve(git, repo, &format!("refs/heads/{branch}"))
        .ok()
        .flatten()
}

pub fn merge_base(git: &Git, repo: &Path, a: &str, b: &str) -> Result<Option<String>> {
    check(a)?;
    check(b)?;
    let argv = ["merge-base", a, b];
    let out = git.run_any(repo, &argv, LOCAL, None)?;
    match out.status.code() {
        Some(0) => Ok(Some(text(out.stdout.trim_ascii()))),
        Some(1) => Ok(None),
        _ => Err(crate::run::failure(&out, &argv).into()),
    }
}

pub fn range(git: &Git, repo: &Path, base: &str, tip: &str) -> Result<Vec<Commit>> {
    check(base)?;
    check(tip)?;
    let span = format!("{base}..{tip}");
    let argv = [
        "--no-optional-locks",
        "rev-list",
        "--reverse",
        "--topo-order",
        "--no-commit-header",
        RANGE_FORMAT,
        &span,
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(parse_range(&out.stdout)?)
}

pub fn parse_range(input: &[u8]) -> std::result::Result<Vec<Commit>, ParseError> {
    let mut flat = Vec::with_capacity(input.len());
    for record in input.split(|b| *b == b'\n').filter(|r| !r.is_empty()) {
        if !record.ends_with(&[0]) {
            return Err(ParseError::Truncated {
                what: "rev-list record",
            });
        }
        flat.extend_from_slice(record);
    }
    parse_log(&flat)
}

pub fn cherry(git: &Git, repo: &Path, upstream: &str, tip: &str) -> Result<Vec<Cherry>> {
    check(upstream)?;
    check(tip)?;
    let argv = ["--no-optional-locks", "cherry", upstream, tip];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(parse_cherry(&out.stdout)?)
}

pub fn parse_cherry(input: &[u8]) -> std::result::Result<Vec<Cherry>, ParseError> {
    let all = String::from_utf8_lossy(input);
    all.lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (mark, oid) = l.split_once(' ').ok_or(ParseError::Truncated {
                what: "cherry line",
            })?;
            let applied = match mark {
                "-" => true,
                "+" => false,
                other => {
                    return Err(ParseError::Unknown {
                        what: "cherry mark",
                        value: other.to_owned(),
                    });
                }
            };
            if oid.is_empty() || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ParseError::Invalid {
                    what: "commit id",
                    value: oid.to_owned(),
                });
            }
            Ok(Cherry {
                oid: oid.to_owned(),
                applied,
            })
        })
        .collect()
}

pub fn diff_range(git: &Git, repo: &Path, base: &str, tip: &str) -> Result<Vec<FileDiff>> {
    diff_range_within(git, repo, base, tip, Caps::STANDARD)
}

pub(crate) fn diff_range_within(
    git: &Git,
    repo: &Path,
    base: &str,
    tip: &str,
    caps: Caps,
) -> Result<Vec<FileDiff>> {
    check(base)?;
    check(tip)?;
    let plan = Plan::new((&["diff"], &["diff"]), &[base, tip], false);
    printed(git, repo, &plan, caps)
}

pub fn uncommitted(git: &Git, root: &Path, staged: bool) -> Result<Vec<FileDiff>> {
    uncommitted_within(git, root, staged, Caps::STANDARD)
}

pub(crate) fn uncommitted_within(
    git: &Git,
    root: &Path,
    staged: bool,
    caps: Caps,
) -> Result<Vec<FileDiff>> {
    let cached: &[&str] = if staged { &["--cached"] } else { &[] };
    let plan = Plan::new((&["diff"], &["diff"]), cached, !staged);
    printed(git, root, &plan, caps)
}

fn printed(git: &Git, cwd: &Path, plan: &Plan<'_>, caps: Caps) -> Result<Vec<FileDiff>> {
    let Fetched { stdout, order } = partial::fetch((git, cwd), plan, "the diff", caps)?;
    order.apply(parse_diff(&stdout)?)
}

pub fn patch_ids(
    git: &Git,
    repo: &Path,
    revs: &[&str],
    walk: bool,
) -> Result<Vec<(String, String)>> {
    revs.iter().try_for_each(|r| check(r))?;
    let mut argv = vec![
        "--no-optional-locks",
        "log",
        "-p",
        "--no-color",
        "--no-ext-diff",
        "--format=commit %H",
    ];
    if !walk {
        argv.push("--no-walk=unsorted");
    }
    argv.extend(revs);
    argv.push("--");
    let log = git.run(repo, &argv, LOCAL)?;
    let pid = ["patch-id", "--stable"];
    let out = git.run_stdin(repo, &pid, &log.stdout, LOCAL, None)?;
    if !out.status.success() {
        return Err(crate::run::failure(&out, &pid).into());
    }
    Ok(parse_patch_ids(&out.stdout)?)
}

pub fn parse_patch_ids(input: &[u8]) -> std::result::Result<Vec<(String, String)>, ParseError> {
    let hex = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_hexdigit());
    String::from_utf8_lossy(input)
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| match l.split_once(' ') {
            Some((p, c)) if hex(p) && hex(c) => Ok((p.to_owned(), c.to_owned())),
            _ => Err(ParseError::Invalid {
                what: "patch-id line",
                value: l.to_owned(),
            }),
        })
        .collect()
}

pub fn in_the_way(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter_map(|l| l.strip_prefix('\t'))
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect()
}

pub fn ahead(git: &Git, repo: &Path, base: &str, tip: &str) -> Result<u64> {
    check(base)?;
    check(tip)?;
    let span = format!("{base}..{tip}");
    let argv = ["rev-list", "--count", "--end-of-options", &span];
    let out = git.run(repo, &argv, LOCAL)?;
    let count = text(out.stdout.trim_ascii());
    count.parse().map_err(|_| {
        ReadError::Parse(ParseError::Invalid {
            what: "commit count",
            value: count,
        })
    })
}

pub fn is_empty(git: &Git, repo: &Path, oid: &str) -> Result<bool> {
    check(oid)?;
    let parent = format!("{oid}^");
    let argv = ["diff-tree", "--quiet", "--no-ext-diff", &parent, oid, "--"];
    let out = git.run_any(repo, &argv, LOCAL, None)?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(crate::run::failure(&out, &argv).into()),
    }
}

pub fn is_ancestor(git: &Git, repo: &Path, rev: &str, onto: &str) -> Result<bool> {
    check(rev)?;
    check(onto)?;
    let argv = ["merge-base", "--is-ancestor", rev, onto];
    let out = git.run_any(repo, &argv, LOCAL, None)?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(crate::run::failure(&out, &argv).into()),
    }
}

const MERGES: &str = "--max-count=500";

fn commit_of(git: &Git, repo: &Path, spec: &str) -> Result<Option<String>> {
    resolve(git, repo, &format!("{spec}^{{commit}}"))
}

fn local_or_origin(git: &Git, repo: &Path, branch: &str) -> Result<Option<String>> {
    for spec in [
        format!("refs/heads/{branch}"),
        format!("refs/remotes/origin/{branch}"),
    ] {
        if let Some(id) = commit_of(git, repo, &spec)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn work_span(git: &Git, repo: &Path, default: &str, tip: &str) -> Result<Vec<String>> {
    let lone = || vec!["-n".into(), "1".into(), tip.to_owned()];
    let Some(base) = local_or_origin(git, repo, default)? else {
        return Ok(lone());
    };
    let argv = [
        "rev-list",
        "--first-parent",
        "--merges",
        "--parents",
        MERGES,
        &base,
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    let merges = parse_merge_parents(&String::from_utf8_lossy(&out.stdout));
    if let Some(m) = merges.iter().find(|m| m.iter().skip(2).any(|p| p == tip)) {
        return Ok(vec![format!("{}..{tip}", m[1])]);
    }
    match merge_base(git, repo, &base, tip) {
        Ok(Some(fork)) if fork != tip => Ok(vec![format!("{fork}..{tip}")]),
        _ => Ok(lone()),
    }
}

/// The commits a branch brought in, oldest first, with the files each touched: the merge that
/// landed it on `default` when there is one, else everything since the fork point, else its tip
/// alone. `None` when the branch exists neither locally nor on origin.
pub fn branch_work(
    git: &Git,
    repo: &Path,
    default: &str,
    branch: &str,
) -> Result<Option<Vec<WorkCommit>>> {
    let Some(tip) = local_or_origin(git, repo, branch)? else {
        return Ok(None);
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
    argv.extend(work_span(git, repo, default, &tip)?);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(Some(parse_work_log(&String::from_utf8_lossy(&out.stdout))))
}

#[cfg(test)]
mod tests;
