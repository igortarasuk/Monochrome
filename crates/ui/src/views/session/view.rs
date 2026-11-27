use std::time::Instant;

use iced::alignment::Vertical;
use iced::font::{Style as FontStyle, Weight};
use iced::keyboard::key::Named;
use iced::widget::text::Wrapping;
use iced::widget::text_editor::{Binding, KeyPress, Status};
use iced::widget::tooltip::Position;
use iced::widget::{button, column, container, row, space};
use iced::{Border, Element, Length};
use mono_core::layout::splits::Axis;

use super::agent::{Answer, EnvAsk};
use super::choice::{self, Knob};
use super::guard::{self, Guard};
use super::model::{AgentTab, ApprovalCard, Focus, Header, Kind, RunState, Tab, TabId, elapsed};
use super::select::select_all;
use super::slash;
use super::term_view::TermGrid;
use super::transcript::{self, CardRow, CardState, Laid, Row, Seg, Tone};
use super::{Msg, SessionView};
use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::kit::avatar::Face;
use crate::kit::block::{self, Level};
use crate::layout::chars_in;
use crate::tabs::elide_middle;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::{mono_width, ui_width};
use crate::views::repo::diff;
use crate::views::repo::diff_view;

const TAB_TITLE_PX: f32 = 160.0;
const COMPOSER_ROWS: f32 = 40.0 / 24.0;
const TX_TOP: f32 = 12.0;
const KNOB_MAX: usize = 24;
const KNOB_MARKED_MAX: usize = 16;
const GAP: f32 = 8.0;
pub(crate) static PLACEHOLDER: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Ask or build · Ctrl+Enter sends"));
pub(crate) const SEND_TIP: &str = "Send";
pub(crate) const CONTINUE_TIP: &str = "Send: continues this ended session";
pub(crate) const ENDED_TIP: &str =
    "This session ended without a usable conversation id and cannot be continued";
pub(crate) const COMPOSER_ID: &str = "session-composer";
pub(crate) const STOP_TIP: &str = "Stop";
pub(crate) const INTERRUPT_TIP: &str =
    "Interrupt: cancel the running step or command, keep the session (Esc)";
pub(crate) const SAVE_NOTE_TIP: &str = "Save to notes: the selection, else the last answer";
pub(crate) const REVIEW_TIP: &str = "Review and Sync";
pub(crate) const SECOND_OPINION_TIP: &str = "Second opinion: a fork of this conversation";
pub(crate) const OPEN_AUDIT_TIP: &str = "Open in audit: this session's calls and commands";
pub(crate) const ALLOW: &str = "Allow for this session";
pub(crate) const ALWAYS: &str = "Always on this branch";
pub(crate) const SKIP: &str = "Skip";
pub(crate) const APPROVAL_ID: &str = "session-approval";
pub(crate) const PERMIT_ALLOW: &str = "Allow";
pub(crate) const PERMIT_DENY: &str = "Deny";
pub(crate) const ASK_TIP: &str = "Answer the permission request first";
pub(crate) const FULL_INPUT: &str = "Full input in the transcript";
pub(crate) const IMAGE_TITLE: &str = "An image is sent as it is";
pub(crate) const IMAGE_WHY: &str =
    "Masking reads text. A token, a password or a name on this picture goes to the model whole.";
pub(crate) const IMAGE_SEND: &str = "Send the image";
pub(crate) const IMAGE_DROP: &str = "Remove the image";
const THUMB_SIDE: f32 = 48.0;

pub(crate) const GUARD_TITLE: &str = "This message looks like it holds a secret";
pub(crate) const GUARD_STORE: &str = "Store in vault and send as $COMPOSER_SECRET_n";
pub(crate) const GUARD_MASKED: &str = "Send masked";
pub(crate) const GUARD_CANCEL: &str = "Cancel";

pub(crate) fn tone(t: Tone) -> u32 {
    match t {
        Tone::Plain => theme::TEXT,
        Tone::Muted | Tone::Thinking | Tone::Answered => theme::TEXT_MUTED,
        Tone::Error | Tone::Bad => theme::ERROR,
        Tone::Good => theme::ADDED,
        Tone::User => theme::TEXT_STRONG,
        Tone::Ask => theme::WAITING,
        Tone::Warn => theme::WARNING,
    }
}

pub(crate) fn slanted(t: Tone) -> bool {
    t == Tone::Thinking
}

pub(crate) fn state_word(s: &RunState) -> (&'static str, u32) {
    match s {
        RunState::Starting => ("starting…", theme::IDLE),
        RunState::Running => ("working…", theme::WORKING),
        RunState::Done(true) => ("done", theme::DONE),
        RunState::Done(false) => ("ended", theme::IDLE),
        RunState::Stopped => ("stopped", theme::IDLE),
        RunState::Failed(_) => ("failed", theme::FAILED),
        RunState::Refused(_) => ("refused", theme::WARNING),
    }
}

