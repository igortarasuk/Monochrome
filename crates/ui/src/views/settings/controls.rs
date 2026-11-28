use iced::Element;
use iced::alignment::Vertical;
use iced::widget::{checkbox, column, row, space};
use mono_agents::harness::models::ModelChoices;
use mono_core::settings::{Kind, Setting};

use super::model::{self, Field, Masked, Target};
use super::profiles::profiles_rows;
use super::rows::{ROW_GAP, meta};
use super::{Msg, SettingsView};

use crate::kit;
use crate::theme::{self, Look};

pub(super) fn control<'a>(l: Look, target: &Target, field: &Field) -> Element<'a, Msg> {
    let pick = |t: &Target, text: String| Msg::Model(model::Msg::Set(t.clone(), text));
    if let Kind::Number { min, max } = target.setting.kind()
        && target.setting == Setting::GlassOpacity
    {
        let value = field
            .text
            .trim()
            .parse::<u16>()
            .unwrap_or(max)
            .clamp(min, max);
        let t = target.clone();
        let slider = kit::input::slider(
            l,
            min..=max,
            value,
            5,
            (
                move |v: u16| Msg::Model(model::Msg::Edit(t.clone(), v.to_string())),
                Msg::Model(model::Msg::Commit(target.clone())),
            ),
        );
        let label = l
            .text(format!("{value}%"))
            .font(theme::mono_font())
            .size(l.meta())
            .color(theme::color(theme::TEXT_STRONG));
        return row![slider, label]
            .spacing(ROW_GAP)
            .align_y(iced::alignment::Vertical::Center)
            .into();
    }
    match target.setting.kind() {
        Kind::Text | Kind::Number { .. } => {
            let placeholder = placeholder(target, field);
            let t = target.clone();
            kit::input::field(l, &placeholder, &field.text, {
                let t = t.clone();
                move |v| Msg::Model(model::Msg::Edit(t.clone(), v))
            })
            .on_submit(Msg::Model(model::Msg::Commit(t)))
            .into()
        }
        Kind::List if target.setting == Setting::AgentProfiles => {
            profiles_rows(l, target, field, &|_| None, None)
        }
        Kind::List => {
            let entries: Vec<String> = field.text.lines().map(str::to_owned).collect();
            let mut col = column![].spacing(ROW_GAP);
            for ix in 0..=entries.len() {
                let (t, all) = (target.clone(), entries.clone());
                let hint = if ix == entries.len() {
                    "add a command"
                } else {
                    ""
                };
                let value = entries.get(ix).map_or("", String::as_str);
                col = col.push(
                    kit::input::field(l, hint, value, move |v| {
                        let mut now = all.clone();
                        match now.get_mut(ix) {
                            Some(slot) => *slot = v,
                            None => now.push(v),
                        }
                        Msg::Model(model::Msg::Edit(t.clone(), now.join("\n")))
                    })
                    .on_submit(Msg::Model(model::Msg::Commit(target.clone()))),
                );
            }
            col.into()
        }
        Kind::Choice(words) => {
            let pills = choice_pills(target, field, words);
            kit::tabs::pill_wrap(l, pills.into_iter().map(|(t, on, m)| (t, on, Some(m))))
        }
        Kind::Secret => space::horizontal().into(),
        Kind::Bool => {
            let own = field.text.trim();
            let inherited = own.is_empty() && field.inherited.is_some();
            let on = if inherited {
                field.inherited.as_deref().map(str::trim) == Some("true")
            } else {
                own == "true"
            };
            let (yes, no) = match target.setting {
                Setting::AllowDirectCommits | Setting::AgentBypass => ("allowed", "refused"),
                _ => ("on", "off"),
            };
            let t = target.clone();
            let toggle = checkbox(on)
                .label(if on { yes } else { no })
                .text_size(l.ui)
                .font(theme::ui_font())
                .style(move |_, status| kit::input::check_style(l, status))
                .on_toggle(move |v| Msg::Model(model::Msg::Set(t.clone(), v.to_string())));
            if field.inherited.is_none() {
                return toggle.into();
            }
            row![
                toggle,
                kit::tabs::pill_tabs(
                    l,
                    [("inherit".to_owned(), inherited, pick(target, String::new()))]
                )
            ]
            .spacing(theme::MAX_PAD)
            .align_y(Vertical::Center)
            .wrap()
            .into()
        }
    }
}

pub(super) fn refused_modes<'a>(l: Look, target: &Target, field: &Field) -> Element<'a, Msg> {
    let Kind::Choice(words) = target.setting.kind() else {
        return control(l, target, field);
    };
    let pills = choice_pills(target, field, words);
    let pills = pills.into_iter().map(|(label, on, m)| {
        let inert = !on && label == mono_agents::harness::claude::BYPASS_MODE;
        (label, on, (!inert).then_some(m))
    });
    kit::tabs::pill_wrap(l, pills)
}

pub(super) fn placeholder(target: &Target, field: &Field) -> String {
    match &field.inherited {
        Some(i) => format!("inherits: {i}"),
        None if KNOBS.contains(&target.setting) => NOT_SET.to_owned(),
        None => String::new(),
    }
}

