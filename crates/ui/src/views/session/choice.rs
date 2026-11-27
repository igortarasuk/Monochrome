use mono_agents::harness::claude::BYPASS_MODE;
use mono_agents::harness::models::ModelChoices;
use mono_agents::harness::{Change, Profile};

use super::model::TabId;
use crate::icons::ui::Ui;
use crate::widgets::menu::{Item, Nav};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Knob {
    Model,
    Mode,
    Effort,
}

impl Knob {
    pub(crate) const ALL: [Knob; 3] = [Knob::Model, Knob::Mode, Knob::Effort];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Knob::Model => "model",
            Knob::Mode => "mode",
            Knob::Effort => "effort",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Knob::Model => "Model · applies from the next message",
            Knob::Mode => "Permission mode · applies from the next message",
            Knob::Effort => "Thinking effort · applies from the next message",
        }
    }
}

pub(crate) fn icon(k: Knob, value: Option<&str>) -> Ui {
    match k {
        Knob::Model => Ui::Cpu,
        Knob::Effort => Ui::Gauge,
        Knob::Mode => match value {
            None => Ui::Shield,
            Some("acceptEdits") => Ui::PencilSimpleLine,
            Some("auto") => Ui::FastForward,
            Some("bypassPermissions") => Ui::ShieldSlash,
            Some("manual" | MANUAL_ALIAS) => Ui::HandPalm,
            Some("dontAsk") => Ui::Prohibit,
            Some("plan") => Ui::MapTrifold,
            Some(_) => Ui::ShieldCheck,
        },
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) model: Option<String>,
    pub(crate) mode: Option<String>,
    pub(crate) effort: Option<String>,
}

impl Choice {
    pub(crate) fn get(&self, k: Knob) -> Option<&str> {
        match k {
            Knob::Model => self.model.as_deref(),
            Knob::Mode => self.mode.as_deref(),
            Knob::Effort => self.effort.as_deref(),
        }
    }

    pub(crate) fn picks(&self) -> mono_agents::harness::Picks {
        mono_agents::harness::Picks {
            model: self.model.clone(),
            mode: self.mode.clone(),
            effort: self.effort.clone(),
        }
    }

    pub(crate) fn set(&mut self, k: Knob, v: Option<String>) {
        match k {
            Knob::Model => self.model = v,
            Knob::Mode => self.mode = v,
            Knob::Effort => self.effort = v,
        }
    }

    pub(crate) fn changes(&self, from: &Choice) -> Vec<Change> {
        let mut out = Vec::new();
        if self.model != from.model {
            out.push(Change::Model(self.model.clone()));
        }
        if let Some(m) = self
            .mode
            .as_ref()
            .filter(|m| from.mode.as_ref() != Some(*m))
        {
            out.push(Change::Mode(m.clone()));
        }
        if let Some(e) = self
            .effort
            .as_ref()
            .filter(|e| from.effort.as_ref() != Some(*e))
        {
            out.push(Change::Effort(e.clone()));
        }
        out
    }

