use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use mono_core::redact::redact_text;
use mono_git::worktree::is_worktree_path;

use super::{NONE, clip, defang, fit, one_line};

pub const CAP: usize = 2_000;
const SOUL_MAX: usize = 1_200;
const FILE_MAX: usize = 100;
pub const FILES_MAX: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Brief {
    pub name: String,
    pub soul: String,
    pub memory_dir: Option<PathBuf>,
    pub files: Vec<String>,
}

pub fn block(b: &Brief) -> String {
    let soul = clip(&defang(&redact_text(b.soul.trim())), SOUL_MAX);
    let soul = if soul.is_empty() { NONE.into() } else { soul };
    let head = format!("## Mono: {}\n{soul}", one_line(&b.name));
    let mut memory = String::from("## Memory\n");
    let dir = b
        .memory_dir
        .as_ref()
        .map(|d| one_line(&d.display().to_string()));
    let _ = write!(memory, "- directory: {}", dir.as_deref().unwrap_or(NONE));
    for f in &b.files {
        let _ = write!(memory, "\n- {}", clip(&one_line(f), FILE_MAX));
    }
    fit(&[head, memory], &[1], CAP)
}

pub fn prepend(b: &Brief, base: Option<String>) -> String {
    let parts: Vec<String> = [Some(block(b)), base].into_iter().flatten().collect();
    parts.join("\n\n")
}

pub fn memory_files(dir: &Path) -> Result<Vec<String>, String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names: Vec<String> = read
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !is_worktree_path(Path::new(n)))
        .collect();
    names.sort();
    names.truncate(FILES_MAX);
    Ok(names)
}

#[cfg(test)]
mod tests;
