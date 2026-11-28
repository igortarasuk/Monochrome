//! A diff over the whole-output cap, shown without the files that are over the per-file cap.
//!
//! When git prints more than [`Caps::diff`], the changed paths are listed with `--raw` (bounded
//! by the number of files), the blob size of each side is asked from `cat-file`, and the diff is
//! run again with the oversized paths excluded. Each excluded file comes back as a [`FileDiff`]
//! marked [`Content::TooLarge`], in the place git listed it. Whenever the smaller diff cannot be
//! matched with the listing, the outcome stays [`TooLarge`] for the whole output.

use std::collections::BTreeSet;
use std::path::Path;

use crate::limit::{self, Caps, TooLarge};
use crate::parse::cat_file::parse_blob_sizes;
use crate::parse::diff::{Content, FileDiff};
use crate::parse::raw::{Change, Side, parse_raw};
use crate::read::{CONTEXT_ARG, DIFF_OPTS, ReadError};
use crate::run::{Git, LOCAL};

const GLOBAL: [&str; 3] = ["-c", "core.quotePath=false", "--no-optional-locks"];
const RAW: [&str; 3] = ["--raw", "-z", "--no-abbrev"];

/// The command that prints the diff and the one that lists its paths, each without the `--`.
pub(crate) struct Plan<'a> {
    full: Vec<&'a str>,
    list: Vec<&'a str>,
    work_tree: bool,
}

/// The options of the listing: the diff's own, except the context that would ask for a patch.
pub(crate) fn list_options() -> Vec<&'static str> {
    let own = DIFF_OPTS.into_iter().filter(|o| *o != CONTEXT_ARG);
    RAW.into_iter().chain(own).collect()
}

impl<'a> Plan<'a> {
    /// `rest`: what follows the diff options (revisions, `--cached`). `work_tree`: the new side
    /// of the diff is the files on disk, whose ids git does not print.
    pub(crate) fn new(
        (full_head, list_head): (&[&'a str], &[&'a str]),
        rest: &[&'a str],
        work_tree: bool,
    ) -> Self {
        let join = |head: &[&'a str], options: &[&'a str]| {
            [GLOBAL.as_slice(), head, options, rest].concat()
        };
        Self {
            full: join(full_head, &DIFF_OPTS),
            list: join(list_head, &list_options()),
            work_tree,
        }
    }
}

enum Slot {
    Kept(Change),
    Left(FileDiff),
}

struct Trimmed {
    slots: Vec<Slot>,
    whole: TooLarge,
}

/// How the files of the smaller diff and the left-out ones interleave.
pub(crate) struct Order(Option<Trimmed>);

impl Order {
    /// The files git printed with the left-out ones put back, or the whole-output outcome when
    /// the printed files are not the listed ones.
    pub(crate) fn apply(self, printed: Vec<FileDiff>) -> Result<Vec<FileDiff>, ReadError> {
        let Some(Trimmed { slots, whole }) = self.0 else {
            return Ok(printed);
        };
        let mut printed = printed.into_iter();
        let mut out = Vec::with_capacity(slots.len());
        for slot in slots {
            out.push(match slot {
                Slot::Left(file) => file,
                Slot::Kept(change) => printed
                    .next()
                    .filter(|f| (&f.old_path, &f.new_path) == (&change.old_path, &change.new_path))
                    .ok_or_else(|| whole.clone())?,
            });
        }
        match printed.next() {
            None => Ok(out),
            Some(_) => Err(whole.into()),
        }
    }
}

pub(crate) struct Fetched {
    pub(crate) stdout: Vec<u8>,
    pub(crate) order: Order,
}

pub(crate) fn fetch(
    (git, cwd): (&Git, &Path),
    plan: &Plan<'_>,
    what: &'static str,
    caps: Caps,
) -> Result<Fetched, ReadError> {
    let run = |specs: &[String]| {
        let argv = closed(&plan.full, specs);
        limit::run::<ReadError>(git, cwd, &argv, LOCAL, (what, caps.diff))
    };
    let whole = match run(&[]) {
        Err(ReadError::TooLarge(whole)) => whole,
        other => {
            return other.map(|o| Fetched {
                stdout: o.stdout,
                order: Order(None),
            });
        }
    };
    let Some((slots, specs)) = leave_out((git, cwd), plan, caps) else {
        return Err(whole.into());
    };
    Ok(Fetched {
        stdout: run(&specs)?.stdout,
        order: Order(Some(Trimmed { slots, whole })),
    })
}

/// The file a one-path diff over the cap stands for, or `None` when it cannot be told.
pub(crate) fn one_file(
    (git, cwd): (&Git, &Path),
    list: &[&str],
    path: &str,
    caps: Caps,
) -> Option<FileDiff> {
    match list_changes((git, cwd), list, &["--", path])?.as_slice() {
        [change] => Some(left_out(change.clone(), caps)),
        _ => None,
    }
}

fn closed<'a>(words: &[&'a str], specs: &'a [String]) -> Vec<&'a str> {
    let rest = specs.iter().map(String::as_str);
    words.iter().copied().chain(["--"]).chain(rest).collect()
}

