use std::time::Instant;

use iced::alignment::Vertical;
use iced::font::Weight;
use iced::keyboard::key::Named;
use iced::widget::text::Wrapping;
use iced::widget::text_editor::{Binding, KeyPress, Status};
use iced::widget::tooltip::Position;
use iced::widget::{button, column, container, row, space};
use iced::{Border, Element, Length};
use mono_core::layout::splits::Axis;

use self::cards::{
    THUMB_SIDE, env_card, gate_notice, lost_line, notice, question_card, refusal, refused_notice,
};
use self::rows::{faint, row_view};
use super::choice::{self, Knob};
use super::model::{AgentTab, Focus, Header, Kind, RunState, Tab, TabId, elapsed};
use super::select::select_all;
use super::slash;
use super::term_view::TermGrid;
use super::transcript::{self, Tone};
use super::{Msg, SessionView};

use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::kit::avatar::Face;
use crate::kit::block::{self, Level};
use crate::layout::chars_in;
use crate::tabs::elide_middle;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::{mono_width, ui_width};

mod cards;
mod rows;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use self::cards::{
    GUARD_CANCEL, GUARD_MASKED, GUARD_STORE, GUARD_TITLE, IMAGE_TITLE, LOST_MARK, PASTE_COPY,
    PASTE_FIRST, PASTE_RUN, refused_words,
};
pub(crate) use self::cards::{IMAGE_DROP, approval};
pub(crate) use self::rows::md_row;

const TAB_TITLE_PX: f32 = 160.0;
const COMPOSER_ROWS: f32 = 40.0 / 24.0;
const TX_TOP: f32 = 12.0;
const KNOB_MAX: usize = 24;
const KNOB_MARKED_MAX: usize = 16;
const GAP: f32 = theme::MAX_PAD;
static PLACEHOLDER: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Ask or build · Ctrl+Enter sends"));
pub(super) const SEND_TIP: &str = "Send";
pub(super) const CONTINUE_TIP: &str = "Send: continues this ended session";
pub(super) const ENDED_TIP: &str =
    "This session ended without a usable conversation id and cannot be continued";
pub(crate) const COMPOSER_ID: &str = "session-composer";
pub(crate) const STOP_TIP: &str = "Stop";
const INTERRUPT_TIP: &str = "Interrupt: cancel the running step or command, keep the session (Esc)";
const SAVE_NOTE_TIP: &str = "Save to notes: the selection, else the last answer";
const REVIEW_TIP: &str = "Review and Sync";
const SECOND_OPINION_TIP: &str = "Second opinion: a fork of this conversation";
const OPEN_AUDIT_TIP: &str = "Open in audit: this session's calls and commands";
pub(crate) const ALLOW: &str = "Allow for this session";
pub(crate) const ALWAYS: &str = "Always on this branch";
pub(crate) const SKIP: &str = "Skip";
pub(super) const APPROVAL_ID: &str = "session-approval";
pub(super) const PERMIT_ALLOW: &str = "Allow";
pub(super) const PERMIT_DENY: &str = "Deny";
pub(super) const ASK_TIP: &str = "Answer the permission request first";
pub(super) const FULL_INPUT: &str = "Full input in the transcript";

pub(crate) fn tone(l: Look, t: Tone) -> u32 {
    match t {
        Tone::Plain => l.ink(),
        Tone::Muted | Tone::Thinking | Tone::Answered => l.ink_muted(),
        Tone::Error | Tone::Bad => theme::ERROR,
        Tone::Good => theme::ADDED,
        Tone::User => l.ink_strong(),
        Tone::Ask => theme::WAITING,
        Tone::Warn => theme::WARNING,
    }
}

fn slanted(t: Tone) -> bool {
    t == Tone::Thinking
}

pub(crate) fn state_word(l: Look, s: &RunState) -> (&'static str, u32) {
    match s {
        RunState::Starting => ("starting…", l.ink_muted()),
        RunState::Running => ("working…", theme::WORKING),
        RunState::Done(true) => ("done", theme::DONE),
        RunState::Done(false) => ("ended", l.ink_muted()),
        RunState::Stopped => ("stopped", l.ink_muted()),
        RunState::Failed(_) => ("failed", theme::FAILED),
        RunState::Refused(_) => ("refused", theme::WARNING),
    }
}

