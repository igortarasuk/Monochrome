use std::sync::Arc;

use iced::widget::{column, container};
use iced::{Element, Task};
use mono_core::settings::Settings;
use mono_core::store::vectors::{self, Embedding};

use super::sync::{FIELD_EM, head, note, row_of};
use crate::kit;
use crate::pool::Pool;
use crate::theme::{self, Look};

pub(crate) const EMBEDDINGS: &str = "Embeddings";
pub(crate) const HOST: &str = "Host";
pub(crate) const MODEL: &str = "Model";
pub(crate) const HOST_NOTE: &str = "ollama on this device or in your network";
pub(crate) const MODEL_NOTE: &str =
    "local embedding models from ollama; vectors are rebuilt for the new model";
pub(crate) const HOST_ID: &str = "embed-host";
pub(crate) const PICK: &str = "pick a model";
pub(crate) const NONE_INSTALLED: &str =
    "ollama runs but has no embedding model; download one, it is picked when done";
pub(crate) const DOWNLOAD: &str = "Download";
pub(crate) const GET: &str = "Get a model";
const FAST: std::time::Duration = std::time::Duration::from_secs(2);
const SLOW: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Load,
    Loaded(u64, Embedding, Result<Vec<String>, String>),
    Host(String),
    Ask,
    Pick(String),
    Saved(Result<Embedding, String>),
    Tick(u64),
    Download(&'static str),
    Downloaded(String, Result<(), String>),
}

pub(crate) type Bytes = Arc<std::sync::Mutex<(u64, u64)>>;

#[derive(Debug)]
pub(crate) struct EmbedView {
    pool: Pool,
    pub(crate) saved: Embedding,
    pub(crate) host: String,
    pub(crate) models: Option<Result<Vec<String>, String>>,
    pub(crate) shown: bool,
    pub(crate) notice: Option<(String, bool)>,
    pub(crate) asked: u64,
    pub(crate) vectors: Option<mono_agents::embed::index::IndexHandle>,
    pub(crate) progress: Option<mono_agents::embed::index::Progress>,
    pub(crate) pulling: Option<(String, Bytes)>,
    ticks: u64,
}

pub(crate) fn pull_line(name: &str, (done, total): (u64, u64)) -> String {
    if total == 0 {
        return format!("downloading {name}…");
    }
    let pct = done.saturating_mul(100) / total;
    format!(
        "downloading {name}: {pct}% ({} / {} MB)",
        done >> 20,
        total >> 20
    )
}

pub(crate) fn offer_line(o: &mono_agents::embed::Offered) -> String {
    format!("{} · ≈{} MB · {}", o.name, o.size_mb, o.note)
}

pub(crate) fn progress_line(p: &mono_agents::embed::index::Progress) -> Option<(String, bool)> {
    if let Some(e) = &p.error {
        return Some((e.clone(), true));
    }
    if p.busy {
        return Some((format!("indexing {} / {}", p.done, p.total), false));
    }
    (p.total > 0).then(|| (format!("{} / {}", p.done, p.total), false))
}

pub(crate) fn host_of(e: &Embedding) -> String {
    e.host
        .clone()
        .unwrap_or_else(|| mono_agents::embed::HOST_DEFAULT.to_owned())
}

pub(crate) fn read(settings: Option<&Settings>) -> Result<Embedding, String> {
    let s = settings.ok_or("the settings are not open")?;
    s.with_store(|st| vectors::embedding(st.conn()))
        .map_err(|e| e.to_string())
}

pub(crate) fn write(settings: Option<&Settings>, e: &Embedding) -> Result<Embedding, String> {
    let s = settings.ok_or("the settings are not open")?;
    s.with_store(|st| vectors::set_embedding(st.conn(), e))
        .map_err(|e| e.to_string())?;
    Ok(e.clone())
}

fn models(host: &str) -> Result<Vec<String>, String> {
    mono_agents::embed::models(host).map_err(|e| e.to_string())
}

impl EmbedView {
    pub(crate) fn new(pool: Pool, vectors: Option<mono_agents::embed::index::IndexHandle>) -> Self {
        Self {
            pool,
            saved: Embedding::default(),
            host: String::new(),
            models: None,
            shown: false,
            notice: None,
            asked: 0,
            vectors,
            progress: None,
            pulling: None,
            ticks: 0,
        }
    }

