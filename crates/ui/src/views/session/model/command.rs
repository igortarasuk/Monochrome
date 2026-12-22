use std::path::PathBuf;

use super::{Effect, SessionModel, TabId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommandCheck {
    pub(crate) pid: u32,
    pub(crate) command: String,
    pub(crate) cwd: PathBuf,
    pub(crate) conversation: String,
    pub(crate) model: Option<String>,
    pub(crate) config_dir: PathBuf,
}

pub(crate) const CHECK_TIP: &str = "Check: a copy of this conversation judges whether the command works or hangs; it stops a hung one";

pub(crate) const STOP_TIP: &str = "Stop this command only; the agent goes on and is told why";

pub(crate) const CHECKING_NOTE: &str =
    "Check: a copy of this conversation is looking at the command";

pub(crate) fn stopped_by_owner(command: &str) -> String {
    format!(
        "the engineer stopped your command `{}` because it looked hung. Do not run it again as is; find out why it hung first.",
        first_line(command)
    )
}

pub(crate) fn stopped_by_check(command: &str, reason: &str) -> String {
    format!(
        "a check by a copy of this conversation found your command `{}` stuck: {reason} Monochrome stopped it. Find out why before running it again.",
        first_line(command)
    )
}

fn first_line(command: &str) -> &str {
    command.lines().next().unwrap_or_default().trim()
}

impl SessionModel {
    pub(crate) fn running_command(&self, id: TabId, entry: usize) -> Option<(u32, String)> {
        let a = self.agent(id)?;
        a.wire.link.as_ref()?;
        Some((a.wire.pid?, a.transcript.command_at(entry)?))
    }

    pub(crate) fn command_check(&self, id: TabId, entry: usize) -> Option<CommandCheck> {
        let (pid, command) = self.running_command(id, entry)?;
        let a = self.agent(id)?;
        Some(CommandCheck {
            pid,
            command,
            cwd: a.origin.cwd.clone()?,
            conversation: a.origin.resume_id.clone()?,
            model: a
                .header
                .model
                .clone()
                .or_else(|| a.origin.spawn_model.clone()),
            config_dir: a.origin.launch_profile.as_ref()?.config_dir.clone(),
        })
    }

    pub(crate) fn tell_agent(&mut self, id: TabId, text: &str) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let Some(link) = a.wire.link.as_ref() else {
            return Vec::new();
        };
        link.send(text.to_owned(), Vec::new());
        a.transcript
            .told(format!("Monochrome to the agent: {text}"));
        self.relayout(id)
    }
}
