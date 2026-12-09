use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, space};
use iced::{Element, Length, Padding, Point, Task};
use mono_core::domain::RepoId;
use mono_core::settings::{NotifySettings, Settings};

use super::{App, Message};
use crate::kit;
use crate::kit::avatar::State;
use crate::notify::delivery::{Feed, Item, Toast};
use crate::notify::sound::{self, Cue};
use crate::notify::{self, Event, Notice, Permission, Target, delivery};
use crate::pool::Pool;
use crate::tabs::Tab;
use crate::theme::{self, Look, color};
use crate::views::repo;
use crate::views::session::{self, model::Kind};

const SHOWN_WAIT: Duration = Duration::from_secs(5);
const ASK_WAIT: Duration = Duration::from_secs(120);

const TOASTS_MAX: usize = 3;
pub(super) const CARD_W: f32 = 320.0;
const BELL_ID: &str = "bell-card";

#[derive(Clone, Debug)]
pub(crate) enum AlertMsg {
    Bell,
    BellClose,
    BellOpen(usize),
    BellClear,
    Toast(Target),
    Permit(Target, u64, String, bool),
    Flags(Vec<RepoId>, Vec<(RepoId, NotifySettings)>),
}

#[derive(Debug, Default)]
pub(super) struct Alerts {
    ready: bool,
    seen: HashMap<Target, State>,
    pipelines: delivery::Seen,
    seq: u64,
    badge: usize,
    pub(super) feed: Feed,
    pub(super) bell: bool,
    flags: HashMap<RepoId, NotifySettings>,
    flags_for: Vec<RepoId>,
}

