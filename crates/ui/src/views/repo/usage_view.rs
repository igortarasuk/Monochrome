use std::path::{Path, PathBuf};
use std::time::Instant;

use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, opaque, responsive, row, space, stack};
use iced::{Border, Element, Length, Padding, Task};
use mono_agents::limits::{self, Level, Limits, Window};
use mono_core::domain::SessionId;
use mono_core::zone::LocalZone;
use time::OffsetDateTime;

use super::{Msg, RepoView, model};
use crate::icons::ui::Ui;
use crate::kit::bar::bar;
use crate::kit::button::small_tool;
use crate::kit::line::HAIRLINE;
use crate::kit::popover;
use crate::kit::status::{self, Part};
use crate::theme::{self, Look, color};
use crate::views::session::model::Kind;

pub(crate) const CARD_ID: &str = "repo-usage-popover";
pub(crate) const CONTEXT_ID: &str = "repo-context-popover";
pub(crate) const CHIP_BAR_ID: &str = "repo-usage-chip-bar";
pub(crate) const CHIP_BAR: f32 = 40.0;
const CHIP_BAR_H: f32 = 6.0;
const BAR_H: f32 = 8.0;
const WIDTH_AT_13: f32 = 320.0;
const GAP: f32 = theme::MAX_PAD;
const INNER: f32 = 6.0;
pub(crate) const BAR_IDS: [&str; 6] = [
    "repo-usage-bar-0",
    "repo-usage-bar-1",
    "repo-usage-bar-2",
    "repo-usage-bar-3",
    "repo-usage-bar-4",
    "repo-usage-bar-5",
];
pub(crate) const UNAVAILABLE: &str = "account data unavailable";
pub(crate) const OUTDATED: &str = "outdated";
pub(crate) const NO_DATA: &str = "no limits data";
const NONE: &str = "—";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Seen {
    pub(crate) limits: Limits,
    pub(crate) account: String,
    pub(crate) stored: bool,
    pub(crate) fetched: bool,
    pub(crate) at: Option<i64>,
    pub(crate) title: String,
    pub(crate) session: Option<SessionId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Refresh {
    #[default]
    Idle,
    Running,
    Failed(String),
    Checked(i64),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) state: Refresh,
    pub(crate) unavailable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Refreshed {
    pub(crate) seen: Option<Seen>,
    pub(crate) account_data: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Usage {
    open: bool,
    seen: Option<(Seen, Instant)>,
    status: Status,
}

impl Usage {
    pub(crate) fn is_open(&self) -> bool {
        self.open && self.seen.is_some()
    }

    pub(crate) fn toggle(&mut self) {
        self.open = !self.is_open() && self.seen.is_some();
    }

    pub(crate) fn close(&mut self) -> bool {
        std::mem::take(&mut self.open) && self.seen.is_some()
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn absorb(&mut self, source: Option<Seen>, now: Instant) -> bool {
        match (source, &self.seen) {
            (Some(new), Some((old, _))) if *old == new || older(&new, old) => false,
            (Some(new), _) => {
                self.seen = Some((new, now));
                true
            }
            (None, _) => false,
        }
    }
}

fn older(new: &Seen, old: &Seen) -> bool {
    matches!((new.at, old.at), (Some(n), Some(o)) if n < o)
}

pub(crate) fn clock(at: i64, now: i64, zone: &LocalZone) -> String {
    let local = |s: i64| {
        OffsetDateTime::from_unix_timestamp(s)
            .ok()
            .map(|t| zone.to_local(t))
    };
    let Some(t) = local(at) else {
        return NONE.to_owned();
    };
    let hm = format!("{:02}:{:02}", t.hour(), t.minute());
    if local(now).is_some_and(|n| n.date() == t.date()) {
        hm
    } else {
        format!("{:02}-{:02} {hm}", u8::from(t.month()), t.day())
    }
}

pub(crate) fn updated_text(at: Option<i64>, now: i64, zone: &LocalZone) -> String {
    match at {
        Some(at) => {
            let age = u64::try_from(now - at).unwrap_or(0);
            format!("Updated {} · {}", clock(at, now, zone), limits::ago(age))
        }
        None => "Updated: time unknown".to_owned(),
    }
}

pub(crate) fn source_text(seen: &Seen) -> String {
    if seen.fetched {
        return "Account data from Claude Code".to_owned();
    }
    let kind = if seen.stored {
        "Stored session"
    } else {
        "Live session"
    };
    if seen.title.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind} · {}", seen.title)
    }
}

pub(crate) fn stale(w: &Window, now: i64) -> bool {
    w.resets_at.is_some_and(|r| r <= now)
}

pub(crate) fn read_refresh(
    cache: Option<&Path>,
    db: Option<&Path>,
    account: String,
) -> Result<Refreshed, String> {
    if let Some((limits, at)) = cache.and_then(limits::cached) {
        let seen = Seen {
            limits,
            account,
            stored: false,
            fetched: true,
            at: Some(at),
            title: String::new(),
            session: None,
        };
        return Ok(Refreshed {
            seen: Some(seen),
            account_data: true,
        });
    }
    let db = db.ok_or("no session store")?;
    let seen = read_newest(db)?.filter(|s| s.account == account);
    Ok(Refreshed {
        seen,
        account_data: false,
    })
}

pub(crate) fn read_newest(db: &Path) -> Result<Option<Seen>, String> {
    let dir = db.parent().ok_or("no session store")?;
    let cap = mono_core::store::sessions::MAX_TRANSCRIPT;
    let found =
        limits::newest(dir, cap).map_err(|e| format!("cannot read the transcripts: {e}"))?;
    let Some(found) = found else {
        return Ok(None);
    };
    let session = SessionId::parse(&found.session);
    let row = session.and_then(|id| about(db, id));
    let (title, profile) = row.unwrap_or_default();
    let Some(account) = profile else {
        return Ok(None);
    };
    Ok(Some(Seen {
        limits: found.limits,
        account,
        stored: true,
        fetched: false,
        at: found.at,
        title,
        session,
    }))
}

fn about(db: &Path, id: SessionId) -> Option<(String, Option<String>)> {
    use mono_core::store::{Store, sessions};
    let store = Store::open(db).ok()?;
    let placed = sessions::placed(store.conn(), id).ok()??;
    let profile = sessions::profile_of(store.conn(), id).ok()?;
    Some((placed.title.unwrap_or_default(), profile))
}

pub(crate) fn level_tone(l: Look, level: Level) -> u32 {
    match level {
        Level::Calm => l.ink_muted(),
        Level::Warn => theme::MODIFIED,
        Level::Alert => theme::ERROR,
    }
}

pub(crate) fn used_text(w: &Window) -> String {
    w.percent()
        .map_or_else(|| NONE.to_owned(), |p| format!("{p} % used"))
}

pub(crate) fn remaining_text(w: &Window) -> Option<String> {
    w.remaining().map(|r| format!("{r} % remaining"))
}

impl RepoView {
    pub(crate) fn usage_source(&self) -> Option<Seen> {
        self.session_page
            .model
            .tabs
            .iter()
            .filter(|t| self.session_page.shows(t))
            .filter_map(|t| match &t.kind {
                Kind::Agent(a) => a.header.limits.as_ref().map(|l| (t, a, l)),
                Kind::Shell(_) => None,
            })
            .filter(|(_, _, l)| !l.windows.is_empty())
            .max_by_key(|(_, a, _)| {
                let h = &a.header;
                (h.limits_at, h.last.is_some(), h.last)
            })
            .map(|(t, a, l)| Seen {
                limits: l.clone(),
                account: a.origin.profile.clone().unwrap_or_else(|| NONE.to_owned()),
                stored: a.header.last.is_none(),
                fetched: false,
                at: a.header.limits_at,
                title: t.title.clone(),
                session: a.session,
            })
    }

    pub(crate) fn refresh_usage(&mut self) {
        let source = self.usage_source();
        self.usage.absorb(source, Instant::now());
    }

    fn usage_cache(&self, account: &str) -> Option<PathBuf> {
        let all = &self.start.loaded.profiles;
        let profile = self
            .session_page
            .profile_named(account)
            .or_else(|| all.iter().find(|p| p.name == account).cloned())?;
        limits::cache_path(&self.wiring.home, &profile)
    }

    pub(crate) fn read_window_usage(&mut self) -> iced::Task<Msg> {
        if self.usage.seen.is_some() || self.db.is_none() {
            return iced::Task::none();
        }
        self.reread_usage()
    }

    pub(crate) fn reread_usage(&mut self) -> iced::Task<Msg> {
        if self.usage.status.state == Refresh::Running {
            return iced::Task::none();
        }
        let Some(account) = self.session_page.window_profile().map(str::to_owned) else {
            return iced::Task::none();
        };
        let cache = self.usage_cache(&account);
        let db = self.db.clone();
        self.usage.status.state = Refresh::Running;
        self.pool.task(
            move || read_refresh(cache.as_deref(), db.as_deref(), account),
            |r| Msg::UsageRead(r.unwrap_or_else(|| Err("the refresh stopped".to_owned()))),
        )
    }

    pub(crate) fn usage_read(&mut self, read: Result<Refreshed, String>) {
        let (mut found, account_data) = match read {
            Ok(r) => (r.seen, r.account_data),
            Err(e) => {
                self.usage.status = Status {
                    state: Refresh::Failed(e),
                    unavailable: true,
                };
                return;
            }
        };
        self.usage.status.unavailable = !account_data;
        if let Some(f) = found.as_mut() {
            let tab = self
                .session_page
                .model
                .tabs
                .iter()
                .find_map(|t| match &t.kind {
                    Kind::Agent(a) if a.session.is_some() && a.session == f.session => Some((t, a)),
                    _ => None,
                });
            if let Some((t, a)) = tab {
                f.stored = a.header.last.is_none();
                f.title.clone_from(&t.title);
            }
        }
        let newer = self.usage.absorb(found, Instant::now());
        self.usage.status.state = if newer {
            Refresh::Idle
        } else {
            Refresh::Checked(unix_now())
        };
    }

    pub(crate) fn usage_item(&self, l: Look) -> Option<Element<'_, Msg>> {
        let Some((seen, _)) = self.usage.seen.as_ref() else {
            let name = self.session_page.window_profile()?;
            let text = format!("{name} · {NO_DATA}");
            return Some(status::part(l, Part::muted(l, None, text)));
        };
        Some(chip(l, seen, unix_now(), Msg::ToggleUsage))
    }

    pub(crate) fn usage_chip_x(&self, l: Look) -> f32 {
        let at = self.ci_chip_x(l);
        let Some((_, p)) = self.model.pipeline() else {
            return at;
        };
        let label = measure(&super::model::chip_text(p), l.meta(), theme::ui_font());
        at + 2.0 * status::PAD + l.icon_sm() + status::GAP + label + status::SPACING
    }

    pub(crate) fn context_x(&self, l: Look) -> f32 {
        let at = self.usage_chip_x(l);
        let Some((seen, _)) = self.usage.seen.as_ref() else {
            return at;
        };
        let font = theme::ui_font();
        let now = unix_now();
        let bar = if fresh_worst(&seen.limits, now).is_some() {
            CHIP_BAR + status::PART_GAP
        } else {
            0.0
        };
        at + 2.0 * status::PAD
            + measure(&seen.account, l.meta(), font)
            + status::PART_GAP
            + bar
            + measure(&chip_summary(&seen.limits, now), l.meta(), font)
            + status::SPACING
    }

    pub(crate) fn context_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if !self.context_open || !self.session_shown() {
            return None;
        }
        let g = self.session_page.model.gauge()?;
        let cache = self.session_page.model.active_cache().cloned();
        let at = self.context_x(l);
        let wide = width(l) + 100.0;
        Some(opaque(responsive(move |window| {
            let bottom = l.status() + HAIRLINE;
            let cap = popover::max_height(window.height, bottom);
            let w = wide.min(window.width);
            let x = popover::left(window.width, at, w);
            let inner = w - 2.0 * popover::PAD;
            let body =
                crate::views::session::transcript::draw::gauge_card(l, (&g, cache.as_ref()), inner);
            let card = popover::card(l, CONTEXT_ID, body, w, cap);
            let placed = container(opaque(card))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(Vertical::Bottom)
                .padding(Padding {
                    left: x,
                    bottom,
                    ..Padding::ZERO
                });
            stack![popover::shade(Msg::ToggleContext), placed].into()
        })))
    }

    pub(crate) fn usage_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if !self.usage.is_open() {
            return None;
        }
        let (seen, at_time) = self.usage.seen.as_ref()?;
        let now = unix_now();
        let mut shown = seen.clone();
        if shown.at.is_none() && !shown.stored {
            let age = i64::try_from(at_time.elapsed().as_secs()).unwrap_or(0);
            shown.at = Some(now - age);
        }
        let (zone, refresh) = (self.env.zone.clone(), self.usage.status.clone());
        let at = self.usage_chip_x(l);
        let wide = width(l);
        Some(opaque(responsive(move |window| {
            let bottom = l.status() + HAIRLINE;
            let cap = popover::max_height(window.height, bottom);
            let w = wide.min(window.width);
            let x = popover::left(window.width, at, w);
            let close = Msg::ToggleUsage;
            let face = body(l, &shown, (now, &zone), &refresh, &close);
            let card = popover::card(l, CARD_ID, face, w, cap);
            let placed = container(opaque(card))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(Vertical::Bottom)
                .padding(Padding {
                    left: x,
                    bottom,
                    ..Padding::ZERO
                });
            stack![popover::shade(close), placed].into()
        })))
    }
    pub(super) fn toggle_usage(&mut self) -> Task<Msg> {
        if self.model.ci_open() {
            let _ = self.apply(model::Msg::ToggleCi);
        }
        self.context_open = false;
        self.usage.toggle();
        Task::none()
    }

    pub(super) fn toggle_context(&mut self) -> Task<Msg> {
        if self.model.ci_open() {
            let _ = self.apply(model::Msg::ToggleCi);
        }
        self.usage.close();
        self.context_open = !self.context_open && self.session_page.model.gauge().is_some();
        Task::none()
    }
}