pub(crate) fn header_meta(h: &Header, now: Option<Instant>) -> Vec<String> {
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

pub(crate) type Measure<'m> = &'m dyn Fn(&str) -> f32;

pub(crate) const MARK_GAP: f32 = 2.0;

pub(crate) fn knob_mark<'a, M: 'a>(l: Look, glyph: Ui, value: String) -> Element<'a, M> {
    row![
        ui::bare(glyph, ui::small(l)).color(color(theme::TEXT_MUTED)),
        l.text(value)
            .size(l.meta())
            .font(theme::mono_font())
            .color(color(theme::TEXT_MUTED))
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
        .color(color(theme::TEXT_MUTED))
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
pub(crate) const HIDE_DOCK: &str = "Hide the panel";

fn lead_tab<'a>(l: Look, lead: Lead) -> Element<'a, Msg> {
    let bg = if lead.on {
        l.bg()
    } else {
        block::tone(l, Level::Bar)
    };
    let title = l
        .text(PROBLEMS_TAB)
        .color(color(if lead.on {
            theme::TEXT_STRONG
        } else {
            theme::TEXT_MUTED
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
        let mut page = column![strip].spacing(block::GAP);
        if let Some(text) = &m.gate_notice {
            page = page.push(gate_notice(l, text));
        }
        if let Some(r) = self.refused.as_ref().filter(|r| m.tab(r.tab).is_some()) {
            page = page.push(refused_notice(l, r));
        }
        page.push(body).height(Length::Fill).into()
    }

    fn strip(&self, l: Look, lead: Option<Lead>, docked: bool) -> Element<'_, Msg> {
        let m = &self.model;
        let shell_on = !lead.is_some_and(|x| x.on);
        let shown: Vec<&Tab> = m.tabs.iter().filter(|t| self.shows(t)).collect();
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
            kit::button::with_tip(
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
        let mut col = column![];
        if let RunState::Failed(why) = &a.state {
            col = col.push(notice(l, why));
        }
        if let RunState::Refused(why) = &a.state {
            col = col.push(refusal(l, why));
        }
        if let Some(line) = &a.refused {
            col = col.push(lost_line(l, line));
        }
        let laid = &a.laid;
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
            .approval
            .front()
            .and_then(|c| a.questions.get(&c.request_id).map(|q| (c, q)));
        let card = match asked {
            Some((c, q)) => question_card(l, id, a, c, q),
            None => approval(l, id, a.approval.front()),
        };
        if let Some(card) = card {
            col = col.push(container(card).padding([0.0, theme::MAX_PAD]));
        }
        if let Some((seq, p)) = &a.waiting {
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

    fn guard_card(&self, l: Look, id: TabId) -> Option<Element<'_, Msg>> {
        let (text, found, storing) = match self.guards.get(id)? {
            Guard::Asking { text, found } => (text, found, false),
            Guard::Storing { text, found } => (text, found, true),
            Guard::Scanning(_) => return None,
        };
        let mut rules: Vec<&str> = Vec::new();
        for f in found {
            if !rules.contains(&f.rule.as_str()) {
                rules.push(f.rule.as_str());
            }
        }
        let preview = guard::preview(text, found);
        let vault = crate::wiring::current().gate.is_some() && !storing;
        let store = kit::button::primary(l, GUARD_STORE, vault.then_some(Msg::GuardStore(id)));
        let mut buttons = row![
            store,
            kit::button::secondary(l, GUARD_MASKED, (!storing).then_some(Msg::GuardMasked(id))),
            kit::button::ghost(l, GUARD_CANCEL, Some(Msg::GuardCancel(id))),
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        if storing {
            buttons = buttons.push(
                l.text("Storing…")
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED)),
            );
        }
        let mut body = column![
            l.text(GUARD_TITLE)
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::WordOrGlyph),
            l.text(format!("{} · {}", rules.join(", "), preview))
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
        ]
        .spacing(GAP);
        if let Some(why) = self.guards.failure(id) {
            body = body.push(
                l.text(why.to_owned())
                    .size(l.meta())
                    .color(color(theme::ERROR))
                    .wrapping(Wrapping::WordOrGlyph),
            );
        }
        let card = container(body.push(buttons))
            .padding(kit::card::PAD)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(color(l.raised()).into()),
                border: Border {
                    color: color(theme::WAITING),
                    width: 1.0,
                    radius: l.radius_popover().into(),
                },
                ..Default::default()
            });
        Some(card.into())
    }

    fn image_card(&self, l: Look, id: TabId) -> Option<Element<'_, Msg>> {
        if !self.asking_image(id) {
            return None;
        }
        let what = shots_label(self.shots_of(id))?;
        let body = column![
            l.text(IMAGE_TITLE)
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::WordOrGlyph),
            l.text(format!("{IMAGE_WHY} · {what}"))
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
            row![
                kit::button::primary(l, IMAGE_SEND, Some(Msg::ShotSend(id))),
                kit::button::ghost(l, IMAGE_DROP, Some(Msg::Unpaste(id))),
            ]
            .spacing(GAP)
            .align_y(Vertical::Center),
        ]
        .spacing(GAP);
        let card = container(body)
            .padding(kit::card::PAD)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(color(l.raised()).into()),
                border: Border {
                    color: color(theme::WAITING),
                    width: 1.0,
                    radius: l.radius_popover().into(),
                },
                ..Default::default()
            });
        Some(card.into())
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
        let Some(content) = self.composers.get(&id) else {
            return faint(l, "no message box for this session");
        };
        let list = self
            .slash
            .as_ref()
            .filter(|s| s.tab == id)
            .map(|s| s.view(l).map(move |act| Msg::Slash(id, act)));
        let suggesting = list.is_some();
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
            .key_binding(move |kp| composer_keys(id, suggesting, kp));
        if open {
            area = area.on_action(move |act| Msg::Composer(id, act));
        }
        let mut chips = row![].spacing(GAP).align_y(Vertical::Center);
        let project = self.launch.choice();
        for knob in Knob::ALL {
            let shown = choice::shown(knob, &a.choice, &a.reported, &project);
            let (max, mark) = if shown.own {
                (KNOB_MARKED_MAX, Some(choice::SESSION_MARK))
            } else {
                (KNOB_MAX, None)
            };
            let tone = if shown.muted() {
                theme::TEXT_MUTED
            } else {
                theme::TEXT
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
            chips = chips.push(kit::button::with_tip(l, chip, tip, Position::Top));
        }
        let send = kit::button::primary_icon(
            l,
            Ui::PaperPlaneRight,
            send_tip(a).to_owned(),
            open.then_some(Msg::Send(id)),
        );
        let save = kit::button::icon_button_maybe(l, Ui::Notepad, false, Some(Msg::SaveNote(id)));
        let save = kit::button::with_tip(l, save, SAVE_NOTE_TIP.to_owned(), Position::Top);
        let mut bottom = row![container(chips.wrap()).width(Length::Fill), save]
            .spacing(GAP)
            .align_y(Vertical::Center);
        if a.state == RunState::Running {
            let face = kit::button::icon_button(l, Ui::XCircle, false, Msg::Interrupt(id));
            let tip = INTERRUPT_TIP.to_owned();
            bottom = bottom.push(kit::button::with_tip(l, face, tip, Position::Top));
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
}

pub(crate) fn send_tip(a: &AgentTab) -> &'static str {
    let ended = matches!(
        a.state,
        RunState::Done(_) | RunState::Stopped | RunState::Failed(_) | RunState::Refused(_)
    );
    if a.asking() {
        ASK_TIP
    } else if a.resumable() {
        CONTINUE_TIP
    } else if ended && !a.sendable() {
        ENDED_TIP
    } else {
        SEND_TIP
    }
}

