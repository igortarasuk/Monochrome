use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use crate::run::{Git, GitError};

const LIST: Duration = Duration::from_secs(60);

fn records(bytes: &[u8]) -> impl Iterator<Item = &str> {
    bytes
        .split(|b| *b == 0)
        .filter_map(|r| std::str::from_utf8(r).ok())
        .filter(|r| !r.is_empty())
}

pub fn working(git: &Git, cwd: &Path) -> Result<BTreeMap<String, String>, GitError> {
    let staged = git.run(cwd, &["ls-files", "-s", "-z"], LIST)?;
    let mut out = BTreeMap::new();
    for rec in records(&staged.stdout) {
        let Some((meta, path)) = rec.split_once('\t') else {
            continue;
        };
        let mut f = meta.split(' ');
        let (Some(mode), Some(blob), Some("0")) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        if mode.starts_with("100") {
            out.insert(path.to_owned(), blob.to_owned());
        }
    }
    let dirty = git.run(
        cwd,
        &["ls-files", "-m", "-o", "--exclude-standard", "-z"],
        LIST,
    )?;
    let mut present = Vec::new();
    for path in records(&dirty.stdout) {
        if path.contains('\n') {
            continue;
        }
        if cwd.join(path).is_file() {
            present.push(path.to_owned());
        } else {
            out.remove(path);
        }
    }
    present.sort();
    present.dedup();
    if present.is_empty() {
        return Ok(out);
    }
    let input = format!("{}\n", present.join("\n"));
    let hashed = git.run_stdin(
        cwd,
        &["hash-object", "--stdin-paths"],
        input.as_bytes(),
        LIST,
        None,
    )?;
    let sums = String::from_utf8_lossy(&hashed.stdout);
    for (path, sum) in present.into_iter().zip(sums.lines()) {
        out.insert(path, sum.trim().to_owned());
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