    pub(crate) fn update(&mut self, msg: Msg, settings: Option<Arc<Settings>>) -> Task<Msg> {
        match msg {
            Msg::Load => {
                self.asked += 1;
                let asked = self.asked;
                self.pool.task(
                    move || {
                        let saved = read(settings.as_deref()).unwrap_or_default();
                        let found = models(&host_of(&saved));
                        (saved, found)
                    },
                    move |r| {
                        let (saved, found) = r.unwrap_or_else(|| {
                            (Embedding::default(), Err("the job stopped".into()))
                        });
                        Msg::Loaded(asked, saved, found)
                    },
                )
            }
            Msg::Loaded(asked, saved, found) => {
                if asked != self.asked {
                    return Task::none();
                }
                if self.host.trim().is_empty() {
                    self.host = host_of(&saved);
                }
                self.saved = saved;
                self.shown |= found.is_ok();
                self.models = Some(found);
                self.tick()
            }
            Msg::Host(h) => {
                self.host = h;
                Task::none()
            }
            Msg::Ask => {
                self.asked += 1;
                let (asked, host, saved) =
                    (self.asked, self.host.trim().to_owned(), self.saved.clone());
                self.models = None;
                self.pool.task(
                    move || models(&host),
                    move |r| {
                        Msg::Loaded(
                            asked,
                            saved,
                            r.unwrap_or_else(|| Err("the job stopped".into())),
                        )
                    },
                )
            }
            Msg::Pick(model) => {
                let host = self.host.trim();
                let wanted = Embedding {
                    host: (host != mono_agents::embed::HOST_DEFAULT && !host.is_empty())
                        .then(|| host.to_owned()),
                    model: Some(model),
                };
                self.pool.task(
                    move || write(settings.as_deref(), &wanted),
                    |r| Msg::Saved(r.unwrap_or_else(|| Err("the job stopped".into()))),
                )
            }
            Msg::Saved(r) => {
                let mut fresh = false;
                self.notice = match r {
                    Ok(e) => {
                        let listed = matches!(
                            (&self.models, &e.model),
                            (Some(Ok(m)), Some(chosen)) if m.contains(chosen)
                        );
                        fresh = !listed;
                        self.saved = e;
                        if let Some(h) = &self.vectors {
                            h.wake();
                        }
                        None
                    }
                    Err(e) => Some((e, true)),
                };
                let tick = self.tick();
                if fresh {
                    return Task::batch([tick, self.update(Msg::Ask, settings)]);
                }
                tick
            }
            Msg::Tick(n) if n == self.ticks => self.tick(),
            Msg::Tick(_) => Task::none(),
            Msg::Download(name) => {
                if self.pulling.is_some() {
                    return Task::none();
                }
                let bytes: Bytes = Arc::default();
                self.pulling = Some((name.to_owned(), bytes.clone()));
                self.notice = None;
                let host = self.host.trim().to_owned();
                let task = self.pool.task(
                    move || {
                        let seen = |c, t| {
                            *bytes
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) = (c, t);
                        };
                        mono_agents::embed::pull(&host, name, &seen).map_err(|e| e.to_string())
                    },
                    move |r| {
                        Msg::Downloaded(
                            name.to_owned(),
                            r.unwrap_or_else(|| Err("the job stopped".into())),
                        )
                    },
                );
                Task::batch([task, self.tick()])
            }
            Msg::Downloaded(name, r) => {
                self.pulling = None;
                match r {
                    Ok(()) => self.update(Msg::Pick(name), settings),
                    Err(e) => {
                        self.notice = Some((format!("{name} not downloaded: {e}"), true));
                        Task::none()
                    }
                }
            }
        }
    }

    fn tick(&mut self) -> Task<Msg> {
        if self.pulling.is_some() {
            self.ticks += 1;
            let n = self.ticks;
            return Task::perform(self.pool.sleep(FAST), move |()| Msg::Tick(n));
        }
        let Some(h) = self.vectors.as_ref().filter(|_| self.shown) else {
            return Task::none();
        };
        let p = h.progress();
        let wait = if p.busy { FAST } else { SLOW };
        self.progress = Some(p);
        self.ticks += 1;
        let n = self.ticks;
        Task::perform(self.pool.sleep(wait), move |()| Msg::Tick(n))
    }

    pub(crate) fn view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if !self.shown {
            return None;
        }
        let host = container(kit::input::input_mono(
            l,
            HOST_ID,
            mono_agents::embed::HOST_DEFAULT,
            &self.host,
            Msg::Host,
            Some(Msg::Ask),
        ))
        .width(FIELD_EM * l.ui);
        let host_under = match &self.models {
            Some(Err(e)) => note(l, e, theme::ERROR),
            None => note(l, "asking ollama…", theme::TEXT_FAINT),
            Some(Ok(_)) => note(l, HOST_NOTE, theme::TEXT_MUTED),
        };
        let mut col =
            column![head(l, EMBEDDINGS), row_of(l, HOST, host, Some(host_under)),].spacing(4);
        let list: Vec<String> = match &self.models {
            Some(Ok(m)) => m.clone(),
            _ => Vec::new(),
        };
        let chosen = self.saved.model.clone().filter(|m| list.contains(m));
        let pick = kit::input::select(l, list, chosen, PICK, Msg::Pick);
        let under = match &self.notice {
            Some((e, true)) => note(l, e, theme::ERROR),
            _ => note(l, MODEL_NOTE, theme::TEXT_MUTED),
        };
        let state = self
            .progress
            .as_ref()
            .and_then(progress_line)
            .map(|(t, bad)| {
                let tone = if bad { theme::ERROR } else { theme::TEXT_MUTED };
                note(l, &t, tone)
            });
        let under = column![under].push(state).spacing(2);
        col = col.push(row_of(
            l,
            MODEL,
            container(pick).width(FIELD_EM * l.ui),
            Some(under.into()),
        ));
        if let Some(offer) = self.offer(l) {
            col = col.push(offer);
        }
        Some(col.into())
    }

    fn offer(&self, l: Look) -> Option<Element<'_, Msg>> {
        let pulling = self.pulling.as_ref();
        if !matches!(&self.models, Some(Ok(m)) if m.is_empty()) && pulling.is_none() {
            return None;
        }
        let mut list = column![note(l, NONE_INSTALLED, theme::TEXT_MUTED)].spacing(4);
        for o in mono_agents::embed::OFFERED {
            let press = pulling.is_none().then_some(Msg::Download(o.name));
            let line = iced::widget::row![
                container(note(l, &offer_line(o), theme::TEXT)).width(iced::Length::Fill),
                kit::button::secondary(l, DOWNLOAD, press),
            ]
            .spacing(8)
            .align_y(iced::alignment::Vertical::Center);
            list = list.push(line);
        }
        if let Some((name, bytes)) = pulling {
            let at = *bytes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            list = list.push(note(l, &pull_line(name, at), theme::TEXT_MUTED));
        }
        Some(row_of(
            l,
            GET,
            container(list).width(FIELD_EM * 2.0 * l.ui),
            None,
        ))
    }
}

#[cfg(test)]
mod tests;