fn measure(text: &str, size: f32, font: iced::Font) -> f32 {
    use iced::advanced::text::{self as adv, Paragraph as _};
    type Paragraph = <iced::Renderer as adv::Renderer>::Paragraph;
    Paragraph::with_text(adv::Text {
        content: text,
        bounds: iced::Size::INFINITE,
        size: iced::Pixels(size),
        line_height: adv::LineHeight::default(),
        font,
        align_x: adv::Alignment::Left,
        align_y: Vertical::Top,
        shaping: adv::Shaping::Basic,
        wrapping: adv::Wrapping::None,
    })
    .min_width()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

#[allow(clippy::cast_possible_truncation, reason = "a percent fits an f32")]
fn fraction(percent: f64) -> f32 {
    (percent / 100.0) as f32
}

pub(crate) fn width(l: Look) -> f32 {
    (WIDTH_AT_13 * l.ui / 13.0).round()
}

pub(crate) fn chip_summary(limits: &Limits, now: i64) -> String {
    limits
        .windows
        .iter()
        .map(|w| match w.used {
            _ if stale(w, now) => format!("{} {OUTDATED}", w.label()),
            Some(used) => format!("{} {}%", w.label(), used.round()),
            None => w.label(),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn fresh_worst(limits: &Limits, now: i64) -> Option<&Window> {
    limits
        .windows
        .iter()
        .filter(|w| w.used.is_some() && !stale(w, now))
        .max_by(|a, b| {
            a.used
                .partial_cmp(&b.used)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

fn chip<'a>(l: Look, seen: &Seen, now: i64, press: Msg) -> Element<'a, Msg> {
    let account = Part::muted(l, None, seen.account.clone());
    let text = chip_summary(&seen.limits, now);
    let summary = if seen.limits.limited {
        Part::muted(l, None, text).all_in(theme::ERROR)
    } else {
        Part::muted(l, None, text)
    };
    let mut parts = vec![status::part(l, account)];
    if let Some(w) = fresh_worst(&seen.limits, now) {
        let share = fraction(w.used.unwrap_or(0.0));
        parts.push(bar(
            l,
            CHIP_BAR_ID,
            share,
            level_tone(l, w.level()),
            CHIP_BAR,
            CHIP_BAR_H,
        ));
    }
    parts.push(status::part(l, summary));
    status::pressable_with(l, parts, press)
}

pub(crate) const REFRESHING: &str = "Refreshing…";

pub(crate) fn body<'a>(
    l: Look,
    seen: &Seen,
    (now, zone): (i64, &LocalZone),
    refresh: &Status,
    close: &Msg,
) -> Element<'a, Msg> {
    let muted = |t: String| {
        l.text(t)
            .size(l.meta())
            .color(color(l.ink_muted()))
            .wrapping(Wrapping::None)
    };
    let head = row![
        l.text("Claude Code usage")
            .color(color(l.ink_strong()))
            .wrapping(Wrapping::None),
        space::horizontal(),
        small_tool(
            l,
            Ui::ArrowsClockwise,
            "Refresh".to_owned(),
            (refresh.state != Refresh::Running).then_some(Msg::RefreshUsage),
        ),
        button(l.text("×").color(color(l.ink_muted())))
            .padding([0, 4])
            .style(button::text)
            .on_press(close.clone()),
    ]
    .spacing(2)
    .align_y(Vertical::Center);
    let mut facts = column![
        muted(updated_text(seen.at, now, zone)),
        l.text(source_text(seen))
            .size(l.meta())
            .color(color(l.ink_muted())),
        muted(format!("Account {}", seen.account)),
    ];
    if refresh.unavailable {
        facts = facts.push(muted(UNAVAILABLE.to_owned()));
    }
    match &refresh.state {
        Refresh::Idle => {}
        Refresh::Running => facts = facts.push(muted(REFRESHING.to_owned())),
        Refresh::Checked(at) => {
            let line = format!("Checked {} · nothing newer", clock(*at, now, zone));
            facts = facts.push(muted(line));
        }
        Refresh::Failed(e) => {
            facts = facts.push(l.text(e.clone()).size(l.meta()).color(color(theme::ERROR)));
        }
    }
    let refused_name = seen.limits.refused.clone().or_else(|| {
        let fallback = seen.limits.worst().or(seen.limits.windows.first());
        fallback
            .filter(|_| seen.limits.limited)
            .map(|w| w.name.clone())
    });
    let mut cards = column![].spacing(GAP);
    for (i, w) in seen.limits.windows.iter().enumerate() {
        let refused = refused_name.as_deref() == Some(w.name.as_str());
        cards = cards.push(window_card(l, i, w, (now, zone), refused));
    }
    column![head, facts, cards].spacing(GAP).into()
}

fn window_card<'a>(
    l: Look,
    i: usize,
    w: &Window,
    (now, zone): (i64, &LocalZone),
    refused: bool,
) -> Element<'a, Msg> {
    let old = stale(w, now);
    let small = |t: String| {
        l.text(t)
            .size(l.meta())
            .color(color(l.ink_muted()))
            .wrapping(Wrapping::None)
    };
    let top = row![
        l.text(w.title())
            .color(color(l.ink_strong()))
            .wrapping(Wrapping::None),
        space::horizontal(),
        l.text(used_text(w))
            .color(color(if old { l.ink_muted() } else { l.ink() }))
            .wrapping(Wrapping::None),
    ]
    .align_y(Vertical::Center);
    let mut col = column![top].spacing(INNER);
    if let Some(used) = w.used {
        let id = BAR_IDS[i.min(BAR_IDS.len() - 1)];
        let share = fraction(used);
        let tone = if old {
            l.ink_muted()
        } else {
            level_tone(l, w.level())
        };
        col = col.push(bar(l, id, share, tone, Length::Fill, BAR_H));
    }
    let (left, right) = match w.resets_at.filter(|_| old) {
        Some(r) => (
            Some(OUTDATED.to_owned()),
            Some(format!("Reset at {}", clock(r, now, zone))),
        ),
        None => (remaining_text(w), w.resets_text(now)),
    };
    if left.is_some() || right.is_some() {
        col = col.push(row![
            small(left.unwrap_or_default()),
            space::horizontal(),
            small(right.unwrap_or_default()),
        ]);
    }
    if refused {
        col = col.push(
            l.text("a request was refused for this limit")
                .size(l.meta())
                .color(color(theme::ERROR))
                .wrapping(Wrapping::None),
        );
    }
    container(col)
        .width(Length::Fill)
        .padding(INNER + 2.0)
        .style(move |_| container::Style {
            background: Some(color(l.surface()).into()),
            border: Border {
                color: color(l.border()),
                width: 1.0,
                radius: l.radius_card().into(),
            },
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests;