pub(super) fn header_meta(h: &Header, now: Option<Instant>) -> Vec<String> {
    let mut out = Vec::new();
    out.extend(h.workstream.as_ref().map(|w| format!("on {w}")));
    out.extend(h.changed.map(|n| format!("{n} changed")));
    match (h.cost, h.session_cost()) {
        (run, Some(total)) => {
            let run = run.map_or_else(|| transcript::dollars(0.0), transcript::dollars);
            out.push(format!("{run} run"));
            out.push(format!("{} total", transcript::dollars(total)));
        }
        (run, None) => out.extend(run.map(transcript::dollars)),
    }
    if let (Some(from), Some(to)) = (h.started, now.or(h.last)) {
        out.push(elapsed(from, to));
    }
    out
}

type Measure<'m> = &'m dyn Fn(&str) -> f32;

pub(crate) const MARK_GAP: f32 = 2.0;

pub(crate) fn knob_mark<'a, M: 'a>(l: Look, glyph: Ui, value: String) -> Element<'a, M> {
    row![
        ui::bare(glyph, ui::small(l)).color(color(l.ink_muted())),
        l.text(value)
            .size(l.meta())
            .font(theme::mono_font())
            .color(color(l.ink_muted()))
            .wrapping(Wrapping::None),
    ]
    .spacing(MARK_GAP)
    .align_y(Vertical::Center)
    .into()
}

pub(crate) fn knob_mark_width(l: Look, value: &str) -> f32 {
    ui::small(l) + MARK_GAP + mono_width(value, l.meta())
}

fn meta_label<'a, M: 'a>(l: Look, label: String) -> Element<'a, M> {
    l.text(label)
        .size(l.meta())
        .font(theme::mono_font())
        .color(color(l.ink_muted()))
        .wrapping(Wrapping::None)
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lead {
    pub(crate) count: usize,
    pub(crate) tone: u32,
    pub(crate) on: bool,
}

pub(crate) const PROBLEMS_TAB: &str = "Problems";
const HIDE_DOCK: &str = "Hide the panel";

fn lead_tab<'a>(l: Look, lead: Lead) -> Element<'a, Msg> {
    let bg = if lead.on {
        l.bg()
    } else {
        block::tone(l, Level::Bar)
    };
    let title = l
        .text(PROBLEMS_TAB)
        .color(color(if lead.on {
            l.ink_strong()
        } else {
            l.ink_muted()
        }))
        .wrapping(Wrapping::None);
    let count = l
        .text(lead.count.to_string())
        .size(l.meta())
        .font(theme::mono_font())
        .color(color(lead.tone))
        .wrapping(Wrapping::None);
    let close = kit::button::icon_button_small(l, Ui::X, Some(Msg::LeadClose));
    let body = row![
        crate::icons::ui::bare(Ui::Warning, l.icon_sm()).color(color(lead.tone)),
        title,
        count,
        close
    ]
    .spacing(6)
    .padding([0.0, theme::MAX_PAD])
    .height(Length::Fill)
    .align_y(Vertical::Center);
    let content = kit::line::accent_tab(l, lead.on, color(bg), body).height(Length::Fill);
    button(content)
        .padding(0)
        .height(crate::tabs::tab_height(l))
        .style(move |_, _| tab_style(l, bg))
        .on_press(Msg::Lead)
        .into()
}

