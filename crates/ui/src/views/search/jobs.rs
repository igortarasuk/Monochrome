use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mono_core::store::Store;
use mono_core::store::sessions::{self, Found};
use mono_git::search::{fuzzy_rank, list_files};

use super::model::{CAP, FileHit, FilesOut, RankJob};
use crate::views::repo::jobs::{git_from, open_settings_at};
use crate::views::repo::model::match_positions;

pub(super) fn list(
    db: Option<&Path>,
    git_path: &std::ffi::OsStr,
    root: &Path,
) -> Result<Arc<Vec<PathBuf>>, String> {
    let settings = db.and_then(open_settings_at);
    let git = git_from(settings.as_ref(), git_path).map_err(|e| e.detail)?;
    list_files(&git, root)
        .map(Arc::new)
        .map_err(mono_core::err::text)
}

pub(super) fn rank(job: &RankJob) -> FilesOut {
    let mut found: Vec<(i32, usize, usize, usize)> = Vec::new();
    let mut total = 0;
    for (li, list) in job.lists.iter().enumerate() {
        if job.cancel.load(Ordering::Relaxed) {
            break;
        }
        let ranked = fuzzy_rank(&job.query, &list.files);
        total += ranked.len();
        found.extend(ranked.into_iter().take(CAP).map(|(ix, score)| {
            let len = list.files[ix].as_os_str().len();
            (score, len, li, ix)
        }));
    }
    found.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    let hits = found
        .into_iter()
        .take(CAP)
        .map(|(_, _, li, ix)| {
            let list = &job.lists[li];
            let path = list.files[ix].to_string_lossy().into_owned();
            FileHit {
                repo: list.repo,
                project: list.project.clone(),
                matched: match_positions(&job.query, &path),
                path,
                generation: list.generation,
            }
        })
        .collect();
    FilesOut {
        hits,
        capped: total > CAP,
        used: job.lists.iter().map(|l| (l.repo, l.generation)).collect(),
    }
}

pub(super) fn transcripts_root(db: &Path) -> PathBuf {
    db.parent()
        .unwrap_or_else(|| Path::new("/"))
        .join("sessions")
}

pub(super) fn sessions(
    db: Option<&Path>,
    query: &str,
    cancel: &AtomicBool,
    profile_dir: Option<&str>,
) -> Result<Found, String> {
    let path = db.ok_or("the store is not available")?;
    let store = Store::open(path).map_err(|e| format!("{e:#}"))?;
    let root = transcripts_root(path);
    sessions::search(store.conn(), query, CAP, cancel, &root, profile_dir)
        .map_err(mono_core::err::text)
}