pub(crate) fn composer_keys(id: TabId, suggesting: bool, kp: KeyPress) -> Option<Binding<Msg>> {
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
    if v && kp.modifiers.command() && !kp.modifiers.shift() {
        return Some(Binding::Custom(Msg::Paste(id)));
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
            l.text(shot.label()).color(color(theme::TEXT_STRONG)),
            l.text("not masked")
                .size(l.meta())
                .color(color(theme::MODIFIED)),
        ]
        .spacing(2.0)
        .width(Length::Fill),
        kit::button::with_tip(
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

pub(crate) fn shots_label(shots: &[crate::clipboard::Pasted]) -> Option<String> {
    match shots {
        [] => None,
        [one] => Some(one.label()),
        many => Some(format!("{} PNG images", many.len())),
    }
}

pub(crate) fn elide_end(text: &str, room: f32, size: f32) -> String {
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

pub(crate) const MOUSE_ON: &str =
    "Clicks go to the app; Shift selects text. Press to keep the mouse for selection";
pub(crate) const MOUSE_OFF: &str = "The mouse selects text. Press to send clicks to the app";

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
        .color(color(if on {
            theme::TEXT_STRONG
        } else {
            theme::TEXT_MUTED
        }))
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

pub(crate) const REVIEW: &str = "Review";

pub(crate) const META_SEP: &str = " · ";
const TITLE_CHARS: usize = 48;

fn word_of(s: &RunState) -> &'static str {
    state_word(s).0
}

pub(crate) fn fit_meta(meta: &[String], room: f32, width: Measure<'_>) -> String {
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

pub(crate) fn header_word(a: &AgentTab) -> (kit::activity::Mark, String) {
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
    let review = a.worktree.is_some();
    let fork = a.resume_id.is_some();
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
            .color(color(theme::TEXT_STRONG))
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
            r = r.push(kit::button::with_tip(l, face, tip, Position::Bottom));
        }
        if let Some(s) = audited.clone() {
            let face = kit::button::icon_button(l, Ui::ShieldCheck, false, Msg::OpenAudit(s));
            let tip = OPEN_AUDIT_TIP.to_owned();
            r = r.push(kit::button::with_tip(l, face, tip, Position::Bottom));
        }
        if fork {
            let face = kit::button::icon_button(l, Ui::GitBranch, false, Msg::SecondOpinion(id));
            let tip = SECOND_OPINION_TIP.to_owned();
            r = r.push(kit::button::with_tip(l, face, tip, Position::Bottom));
        }
        if stoppable {
            let stop = kit::button::icon_button(l, Ui::Stop, false, Msg::Stop(id));
            r = r.push(kit::button::with_tip(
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

fn notice<'a>(l: Look, why: &str) -> Element<'a, Msg> {
    row![
        ui::bare(Ui::Warning, l.icon_sm()).color(color(theme::ERROR)),
        l.text(why.to_owned())
            .size(l.meta())
            .color(color(theme::ERROR))
            .wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

fn refusal<'a>(l: Look, why: &str) -> Element<'a, Msg> {
    row![
        ui::bare(Ui::Warning, l.icon_sm()).color(color(theme::WARNING)),
        l.text(format!("{why} · fix it in {REFUSED_FIX}"))
            .size(l.meta())
            .color(color(theme::WARNING))
            .wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

pub(crate) const REFUSED_FIX: &str = "Settings → Agents";
pub(crate) const LOST_MARK: &str = "✗";

fn lost_line<'a>(l: Look, line: &str) -> Element<'a, Msg> {
    let text = l
        .text(format!("{LOST_MARK} {line}"))
        .font(theme::mono_font())
        .size(transcript::prose::work_size(l))
        .color(color(theme::FAILED))
        .wrapping(Wrapping::WordOrGlyph);
    container(text)
        .padding(iced::Padding {
            top: TX_TOP * transcript::scale(l),
            right: theme::MAX_PAD,
            bottom: 0.0,
            left: theme::MAX_PAD,
        })
        .into()
}

fn ask_tone(card: &ApprovalCard) -> u32 {
    if card.question {
        theme::QUESTION
    } else {
        theme::WAITING
    }
}

pub(crate) fn approval<'a>(
    l: Look,
    id: TabId,
    card: Option<&ApprovalCard>,
) -> Option<Element<'a, Msg>> {
    let card = card?;
    let edge = ask_tone(card);
    let press = |allowed: bool| Some(Msg::Permit(id, card.run, card.request_id.clone(), allowed));
    let mut body = column![
        l.text(card.title())
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph),
        input_block(l, &card.input),
    ]
    .spacing(GAP);
    if card.cut {
        body = body.push(
            l.text(FULL_INPUT)
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
        );
    }
    if !card.description.trim().is_empty() {
        body = body.push(
            l.text(card.description.clone())
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
        );
    }
    for d in &card.details {
        body = body.push(
            l.text(d.text.clone())
                .size(l.meta())
                .color(color(d.tone.colour()))
                .wrapping(Wrapping::WordOrGlyph),
        );
    }
    let buttons = row![
        kit::button::primary(l, PERMIT_ALLOW, press(true)),
        kit::button::secondary(l, PERMIT_DENY, press(false)),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .wrap();
    Some(
        container(body.push(buttons))
            .id(APPROVAL_ID)
            .padding(kit::card::PAD)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(color(l.raised()).into()),
                border: Border {
                    color: color(edge),
                    width: 1.0,
                    radius: l.radius_popover().into(),
                },
                ..Default::default()
            })
            .into(),
    )
}

pub(crate) const NOTICE_CLOSE: &str = "Dismiss";

fn gate_notice<'a>(l: Look, text: &str) -> Element<'a, Msg> {
    let close = kit::button::with_tip(
        l,
        kit::button::icon_button_small(l, Ui::X, Some(Msg::GateNoticeClose)),
        NOTICE_CLOSE.to_owned(),
        Position::Bottom,
    );
    row![
        l.text(text.to_owned())
            .size(l.meta())
            .color(color(theme::ERROR))
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill),
        close,
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

fn refused_notice<'a>(l: Look, r: &super::Refused) -> Element<'a, Msg> {
    use super::RefusedAct as A;
    let act = |label: &str, a: A| {
        let kind = kit::button::Kind::Secondary;
        kit::button::text_button(l, kind, label, Some(Msg::Refused(a)))
    };
    let close = kit::button::icon_button_small(l, Ui::X, Some(Msg::Refused(A::Dismiss)));
    row![
        l.text(refused_words(r.lines))
            .size(l.meta())
            .color(color(theme::MODIFIED))
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill),
        act(PASTE_FIRST, A::FirstLine),
        act(PASTE_RUN, A::Run),
        act(PASTE_COPY, A::Copy),
        close,
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

pub(crate) const PASTE_FIRST: &str = "Paste first line";
pub(crate) const PASTE_RUN: &str = "Paste and run";
pub(crate) const PASTE_COPY: &str = "Copy";

pub(crate) fn refused_words(lines: usize) -> String {
    format!("This shell does not take a safe paste: {lines} lines would run.")
}

pub(crate) const TO_END_TIP: &str = "Scroll to the end";

fn to_end_button<'a>(l: Look, id: TabId) -> Element<'a, Msg> {
    let glyph = ui::bare(Ui::ArrowLineDown, ui::size(l));
    let side = ui::size(l) + 2.0 * kit::card::PAD;
    let press = kit::card::card_button(l, glyph, kit::card::Edge::Plain, side, Msg::ToEnd(id));
    let press = kit::button::with_tip(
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

const CARD_ROWS: f32 = 5.0;

fn input_block<'a>(l: Look, input: &str) -> Element<'a, Msg> {
    let text = l
        .text(input.to_owned())
        .font(theme::mono_font())
        .size(l.mono)
        .color(color(theme::TEXT))
        .wrapping(Wrapping::WordOrGlyph);
    let scroll = crate::kit::scroll::thin(container(text).padding(l.mono / 4.0))
        .height(Length::Shrink)
        .width(Length::Fill);
    container(scroll)
        .max_height(l.row_h() * CARD_ROWS)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.bg()).into()),
            ..Default::default()
        })
        .into()
}

pub(crate) fn env_lines(ask: &EnvAsk) -> (String, String) {
    let place = match &ask.branch {
        Some(b) => format!("on {b}"),
        None => "on a detached checkout".to_owned(),
    };
    let title = format!("Session variables not allowed {place}");
    let vars = ask
        .vars
        .iter()
        .map(|v| {
            let kind = match v.kind {
                mono_core::settings::EnvKind::Masked => "masked",
                mono_core::settings::EnvKind::Public => "public",
            };
            format!("{} ({kind}, {})", v.name, v.branches.describe())
        })
        .collect::<Vec<_>>()
        .join(" · ");
    (title, vars)
}

fn env_card<'a>(l: Look, id: TabId, seq: u64, ask: &EnvAsk) -> Element<'a, Msg> {
    let (title, vars) = env_lines(ask);
    let answer = |a: Answer| Some(Msg::EnvAnswer(id, seq, a));
    let mut buttons = row![kit::button::secondary(l, ALLOW, answer(Answer::Allow))]
        .spacing(GAP)
        .align_y(Vertical::Center);
    if ask.branch.is_some() {
        buttons = buttons.push(kit::button::secondary(l, ALWAYS, answer(Answer::Always)));
    }
    buttons = buttons.push(kit::button::secondary(l, SKIP, answer(Answer::Skip)));
    let body = column![
        l.text(title)
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph),
        l.text(vars)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::WordOrGlyph),
        buttons,
    ]
    .spacing(GAP);
    container(body)
        .padding(kit::card::PAD)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.raised()).into()),
            border: Border {
                color: color(theme::WAITING),
                width: 1.0,
                radius: l.radius_popover().into(),
            },
            ..Default::default()
        })
        .into()
}

