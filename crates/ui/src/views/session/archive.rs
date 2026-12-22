use std::path::Path;

use iced::Task;
use mono_agents::audit::sources::Context;
use mono_agents::harness::Attachment;
use mono_core::domain::{RepoId, SessionId};

use super::model::TabId;
use super::{Ctx, Msg, SessionView};

pub(super) fn context(
    session: Option<SessionId>,
    repo: Option<RepoId>,
    cwd: Option<&Path>,
    root: &Path,
) -> Context {
    Context {
        session: session.map(|s| s.0.to_string()),
        repo: repo.map(|r| r.0.to_string()),
        cwd: Some(cwd.unwrap_or(root).display().to_string()),
    }
}

pub(super) struct Decision {
    pub(super) allowed: bool,
    pub(super) delivered: bool,
    pub(super) tool: String,
    pub(super) summary: String,
    pub(super) input: String,
}

impl SessionView {
    pub(super) fn archive_message(
        &self,
        id: TabId,
        text: &str,
        images: &[Attachment],
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let Some(store) = self.wiring.audit.clone() else {
            return Task::none();
        };
        let a = self.model.agent(id);
        let audit_ctx = context(
            a.and_then(|a| a.session),
            ctx.repo
                .as_ref()
                .and_then(|r| r.repo_row.as_ref())
                .map(|r| r.id),
            a.and_then(|a| a.origin.cwd.as_deref()),
            ctx.root,
        );
        let entry = mono_agents::audit::sources::engineer_message_with(&audit_ctx, text, images);
        ctx.pool.task(
            move || {
                if let Err(e) = store.append(entry) {
                    tracing::warn!("engineer message not archived: {e}");
                }
            },
            |_| Msg::Finished(Ok(true)),
        )
    }

    pub(super) fn archive_decision(&self, id: TabId, d: &Decision, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(store) = self.wiring.audit.clone() else {
            return Task::none();
        };
        let a = self.model.agent(id);
        let audit_ctx = context(
            a.and_then(|a| a.session),
            ctx.repo
                .as_ref()
                .and_then(|r| r.repo_row.as_ref())
                .map(|r| r.id),
            a.and_then(|a| a.origin.cwd.as_deref()),
            ctx.root,
        );
        let entry = mono_agents::audit::sources::engineer_permission(
            &audit_ctx,
            d.allowed,
            d.delivered,
            &d.tool,
            &d.summary,
            &d.input,
        );
        ctx.pool.task(
            move || {
                if let Err(e) = store.append(entry) {
                    tracing::warn!("permission answer not archived: {e}");
                }
            },
            |_| Msg::Finished(Ok(true)),
        )
    }
}

#[cfg(test)]
mod tests;
