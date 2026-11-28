use std::ffi::OsString;
use std::sync::Arc;

use iced::alignment::Vertical;
use iced::widget::{column, container, row};
use iced::{Element, Length, Task};
use mono_agents::status::{Check, State};
use mono_core::settings::Settings;

use super::sync::note;
use crate::kit;
use crate::pool::Pool;
use crate::theme::{self, Look, color};
use crate::wiring::AgentWiring;

pub(crate) const REFRESH: &str = "Check again";
pub(crate) const CHECKING: &str = "checking…";
pub(crate) const MONOCHROME: &str = "Monochrome";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Load,
    Loaded(u64, Vec<Check>),
}

#[derive(Debug)]
pub(crate) struct ToolsView {
    pool: Pool,
    wiring: AgentWiring,
    asked: u64,
    pub(crate) checks: Option<Vec<Check>>,
}

pub(crate) const INDEX: &str = "vector index";
pub(crate) const LIGHT: &str = "memory";

pub(crate) fn vector_state(p: Option<&mono_agents::embed::index::Progress>) -> State {
    let Some(p) = p else {
        return State::Off("the indexer is not running; memory search matches words".to_owned());
    };
    if let Some(e) = &p.error {
        return State::Missing(format!("{e}; memory search matches words"));
    }
    let Some(model) = p.model.as_deref().filter(|_| p.tag.is_some()) else {
        return State::Off("no embedding model; memory search matches words".to_owned());
    };
    if p.busy {
        return State::Partial(format!("indexing {} / {} with {model}", p.done, p.total));
    }
    if p.done < p.total {
        return State::Partial(format!(
            "{} / {} indexed with {model}; the rest after the session ends",
            p.done, p.total
        ));
    }
    State::Ok(format!(
        "{} / {} indexed with {model}; memory search matches meaning and words",
        p.done, p.total
    ))
}

fn own(w: &AgentWiring) -> Vec<Check> {
    let index = Check {
        group: mono_agents::status::VECTORS,
        name: INDEX.to_owned(),
        what: "records with a vector are found by meaning",
        state: vector_state(
            w.vectors
                .as_ref()
                .map(mono_agents::embed::index::IndexHandle::progress)
                .as_ref(),
        ),
    };
    let socket = match w.socket.as_ref() {
        Some(p) if p.exists() => State::Ok(p.display().to_string()),
        Some(p) => State::Missing(format!("{} is not listening", p.display())),
        None => State::Missing("no socket path".to_owned()),
    };
    let on = |present: bool, off: &str| {
        if present {
            State::Ok("running".to_owned())
        } else {
            State::Missing(off.to_owned())
        }
    };
    vec![
        Check {
            group: MONOCHROME,
            name: "agent tools".to_owned(),
            what: "the MCP socket: memory, tasks, secrets, lint_report",
            state: socket,
        },
        Check {
            group: MONOCHROME,
            name: "secret gate".to_owned(),
            what: "masks secrets and asks before an agent uses one",
            state: on(w.gate.is_some(), "the vault did not open"),
        },
        Check {
            group: MONOCHROME,
            name: "audit store".to_owned(),
            what: "the record of what agents ran",
            state: on(w.audit.is_some(), "not open"),
        },
        index,
    ]
}

impl ToolsView {
    pub(crate) fn new(pool: Pool, wiring: AgentWiring) -> Self {
        Self {
            pool,
            wiring,
            asked: 0,
            checks: None,
        }
    }

    pub(crate) fn update(
        &mut self,
        msg: Msg,
        settings: Option<Arc<Settings>>,
        path: OsString,
    ) -> Task<Msg> {
        match msg {
            Msg::Load => {
                self.asked += 1;
                self.checks = None;
                let asked = self.asked;
                let wiring = self.wiring.clone();
                self.pool.task(
                    move || {
                        let mut all = own(&wiring);
                        all.extend(mono_agents::status::binaries(&path));
                        let e = super::embed::read(settings.as_deref()).unwrap_or_default();
                        let host = super::embed::host_of(&e);
                        all.extend(mono_agents::status::ollama(&host, e.model.as_deref()));
                        all
                    },
                    move |r| Msg::Loaded(asked, r.unwrap_or_default()),
                )
            }
            Msg::Loaded(asked, checks) => {
                if asked == self.asked {
                    self.checks = Some(checks);
                }
                Task::none()
            }
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let busy = self.checks.is_none();
        let again = kit::button::secondary(l, REFRESH, (!busy).then_some(Msg::Load));
        let mut col = column![
            row![again]
                .push(busy.then(|| note(l, CHECKING, theme::TEXT_FAINT)))
                .spacing(8)
                .align_y(Vertical::Center)
        ]
        .spacing(10);
        let Some(checks) = &self.checks else {
            return col.into();
        };
        let mut groups: Vec<&str> = Vec::new();
        for c in checks {
            if !groups.contains(&c.group) {
                groups.push(c.group);
            }
        }
        for g in groups {
            let mut block = column![
                l.text(g.to_owned())
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED))
            ]
            .spacing(4);
            for c in checks.iter().filter(|c| c.group == g) {
                block = block.push(check_row(l, c));
            }
            col = col.push(block);
        }
        col.into()
    }
}

pub(crate) fn tone(s: &State) -> u32 {
    match s {
        State::Ok(_) => theme::ADDED,
        State::Partial(_) => theme::WAITING,
        State::Missing(_) => theme::ERROR,
        State::Off(_) => theme::TEXT_FAINT,
    }
}

fn check_row<'a>(l: Look, c: &Check) -> Element<'a, Msg> {
    let detail = c.state.detail().to_owned();
    row![
        l.text("●").size(l.meta()).color(color(tone(&c.state))),
        container(l.text(c.name.clone()).color(color(theme::TEXT_STRONG)))
            .width(Length::Fixed(10.0 * l.ui)),
        column![
            note(l, c.what, theme::TEXT_MUTED),
            note(l, &detail, tone(&c.state)),
        ]
        .spacing(1)
        .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Vertical::Center)
    .into()
}

#[cfg(test)]
mod tests {
    use mono_agents::embed::index::Progress;

    use super::*;

    fn at(f: impl FnOnce(&mut Progress)) -> State {
        let mut p = Progress {
            model: Some("nomic-embed-text".into()),
            tag: Some("ollama:nomic-embed-text:latest@d".into()),
            done: 15,
            total: 15,
            ..Progress::default()
        };
        f(&mut p);
        vector_state(Some(&p))
    }

    #[test]
    fn the_index_says_whether_memory_search_finds_by_meaning() {
        assert!(at(|_| {}).ok());
        assert!(matches!(at(|p| p.done = 12), State::Partial(t) if t.starts_with("12 / 15")));
        assert!(matches!(at(|p| p.busy = true), State::Partial(t) if t.starts_with("indexing")));
        assert!(matches!(
            at(|p| p.error = Some("refused".into())),
            State::Missing(_)
        ));
        assert!(matches!(at(|p| p.tag = None), State::Off(t) if t.contains("no embedding model")));
        assert!(matches!(vector_state(None), State::Off(_)));
    }
}
