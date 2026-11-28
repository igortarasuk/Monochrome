use iced::Task;
use iced::futures::{Stream, stream};
use mono_core::diagnostics::Tool;
use mono_core::settings::{Scope, Setting, Settings};

use super::Msg;

pub(super) fn changes(
    rx: tokio::sync::watch::Receiver<mono_core::settings::Change>,
    msg: Msg,
) -> impl Stream<Item = Msg> {
    stream::unfold(rx, move |mut rx| {
        let msg = msg.clone();
        async move {
            rx.changed().await.ok()?;
            Some((msg, rx))
        }
    })
}

pub(super) fn lint_changes(
    rx: tokio::sync::watch::Receiver<mono_core::settings::Change>,
) -> impl Stream<Item = Msg> {
    scoped(rx, Msg::LintChanged)
}

pub(super) fn scoped(
    rx: tokio::sync::watch::Receiver<mono_core::settings::Change>,
    msg: fn(Scope) -> Msg,
) -> impl Stream<Item = Msg> {
    stream::unfold(rx, move |mut rx| async move {
        rx.changed().await.ok()?;
        let scope = rx.borrow_and_update().scope.clone();
        Some((msg(scope), rx))
    })
}

pub(super) const REFRESH_SETTINGS: [Setting; 2] = [Setting::ForgeRefreshSecs, Setting::GitBinary];

pub(super) fn watch_policy(settings: &Settings) -> Task<Msg> {
    let lint = Tool::ALL.map(|t| Task::stream(lint_changes(settings.watch_setting(t.setting()))));
    let agents = [
        Setting::AgentModel,
        Setting::AgentMode,
        Setting::AgentEffort,
        Setting::AgentBypass,
    ]
    .map(|s| Task::stream(scoped(settings.watch_setting(s), Msg::AgentsChanged)));
    let look = [
        Setting::Theme,
        Setting::Glass,
        Setting::GlassOpacity,
        Setting::UiFontSize,
        Setting::MonoFontSize,
        Setting::TrailingNewline,
        Setting::InlineBlame,
        Setting::DiffWrap,
        Setting::SoftWrap,
        Setting::FileIcons,
        Setting::Minimap,
        Setting::Motion,
        Setting::TerminalCopy,
    ]
    .map(|s| Task::stream(changes(settings.watch_setting(s), Msg::LookChanged)));
    let refresh = REFRESH_SETTINGS
        .map(|s| Task::stream(changes(settings.watch_setting(s), Msg::RefreshChanged)));
    Task::batch(
        look.into_iter()
            .chain(lint)
            .chain(agents)
            .chain(refresh)
            .chain([
                Task::stream(changes(
                    settings.watch_setting(Setting::DefaultBranch),
                    Msg::PolicyChanged,
                )),
                Task::stream(changes(
                    settings.watch_setting(Setting::AllowDirectCommits),
                    Msg::PolicyChanged,
                )),
            ]),
    )
}