    pub(crate) fn apply(&mut self, c: &Change) {
        match c {
            Change::Model(m) => self.model.clone_from(m),
            Change::Mode(m) => self.mode = Some(m.clone()),
            Change::Effort(e) => self.effort = Some(e.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Set(Knob, Option<String>),
    Project(Knob, Option<String>),
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chip {
    Knob(Knob),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Open {
    pub(crate) tab: TabId,
    pub(crate) chip: Chip,
    pub(crate) at: (f32, f32),
    pub(crate) nav: Nav,
}

pub(crate) fn words(v: &str) -> String {
    if v.contains([' ', '-', '_', '.', '/', ':']) {
        return v.to_owned();
    }
    let mut out = String::with_capacity(v.len() + 2);
    for (i, c) in v.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) const SESSION_MARK: &str = "this session";

const MANUAL_ALIAS: &str = "default";

pub(crate) fn canon(k: Knob, v: &str) -> &str {
    if k == Knob::Mode && v == MANUAL_ALIAS {
        "manual"
    } else {
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Harness,
    Session,
    Project,
    Fallback,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) value: Option<String>,
    pub(crate) text: String,
    pub(crate) source: Source,
    pub(crate) own: bool,
}

impl Shown {
    pub(crate) fn muted(&self) -> bool {
        self.source == Source::Unknown
    }

    pub(crate) fn tip(&self, k: Knob, project: Option<&str>) -> String {
        let saved = project.map_or_else(|| "nothing".to_owned(), |v| words(canon(k, v)));
        let from = match self.source {
            Source::Harness => "from the harness".to_owned(),
            Source::Session => format!("this session; the project setting is {saved}"),
            Source::Project => "project setting".to_owned(),
            Source::Fallback => format!("no project setting: sessions launch in {FALLBACK}"),
            Source::Unknown if k == Knob::Model => {
                "not known until the harness starts; no project setting".to_owned()
            }
            Source::Unknown => "no project setting".to_owned(),
        };
        let mut tip = format!("{} · {from}", k.title());
        if k == Knob::Effort && self.source != Source::Unknown {
            tip.push_str(" (the app's choice: the harness does not report effort)");
        }
        if self.own && self.source == Source::Harness {
            tip.push_str("; this session; the project setting is ");
            tip.push_str(&saved);
        }
        tip
    }
}

const FALLBACK: &str = mono_agents::harness::claude::FALLBACK_MODE;

pub(crate) fn shown(k: Knob, choice: &Choice, reported: &Choice, project: &Choice) -> Shown {
    let mine = choice.get(k).map(|v| canon(k, v));
    let own = mine.is_some_and(|v| project.get(k).map(|p| canon(k, p)) != Some(v));
    let say = |v: &str| words(canon(k, v));
    if let Some(v) = reported.get(k).filter(|v| !v.is_empty()) {
        return Shown {
            value: Some(canon(k, v).to_owned()),
            text: say(v),
            source: Source::Harness,
            own,
        };
    }
    if let Some(v) = mine {
        let source = if own {
            Source::Session
        } else {
            Source::Project
        };
        return Shown {
            value: Some(v.to_owned()),
            text: say(v),
            source,
            own,
        };
    }
    if k == Knob::Mode {
        return Shown {
            value: Some(FALLBACK.to_owned()),
            text: say(FALLBACK),
            source: Source::Fallback,
            own: false,
        };
    }
    Shown {
        value: None,
        text: format!("{} —", k.name()),
        source: Source::Unknown,
        own: false,
    }
}

pub(crate) const SAVE_ROW: &str = "Save as project setting";

pub(crate) const BYPASS_OFF: &str =
    "the project does not allow it: Settings, Agents, Allow Bypass permissions";

pub(crate) fn items(
    k: Knob,
    chosen: Option<&str>,
    choices: Option<&Result<ModelChoices, String>>,
    bypass: bool,
) -> Vec<Item<Pick, ()>> {
    let mut items = Vec::new();
    let named = match choices {
        Some(Ok(c)) => match k {
            Knob::Model => &c.aliases,
            Knob::Mode => &c.modes,
            Knob::Effort => &c.efforts,
        },
        Some(Err(e)) => {
            items.push(Item::act("Choices unavailable", Pick::Nothing).disabled(e));
            return items;
        }
        None => {
            items.push(Item::act("Reading choices…", Pick::Nothing).disabled(""));
            return items;
        }
    };
    let chosen = chosen.map(|c| canon(k, c));
    let mut values = named.clone();
    if let Some(c) = chosen.filter(|c| !values.iter().any(|v| v == c)) {
        values.push(c.to_owned());
    }
    if values.is_empty() {
        items.push(Item::act("The harness names none", Pick::Nothing).disabled(""));
    }
    for v in values {
        let on = chosen == Some(v.as_str());
        let off = k == Knob::Mode && !bypass && !on && v == BYPASS_MODE;
        let item = Item::act(words(&v), Pick::Set(k, Some(v.clone())))
            .checked(on)
            .icon(icon(k, Some(&v)));
        items.push(if off { item.disabled(BYPASS_OFF) } else { item });
    }
    let save = Item::act(SAVE_ROW, Pick::Project(k, chosen.map(str::to_owned)));
    items.push(match chosen {
        Some(_) => save,
        None => save.disabled("pick a value first"),
    });
    items
}

pub(crate) fn is_removed(profiles: &[Profile], name: Option<&str>) -> bool {
    name.is_some_and(|n| !profiles.iter().any(|p| p.name == n))
}

#[cfg(test)]
mod tests;
