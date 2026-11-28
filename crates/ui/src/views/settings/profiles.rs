use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Element, Length};

use super::controls::Guard;
use super::model::{self, Field, Target};
use super::rows::{ROW_GAP, em_w, meta};
use super::{Msg, SettingsView};

use crate::icons::ui::Ui;
use crate::kit;
use crate::theme::{self, Look};

fn sessions_word(n: usize) -> String {
    match n {
        1 => "1 session".to_owned(),
        n => format!("{n} sessions"),
    }
}

pub(crate) fn remove_question(name: &str, n: usize) -> String {
    format!(
        "Delete {name}? Its {} stay in history, read-only.",
        sessions_word(n)
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ProfileRow {
    pub(super) name: String,
    pub(super) dir: String,
    pub(super) git: String,
}

impl ProfileRow {
    pub(super) fn parse(line: &str) -> Self {
        let Some((name, rest)) = line.split_once('=') else {
            return Self {
                name: line.trim().to_owned(),
                ..Self::default()
            };
        };
        let (dir, git) = rest.split_once('|').unwrap_or((rest, ""));
        Self {
            name: name.trim().to_owned(),
            dir: dir.trim().to_owned(),
            git: git.trim().to_owned(),
        }
    }

    pub(super) fn line(&self) -> String {
        let (name, dir, git) = (self.name.as_str(), self.dir.trim(), self.git.trim());
        match (dir, git) {
            ("", "") => name.to_owned(),
            (d, "") => format!("{name} = {d}"),
            (d, g) => format!("{name} = {d} | {g}"),
        }
    }
}

pub(super) fn joined(rows: &[ProfileRow]) -> String {
    rows.iter()
        .map(ProfileRow::line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn scan_line<'a>(l: Look, c: &mono_agents::harness::scan::Checked) -> Element<'a, Msg> {
    use mono_agents::harness::scan::Health;
    let (text, tone) = match &c.health {
        Health::Ok { account, method } => {
            let who = account
                .as_deref()
                .map_or(String::new(), |a| format!(" as {a}"));
            (format!("signed in{who} ({method})"), theme::ADDED)
        }
        Health::Problem(why) => (why.clone(), theme::WARNING),
    };
    let mark = match c.health {
        Health::Ok { .. } => "✓",
        Health::Problem(_) => "!",
    };
    let open: Element<'a, Msg> = match c.dir.as_ref().filter(|d| d.is_absolute()) {
        Some(d) => kit::button::tool_button(
            l,
            Ui::Folder,
            "Open folder".into(),
            Some(Msg::OpenFolder(d.clone())),
        ),
        None => space().width(l.ctrl()).into(),
    };
    row![
        meta(l, mark, tone),
        container(meta(l, text, tone).wrapping(Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        open,
    ]
    .spacing(ROW_GAP)
    .align_y(Vertical::Center)
    .into()
}

pub(super) fn profiles_rows<'a>(
    l: Look,
    target: &Target,
    field: &Field,
    status: &dyn Fn(&ProfileRow) -> Option<Element<'a, Msg>>,
    guard: Option<&Guard<'_>>,
) -> Element<'a, Msg> {
    let entries: Vec<ProfileRow> = field.text.lines().map(ProfileRow::parse).collect();
    let mut col = column![].spacing(ROW_GAP);
    for ix in 0..=entries.len() {
        let row = entries.get(ix).cloned().unwrap_or_default();
        let name = row.name.clone();
        let edit = |set: fn(&mut ProfileRow, String)| {
            let (t, all) = (target.clone(), entries.clone());
            move |v: String| {
                let mut now = all.clone();
                if now.len() <= ix {
                    now.push(ProfileRow::default());
                }
                set(&mut now[ix], v);
                Msg::Model(model::Msg::Edit(t.clone(), joined(&now)))
            }
        };
        let hint = if ix == entries.len() {
            "add a profile"
        } else {
            "name"
        };
        let commit = Msg::Model(model::Msg::Commit(target.clone()));
        let without = || {
            let rest: Vec<ProfileRow> = entries
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != ix)
                .map(|(_, r)| r.clone())
                .collect();
            Msg::Model(model::Msg::Set(target.clone(), joined(&rest)))
        };
        let end: Element<'a, Msg> = if ix < entries.len() {
            let sessions = guard.map_or(0, |g| (g.count)(name.trim()));
            let press = if sessions == 0 {
                without()
            } else {
                Msg::Model(model::Msg::ArmRemove(Some(name.trim().to_owned())))
            };
            kit::button::tool_button(l, Ui::Trash, "Remove profile".into(), Some(press))
        } else {
            space().width(l.ctrl()).into()
        };
        let line = row![
            kit::input::field(l, hint, &row.name, edit(|r, v| r.name = v))
                .width(em_w(l, PROFILE_NAME_EM))
                .on_submit(commit.clone()),
            kit::input::field(l, "config dir", &row.dir, edit(|r, v| r.dir = v))
                .width(Length::Fill)
                .on_submit(commit.clone()),
            end,
        ]
        .spacing(ROW_GAP)
        .align_y(Vertical::Center);
        col = col.push(line);
        if ix < entries.len() {
            let git = row![
                container(meta(l, "commits as", theme::TEXT_MUTED)).width(em_w(l, PROFILE_NAME_EM)),
                kit::input::field(l, PROFILE_GIT_HINT, &row.git, edit(|r, v| r.git = v))
                    .width(Length::Fill)
                    .on_submit(commit),
                space().width(l.ctrl()),
            ]
            .spacing(ROW_GAP)
            .align_y(Vertical::Center);
            col = col.push(git);
        }
        if ix < entries.len() {
            col = col.push(status(&row));
        }
        let armed = guard.filter(|g| ix < entries.len() && g.armed == Some(name.trim()));
        if let Some(g) = armed {
            let ask = remove_question(name.trim(), (g.count)(name.trim()));
            col = col.push(
                row![
                    container(meta(l, ask, theme::WARNING)).width(Length::Fill),
                    kit::button::secondary(l, "Delete", Some(without())),
                    kit::button::ghost(l, "Cancel", Some(Msg::Model(model::Msg::ArmRemove(None)))),
                ]
                .spacing(ROW_GAP)
                .align_y(Vertical::Center),
            );
        }
    }
    col.into()
}

pub(crate) const PROFILE_GIT_HINT: &str = "Name <email>";

pub(crate) const PROFILE_UNSAVED: &str = "not saved: press Enter in the field to store it";

const PROFILE_NAME_EM: f32 = 12.0;

impl SettingsView {
    pub(super) fn profiles_block(
        &self,
        l: Look,
        target: &Target,
        field: &Field,
    ) -> Element<'_, Msg> {
        let stored: Vec<ProfileRow> = self
            .model
            .stored_text(target)
            .unwrap_or_default()
            .lines()
            .map(ProfileRow::parse)
            .collect();
        let status = |row: &ProfileRow| -> Option<Element<'_, Msg>> {
            let name = row.name.trim();
            let same = |s: &ProfileRow| {
                s.name == name && s.dir == row.dir.trim() && s.git == row.git.trim()
            };
            if !stored.iter().any(same) {
                return Some(meta(l, PROFILE_UNSAVED, theme::WARNING).into());
            }
            let count = meta(
                l,
                sessions_word(self.model.sessions_of(name)),
                theme::TEXT_MUTED,
            );
            let scan = self.model.scan(name).map(|c| scan_line(l, c));
            Some(
                row![container(scan).width(Length::Fill), count]
                    .spacing(ROW_GAP)
                    .align_y(Vertical::Center)
                    .into(),
            )
        };
        let guard = Guard {
            armed: self.model.armed(),
            count: &|n: &str| self.model.sessions_of(n),
        };
        profiles_rows(l, target, field, &status, Some(&guard))
    }
}