impl SessionView {
    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        self.page(l, None, false)
    }

    pub(crate) fn strip_bar(&self, l: Look, lead: Option<Lead>) -> Element<'_, Msg> {
        block::block(l, Level::Bar, self.strip(l, lead, true))
            .width(Length::Fill)
            .into()
    }

    pub(crate) fn view_with(&self, l: Look, lead: Option<Lead>) -> Element<'_, Msg> {
        self.page(l, lead, true)
    }

    fn page(&self, l: Look, lead: Option<Lead>, docked: bool) -> Element<'_, Msg> {
        let m = &self.model;
        let body: Element<'_, Msg> = match (m.active_tab(), m.split) {
            (None, _) => faint(l, "no terminal yet: + opens a shell in the project root"),
            (Some(t), None) => self.pane(l, t),
            (Some(t), Some((axis, other))) => match m.tab(other) {
                Some(o) if axis == Axis::Row => row![self.pane(l, t), self.pane(l, o)]
                    .spacing(block::GAP)
                    .into(),
                Some(o) => column![self.pane(l, t), self.pane(l, o)]
                    .spacing(block::GAP)
                    .into(),
                None => self.pane(l, t),
            },
        };
        let strip = block::block(l, Level::Bar, self.strip(l, lead, docked)).width(Length::Fill);
        let mut notices = column![].spacing(block::GAP);
        let mut any = false;
        if let Some(text) = &m.gate_notice {
            notices = notices.push(gate_notice(l, text));
            any = true;
        }
        if let Some(r) = self.refused.as_ref().filter(|r| m.tab(r.tab).is_some()) {
            notices = notices.push(refused_notice(l, r));
            any = true;
        }
        let gap = |on: bool| iced::Padding::ZERO.top(if on { block::GAP } else { 0.0 });
        column![
            strip,
            notices.padding(gap(any)),
            container(body).padding(gap(true)).height(Length::Fill)
        ]
        .height(Length::Fill)
        .into()
    }

    fn strip(&self, l: Look, lead: Option<Lead>, docked: bool) -> Element<'_, Msg> {
        let m = &self.model;
        let shell_on = !lead.is_some_and(|x| x.on);
        let shown: Vec<&Tab> = m
            .tabs
            .iter()
            .filter(|t| !t.hidden && self.shows(t))
            .collect();
        let face = m.face;
        let fitted = iced::widget::responsive(move |size| {
            let chrome = |t: &Tab| tab_chrome(l) + mouse_chip(l, t);
            let natural: Vec<f32> = shown
                .iter()
                .map(|t| {
                    chrome(t)
                        + ui_width(&elide_end(&t.title, TAB_TITLE_PX * l.ui / 13.0, l.ui), l.ui)
                })
                .collect();
            let floors: Vec<f32> = shown
                .iter()
                .map(|t| chrome(t) + ui_width(&title_floor(&t.title), l.ui))
                .collect();
            let ws = crate::tabs::fit_widths(&natural, &floors, size.width, 1.0);
            let tabs = row(shown.iter().zip(ws).map(|(t, w)| {
                let chrome = chrome(t);
                tab_button(l, t, shell_on && m.shown(t.id), face, (w, w - chrome))
            }))
            .spacing(1);
            crate::kit::scroll::horizontal(tabs, crate::kit::scroll::STRIP, None)
                .width(Length::Fill)
                .into()
        });
        let mut tabs = row![].spacing(1);
        if let Some(lead) = lead {
            tabs = tabs.push(lead_tab(l, lead));
        }
        let tabs = tabs.push(
            container(fitted)
                .width(Length::Fill)
                .height(crate::tabs::tab_height(l)),
        );
        let tool = |g: Ui, tip: &str, press: Msg| {
            kit::tip::with_tip(
                l,
                kit::button::icon_button_small(l, g, Some(press)),
                tip.to_owned(),
                Position::Bottom,
            )
        };
        let split = if m.split.is_some() {
            row![tool(Ui::Square, "Unsplit", Msg::Unsplit)]
        } else {
            row![
                tool(Ui::Columns, "Split right", Msg::Split(Axis::Row)),
                tool(Ui::Rows, "Split down", Msg::Split(Axis::Column)),
            ]
        };
        let zoom = if m.zoomed {
            tool(Ui::ArrowsInSimple, "Unzoom", Msg::Zoom)
        } else {
            tool(Ui::ArrowsOutSimple, "Zoom", Msg::Zoom)
        };
        row![tabs.width(Length::Fill)]
            .push(tool(Ui::Plus, "New shell", Msg::NewShell))
            .push(split)
            .push(zoom)
            .push(docked.then(|| tool(Ui::CaretDown, HIDE_DOCK, Msg::HideDock)))
            .spacing(2)
            .padding([0.0, theme::MAX_PAD / 2.0])
            .align_y(Vertical::Center)
            .height(crate::tabs::tab_height(l))
            .into()
    }

    fn pane<'a>(&'a self, l: Look, t: &'a Tab) -> Element<'a, Msg> {
        let body: Element<'a, Msg> = match &t.kind {
            Kind::Shell(s) => match (&s.error, &s.frame) {
                (Some(e), _) => faint(l, e),
                (None, None) => faint(l, "starting the shell…"),
                (None, Some(f)) => {
                    let focused = self.model.focus == Focus::Terminal(t.id);
                    TermGrid::new(t.id, f, focused, l)
                        .select_all(self.all_of(t.id))
                        .capture(!s.mouse_off)
                        .into()
                }
            },
            Kind::Agent(a) => self.agent_page(l, t, a),
        };
        let body: Element<'a, Msg> = match &t.kind {
            Kind::Shell(_) => block::block(l, Level::Body, body)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            Kind::Agent(_) => body,
        };
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true)
            .into()
    }

    fn agent_page<'a>(&'a self, l: Look, t: &'a Tab, a: &'a AgentTab) -> Element<'a, Msg> {
        let head = block::block(l, Level::Bar, header(l, (t, a), self.model.face));
        let body =
            iced::widget::responsive(move |size| self.agent_body(l, t, a, size.height / 2.0));
        column![
            head.width(Length::Fill),
            block::block(l, Level::Body, body)
                .width(Length::Fill)
                .height(Length::Fill)
        ]
        .spacing(block::GAP)
        .height(Length::Fill)
        .into()
    }

    fn agent_body<'a>(
        &'a self,
        l: Look,
        t: &'a Tab,
        a: &'a AgentTab,
        tallest: f32,
    ) -> Element<'a, Msg> {
        let id = t.id;
        let mut above = column![];
        if let RunState::Failed(why) = &a.state {
            above = above.push(notice(l, why));
        }
        if let RunState::Refused(why) = &a.state {
            above = above.push(refusal(l, why));
        }
        if let Some(line) = &a.refused {
            above = above.push(lost_line(l, line));
        }
        let mut col = column![above];
        let laid = &a.page.laid;
        let own = self.list_of(id);
        let list = own.view_sparse(
            laid.rows.len(),
            &transcript::extra_at(l, laid),
            move |ix, _| {
                let who = (self.model.face, self.model.initials.as_deref());
                row_view(l, id, laid, ix, who)
            },
            move |v| Msg::Scrolled(id, v),
        );
        let list = select_all(
            id,
            laid,
            (own.offset(), own.row_height()),
            (l, self.all_of(id)),
            list,
        );
        let jump: Element<'a, Msg> = if self.offers_end(id) {
            to_end_button(l, id)
        } else {
            space().into()
        };
        let list = iced::widget::stack![list, jump];
        col = col.push(
            container(list)
                .padding(iced::Padding {
                    top: TX_TOP * transcript::scale(l),
                    right: theme::MAX_PAD,
                    bottom: 0.0,
                    left: theme::MAX_PAD,
                })
                .height(Length::Fill),
        );
        let asked = a
            .asks
            .approval
            .front()
            .and_then(|c| a.asks.questions.get(&c.request_id).map(|q| (c, q)));
        let card = match asked {
            Some((c, q)) => question_card(l, id, a, c, q),
            None => approval(l, id, a.asks.approval.front()),
        };
        if let Some(card) = card {
            col = col.push(container(card).padding([0.0, theme::MAX_PAD]));
        }
        if let Some((seq, p)) = &a.asks.waiting {
            let card = env_card(l, id, *seq, &p.ask);
            col = col.push(container(card).padding([0.0, theme::MAX_PAD]));
        }
        if let Some(card) = self.guard_card(l, id) {
            col = col.push(container(card).padding([0.0, theme::MAX_PAD]));
        }
        if let Some(card) = self.image_card(l, id) {
            col = col.push(container(card).padding([0.0, theme::MAX_PAD]));
        }
        if let Some(c) = self.asking_cache(id) {
            let card = super::cache::expired_card(
                l,
                c,
                time::OffsetDateTime::now_utc(),
                (Msg::CacheResume(id), Msg::CacheFresh(id)),
            );
            col = col.push(container(card).padding([0.0, theme::MAX_PAD]));
        }
        col.push(self.composer(l, id, a, tallest))
            .height(Length::Fill)
            .into()
    }

    fn shot_strip(&self, l: Look, id: TabId) -> Option<Element<'_, Msg>> {
        let shots = self.shots_of(id);
        if shots.is_empty() {
            return None;
        }
        let rows = shots
            .iter()
            .enumerate()
            .map(|(ix, shot)| shot_row(l, id, ix, shot));
        Some(column(rows).spacing(GAP).into())
    }

    fn composer<'a>(&'a self, l: Look, id: TabId, a: &AgentTab, tallest: f32) -> Element<'a, Msg> {
        let open = a.sendable();
        let Some(content) = self.states.get(&id).and_then(|s| s.composer.as_ref()) else {
            return faint(l, "no message box for this session");
        };
        let list = self
            .slash
            .as_ref()
            .filter(|s| s.tab == id)
            .map(|s| s.view(l).map(move |act| Msg::Slash(id, act)));
        let suggesting = list.is_some();
        let dictates = open && self.wiring.speech().is_some();
        let hint: &'a str = self
            .model
            .agent(id)
            .and_then(|x| x.lost.as_deref())
            .unwrap_or(&PLACEHOLDER);
        let least = l.row_h() * COMPOSER_ROWS;
        let mut area = kit::input::area(l, content, hint, COMPOSER_ROWS)
            .height(Length::Shrink)
            .min_height(least)
            .max_height(tallest.max(least))
            .key_binding(move |kp| {
                dictate_key(id, dictates, &kp).or_else(|| composer_keys(id, suggesting, kp))
            });
        if open {
            area = area.on_action(move |act| Msg::Composer(id, act));
        }
        let mut chips = row![].spacing(GAP).align_y(Vertical::Center);
        let project = self.launch.choice();
        for knob in Knob::ALL {
            let shown = choice::shown(knob, &a.knobs.choice, &a.knobs.reported, &project);
            let (max, mark) = if shown.own {
                (KNOB_MARKED_MAX, Some(choice::SESSION_MARK))
            } else {
                (KNOB_MAX, None)
            };
            let tone = if shown.muted() {
                l.ink_muted()
            } else {
                l.ink()
            };
            let chip = kit::chip::knob_at_in(
                l,
                kit::chip::Size::Control,
                choice::icon(knob, shown.value.as_deref()),
                elide_middle(&shown.text, max),
                tone,
                mark,
                move |at| Msg::Knob(id, knob, (at.x, at.y)),
            );
            let tip = shown.tip(knob, project.get(knob));
            chips = chips.push(kit::tip::with_tip(l, chip, tip, Position::Top));
        }
        let send = kit::button::primary_icon(
            l,
            Ui::PaperPlaneRight,
            send_tip(a).to_owned(),
            open.then_some(Msg::Send(id)),
        );
        let save = kit::button::icon_button_maybe(l, Ui::Notepad, false, Some(Msg::SaveNote(id)));
        let save = kit::tip::with_tip(l, save, SAVE_NOTE_TIP.to_owned(), Position::Top);
        let mut bottom = row![container(chips.wrap()).width(Length::Fill)]
            .spacing(GAP)
            .align_y(Vertical::Center);
        if dictates {
            bottom = self.mic(l, id, bottom);
        }
        let mut bottom = bottom.push(save);
        if a.state == RunState::Running {
            let face = kit::button::icon_button(l, Ui::XCircle, false, Msg::Interrupt(id));
            let tip = INTERRUPT_TIP.to_owned();
            bottom = bottom.push(kit::tip::with_tip(l, face, tip, Position::Top));
        }
        let bottom = bottom.push(send);
        let mut body = column![].spacing(GAP);
        if let Some(list) = list {
            body = body.push(list);
        }
        if let Some(strip) = self.shot_strip(l, id) {
            body = body.push(strip);
        }
        let body = body.push(area).push(bottom);
        container(container(kit::card::card(l, body)).id(COMPOSER_ID))
            .padding(theme::MAX_PAD)
            .into()
    }

    fn mic<'a>(
        &self,
        l: Look,
        id: TabId,
        bottom: iced::widget::Row<'a, Msg>,
    ) -> iced::widget::Row<'a, Msg> {
        use super::dictate::{DICTATE_TIP, Dictation, HEARING, HEARING_TIP, RECORDING_TIP};
        let (face, tip, said) = match self.dictation(id) {
            Dictation::Recording { since, .. } => (
                kit::button::hold_icon(l, Ui::Microphone, true, None),
                RECORDING_TIP,
                Some(super::dictate::recording_line(since.elapsed())),
            ),
            Dictation::Hearing => (
                kit::button::hold_icon(l, Ui::Microphone, false, None),
                HEARING_TIP,
                Some(HEARING.to_owned()),
            ),
            Dictation::Starting { .. } => (
                kit::button::hold_icon(l, Ui::Microphone, true, None),
                DICTATE_TIP,
                None,
            ),
            Dictation::Idle => (
                kit::button::hold_icon(l, Ui::Microphone, false, Some(Msg::DictateDown(id))),
                DICTATE_TIP,
                None,
            ),
        };
        let said = said.map(|t| l.text(t).size(l.meta()).color(color(l.ink_muted())));
        bottom
            .push(said)
            .push(kit::tip::with_tip(l, face, tip.to_owned(), Position::Top))
    }
}

