use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use mono_core::domain::{Repo, Skill};
use mono_core::redact::redact_text;
use mono_core::store::profiles::Profiled;
use mono_core::store::{Store, skill_review, skills};
use mono_git::run::Git;

use super::materialise::valid_name;
use super::{Error, Result, fs as at};

pub const PLUGINS: &str = "plugins";
pub const NAME: &str = "monochrome";
const ANY_PROFILE: &str = "default";
const MANIFEST: &str = ".claude-plugin/plugin.json";
const READ_ONLY: u32 = 0o444;
const DESCRIPTION: &str = "Skills from Monochrome's database for this project and profile; \
rebuilt at every session start, so edits made here are overwritten.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub dir: PathBuf,
    pub skills: Vec<String>,
    pub skipped: Vec<(String, &'static str)>,
}

pub fn plugin_dir(data: &Path, profile: Option<&str>, git: &Git, project: &Path) -> PathBuf {
    let who = profile.map_or_else(|| ANY_PROFILE.to_owned(), mono_core::identity::key);
    let place = mono_core::identity::key(&mono_git::identity::of(git, project));
    data.join(PLUGINS).join(who).join(place)
}

fn mine(store: &Store, repo: &Repo, profile: Option<&str>) -> Result<Vec<Skill>> {
    let conn = store.conn();
    let held = skill_review::proposed(conn)?;
    let who = Profiled::Only(profile.map(str::to_owned));
    let mut all: Vec<Skill> = skills::list_as(conn, &who)?
        .into_iter()
        .filter(|k| !k.stale && !held.contains(&k.id))
        .filter(|k| k.repo.is_none_or(|r| r == repo.id))
        .collect();
    all.sort_by_key(|k| (k.repo.is_none(), k.name.to_lowercase()));
    Ok(all)
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
}

pub(crate) fn skill_md(skill: &Skill) -> String {
    let body = redact_text(&skill.body);
    let mut out = if body.trim_start().starts_with("---") {
        body
    } else {
        let about = crate::context::summary(&body);
        format!(
            "---\nname: {}\ndescription: {}\n---\n\n{body}",
            skill.name,
            quoted(&about)
        )
    };
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn manifest() -> String {
    let v = serde_json::json!({
        "name": NAME,
        "version": "1.0.0",
        "description": DESCRIPTION,
        "author": { "name": "Monochrome" },
    });
    format!("{v:#}\n")
}

fn refuse_links(data: &Path, dir: &Path) -> Result<()> {
    let mut at_path = data.to_owned();
    for part in dir.strip_prefix(data).unwrap_or(dir).components() {
        at_path.push(part);
        if fs::symlink_metadata(&at_path).is_ok_and(|m| m.is_symlink()) {
            return Err(Error::Symlink { path: at_path });
        }
    }
    Ok(())
}

fn put(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(at(parent))?;
    }
    fs::write(path, text).map_err(at(path))?;
    fs::set_permissions(path, fs::Permissions::from_mode(READ_ONLY)).map_err(at(path))
}

pub fn render(
    store: &Store,
    data: &Path,
    git: &Git,
    repo: &Repo,
    profile: Option<&str>,
) -> Result<Rendered> {
    let dir = plugin_dir(data, profile, git, &repo.path);
    refuse_links(data, &dir)?;
    match fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(at(&dir)(e)),
        _ => {}
    }
    put(&dir.join(MANIFEST), &manifest())?;
    let mut out = Rendered {
        dir: dir.clone(),
        ..Rendered::default()
    };
    let mut taken = HashSet::new();
    for k in mine(store, repo, profile)? {
        if !valid_name(&k.name) {
            out.skipped.push((k.name, "not a plain file name"));
            continue;
        }
        if !taken.insert(k.name.to_lowercase()) {
            out.skipped.push((k.name, "a project skill has this name"));
            continue;
        }
        put(
            &dir.join("skills").join(&k.name).join("SKILL.md"),
            &skill_md(&k),
        )?;
        out.skills.push(k.name);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
