use std::path::Path;

use mono_core::identity::normal_url;

use crate::read;
use crate::run::Git;

pub fn of(git: &Git, project: &Path) -> String {
    let url = read::remote_url(git, project, "origin").ok();
    if let Some(url) = url.filter(|u| !u.is_empty()) {
        return normal_url(&url);
    }
    if let Some(first) = read::root_commits(git, project)
        .ok()
        .and_then(|roots| roots.last().cloned())
    {
        return format!("commit:{first}");
    }
    let path = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_owned());
    format!("path:{}", path.display())
}

#[cfg(test)]
mod tests;
