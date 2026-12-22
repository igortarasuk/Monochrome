use iced::keyboard::{Key, key::Named};
use iced::widget::text_editor::{self, Binding, KeyPress};
use iced::widget::{column, row};
use iced::{Element, Length, Task};

use super::model::{self, ChangesTarget, PanelAct};
use super::panel::{Ctx, explain};
use super::{Msg, RepoView};
use crate::icons::ui::Ui;
use crate::kit;
use crate::theme::{self, Look, color};
use mono_git::state::Op;

pub(crate) const MESSAGE_ID: &str = "repo-commit-message";

pub(super) static PLACEHOLDER: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Message (Ctrl+↵ to commit)"));

pub(super) const SPARKLE: &str = "Generate a commit message";

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spark<'a> {
    pub(super) refusal: Option<&'static str>,
    pub(super) note: Option<&'a str>,
    pub(super) running: bool,
}

pub(super) fn sparkle<'a>(l: Look, spark: Spark<'_>, press: Msg) -> Element<'a, Msg> {
    let tip = spark.refusal.unwrap_or(SPARKLE);
    let press = spark.refusal.is_none().then_some(press);
    kit::button::tool_button(l, Ui::Sparkle, tip.into(), press)
}

pub(super) fn spark_line<'a>(l: Look, spark: Spark<'_>) -> Option<Element<'a, Msg>> {
    if spark.running {
        return Some(faint(l, super::model::GENERATING));
    }
    spark
        .note
        .map(|n| l.text(n.to_owned()).color(color(theme::ERROR)).into())
}

const MAX_ROWS: f32 = 6.0;

const GAP: f32 = theme::MAX_PAD;

fn faint<'a>(l: Look, text: &str) -> Element<'a, Msg> {
    l.text(text.to_owned()).color(color(l.ink_muted())).into()
}

fn commit_press(generation: u64) -> Msg {
    model::Msg::Panel {
        generation,
        act: PanelAct::Op(Op::Commit),
    }
    .into()
}

fn keys(generation: u64) -> impl Fn(KeyPress) -> Option<Binding<Msg>> {
    move |kp: KeyPress| {
        if !matches!(kp.status, iced::widget::text_editor::Status::Focused { .. }) {
            return None;
        }
        let enter = matches!(kp.key, Key::Named(Named::Enter));
        if enter && kp.modifiers.command() {
            return Some(Binding::Custom(commit_press(generation)));
        }
        Binding::from_key_press(kp)
    }
}

pub(super) fn view<'a>(
    l: Look,
    ctx: &Ctx<'_>,
    message: &'a text_editor::Content,
    spark: Spark<'_>,
) -> Element<'a, Msg> {
    let state = ctx.state;
    let generation = state.generation;
    let mut col = column![].spacing(GAP).width(Length::Fill);
    if let Some(n) = ctx.notice {
        col = col.push(l.text(n.to_owned()).color(color(theme::ERROR)));
    }
    if !state.editor {
        if let Some(e) = &state.explain {
            col = col.push(explain(l, e));
        }
        return col.into();
    }
    {
        let editor = iced::widget::text_editor(message)
            .id(MESSAGE_ID)
            .placeholder(&*PLACEHOLDER)
            .size(l.ui)
            .font(theme::ui_font())
            .min_height(l.ctrl())
            .max_height(l.row_h() * MAX_ROWS)
            .key_binding(keys(generation))
            .on_action(Msg::Editor)
            .style(move |_, status| kit::input::boxed_style(l, status));
        let press = model::Msg::Generate(model::Generate::Commit).into();
        col = col.push(
            row![editor, sparkle(l, spark, press)]
                .spacing(4)
                .align_y(iced::alignment::Vertical::Top),
        );
        if let Some(line) = spark_line(l, spark) {
            col = col.push(line);
        }
    }
    let button = state.buttons.iter().find(|b| b.op == Op::Commit);
    let commit = button
        .is_some_and(|b| b.blocked.is_none())
        .then(|| commit_press(generation));
    col = col.push(kit::button::primary_split(
        l,
        Ui::Check,
        "Commit",
        commit,
        |p| {
            model::Msg::ChangesMenu {
                target: ChangesTarget::Commit,
                at: (p.x, p.y),
            }
            .into()
        },
    ));
    match (button.and_then(|b| b.blocked), &state.explain) {
        (Some(why), _) => col = col.push(faint(l, why)),
        (None, Some(e)) => col = col.push(explain(l, e)),
        (None, None) => {}
    }
    if state.running {
        col = col.push(faint(l, "running…"));
    }
    col.into()
}

impl RepoView {
    pub(super) fn message_action(&mut self, action: text_editor::Action) -> Task<Msg> {
        let edit = action.is_edit();
        self.message.perform(action);
        if edit {
            self.apply(model::Msg::MessageEdited(self.message.text()))
        } else {
            Task::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Code;

    fn key_press(
        key: iced::keyboard::Key,
        physical: iced::keyboard::key::Code,
        focused: bool,
    ) -> iced::widget::text_editor::KeyPress {
        use iced::keyboard::{Modifiers, key::Physical};
        use iced::widget::text_editor::{KeyPress, Status};
        KeyPress {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Code(physical),
            modifiers: Modifiers::COMMAND,
            text: None,
            status: if focused {
                Status::Focused { is_hovered: false }
            } else {
                Status::Active
            },
        }
    }

    #[test]
    fn the_commit_box_commits_on_ctrl_enter_only_while_focused() {
        let enter = || Key::Named(Named::Enter);
        let keys = keys(3);
        assert!(keys(key_press(enter(), Code::Enter, false)).is_none());
        assert!(matches!(
            keys(key_press(enter(), Code::Enter, true)),
            Some(Binding::Custom(_))
        ));
    }
}