fn list_changes((git, cwd): (&Git, &Path), words: &[&str], tail: &[&str]) -> Option<Vec<Change>> {
    let argv = [words, tail].concat();
    let out = git.run_any(cwd, &argv, LOCAL, Some(limit::REPLY)).ok()?;
    if !out.status.success() {
        return None;
    }
    parse_raw(&out.stdout).ok()
}

fn leave_out(
    (git, cwd): (&Git, &Path),
    plan: &Plan<'_>,
    caps: Caps,
) -> Option<(Vec<Slot>, Vec<String>)> {
    let changes = list_changes((git, cwd), &plan.list, &["--"])?;
    let big = oversized((git, cwd), &changes, plan.work_tree, caps.file)?;
    if !big.contains(&true) {
        return None;
    }
    let mut specs = BTreeSet::new();
    let mut slots = Vec::with_capacity(changes.len());
    for (change, big) in changes.into_iter().zip(big) {
        if big {
            for path in [&change.old_path, &change.new_path].into_iter().flatten() {
                specs.insert(format!(":(top,exclude,literal){path}"));
            }
            slots.push(Slot::Left(left_out(change, caps)));
        } else {
            slots.push(Slot::Kept(change));
        }
    }
    Some((slots, specs.into_iter().collect()))
}

fn left_out(change: Change, caps: Caps) -> FileDiff {
    FileDiff {
        old_path: change.old_path,
        new_path: change.new_path,
        status: change.status,
        content: Content::TooLarge(caps.file_outcome()),
        header: Vec::new(),
        hunks: Vec::new(),
    }
}

/// Per change, whether either side is over `cap` bytes. `None` when the sizes cannot be read.
fn oversized(
    (git, cwd): (&Git, &Path),
    changes: &[Change],
    work_tree: bool,
    cap: u64,
) -> Option<Vec<bool>> {
    let ids: Vec<&str> = changes
        .iter()
        .flat_map(|c| [&c.old, &c.new])
        .filter_map(Side::blob)
        .collect();
    let mut known = blob_sizes((git, cwd), &ids)?.into_iter();
    let mut size = |side: &Side, on_disk: Option<&str>| -> u64 {
        let named = side.blob().and_then(|_| known.next().flatten());
        let disk = || {
            std::fs::symlink_metadata(cwd.join(on_disk?))
                .ok()
                .map(|m| m.len())
        };
        named.or_else(disk).unwrap_or(0)
    };
    Some(
        changes
            .iter()
            .map(|c| {
                let old = size(&c.old, None);
                let new_on_disk = c
                    .new_path
                    .as_deref()
                    .filter(|_| work_tree && c.new.is_file());
                let new = size(&c.new, new_on_disk);
                old.max(new) > cap
            })
            .collect(),
    )
}

fn blob_sizes((git, cwd): (&Git, &Path), ids: &[&str]) -> Option<Vec<Option<u64>>> {
    if ids.is_empty() {
        return Some(Vec::new());
    }
    let input = format!("{}\n", ids.join("\n"));
    let argv = ["cat-file", "--batch-check"];
    let out = git
        .run_stdin(cwd, &argv, input.as_bytes(), LOCAL, Some(limit::REPLY))
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sizes = parse_blob_sizes(&String::from_utf8_lossy(&out.stdout));
    (sizes.len() == ids.len()).then_some(sizes)
}

#[cfg(test)]
mod tests;