pub(super) fn dictate_key(id: TabId, dictates: bool, kp: &KeyPress) -> Option<Binding<Msg>> {
    let space = matches!(&kp.key, iced::keyboard::Key::Named(Named::Space));
    (dictates
        && space
        && kp.modifiers == iced::keyboard::Modifiers::CTRL
        && matches!(kp.status, Status::Focused { .. }))
    .then_some(Binding::Custom(Msg::DictateDown(id)))
}

pub(super) fn send_tip(a: &AgentTab) -> &'static str {
    let ended = matches!(
        a.state,
        RunState::Done(_) | RunState::Stopped | RunState::Failed(_) | RunState::Refused(_)
    );
    if a.asks.asking() {
        ASK_TIP
    } else if a.resumable() {
        CONTINUE_TIP
    } else if ended && !a.sendable() {
        ENDED_TIP
    } else {
        SEND_TIP
    }
}

pub(super) fn composer_keys(id: TabId, suggesting: bool, kp: KeyPress) -> Option<Binding<Msg>> {
    if !matches!(kp.status, Status::Focused { .. }) {
        return None;
    }
    let named = |n: Named| matches!(&kp.key, iced::keyboard::Key::Named(k) if *k == n);
    let enter = named(Named::Enter);
    let force = if cfg!(target_os = "macos") {
        kp.modifiers.control() && !kp.modifiers.logo()
    } else {
        kp.modifiers.control() && kp.modifiers.shift()
    };
    if enter && force {
        return Some(Binding::Custom(Msg::ForceSend(id)));
    }
    if enter && kp.modifiers.command() && !kp.modifiers.shift() {
        return Some(Binding::Custom(Msg::Send(id)));
    }
    let v = kp.key.to_latin(kp.physical_key) == Some('v');
    let shift_insert = named(Named::Insert) && kp.modifiers == iced::keyboard::Modifiers::SHIFT;
    if shift_insert || (v && kp.modifiers.command() && !kp.modifiers.shift()) {
        return Some(Binding::Custom(Msg::Paste(id)));
    }
    if named(Named::Insert) && kp.modifiers == iced::keyboard::Modifiers::CTRL {
        return Some(Binding::Copy);
    }
    if suggesting && !kp.modifiers.command() {
        let act = if enter || named(Named::Tab) {
            Some(slash::Act::Accept)
        } else if named(Named::ArrowUp) {
            Some(slash::Act::Move(-1))
        } else if named(Named::ArrowDown) {
            Some(slash::Act::Move(1))
        } else if named(Named::Escape) {
            Some(slash::Act::Close)
        } else {
            None
        };
        if let Some(act) = act {
            return Some(Binding::Custom(Msg::Slash(id, act)));
        }
    }
    if named(Named::Escape) && kp.modifiers.is_empty() {
        return Some(Binding::Custom(Msg::Escape(id)));
    }
    Binding::from_key_press(kp)
}