pub(super) fn choice_pills(
    target: &Target,
    field: &Field,
    words: &[&str],
) -> Vec<(String, bool, Msg)> {
    let pick = |text: String| Msg::Model(model::Msg::Set(target.clone(), text));
    let chosen = field.text.trim();
    let mut items = Vec::new();
    if field.inherited.is_some() {
        items.push(("inherit".to_owned(), chosen.is_empty(), pick(String::new())));
    } else if target.setting.parse("").is_ok() {
        items.push((NOT_SET.to_owned(), chosen.is_empty(), pick(String::new())));
    }
    for word in words {
        items.push(((*word).to_owned(), chosen == *word, pick((*word).into())));
    }
    items
}

pub(super) fn suggestions(
    setting: Setting,
    help: Option<&ModelChoices>,
    reported: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = match (setting, help) {
        (Setting::AgentModel, Some(h)) => h.aliases.clone(),
        (Setting::AgentEffort, Some(h)) => h.efforts.clone(),
        _ => Vec::new(),
    };
    if setting == Setting::AgentModel {
        for m in reported {
            if !out.contains(m) {
                out.push(m.clone());
            }
        }
    }
    out
}

pub(super) fn suggested_control<'a>(
    l: Look,
    target: &Target,
    field: &Field,
    offered: Vec<String>,
) -> Element<'a, Msg> {
    let input = control(l, target, field);
    if offered.is_empty() {
        return input;
    }
    let typed = field.text.trim().to_owned();
    let pills = offered.into_iter().map(|v| {
        let on = v == typed;
        let pick = Msg::Model(model::Msg::Set(target.clone(), v.clone()));
        (v, on, Some(pick))
    });
    column![input, kit::tabs::pill_wrap(l, pills)]
        .spacing(ROW_GAP)
        .into()
}

pub(super) struct Guard<'g> {
    pub(super) armed: Option<&'g str>,
    pub(super) count: &'g dyn Fn(&str) -> usize,
}

pub(super) const NOT_SET: &str = "not set";

const KNOBS: [Setting; 4] = [
    Setting::AgentModel,
    Setting::AgentMode,
    Setting::AgentEffort,
    Setting::AgentBypass,
];

pub(crate) const ALERT_DENIED: &str = "Permission needed";

pub(crate) const ALERT_OPEN: &str = "Open System Settings";

pub(crate) const ALERT_UNSUPPORTED: &str = "Not available on this system";

impl SettingsView {
    pub(super) fn banners_control<'a>(
        &self,
        l: Look,
        target: &Target,
        field: &Field,
    ) -> Element<'a, Msg> {
        use crate::notify::Permission;
        let toggle = control(l, target, field);
        let on = field.text.trim() == "true"
            || (field.text.trim().is_empty() && field.inherited.as_deref() == Some("true"));
        let extra: Option<Element<'a, Msg>> = match self.alert_permission {
            Some(Permission::Denied) if on => Some(
                row![
                    meta(l, ALERT_DENIED, theme::WARNING),
                    kit::button::secondary(l, ALERT_OPEN, Some(Msg::OpenAlertSettings)),
                ]
                .spacing(ROW_GAP)
                .align_y(Vertical::Center)
                .into(),
            ),
            Some(Permission::Unsupported) if on => {
                Some(meta(l, ALERT_UNSUPPORTED, theme::TEXT_MUTED).into())
            }
            _ => None,
        };
        row![toggle]
            .push(extra)
            .spacing(theme::MAX_PAD)
            .align_y(Vertical::Center)
            .wrap()
            .into()
    }

    pub(super) fn token_control(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let typed = m.token_typed();
        let hint = if m.token_set() {
            "a token is set; type a new one to replace it"
        } else {
            "paste the token"
        };
        let edit = |t: String| Msg::Model(model::Msg::TokenEdit(Masked::new(t)));
        let input = kit::input::field(l, hint, typed.expose(), edit)
            .secure(true)
            .on_submit(Msg::Model(model::Msg::TokenSet));
        let set = kit::button::secondary(
            l,
            "Set",
            (!typed.is_empty()).then(|| Msg::Model(model::Msg::TokenSet)),
        );
        let clear = kit::button::secondary(
            l,
            "Clear",
            m.token_set().then(|| Msg::Model(model::Msg::TokenClear)),
        );
        row![input, set, clear]
            .spacing(ROW_GAP)
            .align_y(Vertical::Center)
            .into()
    }

    pub(super) fn team_control(&self, l: Look, target: &Target, field: &Field) -> Element<'_, Msg> {
        let pick = |text: String| Msg::Model(model::Msg::Set(target.clone(), text));
        let chosen = field.text.trim();
        let mut items = vec![("first".to_owned(), chosen.is_empty(), pick(String::new()))];
        for team in self.model.teams() {
            items.push((team.key.clone(), chosen == team.key, pick(team.key.clone())));
        }
        kit::tabs::pill_wrap(l, items.into_iter().map(|(t, on, m)| (t, on, Some(m))))
    }
}