fn row_view<'a>(
    l: Look,
    id: TabId,
    laid: &'a Laid,
    ix: usize,
    (project, initials): (Face, Option<&'a str>),
) -> Element<'a, Msg> {
    let body = threaded(l, id, laid, ix);
    transcript::draw::row_in(l, laid, ix, body, |side| face(l, side, project, initials))
}

fn question_card<'a>(
    l: Look,
    id: TabId,
    a: &'a AgentTab,
    c: &ApprovalCard,
    asked: &'a super::model::QuestionAsk,
) -> Option<Element<'a, Msg>> {
    let at = asked.given.len();
    let q = asked.questions.get(at)?;
    let (run, rq) = (c.run, c.request_id.clone());
    let answer_with = {
        let rq = rq.clone();
        move |answer: String| Msg::Answer(id, run, rq.clone(), answer)
    };
    let send = transcript::draw::answer_of(&a.picks, &a.typed).map(&answer_with);
    let on = transcript::draw::Answers {
        pick: Box::new(answer_with),
        toggle: Box::new(move |label| Msg::Pick(id, label)),
        text: Box::new(move |t| Msg::Typed(id, t)),
        send,
        deny: Msg::Permit(id, run, rq, false),
    };
    let edge = ask_tone(c);
    Some(transcript::draw::question(
        l,
        q,
        (at + 1, asked.questions.len()),
        (&a.picks, &a.typed),
        on,
        edge,
    ))
}

pub(crate) fn initials_box<'a, M: 'a>(l: Look, initials: &str) -> Element<'a, M> {
    let side = (l.icon() * 20.0 / 16.0).round();
    let (fill, rim) = (l.selected(), l.border_strong());
    container(
        l.text(initials.to_owned())
            .size((10.0 * l.ui / 13.0).round())
            .font(iced::Font {
                weight: Weight::Semibold,
                ..theme::ui_font()
            })
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::None),
    )
    .width(side)
    .height(side)
    .center_x(side)
    .center_y(side)
    .style(move |_| container::Style {
        background: Some(color(fill).into()),
        border: Border {
            color: color(rim),
            width: 1.0,
            radius: l.radius_row().into(),
        },
        ..container::Style::default()
    })
    .into()
}