fn shot_row(l: Look, id: TabId, ix: usize, shot: &crate::clipboard::Pasted) -> Element<'_, Msg> {
    row![
        shot.thumb.view(THUMB_SIDE, 1.0),
        column![
            l.text(shot.label()).color(color(l.ink_strong())),
            l.text("not masked")
                .size(l.meta())
                .color(color(theme::MODIFIED)),
        ]
        .spacing(2.0)
        .width(Length::Fill),
        kit::tip::with_tip(
            l,
            kit::button::icon_button(l, Ui::X, false, Msg::UnpasteOne(id, ix)),
            IMAGE_DROP.to_owned(),
            Position::Top,
        ),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .into()
}

pub(super) fn shots_label(shots: &[crate::clipboard::Pasted]) -> Option<String> {
    match shots {
        [] => None,
        [one] => Some(one.label()),
        many => Some(format!("{} PNG images", many.len())),
    }
}

fn elide_end(text: &str, room: f32, size: f32) -> String {
    if ui_width(text, size) <= room {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let fits = |n: usize| {
        let cut: String = chars[..n].iter().collect();
        ui_width(&format!("{}…", cut.trim_end()), size) <= room
    };
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let cut: String = chars[..lo].iter().collect();
    format!("{}…", cut.trim_end())
}

fn tab_chrome(l: Look) -> f32 {
    2.0 * theme::MAX_PAD + l.ui + l.chip() + 2.0 * 6.0 + 2.0
}

fn mouse_chip(l: Look, t: &Tab) -> f32 {
    match &t.kind {
        Kind::Shell(s) if s.wants_mouse() => l.chip() + 6.0,
        _ => 0.0,
    }
}

const MOUSE_ON: &str =
    "Clicks go to the app; Shift selects text. Press to keep the mouse for selection";
const MOUSE_OFF: &str = "The mouse selects text. Press to send clicks to the app";

fn mouse_toggle<'a>(l: Look, t: &Tab) -> Option<Element<'a, Msg>> {
    let Kind::Shell(s) = &t.kind else {
        return None;
    };
    s.wants_mouse().then(|| {
        let tip = if s.mouse_off { MOUSE_OFF } else { MOUSE_ON };
        kit::button::small_toggle(
            l,
            Ui::Mouse,
            tip.to_owned(),
            !s.mouse_off,
            Msg::MouseCapture(t.id),
        )
    })
}

fn title_floor(title: &str) -> String {
    let n = crate::tabs::TITLE_FLOOR;
    if title.chars().count() <= n + 1 {
        return title.to_owned();
    }
    let head: String = title.chars().take(n).collect();
    format!("{head}…")
}

fn tab_button<'a>(
    l: Look,
    t: &Tab,
    on: bool,
    face: kit::avatar::Face,
    (width, room): (f32, f32),
) -> Element<'a, Msg> {
    let lead: Element<'a, Msg> = match &t.kind {
        Kind::Shell(_) => crate::icons::view(l, crate::icons::Icon::Shell, l.ui, false),
        Kind::Agent(a) => kit::avatar::view(l, face, a.avatar_state()),
    };
    let title = l
        .text(elide_end(&t.title, room, l.ui))
        .color(color(if on { l.ink_strong() } else { l.ink_muted() }))
        .wrapping(Wrapping::None);
    let close = kit::button::icon_button_small(l, Ui::X, Some(Msg::Close(t.id)));
    let bg = if on {
        l.bg()
    } else {
        block::tone(l, Level::Bar)
    };
    let body = row![lead]
        .push(container(title).width(Length::Fill).clip(true))
        .push(mouse_toggle(l, t))
        .push(close)
        .spacing(6)
        .padding([0.0, theme::MAX_PAD])
        .height(Length::Fill)
        .align_y(Vertical::Center);
    let content = kit::line::accent_tab(l, on, color(bg), body).height(Length::Fill);
    button(content)
        .padding(0)
        .width(width)
        .height(crate::tabs::tab_height(l))
        .style(move |_, _| tab_style(l, bg))
        .on_press(Msg::Select(t.id))
        .into()
}

