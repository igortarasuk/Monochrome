use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mono_core::events::Event;
use mono_git::search::{self, Limits, Replaced};

use super::super::file;
use super::super::model::{
    ContextJob, ReplaceJob, Results, SearchJob, SearchOut, group, line_range, search_rows,
};
use super::Session;

const MAX_BYTES: u64 = 4 << 20;

pub(crate) fn list_files(s: &Session) -> Result<Arc<Vec<PathBuf>>, String> {
    if !s.handle.tracked() {
        return Ok(Arc::new(search::walk_files(&s.root)));
    }
    search::list_files(&s.git, &s.root)
        .map(Arc::new)
        .map_err(mono_core::err::text)
}

pub(crate) fn list_files_in(s: &Session, tree: Option<&Path>) -> Result<Arc<Vec<PathBuf>>, String> {
    let Some(tree) = tree else {
        return list_files(s);
    };
    let tree = tree.canonicalize().unwrap_or_else(|_| tree.to_owned());
    let Ok(rel) = tree.strip_prefix(&s.root) else {
        return Err(format!("{} lies outside the project", tree.display()));
    };
    let files = search::list_files(&s.git, &tree).map_err(mono_core::err::text)?;
    Ok(Arc::new(files.into_iter().map(|f| rel.join(f)).collect()))
}

pub(super) fn read_text(root: &Path, rel: &str) -> Option<String> {
    if !file::inside(rel) {
        return None;
    }
    let root = std::fs::canonicalize(root).ok()?;
    let target = std::fs::canonicalize(root.join(rel)).ok()?;
    if !target.starts_with(&root) {
        return None;
    }
    let meta = std::fs::metadata(&target).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&target)
        .ok()?
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) fn run(root: &Path, job: &SearchJob) -> Result<SearchOut, String> {
    let limits = Limits {
        max_hits: crate::views::repo::model::MAX_HITS,
    };
    let hits = search::search(root, &job.files, &job.fields.query(), &limits, &job.cancel)
        .map_err(mono_core::err::text)?;
    let stopped = hits.len() >= limits.max_hits;
    let files = group(hits, |rel| read_text(root, rel));
    let rows = search_rows(&files, &HashSet::new());
    Ok(SearchOut {
        results: Results {
            fields: job.fields.clone(),
            files,
            stopped,
        },
        rows,
    })
}

pub(crate) fn context(root: &Path, job: &ContextJob) -> Option<(Vec<(u32, String)>, u32)> {
    let text = read_text(root, &job.path)?;
    Some(line_range(&text, job.from, job.to))
}

pub(crate) fn replace(s: &Session, job: &ReplaceJob) -> (Result<Replaced, String>, u64) {
    let done = search::replace(&s.root, &job.files, &job.fields.query(), &job.replacement)
        .map_err(mono_core::err::text);
    let wait_for = match s.handle.refresh(&s.git) {
        Ok(Some(generation)) => {
            s.bus.publish(Event::RepoChanged {
                repo: s.handle.id(),
                generation,
            });
            generation
        }
        Ok(None) => s.handle.latest().generation,
        Err(e) => {
            tracing::warn!("snapshot after replace: {e}");
            s.handle.latest().generation
        }
    };
    (done, wait_for)
}

#[cfg(test)]
mod tests;