fn face<'a>(
    l: Look,
    side: transcript::Side,
    project: Face,
    initials: Option<&str>,
) -> Element<'a, Msg> {
    match side {
        transcript::Side::Model => kit::avatar::view(l, project, kit::avatar::State::Idle),
        transcript::Side::Mine => match initials {
            Some(i) => initials_box(l, i),
            None => ui::bare(Ui::UserCircle, l.icon_sm())
                .color(color(theme::IDLE))
                .into(),
        },
        transcript::Side::Note(_) => space().into(),
    }
}

fn threaded(l: Look, id: TabId, laid: &Laid, ix: usize) -> Element<'_, Msg> {
    let body = row_body(l, id, laid, ix);
    let depth = laid.depth_of(ix);
    if depth == 0 {
        return body;
    }
    let slot = super::select::span(l, transcript::NEST_COLS);
    let under_glyph = super::select::span(l, transcript::SLOT_COLS) / 2.0;
    let mut r = row![].height(Length::Fill);
    for _ in 0..depth {
        r = r.push(
            container(kit::line::vline(l))
                .width(slot)
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(under_glyph)),
        );
    }
    r.push(body).into()
}

fn command_acts<'a>(l: Look, id: TabId, entry: usize) -> Element<'a, Msg> {
    let act = |label: &str, tip: &str, msg: Msg| {
        kit::button::with_tip(
            l,
            kit::button::mini(l, kit::button::Kind::Secondary, label, Some(msg)),
            tip.to_owned(),
            iced::widget::tooltip::Position::Top,
        )
    };
    row![
        act(
            "Check",
            super::model::CHECK_TIP,
            Msg::CheckCommand(id, entry)
        ),
        act("Stop", super::model::STOP_TIP, Msg::StopCommand(id, entry)),
        space().width(6),
    ]
    .spacing(4)
    .align_y(Vertical::Center)
    .into()
}

fn card_view<'a>(l: Look, id: TabId, c: &CardRow) -> Element<'a, Msg> {
    let cw = super::term_view::cell(l).0;
    let slot = super::select::span(l, transcript::SLOT_COLS);
    let mono = |s: &str, tone: u32| {
        l.text(s.to_owned())
            .font(theme::mono_font())
            .size(l.mono)
            .color(color(tone))
            .wrapping(Wrapping::None)
    };
    let raised = l.raised();
    let chip = |s: &str| {
        container(mono(s, theme::TEXT_MUTED)).style(move |_| container::Style {
            background: Some(color(raised).into()),
            ..Default::default()
        })
    };
    let glyph = |g: Ui, tone: u32| {
        container(ui::bare(g, l.icon_sm()).color(color(tone)))
            .width(slot)
            .align_x(iced::alignment::Horizontal::Center)
    };
    let mut r = row![
        glyph(c.icon, theme::TEXT_MUTED),
        mono(&c.title, theme::TEXT_STRONG)
    ]
    .spacing(cw)
    .height(Length::Fill)
    .align_y(Vertical::Center);
    if let Some(m) = &c.model {
        r = r.push(chip(m));
    }
    if let Some(s) = &c.steps {
        r = r.push(mono(s, theme::TEXT_MUTED));
    }
    if let Some(f) = &c.failed {
        r = r.push(mono(f, theme::REMOVED));
    }
    let state = match c.state {
        CardState::Running => theme::WORKING,
        CardState::Done => theme::IDLE,
        CardState::Failed => theme::FAILED,
    };
    r = r.push(mono(c.state.word(), state));
    if let Some(b) = &c.background {
        r = r.push(chip(b));
    }
    let chevron = if c.open {
        Ui::CaretDown
    } else {
        Ui::CaretRight
    };
    let r = r
        .push(space().width(Length::Fill))
        .push(c.acts.then(|| command_acts(l, id, c.entry)))
        .push(glyph(chevron, theme::TEXT_FAINT));
    button(container(r).width(Length::Fill).clip(true))
        .padding(0)
        .width(Length::Fill)
        .style(button::text)
        .on_press(Msg::Toggle(id, c.entry))
        .into()
}

