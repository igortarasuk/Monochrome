use std::path::{Path, PathBuf};

use mono_core::domain::{RepoId, Tool};
use mono_core::store::{Store, tools};

use crate::views::monos::start::MonoStart;
use crate::views::repo::jobs;
use crate::views::session::agent::AgentSpec;

pub(crate) fn scope(repo: Option<RepoId>, mono: Option<&MonoStart>) -> Vec<RepoId> {
    let mut out: Vec<RepoId> = repo.into_iter().collect();
    for r in mono.iter().flat_map(|m| m.mono.projects.iter()) {
        if !out.contains(r) {
            out.push(*r);
        }
    }
    out
}

pub(crate) fn enabled(store: &Store, repos: &[RepoId]) -> Vec<Tool> {
    tools::enabled(store.conn(), repos).unwrap_or_else(|e| {
        tracing::warn!("session tools not read: {e}");
        Vec::new()
    })
}

pub(crate) fn config(spec: &AgentSpec, session: Option<&str>) -> String {
    let own = spec.repo.repo_row.as_ref().map(|r| r.id);
    let repos = scope(own, spec.mono.as_ref());
    let tools = jobs::with_store(&spec.repo, |s| enabled(s, &repos)).unwrap_or_default();
    mono_agents::ops::mcp_config(spec.mcp_command.as_deref(), session, &tools)
}

pub(crate) fn config_path(transcript: &Path) -> PathBuf {
    transcript.with_extension("mcp.json")
}

pub(crate) fn forget(transcript: &Path) {
    let path = config_path(transcript);
    if let Err(e) = std::fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), "session MCP config not removed: {e}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_ended_sessions_config_is_removed_beside_its_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("0192f0a0.jsonl");
        let c = super::config_path(&t);
        assert_eq!(c, dir.path().join("0192f0a0.mcp.json"));
        crate::testing::put(&c, "{}");
        super::forget(&t);
        assert!(!c.exists());
        super::forget(&t);
    }
}