fn tab_style(l: Look, bg: u32) -> button::Style {
    button::Style {
        background: Some(color(bg).into()),
        border: Border {
            radius: iced::border::Radius {
                top_left: l.radius_row(),
                top_right: l.radius_row(),
                bottom_right: 0.0,
                bottom_left: 0.0,
            },
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub(super) const REVIEW: &str = "Review";

const META_SEP: &str = " · ";
const TITLE_CHARS: usize = 48;

fn word_of(s: &RunState) -> &'static str {
    state_word(Look::DEFAULT, s).0
}

pub(super) fn fit_meta(meta: &[String], room: f32, width: Measure<'_>) -> String {
    let mut shown = String::new();
    for label in meta {
        let next = if shown.is_empty() {
            label.clone()
        } else {
            format!("{shown}{META_SEP}{label}")
        };
        if width(&next) > room {
            break;
        }
        shown = next;
    }
    if shown.is_empty()
        && let Some(first) = meta.first()
    {
        return crate::layout::elide_to(first, room, width);
    }
    shown
}

fn header_word(a: &AgentTab) -> (kit::activity::Mark, String) {
    let (mark, word) = a.activity();
    match mark {
        kit::activity::Mark::Tool | kit::activity::Mark::Thinking => {
            (kit::activity::Mark::Tool, word_of(&a.state).to_owned())
        }
        _ => (mark, word),
    }
}

fn header<'a>(l: Look, (t, a): (&Tab, &AgentTab), face: Face) -> Element<'a, Msg> {
    let id = t.id;
    let meta = header_meta(&a.header, None);
    let title = elide_middle(&t.title, TITLE_CHARS);
    let (mark, word) = header_word(a);
    let state = a.avatar_state();
    let stoppable = matches!(a.state, RunState::Running | RunState::Starting);
    let review = a.origin.worktree.is_some();
    let fork = a.origin.resume_id.is_some();
    let audited = a.session.map(|s| s.0.to_string());
    let line = iced::widget::responsive(move |size| {
        let tool = if review {
            ui_width(REVIEW, l.ui) + 2.0 * kit::button::TEXT_PAD + GAP
        } else {
            0.0
        };
        let fixed = 2.0 * theme::MAX_PAD
            + kit::avatar::side(l)
            + ui_width(&title, l.ui)
            + mono_width(&word, l.meta())
            + l.ctrl()
            + tool
            + 4.0 * GAP;
        let room = (size.width - fixed - 1.0).max(0.0);
        let fitted = fit_meta(&meta, room, &|s: &str| mono_width(s, l.meta()));
        let name = l
            .text(title.clone())
            .font(iced::Font {
                weight: Weight::Semibold,
                ..theme::ui_font()
            })
            .color(color(l.ink_strong()))
            .wrapping(Wrapping::None);
        let mut r = row![
            kit::avatar::view(l, face, state),
            name,
            kit::activity::words(l, mark, word.clone()),
        ]
        .spacing(GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
        if !fitted.is_empty() {
            r = r.push(meta_label(l, fitted));
        }
        r = r.push(space().width(Length::Fill));
        if review {
            let face = kit::button::secondary(l, REVIEW, Some(Msg::Review(id)));
            let tip = REVIEW_TIP.to_owned();
            r = r.push(kit::tip::with_tip(l, face, tip, Position::Bottom));
        }
        if let Some(s) = audited.clone() {
            let face = kit::button::icon_button(l, Ui::ShieldCheck, false, Msg::OpenAudit(s));
            let tip = OPEN_AUDIT_TIP.to_owned();
            r = r.push(kit::tip::with_tip(l, face, tip, Position::Bottom));
        }
        if fork {
            let face = kit::button::icon_button(l, Ui::GitBranch, false, Msg::SecondOpinion(id));
            let tip = SECOND_OPINION_TIP.to_owned();
            r = r.push(kit::tip::with_tip(l, face, tip, Position::Bottom));
        }
        if stoppable {
            let stop = kit::button::icon_button(l, Ui::Stop, false, Msg::Stop(id));
            r = r.push(kit::tip::with_tip(
                l,
                stop,
                STOP_TIP.to_owned(),
                Position::Bottom,
            ));
        }
        r.into()
    });
    container(line)
        .height(l.header())
        .padding([0.0, theme::MAX_PAD])
        .clip(true)
        .into()
}

const TO_END_TIP: &str = "Scroll to the end";

fn to_end_button<'a>(l: Look, id: TabId) -> Element<'a, Msg> {
    let glyph = ui::bare(Ui::ArrowLineDown, ui::size(l));
    let side = ui::size(l) + 2.0 * kit::card::PAD;
    let press = kit::card::card_button(l, glyph, kit::card::Edge::Plain, side, Msg::ToEnd(id));
    let press = kit::tip::with_tip(
        l,
        container(press).width(side),
        TO_END_TIP.to_owned(),
        Position::Left,
    );
    container(press)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_right(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(
            iced::Padding::ZERO
                .right(kit::row::SCROLLBAR + theme::MAX_PAD / 2.0)
                .bottom(theme::MAX_PAD / 2.0),
        )
        .into()
}

pub(crate) fn columns(l: Look, width: f32) -> usize {
    let room = width - 2.0 * theme::MAX_PAD - kit::row::SCROLLBAR;
    transcript::draw::inner_cols(chars_in(room, l.mono))
}