fn row_body<'a>(l: Look, id: TabId, laid: &'a Laid, ix: usize) -> Element<'a, Msg> {
    let lead = super::select::lead(l, laid, ix);
    let small = laid.rows.get(ix).is_some_and(transcript::small);
    let size = if small {
        transcript::prose::work_size(l)
    } else {
        l.mono
    };
    let piece = move |text: String, t: Tone| {
        l.text(text)
            .font(slant(theme::mono_font(), slanted(t)))
            .size(size)
            .color(color(tone(t)))
            .wrapping(Wrapping::None)
    };
    let line = move |text: String, t: Tone| -> Element<'a, Msg> {
        container(piece(text, t))
            .padding(iced::Padding::ZERO.left(lead))
            .height(Length::Fill)
            .width(Length::Fill)
            .align_y(Vertical::Center)
            .clip(true)
            .into()
    };
    let press = move |body: Element<'a, Msg>, msg: Msg| -> Element<'a, Msg> {
        button(body)
            .padding(0)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |th, st| work_button(l, th, st))
            .on_press(msg)
            .into()
    };
    let fold = move |label: &str, open: bool, t: Tone, msg: Msg| -> Element<'a, Msg> {
        let mark = if open { "▾" } else { "▸" };
        if t == Tone::Answered {
            let head = piece(format!("{mark} "), Tone::Muted).color(color(theme::QUESTION));
            let body = row![head, piece(label.to_owned(), t)]
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(lead))
                .align_y(Vertical::Center);
            return press(body.into(), msg);
        }
        press(line(format!("{mark} {label}"), t), msg)
    };
    let rich = move |open: bool, bits: Vec<(String, u32, bool)>, msg: Msg| -> Element<'a, Msg> {
        let mark = if open { "▾ " } else { "▸ " };
        let mut r = row![piece(mark.to_owned(), Tone::Muted)]
            .height(Length::Fill)
            .padding(iced::Padding::ZERO.left(lead))
            .align_y(Vertical::Center);
        for (text, ink, masked) in bits {
            let t = piece(text, Tone::Muted).color(color(ink));
            r = r.push(if masked { mask_chip(l, t) } else { t.into() });
        }
        press(container(r).width(Length::Fill).clip(true).into(), msg)
    };
    let Some(r) = laid.rows.get(ix) else {
        return space().into();
    };
    match r {
        Row::Gap => space().height(Length::Fill).into(),
        Row::Tool {
            entry,
            name,
            summary,
            took,
            started,
            mark,
            open,
        } => {
            let running = *mark == "…";
            let bash = running && name == transcript::BASH_TOOL;
            let fold = if *open { "▾ " } else { "▸ " };
            let ink = match *mark {
                "✓" => theme::DONE,
                "✗" => theme::FAILED,
                _ => theme::WORKING,
            };
            let head = piece(fold.to_owned(), Tone::Muted);
            let name = piece(name.clone(), Tone::Plain);
            let said: Element<'a, Msg> = if running {
                kit::activity::shimmer(l, format!("  {summary}"), theme::TEXT_MUTED)
            } else {
                piece(format!("  {summary}"), Tone::Muted).into()
            };
            let rest = container(said).width(Length::Fill).clip(true);
            let took: Element<'a, Msg> = match started {
                Some(since) => transcript::draw::elapsed(l, *since),
                None => piece(format!("{took} "), Tone::Muted)
                    .color(color(theme::TEXT_FAINT))
                    .into(),
            };
            let mark = piece((*mark).to_owned(), Tone::Muted).color(color(ink));
            let acts: Option<Element<'a, Msg>> = bash.then(|| command_acts(l, id, *entry));
            let body = row![head, name, rest]
                .push(acts)
                .push(took)
                .push(mark)
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(lead).right(lead))
                .align_y(Vertical::Center);
            if !running {
                return press(body.into(), Msg::Toggle(id, *entry));
            }
            let tint = theme::mix(l.bg(), theme::ACCENT, RUN_TINT);
            let radius = l.radius_row();
            let edge = container(space())
                .width(kit::line::ACCENT_LINE)
                .height(Length::Fill)
                .style(|_| container::Style::default().background(color(theme::ACCENT)));
            let lit = container(row![edge, body])
                .height(Length::Fill)
                .clip(true)
                .style(move |_| container::Style {
                    background: Some(tint.into()),
                    border: Border {
                        radius: radius.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                });
            press(lit.into(), Msg::Toggle(id, *entry))
        }
        Row::Line { text, tone: t, .. } => match transcript::body_edges(laid, ix) {
            Some(edges) => {
                let frame_x = lead - super::select::body_inset(l);
                body_frame(l, piece(text.clone(), *t), frame_x, edges)
            }
            None => line(text.clone(), *t),
        },
        Row::Md {
            segs,
            tone: t,
            code,
            ..
        } => match laid.blocks.binary_search_by_key(&ix, |b| b.0) {
            Ok(b) => send_row(l, md_row_in(l, segs, *t, *code), &laid.blocks[b].1),
            Err(_) => md_row_in(l, segs, *t, *code),
        },
        Row::Fold {
            entry,
            label,
            open,
            tone: t,
        } => fold(label, *open, *t, Msg::Toggle(id, *entry)),
        Row::Run {
            first,
            label,
            open,
            tone: t,
        } => {
            let lead = "→ API · ";
            let (api, rest) = match label.strip_prefix(lead) {
                Some(r) => (true, r),
                None => (false, label.as_str()),
            };
            let split = rest
                .rsplit_once(" · ")
                .filter(|(_, m)| m.ends_with(" masked"));
            if !api && split.is_none() {
                return fold(label, *open, *t, Msg::ToggleRun(id, *first));
            }
            let mut bits = Vec::new();
            if api {
                bits.push(("→ API ".to_owned(), theme::TEXT_FAINT, false));
            }
            match split {
                Some((head, masked)) => {
                    bits.push((format!("{head} · "), tone(*t), false));
                    bits.push((masked.to_owned(), theme::WAITING, true));
                }
                None => bits.push((rest.to_owned(), tone(*t), false)),
            }
            rich(*open, bits, Msg::ToggleRun(id, *first))
        }
        Row::Diff(d) => diff_row(l, laid, d),
        Row::Card(c) => card_view(l, id, c),
        Row::Pass {
            entry,
            label,
            open,
            undone,
        } => {
            let mut bits = crate::views::memory::pass::head_bits(label).into_iter();
            let mark = if *open { "▾ " } else { "▸ " };
            let mut r = row![piece(mark.to_owned(), Tone::Muted)]
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(lead))
                .align_y(Vertical::Center);
            if let Some((t, ink)) = bits.next() {
                r = r.push(piece(t, Tone::Muted).color(color(ink)));
            }
            r = r.push(space().width(Length::Fill));
            for (t, ink) in bits {
                r = r.push(piece(t, Tone::Muted).color(color(ink)));
            }
            let head = press(r.into(), Msg::Toggle(id, *entry));
            if *undone {
                return head;
            }
            let undo = kit::button::ghost(
                l,
                crate::views::memory::pass::UNDO,
                Some(Msg::UndoPass(id, *entry)),
            );
            row![container(head).width(Length::Fill).clip(true), undo]
                .height(Length::Fill)
                .align_y(Vertical::Center)
                .into()
        }
    }
}

fn body_frame(
    l: Look,
    text: iced::widget::Text<'_>,
    left: f32,
    (first, last): (bool, bool),
) -> Element<'_, Msg> {
    let k = transcript::scale(l);
    let rim = transcript::draw::RIM;
    let pad = f32::from(transcript::BODY_EDGE_PX) * k - rim;
    let on = |yes: bool| if yes { 1.0 } else { 0.0 };
    let r = l.radius_row();
    let (top, bottom) = (on(first), on(last));
    let radius = move |r: f32| iced::border::Radius {
        top_left: r * top,
        top_right: r * top,
        bottom_right: r * bottom,
        bottom_left: r * bottom,
    };
    let (fill, edge) = (color(l.surface()), color(l.border()));
    let inner = container(text)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Vertical::Center)
        .padding(iced::Padding {
            top: pad * on(first),
            bottom: pad * on(last),
            left: f32::from(transcript::BODY_PAD_PX) * k,
            right: 0.0,
        })
        .clip(true)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: Border {
                radius: radius((r - rim).max(0.0)),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let outer = container(inner)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding {
            top: rim * on(first),
            right: rim,
            bottom: rim * on(last),
            left: rim,
        })
        .style(move |_| container::Style {
            background: Some(edge.into()),
            border: Border {
                radius: radius(r),
                ..Border::default()
            },
            ..container::Style::default()
        });
    container(outer)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding::ZERO.left(left))
        .into()
}

