use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use iced::widget::{column, container, row};
use iced::{Element, Length, Task};
use mono_agents::speech::{self, Offered};
use mono_core::settings::{Settings, speech_server};

use super::sync::{FIELD_EM, head, note, row_of};
use crate::kit;
use crate::pool::Pool;
use crate::theme::{self, Look};
use crate::wiring::AgentWiring;

pub(super) const SPEECH: &str = "Speech";
const SERVER: &str = "Server";
const MODEL: &str = "Model";
const GET: &str = "Get a model";
const DOWNLOAD: &str = "Download";
const PICK: &str = "pick a model";
pub(super) const SERVER_ID: &str = "speech-server";
const SERVER_HINT: &str = "http://127.0.0.1:8178";
const SERVER_NOTE: &str = "whisper-server on this device; Enter saves; empty hides the microphone";
const NO_FOLDER: &str = "no models folder: HOME is not set";
const FAST: std::time::Duration = std::time::Duration::from_millis(500);

type Bytes = Arc<Mutex<(u64, u64)>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) address: Option<String>,
    pub(crate) installed: Vec<String>,
    pub(crate) current: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Load,
    Loaded(u64, Result<Found, String>),
    Address(String),
    Save,
    Saved(Result<Option<String>, String>),
    Pick(String),
    Picked(String, Result<Option<String>, String>),
    Download(&'static str),
    Downloaded(&'static str, Result<(), String>),
    Tick(u64),
}

#[derive(Debug)]
pub(crate) struct SpeechView {
    pool: Pool,
    wiring: AgentWiring,
    dir: Option<PathBuf>,
    address: String,
    found: Found,
    notice: Option<(String, bool)>,
    asked: u64,
    pulling: Option<(&'static str, Bytes)>,
    ticks: u64,
}

fn read(settings: Option<&Settings>, dir: Option<&PathBuf>) -> Result<Found, String> {
    let s = settings.ok_or("the settings are not open")?;
    let address = s
        .with_store(|st| speech_server::read(st.conn()))
        .map_err(|e| e.to_string())?;
    let (installed, current) = dir.map_or_else(Default::default, |d| {
        (speech::installed(d), speech::current(d))
    });
    Ok(Found {
        address,
        installed,
        current,
    })
}

fn pull_line(name: &str, (done, total): (u64, u64)) -> String {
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

fn offer_line(o: &Offered) -> String {
    format!("{} · ≈{} MB · {}", o.name, o.size_mb, o.note)
}

impl SpeechView {
    pub(super) fn new(pool: Pool, wiring: AgentWiring) -> Self {
        let dir = speech::models_dir(
            wiring.launch.data_home.as_deref(),
            wiring.launch.home.as_deref(),
        );
        Self {
            pool,
            wiring,
            dir,
            address: String::new(),
            found: Found::default(),
            notice: None,
            asked: 0,
            pulling: None,
            ticks: 0,
        }
    }

    pub(crate) fn update(&mut self, msg: Msg, settings: Option<Arc<Settings>>) -> Task<Msg> {
        match msg {
            Msg::Load => {
                self.asked += 1;
                let (asked, dir) = (self.asked, self.dir.clone());
                self.pool.task(
                    move || read(settings.as_deref(), dir.as_ref()),
                    move |r| Msg::Loaded(asked, r.unwrap_or_else(|| Err("the job stopped".into()))),
                )
            }
            Msg::Loaded(asked, r) => {
                if asked != self.asked {
                    return Task::none();
                }
                match r {
                    Ok(found) => {
                        self.wiring.set_speech(found.address.clone());
                        self.address = found.address.clone().unwrap_or_default();
                        self.found = found;
                    }
                    Err(e) => self.notice = Some((e, true)),
                }
                Task::none()
            }
            Msg::Address(a) => {
                self.address = a;
                Task::none()
            }
            Msg::Save => {
                let address = self.address.clone();
                self.pool.task(
                    move || {
                        let s = settings.as_deref().ok_or("the settings are not open")?;
                        s.with_store(|st| speech_server::write(st.conn(), &address))
                            .map_err(|e| e.to_string())
                    },
                    |r| Msg::Saved(r.unwrap_or_else(|| Err("the job stopped".into()))),
                )
            }
            Msg::Saved(r) => {
                self.notice = match r {
                    Ok(address) => {
                        self.wiring.set_speech(address.clone());
                        self.address = address.clone().unwrap_or_default();
                        self.found.address = address;
                        let said = if self.found.address.is_some() {
                            "saved; the microphone is in every message box"
                        } else {
                            "cleared; the microphone is hidden"
                        };
                        Some((said.to_owned(), false))
                    }
                    Err(e) => Some((e, true)),
                };
                Task::none()
            }
            Msg::Pick(name) => {
                let Some(dir) = self.dir.clone() else {
                    self.notice = Some((NO_FOLDER.to_owned(), true));
                    return Task::none();
                };
                let address = self.found.address.clone();
                let asked = name.clone();
                self.pool.task(
                    move || {
                        let model = speech::choose(&dir, &asked)?;
                        Ok(address.and_then(|a| speech::load(&a, &model).err()))
                    },
                    move |r| Msg::Picked(name, r.unwrap_or_else(|| Err("the job stopped".into()))),
                )
            }
            Msg::Picked(name, r) => {
                self.notice = Some(match r {
                    Ok(None) => (format!("{name} is the model"), false),
                    Ok(Some(e)) => (
                        format!("{name} is the model from the server's next start; now: {e}"),
                        true,
                    ),
                    Err(e) => (e, true),
                });
                self.update(Msg::Load, settings)
            }
            Msg::Download(name) => {
                let (Some(dir), None) = (self.dir.clone(), self.pulling.as_ref()) else {
                    return Task::none();
                };
                let Some(o) = speech::OFFERED.iter().find(|o| o.name == name).copied() else {
                    return Task::none();
                };
                let bytes: Bytes = Arc::default();
                self.pulling = Some((name, bytes.clone()));
                self.notice = None;
                let task = self.pool.task(
                    move || {
                        let seen = |d, t| {
                            *bytes.lock().unwrap_or_else(PoisonError::into_inner) = (d, t);
                        };
                        speech::download(speech::HF_BASE, &dir, &o, &seen)
                    },
                    move |r| {
                        Msg::Downloaded(name, r.unwrap_or_else(|| Err("the job stopped".into())))
                    },
                );
                Task::batch([task, self.tick()])
            }
            Msg::Downloaded(name, r) => {
                self.pulling = None;
                match r {
                    Ok(()) => self.update(Msg::Pick(name.to_owned()), settings),
                    Err(e) => {
                        self.notice = Some((format!("{name} not downloaded: {e}"), true));
                        Task::none()
                    }
                }
            }
            Msg::Tick(n) if n == self.ticks => self.tick(),
            Msg::Tick(_) => Task::none(),
        }
    }

    fn tick(&mut self) -> Task<Msg> {
        if self.pulling.is_none() {
            return Task::none();
        }
        self.ticks += 1;
        let n = self.ticks;
        Task::perform(self.pool.sleep(FAST), move |()| Msg::Tick(n))
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let server = container(kit::input::input_mono(
            l,
            SERVER_ID,
            SERVER_HINT,
            &self.address,
            Msg::Address,
            Some(Msg::Save),
        ))
        .width(FIELD_EM * l.ui);
        let server_under = note(l, SERVER_NOTE, l.ink_muted());
        let pick = kit::input::select(
            l,
            self.found.installed.clone(),
            self.found.current.clone(),
            PICK,
            Msg::Pick,
        );
        let folder = self.dir.as_ref().map_or_else(
            || NO_FOLDER.to_owned(),
            |d| format!("models in {}", d.display()),
        );
        let mut under = column![note(l, &folder, l.ink_muted())].spacing(2);
        if let Some((t, bad)) = &self.notice {
            let tone = if *bad { theme::ERROR } else { l.ink_muted() };
            under = under.push(note(l, t, tone));
        }
        let mut col = column![
            head(l, SPEECH),
            row_of(l, SERVER, server, Some(server_under)),
            row_of(
                l,
                MODEL,
                container(pick).width(FIELD_EM * l.ui),
                Some(under.into())
            ),
        ]
        .spacing(4);
        if let Some(offer) = self.offer(l) {
            col = col.push(offer);
        }
        col.into()
    }

    fn offer(&self, l: Look) -> Option<Element<'_, Msg>> {
        let missing: Vec<&Offered> = speech::OFFERED
            .iter()
            .filter(|o| !self.found.installed.iter().any(|i| i == o.name))
            .collect();
        if missing.is_empty() && self.pulling.is_none() {
            return None;
        }
        let mut list = column![].spacing(4);
        for o in missing {
            let press =
                (self.pulling.is_none() && self.dir.is_some()).then_some(Msg::Download(o.name));
            list = list.push(
                row![
                    container(note(l, &offer_line(o), l.ink())).width(Length::Fill),
                    kit::button::secondary(l, DOWNLOAD, press),
                ]
                .spacing(8)
                .align_y(iced::alignment::Vertical::Center),
            );
        }
        if let Some((name, bytes)) = &self.pulling {
            let at = *bytes.lock().unwrap_or_else(PoisonError::into_inner);
            list = list.push(note(l, &pull_line(name, at), l.ink_muted()));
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