fn load_flags(db: Option<&std::path::Path>, repos: Vec<RepoId>) -> Vec<(RepoId, NotifySettings)> {
    let Some(settings) = db.and_then(|p| Settings::open_at(p).ok()) else {
        return Vec::new();
    };
    repos
        .into_iter()
        .filter_map(|r| Some((r, NotifySettings::load(&settings, Some(r)).ok()?)))
        .collect()
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

struct Delivery {
    db: Option<PathBuf>,
    target: Target,
    event: Event,
    focused: bool,
    visible: bool,
    notice: Notice,
}

fn deliver(d: Delivery) {
    let Some(settings) = d.db.as_deref().and_then(|p| Settings::open_at(p).ok()) else {
        return;
    };
    let Ok(n) = NotifySettings::load(&settings, Some(d.target.repo())) else {
        return;
    };
    drop(settings);
    let (on, cue) = match d.event {
        Event::Finished => (n.agent_done, Cue::Finished),
        Event::Input => (n.needs_input, Cue::Input),
        Event::CiFailed => (n.ci_failed, Cue::Input),
    };
    if !on {
        return;
    }
    let dir = d.db.as_deref().and_then(|p| p.parent()).map(PathBuf::from);
    let shown = delivery::banner(n.banners, d.focused, d.visible)
        && notify::show(Notice {
            sound: n.sounds,
            ..d.notice
        })
        .recv_timeout(SHOWN_WAIT)
        .is_ok_and(|r| r.is_ok());
    if !shown && n.sounds {
        sound::play(cue, dir);
    }
}

pub(super) fn ask_permission(pool: &Pool, request: bool) -> Task<Message> {
    pool.task(
        move || {
            let rx = if request {
                notify::request_permission()
            } else {
                notify::permission()
            };
            rx.recv_timeout(ASK_WAIT).ok()
        },
        |p| Message::AlertPermission(p.flatten()),
    )
}

impl App {
    pub(super) fn sync_alerts(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        if !self.alerts.ready {
            self.alerts.ready = true;
            if notify::initialize(&self.agents.launch) {
                notify::set_dock_badge(0);
                tasks.push(ask_permission(&self.pool, false));
            }
        }
        for target in notify::drain_clicks() {
            tasks.push(self.open_alert(target));
        }
        let open: Vec<RepoId> = self.projects.keys().copied().collect();
        self.alerts.flags_for.retain(|r| open.contains(r));
        self.alerts.flags.retain(|r, _| open.contains(r));
        let fresh: Vec<RepoId> = open
            .into_iter()
            .filter(|r| !self.alerts.flags_for.contains(r))
            .collect();
        if !fresh.is_empty() {
            self.alerts.flags_for.extend(fresh.iter().copied());
            tasks.push(self.refresh_flags(fresh));
        }
        let now = self.agent_states();
        let fired = delivery::events(&self.alerts.seen, &now);
        let badge = delivery::badge(&now);
        self.alerts.seen = now.into_iter().collect();
        if badge != self.alerts.badge {
            self.alerts.badge = badge;
            notify::set_dock_badge(badge);
        }
        for (target, event) in fired {
            tasks.push(self.alert(target, event));
        }
        Task::batch(tasks)
    }

    pub(super) fn agent_states(&self) -> Vec<(Target, State)> {
        self.projects
            .iter()
            .flat_map(|(repo, v)| {
                v.session_page
                    .model
                    .tabs
                    .iter()
                    .filter_map(move |t| match &t.kind {
                        Kind::Agent(a) => Some((
                            Target::Session {
                                repo: *repo,
                                tab: t.id,
                            },
                            a.avatar_state(),
                        )),
                        Kind::Shell(_) => None,
                    })
            })
            .collect()
    }

    pub(super) fn ci_alerts(&mut self, now: &mono_agents::forge::Snapshot) -> Task<Message> {
        let failed = delivery::ci_failures(&mut self.alerts.pipelines, now);
        let tasks: Vec<_> = failed
            .into_iter()
            .map(|t| self.alert(t, Event::CiFailed))
            .collect();
        Task::batch(tasks)
    }

    fn alert_visible(&self, t: Target) -> bool {
        let here = self.rail.model.selected() == Some(t.repo());
        match t {
            Target::Session { repo, tab } => {
                here && matches!(self.active_tab(), Some(Tab::Session))
                    && self
                        .projects
                        .get(&repo)
                        .is_some_and(|v| v.session_page.model.shown(tab))
            }
            Target::Pipeline { .. } => here,
        }
    }

    fn alert_text(&self, target: Target, event: Event) -> Option<(String, String)> {
        let repo = target.repo();
        match target {
            Target::Session { tab, .. } => {
                let title = self
                    .projects
                    .get(&repo)?
                    .session_page
                    .model
                    .tab(tab)?
                    .title
                    .clone();
                let body = match event {
                    Event::Input => "Agent needs your answer",
                    Event::Finished | Event::CiFailed => "Agent finished",
                };
                Some((title, body.to_owned()))
            }
            Target::Pipeline { number, .. } => {
                let project = self.rail.model.project(repo)?.name.clone();
                let branch = self
                    .pipelines
                    .get(&repo)
                    .map(|(_, p)| p.branch.clone())
                    .unwrap_or_default();
                let on = if branch.is_empty() {
                    String::new()
                } else {
                    format!(" on {branch}")
                };
                Some((project, format!("Pipeline #{number} failed{on}")))
            }
        }
    }

    fn alert(&mut self, target: Target, event: Event) -> Task<Message> {
        let muted = self
            .rail
            .model
            .project(target.repo())
            .is_some_and(|p| p.meta.muted_at(now_unix()));
        if muted {
            return Task::none();
        }
        let Some((title, body)) = self.alert_text(target, event) else {
            return Task::none();
        };
        let flagged = self
            .alerts
            .flags
            .get(&target.repo())
            .is_none_or(|n| match event {
                Event::Finished => n.agent_done,
                Event::Input => n.needs_input,
                Event::CiFailed => n.ci_failed,
            });
        if flagged {
            self.alerts.feed.push(Item {
                target,
                title: title.clone(),
                body: body.clone(),
                at: now_unix(),
                read: false,
            });
        }
        self.alerts.seq = self.alerts.seq.wrapping_add(1);
        let d = Delivery {
            db: self.db.clone(),
            target,
            event,
            focused: self.focused,
            visible: self.alert_visible(target),
            notice: Notice {
                tag: target.tag(self.alerts.seq),
                subtitle: delivery::clip_body(&title),
                body,
                sound: false,
            },
        };
        self.pool.task(move || deliver(d), |_| ()).discard()
    }

    pub(super) fn open_alert(&mut self, t: Target) -> Task<Message> {
        let id = t.repo();
        if !self.projects.contains_key(&id) || self.rail.model.project(id).is_none() {
            return self.show_main();
        }
        self.overlay = None;
        let select = self
            .rail
            .update(crate::views::projects::model::Msg::Select(id).into())
            .map(Message::Rail);
        let opened = self.open_project(id);
        let Some(v) = self.projects.get_mut(&id) else {
            return self.ensure_main(Task::batch([select, opened]));
        };
        let shown = match t {
            Target::Session { tab, .. } => v.show_session(tab),
            Target::Pipeline { .. } => v.show_ci(),
        };
        let shown = shown.map(move |m| Message::Project(id, m));
        self.ensure_main(Task::batch([select, opened, shown]))
    }

    pub(super) fn refresh_flags(&self, repos: Vec<RepoId>) -> Task<Message> {
        let db = self.db.clone();
        let asked = repos.clone();
        self.pool.task(
            move || load_flags(db.as_deref(), repos),
            move |found| Message::Alert(AlertMsg::Flags(asked, found.unwrap_or_default())),
        )
    }

    pub(super) fn alert_msg(&mut self, m: AlertMsg) -> Task<Message> {
        match m {
            AlertMsg::Bell => {
                if self.alerts.bell {
                    self.alerts.feed.read_all();
                }
                self.alerts.bell = !self.alerts.bell;
                Task::none()
            }
            AlertMsg::BellClose => {
                self.alerts.bell = false;
                self.alerts.feed.read_all();
                Task::none()
            }
            AlertMsg::BellOpen(ix) => {
                self.alerts.bell = false;
                match self.alerts.feed.read(ix) {
                    Some(t) => self.open_alert(t),
                    None => Task::none(),
                }
            }
            AlertMsg::BellClear => {
                self.alerts.feed.clear();
                self.alerts.bell = false;
                Task::none()
            }
            AlertMsg::Toast(t) => self.open_alert(t),
            AlertMsg::Permit(t, run, request_id, allowed) => {
                let Target::Session { repo, tab } = t else {
                    return Task::none();
                };
                let Some(v) = self.projects.get_mut(&repo) else {
                    return Task::none();
                };
                let msg = session::Msg::Permit(tab, run, request_id, allowed);
                v.update(repo::Msg::Session(msg))
                    .map(move |m| Message::Project(repo, m))
            }
            AlertMsg::Flags(asked, found) => {
                for r in asked {
                    self.alerts.flags.remove(&r);
                }
                self.alerts.flags.extend(found);
                Task::none()
            }
        }
    }

    pub(super) fn toasts(&self) -> Vec<Toast> {
        let now = now_unix();
        let mut out = Vec::new();
        let mut repos: Vec<_> = self.projects.iter().collect();
        repos.sort_by_key(|(r, _)| r.0);
        for (repo, v) in repos {
            let Some(p) = self.rail.model.project(*repo) else {
                continue;
            };
            let quiet =
                p.meta.muted_at(now) || self.alerts.flags.get(repo).is_some_and(|n| !n.needs_input);
            if quiet {
                continue;
            }
            for t in &v.session_page.model.tabs {
                let Kind::Agent(a) = &t.kind else { continue };
                let Some(card) = a.approval.front() else {
                    continue;
                };
                let target = Target::Session {
                    repo: *repo,
                    tab: t.id,
                };
                if self.focused && self.alert_visible(target) {
                    continue;
                }
                let question = a.question_pending();
                let label = if card.summary.trim().is_empty() {
                    card.tool_name.clone()
                } else {
                    card.summary.clone()
                };
                out.push(Toast {
                    target,
                    project: p.name.clone(),
                    title: t.title.clone(),
                    question,
                    label: delivery::clip_body(&label),
                    run: card.run,
                    request_id: card.request_id.clone(),
                });
            }
        }
        out.truncate(TOASTS_MAX);
        out
    }

    pub(super) fn toasts_view(&self, l: Look) -> Option<Element<'_, Message>> {
        let toasts = self.toasts();
        if toasts.is_empty() {
            return None;
        }
        let cards = column(toasts.into_iter().map(|t| toast_card(l, t))).spacing(kit::block::GAP);
        Some(
            container(container(cards).width(CARD_W))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Horizontal::Right)
                .align_y(Vertical::Top)
                .padding(Padding {
                    top: super::titlebar::height(l) + kit::block::GAP,
                    right: kit::block::GAP * 2.0,
                    ..Padding::ZERO
                })
                .into(),
        )
    }

    pub(super) fn bell_view(&self, l: Look) -> Option<Element<'_, Message>> {
        if !self.alerts.bell {
            return None;
        }
        let now = now_unix();
        let items: Vec<(usize, Item)> = self.alerts.feed.items().cloned().enumerate().collect();
        let at = Point::new(f32::MAX, super::titlebar::height(l));
        let width = CARD_W + kit::block::GAP * 2.0;
        Some(kit::popover::anchored(
            at,
            width,
            Message::Alert(AlertMsg::BellClose),
            move |cap| {
                let head = row![
                    l.text(BELL_TITLE).color(color(theme::TEXT_STRONG)),
                    space().width(Length::Fill),
                    kit::button::ghost(
                        l,
                        BELL_CLEAR,
                        (!items.is_empty()).then_some(Message::Alert(AlertMsg::BellClear)),
                    ),
                ]
                .align_y(Vertical::Center);
                let mut list = column![head].spacing(kit::block::GAP);
                if items.is_empty() {
                    list = list.push(
                        l.text(BELL_EMPTY)
                            .size(l.meta())
                            .color(color(theme::TEXT_MUTED)),
                    );
                }
                for (ix, item) in &items {
                    list = list.push(bell_row(l, *ix, item, now));
                }
                kit::popover::card(l, BELL_ID, kit::scroll::vertical(list), CARD_W, cap)
            },
        ))
    }

    pub(super) fn alert_permission(&mut self, p: Option<Permission>) {
        if let Some(p) = p {
            self.settings.set_alert_permission(p);
        }
    }
}