const KIND_TINT: f32 = 0.10;
const RUN_TINT: f32 = 0.10;

fn pill_chip<'a, M: 'a>(
    l: Look,
    body: iced::widget::Text<'a>,
    pill: transcript::Pill,
) -> Element<'a, M> {
    let (fill, rim) = match pill {
        transcript::Pill::Kind(tone) => (theme::mix(l.raised(), tone, KIND_TINT), None),
        transcript::Pill::File => (color(l.surface()), Some(color(l.border()))),
    };
    container(body)
        .padding([0.0, transcript::prose::chip_pad(l)])
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: Border {
                color: rim.unwrap_or(iced::Color::TRANSPARENT),
                width: if rim.is_some() { 1.0 } else { 0.0 },
                radius: l.radius_row().into(),
            },
            ..Default::default()
        })
        .into()
}

const MASK_TINT: f32 = 0.16;
const MASK_RING: f32 = 0.35;

pub(crate) fn mask_chip<'a, M: 'a>(l: Look, body: iced::widget::Text<'a>) -> Element<'a, M> {
    container(body)
        .padding([0.0, transcript::prose::chip_pad(l)])
        .style(move |_| container::Style {
            background: Some(theme::mix(l.bg(), theme::WAITING, MASK_TINT).into()),
            border: Border {
                color: theme::mix(l.bg(), theme::WAITING, MASK_RING),
                width: 1.0,
                radius: l.radius_row().into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn work_button(l: Look, th: &iced::Theme, st: button::Status) -> button::Style {
    let base = button::text(th, st);
    match st {
        button::Status::Hovered => button::Style {
            background: Some(color(l.raised()).into()),
            border: Border {
                radius: l.radius_row().into(),
                ..Border::default()
            },
            ..base
        },
        _ => base,
    }
}

pub(crate) const TERMINAL_TIP: &str = "Send to Terminal";

fn send_row<'a>(l: Look, body: Element<'a, Msg>, text: &str) -> Element<'a, Msg> {
    let send = kit::button::icon_button_small(l, Ui::Terminal, Some(Msg::SendText(text.into())));
    let send = kit::button::with_tip(l, send, TERMINAL_TIP.to_owned(), Position::Left);
    let send = container(send).padding(iced::Padding::ZERO.right(kit::row::SCROLLBAR));
    row![body, send]
        .height(Length::Fill)
        .align_y(Vertical::Center)
        .into()
}

fn md_piece<'a, M: 'a>(
    l: Look,
    s: &'a Seg,
    base: u32,
    (italic, prose): (bool, bool),
    small: bool,
) -> Element<'a, M> {
    let sans = prose && !s.code && !s.mono && s.pill.is_none();
    let face = if sans {
        theme::ui_font()
    } else {
        theme::mono_font()
    };
    let font = iced::Font {
        weight: if s.bold {
            Weight::Semibold
        } else {
            Weight::Normal
        },
        ..slant(face, s.italic || italic)
    };
    let ink = if s.strike {
        theme::TEXT_FAINT
    } else {
        s.color.unwrap_or(base)
    };
    let size = match (sans, s.code || s.pill.is_some() || small) {
        (true, _) => l.ui,
        (false, true) => transcript::prose::work_size(l),
        (false, false) => l.mono,
    };
    let t = l
        .text(s.text.as_str())
        .font(font)
        .size(size)
        .color(color(if s.code { theme::TEXT_STRONG } else { ink }))
        .wrapping(Wrapping::None);
    if let Some(pill) = s.pill {
        return pill_chip(l, t, pill);
    }
    if !s.code {
        return t.into();
    }
    let chip = l.selected();
    let radius = l.radius_row();
    container(t)
        .padding([0.0, transcript::prose::chip_pad(l)])
        .style(move |_| container::Style {
            background: Some(color(chip).into()),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..Default::default()
        })
        .into()
}

pub(crate) fn md_row<'a, M: 'a>(l: Look, segs: &'a [Seg], base: u32, code: bool) -> Element<'a, M> {
    md_row_slanted(l, segs, base, code, (false, false))
}

fn md_row_in<'a, M: 'a>(l: Look, segs: &'a [Seg], t: Tone, code: bool) -> Element<'a, M> {
    let prose = !code && !segs.iter().any(|s| s.mono);
    md_row_slanted(l, segs, tone(t), code, (slanted(t), prose))
}

fn slant(font: iced::Font, italic: bool) -> iced::Font {
    iced::Font {
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..font
    }
}

fn md_row_slanted<'a, M: 'a>(
    l: Look,
    segs: &'a [Seg],
    base: u32,
    code: bool,
    style: (bool, bool),
) -> Element<'a, M> {
    let raised = l.raised();
    let small = segs.iter().any(|s| s.pill.is_some());
    let piece = move |s| md_piece(l, s, base, style, small);
    container(row(segs.iter().map(piece)).align_y(Vertical::Center))
        .height(Length::Fill)
        .align_y(Vertical::Center)
        .width(Length::Fill)
        .clip(true)
        .style(move |_| container::Style {
            background: code.then(|| color(raised).into()),
            ..Default::default()
        })
        .into()
}

fn diff_row<'a>(l: Look, laid: &'a Laid, d: &diff::Row) -> Element<'a, Msg> {
    match d {
        diff::Row::FileHeader {
            file,
            added,
            removed,
        } => {
            let path = laid.diff_paths.get(*file).cloned().unwrap_or_default();
            row![
                l.text(path)
                    .color(color(theme::TEXT_STRONG))
                    .wrapping(Wrapping::None),
                l.text(format!("+{added}")).color(color(theme::ADDED)),
                l.text(format!("−{removed}")).color(color(theme::REMOVED)),
            ]
            .spacing(6)
            .height(Length::Fill)
            .align_y(iced::alignment::Vertical::Center)
            .clip(true)
            .into()
        }
        diff::Row::Line {
            kind,
            old,
            new,
            line,
        } => {
            let text = laid.diff_lines.get(*line).cloned().unwrap_or_default();
            let code = l
                .text(text)
                .font(theme::mono_font())
                .size(l.mono)
                .color(color(theme::TEXT))
                .wrapping(Wrapping::None);
            let bg = diff_view::line_bg(*kind);
            container(
                row![
                    diff_view::bar(l, diff_view::bar_tone(*kind, false)),
                    diff_view::number(l, *old, diff_view::number_tone(*kind)),
                    diff_view::number(l, *new, diff_view::number_tone(*kind)),
                    container(code).clip(true).width(Length::Fill),
                ]
                .align_y(iced::alignment::Vertical::Center),
            )
            .height(Length::Fill)
            .width(Length::Fill)
            .clip(true)
            .style(move |_| container::Style {
                background: bg.map(Into::into),
                ..Default::default()
            })
            .into()
        }
        diff::Row::Rule => diff_view::rule(l),
        _ => space().height(Length::Fill).into(),
    }
}

fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    container(
        l.text(s.to_owned())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::WordOrGlyph),
    )
    .padding(theme::MAX_PAD)
    .into()
}

pub(crate) fn columns(l: Look, width: f32) -> usize {
    let room = width - 2.0 * theme::MAX_PAD - kit::row::SCROLLBAR;
    transcript::draw::inner_cols(chars_in(room, l.mono))
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn each_run_state_reads_its_status_token() {
        let words = [
            (RunState::Starting, ("starting…", theme::IDLE)),
            (RunState::Running, ("working…", theme::WORKING)),
            (RunState::Done(true), ("done", theme::DONE)),
            (RunState::Done(false), ("ended", theme::IDLE)),
            (RunState::Stopped, ("stopped", theme::IDLE)),
            (RunState::Failed("x".into()), ("failed", theme::FAILED)),
        ];
        for (s, want) in words {
            assert_eq!(state_word(&s), want, "{s:?}");
        }
        assert_ne!(
            state_word(&RunState::Stopped).1,
            theme::WAITING,
            "stopped never reads as waiting"
        );
    }

    #[test]
    fn thinking_is_grey_italic_and_a_question_waits() {
        assert_eq!(tone(Tone::Thinking), theme::TEXT_MUTED);
        assert_eq!(tone(Tone::Ask), theme::WAITING);
        let all = [
            Tone::Plain,
            Tone::Muted,
            Tone::Thinking,
            Tone::Error,
            Tone::Good,
            Tone::Bad,
            Tone::User,
            Tone::Ask,
            Tone::Answered,
        ];
        assert_eq!(
            tone(Tone::Answered),
            theme::TEXT_MUTED,
            "an answered question is grey"
        );
        let slant_of: Vec<Tone> = all.into_iter().filter(|t| slanted(*t)).collect();
        assert_eq!(slant_of, [Tone::Thinking]);
    }

    #[test]
    fn slant_sets_only_the_style() {
        let f = theme::mono_font();
        assert_eq!(slant(f, true).style, FontStyle::Italic);
        assert_eq!(
            slant(f, false),
            iced::Font {
                style: FontStyle::Normal,
                ..f
            }
        );
        assert_eq!(slant(f, true).family, f.family);
    }

    #[test]
    fn a_session_tab_has_its_background_and_no_outline() {
        let l = Look::DEFAULT;
        let s = tab_style(l, theme::BG);
        assert_eq!(s.background, Some(color(theme::BG).into()));
        assert!(s.border.width.abs() < f32::EPSILON, "no accent outline");
        assert_eq!(
            (s.border.radius.top_left, s.border.radius.bottom_left),
            (l.radius_row(), 0.0),
            "rounded on top only (T1)"
        );
    }

    #[test]
    fn a_thinking_markdown_row_draws_its_text() {
        let segs = vec![Seg {
            text: "pondering".into(),
            ..Seg::default()
        }];
        let el: Element<'_, ()> = md_row_in(Look::DEFAULT, &segs, Tone::Thinking, false);
        let mut ui = crate::testing::simulator(el);
        assert!(ui.find("pondering").is_ok());
    }

    #[test]
    fn the_header_meta_is_the_session_only_in_one_mono_line() {
        let h = Header {
            workstream: Some("main".into()),
            cost: Some(0.11),
            context: Some(35_100),
            window: Some(1_000_000),
            ..Header::default()
        };
        let meta = header_meta(&h, None);
        assert_eq!(meta, ["on main", "$0.1100"]);
        assert!(
            !meta.iter().any(|m| m.contains("ctx")),
            "context lives in the status bar"
        );
        let l = Look::DEFAULT;
        let el: Element<'_, ()> = meta_label(l, meta.join(META_SEP));
        assert!(
            crate::testing::simulator(el)
                .find("on main · $0.1100")
                .is_ok()
        );
    }

    #[test]
    fn a_question_card_is_outlined_in_question_a_permission_in_waiting() {
        use mono_agents::harness::SessionEvent;
        let capture = include_str!("../../../../../tests/fixtures/claude/ask-user-question.jsonl");
        let Some(SessionEvent::PermissionAsked(ask)) = capture
            .lines()
            .filter_map(mono_agents::harness::claude::parse_line)
            .find(|e| matches!(e, SessionEvent::PermissionAsked(_)))
        else {
            panic!("the capture holds the ask");
        };
        assert_eq!(ask_tone(&ApprovalCard::of(1, &ask)), theme::QUESTION);
        let mut shapeless = (*ask).clone();
        shapeless.input = serde_json::json!({});
        assert_eq!(ask_tone(&ApprovalCard::of(1, &shapeless)), theme::WAITING);
        let mut bash = (*ask).clone();
        bash.tool_name = "Bash".into();
        assert_eq!(ask_tone(&ApprovalCard::of(1, &bash)), theme::WAITING);
    }
}