pub(crate) const BELL_TITLE: &str = "Notifications";
pub(crate) const BELL_CLEAR: &str = "Clear";
pub(crate) const BELL_EMPTY: &str = "Nothing yet";
pub(crate) const ALLOW: &str = "Allow";
pub(crate) const DENY: &str = "Deny";
pub(crate) const OPEN: &str = "Open";

pub(super) fn toast_card(l: Look, t: Toast) -> Element<'static, Message> {
    let (tag, tone) = if t.question {
        ("Question", theme::QUESTION)
    } else {
        ("Approval", theme::WAITING)
    };
    let head = row![
        l.text(t.title)
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::None),
        space().width(Length::Fill),
        l.text(tag).size(l.meta()).color(color(tone)),
    ]
    .spacing(theme::MAX_PAD)
    .align_y(Vertical::Center);
    let body = column![
        head,
        l.text(t.project)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED)),
        l.text(t.label).color(color(theme::TEXT)),
    ]
    .spacing(4);
    let open = button(container(body).width(Length::Fill))
        .padding(0)
        .style(button::text)
        .on_press(Message::Alert(AlertMsg::Toast(t.target)));
    let buttons = if t.question {
        row![kit::button::primary(
            l,
            OPEN,
            Some(Message::Alert(AlertMsg::Toast(t.target)))
        )]
    } else {
        let permit = |allowed| {
            Message::Alert(AlertMsg::Permit(
                t.target,
                t.run,
                t.request_id.clone(),
                allowed,
            ))
        };
        row![
            kit::button::primary(l, ALLOW, Some(permit(true))),
            kit::button::secondary(l, DENY, Some(permit(false))),
        ]
    };
    let card = column![open, buttons.spacing(theme::MAX_PAD)].spacing(kit::popover::PAD);
    container(card)
        .padding(kit::popover::PAD)
        .width(Length::Fill)
        .style(move |_| kit::popover::card_style(l))
        .into()
}

fn bell_row(l: Look, ix: usize, item: &Item, now: i64) -> Element<'static, Message> {
    let tone = if item.read {
        theme::TEXT
    } else {
        theme::TEXT_STRONG
    };
    let head = row![
        l.text(item.title.clone())
            .color(color(tone))
            .wrapping(Wrapping::None),
        space().width(Length::Fill),
        l.text(delivery::ago(now - item.at))
            .size(l.meta())
            .color(color(theme::TEXT_MUTED)),
    ]
    .spacing(theme::MAX_PAD)
    .align_y(Vertical::Center);
    let body = l
        .text(item.body.clone())
        .size(l.meta())
        .color(color(if item.read {
            theme::TEXT_MUTED
        } else {
            theme::ACCENT
        }));
    button(column![head, body].spacing(2).width(Length::Fill))
        .padding([4.0, 0.0])
        .style(button::text)
        .on_press(Message::Alert(AlertMsg::BellOpen(ix)))
        .into()
}
