use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::text_editor::{Binding, KeyPress};
use iced::widget::{column, container, row, space, text_editor};
use iced::{Element, Length, Task};
use mono_core::domain::{CommentSide, SessionId};

use super::diff::{Entry, Mode, Shown};
use super::diff_view::{BAR_W, Ctx, LINE_REL};
use super::model::{
    self, CommentCard, ENDED, NOTHING_TO_SEND, Review, ReviewDoc, ReviewMsg, Target,
};
use super::{DiffPane, Msg, NO_W, RepoView};
use crate::icons::ui::Ui;
use crate::kit;
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::{mono_width, ui_width};

pub(crate) const COMMENT_ID: &str = "review-comment";
pub(crate) const BODY_MAX: usize = 6;
const AREA_ROWS: f32 = 4.0;
const MARGIN: f32 = 4.0;
const GAP: f32 = 4.0;
static PLACEHOLDER: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Comment · Ctrl+Enter saves · Esc cancels"));
pub(crate) const OUTDATED: &str = "outdated";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Laid {
    pub(super) height: f32,
    pub(super) lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    doc: usize,
    mode: Mode,
    width: Option<u32>,
    ui: u32,
    mono: u32,
    editing: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Cards {
    key: Option<Key>,
    pub(super) laid: Vec<Laid>,
}

const BOOT_EMS: f32 = 48.0;
const TOOLS_GAP: f32 = 2.0;

fn boot_width(l: Look) -> f32 {
    l.ui * BOOT_EMS
}

pub(crate) fn card_box(mode: Mode, side: CommentSide, width: f32, l: Look) -> (f32, f32) {
    let right = kit::card::PAD;
    match mode {
        Mode::Stacked => {
            let left = BAR_W + 2.0 * NO_W + l.mono;
            (left, (width - left - right).max(0.0))
        }
        Mode::Mirror => {
            let mid = kit::line::HAIRLINE;
            let half = (width - mid) / 2.0;
            let lead = BAR_W + NO_W;
            let left = match side {
                CommentSide::Old => lead,
                CommentSide::New => half + mid + lead,
            };
            (left, (half - lead - right).max(0.0))
        }
    }
}

fn text_room(width: f32) -> f32 {
    (width - 2.0 * kit::card::PAD).max(0.0)
}

pub(crate) fn wrap(
    text: &str,
    room: f32,
    measure: &dyn Fn(&str) -> f32,
    max: usize,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for para in text.trim_end().split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if measure(&next) <= room || line.is_empty() {
                line = next;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            }
        }
        lines.push(line);
    }
    if lines.len() > max {
        lines.truncate(max);
        if let Some(last) = lines.last_mut() {
            *last = elide_to(&format!("{last} …"), room, measure);
            if !last.ends_with('…') {
                last.push('…');
            }
        }
    }
    lines
        .into_iter()
        .map(|l| elide_to(&l, room, measure))
        .collect()
}

fn line_h(l: Look) -> f32 {
    (l.ui * LINE_REL).round()
}

fn meta_h(l: Look) -> f32 {
    (l.meta() * LINE_REL).round()
}

pub(crate) fn card_height(l: Look, lines: usize, outdated: bool) -> f32 {
    let body = crate::widgets::virtual_list::px(lines, line_h(l));
    let anchor = if outdated { GAP + meta_h(l) } else { 0.0 };
    2.0 * (MARGIN + kit::card::PAD) + l.chip() + GAP + body + anchor
}

pub(crate) fn editing_height(l: Look) -> f32 {
    2.0 * (MARGIN + kit::card::PAD) + l.row_h() * AREA_ROWS + GAP + l.ctrl()
}

fn lay(l: Look, width: f32, mode: Mode, doc: &ReviewDoc, r: &Review) -> Vec<Laid> {
    let measure = |t: &str| ui_width(t, l.ui);
    let editing = |id| {
        r.draft
            .as_ref()
            .is_some_and(|d| d.target == Target::Edit(id))
    };
    let mut out: Vec<Laid> = doc
        .comments
        .iter()
        .map(|card| {
            let c = &card.comment;
            if editing(c.id) {
                return Laid {
                    height: editing_height(l),
                    lines: Vec::new(),
                };
            }
            let (_, w) = card_box(mode, c.side, width, l);
            let lines = wrap(&c.body, text_room(w), &measure, BODY_MAX);
            Laid {
                height: card_height(l, lines.len(), c.outdated),
                lines,
            }
        })
        .collect();
    out.push(Laid {
        height: editing_height(l),
        lines: Vec::new(),
    });
    out
}

fn comment_keys(session: SessionId, pair: (u64, u64), kp: KeyPress) -> Option<Binding<Msg>> {
    if !matches!(kp.status, iced::widget::text_editor::Status::Focused { .. }) {
        return None;
    }
    let named = |n| matches!(&kp.key, iced::keyboard::Key::Named(k) if *k == n);
    let review = |m| Binding::Custom(model::Msg::Review(m).into());
    if named(Named::Enter) && kp.modifiers.command() {
        return Some(review(ReviewMsg::SaveDraft { session, pair }));
    }
    if named(Named::Escape) {
        return Some(review(ReviewMsg::CancelDraft(session)));
    }
    Binding::from_key_press(kp)
}

pub(crate) fn meta_words(c: &CommentCard) -> String {
    let side = c.comment.side.word();
    format!("line {} · {side} · {}", c.comment.line, c.age)
}

pub(crate) fn count_label(n: usize, outdated: usize, wide: bool) -> String {
    if outdated > 0 && wide {
        format!("{n} · {outdated} {OUTDATED}")
    } else {
        n.to_string()
    }
}

pub(crate) fn send_tip(n: usize) -> String {
    if n == 1 {
        "Send 1 comment to agent".to_owned()
    } else {
        format!("Send {n} comments to agent")
    }
}

pub(crate) fn send_refusal(unsent: usize, live: bool) -> Option<&'static str> {
    if unsent == 0 {
        Some(NOTHING_TO_SEND)
    } else if live {
        None
    } else {
        Some(ENDED)
    }
}

const WIDE_EMS: f32 = 30.0;

impl RepoView {
    pub(super) fn refresh_cards(&mut self) {
        self.refresh_wraps();
        let l = self.look;
        let Some((r, doc)) = self.model.review_shown() else {
            self.diff_pane.cards = Cards::default();
            return;
        };
        let mode = self.model.diff_state.mode();
        let width = self.lists.diff.width();
        let key = Key {
            doc: Arc::as_ptr(doc) as usize,
            mode,
            width: width.map(f32::to_bits),
            ui: l.ui.to_bits(),
            mono: l.mono.to_bits(),
            editing: r.draft.as_ref().map(|d| d.seq),
        };
        if self.diff_pane.cards.key.as_ref() == Some(&key) {
            return;
        }
        let laid = lay(l, width.unwrap_or_else(|| boot_width(l)), mode, doc, r);
        self.diff_pane.cards = Cards {
            key: Some(key),
            laid,
        };
    }

    pub(super) fn diff_extras(&self, shown: &Shown) -> Vec<(usize, f32)> {
        let fallback = editing_height(self.look);
        let cards = shown
            .extras()
            .filter_map(|(pos, e)| match e {
                Entry::Card(k) => {
                    let h = self
                        .diff_pane
                        .cards
                        .laid
                        .get(k)
                        .map_or(fallback, |x| x.height);
                    Some((pos, h))
                }
                Entry::Note | Entry::Row(_) => None,
            })
            .collect();
        super::diff_view::merged(cards, self.wrap_extras(shown))
    }

    pub(super) fn card_view<'a>(&'a self, c: Ctx<'a>, k: usize) -> Element<'a, Msg> {
        let l = c.l;
        let (Some((r, doc)), Some((session, pair))) = (self.model.review_shown(), c.review) else {
            return space().into();
        };
        let width = self.lists.diff.width().unwrap_or_else(|| boot_width(l));
        let laid = self.diff_pane.cards.laid.get(k);
        let height = laid.map_or_else(|| editing_height(l), |x| x.height);
        let (side, inner) = if let Some(card) = doc.comments.get(k) {
            let edited = r
                .draft
                .as_ref()
                .is_some_and(|d| d.target == Target::Edit(card.comment.id));
            let inner = if edited {
                self.diff_pane.editing_card(l, session, pair)
            } else {
                let lines = laid.map_or(&[][..], |x| x.lines.as_slice());
                comment_card(l, card, lines, (session, pair), width, c.mode)
            };
            (card.comment.side, inner)
        } else {
            let Some(Target::New(n)) = r.draft.as_ref().map(|d| &d.target) else {
                return space().into();
            };
            (n.side, self.diff_pane.editing_card(l, session, pair))
        };
        let (left, w) = card_box(c.mode, side, width, l);
        let placed = row![space().width(left), container(inner).width(w)];
        container(placed)
            .padding([MARGIN, 0.0])
            .height(height)
            .width(Length::Fill)
            .clip(true)
            .into()
    }

    pub(super) fn outdated_note<'a>(&self, l: Look) -> Element<'a, Msg> {
        let n = self.model.review_shown().map_or(0, |(_, d)| {
            d.comments
                .iter()
                .filter(|c| c.at == model::Place::Outdated { file: None })
                .count()
        });
        let words = if n == 1 {
            "1 outdated comment".to_owned()
        } else {
            format!("{n} outdated comments")
        };
        let t = l
            .text(words)
            .size(l.meta())
            .color(color(l.ink_muted()))
            .wrapping(Wrapping::None);
        container(t)
            .padding([0.0, kit::card::PAD])
            .height(l.row_h())
            .align_y(iced::alignment::Vertical::Center)
            .clip(true)
            .into()
    }

    pub(super) fn comment_tools<'a>(
        &self,
        l: Look,
        r: &Review,
        doc: &ReviewDoc,
    ) -> Element<'a, Msg> {
        let (n, out) = (doc.comments.len(), doc.outdated());
        let wide = self
            .lists
            .diff
            .width()
            .is_some_and(|w| w >= l.ui * WIDE_EMS);
        let label = count_label(n, out, wide);
        let next = (n > 0).then_some(Msg::NextComment);
        let chat = kit::button::tool_count(l, Ui::ChatCircle, label, "Next comment".into(), next);
        let unsent = doc.unsent().count();
        let press: Msg = model::Msg::Review(ReviewMsg::Send {
            session: r.session,
            pair: doc.pair(),
        })
        .into();
        let live = self.session_page.model.takes(r.session).is_some();
        let send = match send_refusal(unsent, live) {
            None => kit::button::tool_button(l, Ui::PaperPlaneRight, send_tip(unsent), Some(press)),
            Some(w) => {
                let tip = format!("Send to agent: {w}");
                kit::button::tool_refused(l, Ui::PaperPlaneRight, tip, press)
            }
        };
        row![chat, send]
            .spacing(TOOLS_GAP)
            .align_y(iced::alignment::Vertical::Center)
            .into()
    }

    pub(super) fn next_comment(&mut self) -> Task<Msg> {
        let Some(shown) = self.model.shown() else {
            return Task::none();
        };
        let extra = self.diff_extras(&shown);
        let n = shown.count();
        let top = self.lists.diff.visible_sparse(n, &extra).start;
        let cards: Vec<usize> = shown
            .extras()
            .filter(|(_, e)| matches!(e, Entry::Card(_)))
            .map(|(p, _)| p)
            .collect();
        let Some(&to) = cards.iter().find(|p| **p > top).or(cards.first()) else {
            return Task::none();
        };
        self.lists.diff.scroll_to_sparse(to, n, &extra)
    }

    pub(super) fn comment_box(&mut self, action: text_editor::Action) -> Task<Msg> {
        let edit = action.is_edit();
        self.diff_pane.comment_box.perform(action);
        let Some(super::diff::DiffKey::Session(session)) = self.model.diff_state.selection else {
            return Task::none();
        };
        if !edit {
            return Task::none();
        }
        let text = self.diff_pane.comment_box.text();
        self.apply(model::Msg::Review(ReviewMsg::DraftText { session, text }))
    }

    pub(super) fn sync_comment_box(&mut self) -> Task<Msg> {
        let draft = self
            .model
            .review_shown()
            .and_then(|(r, _)| r.draft.as_ref())
            .map(|d| (d.seq, d.text.clone()));
        let seq = draft.as_ref().map(|d| d.0);
        if seq == self.diff_pane.box_seq {
            return Task::none();
        }
        self.diff_pane.box_seq = seq;
        let text = draft.map(|d| d.1).unwrap_or_default();
        self.diff_pane.comment_box = text_editor::Content::with_text(&text);
        self.refresh_cards();
        self.reveal_draft()
    }

    fn reveal_draft(&mut self) -> Task<Msg> {
        let Some((r, doc)) = self.model.review_shown() else {
            return Task::none();
        };
        let card = match r.draft.as_ref().map(|d| &d.target) {
            Some(Target::New(_)) => doc.comments.len(),
            Some(Target::Edit(id)) => match doc.comments.iter().position(|c| c.comment.id == *id) {
                Some(k) => k,
                None => return Task::none(),
            },
            None => return Task::none(),
        };
        let Some(shown) = self.model.shown() else {
            return Task::none();
        };
        let at = shown.extras().find(|(_, e)| *e == Entry::Card(card));
        let Some((pos, _)) = at else {
            return Task::none();
        };
        let extra = self.diff_extras(&shown);
        self.lists.diff.reveal_sparse(pos, shown.count(), &extra)
    }

    pub(super) fn send_comments(
        &mut self,
        session: SessionId,
        (block, ids): (String, Vec<mono_core::domain::ReviewCommentId>),
        doc: Arc<ReviewDoc>,
    ) -> Task<Msg> {
        let Some(tab) = self.session_page.model.takes(session) else {
            let why = ENDED.to_owned();
            return self.apply(model::Msg::Review(ReviewMsg::SendRefused { session, why }));
        };
        self.session_page.put_prompt(tab, &block);
        let shown = self.show_sessions_page();
        let select = self.session_msg(crate::views::session::Msg::Select(tab));
        let act = model::CommentAct::Sent(ids);
        let mark = self.comment_write(session, None, act, doc);
        Task::batch([shown, select, mark])
    }

    pub(super) fn comment_write(
        &mut self,
        session: SessionId,
        seq: Option<u64>,
        act: model::CommentAct,
        doc: Arc<ReviewDoc>,
    ) -> Task<Msg> {
        let pair = doc.pair();
        let done = move |out| -> Msg {
            let m = ReviewMsg::Commented {
                session,
                pair,
                seq,
                out,
            };
            model::Msg::Review(m).into()
        };
        if self.session.is_none() {
            return self.apply(match done(Err(model::ErrorCard::died())) {
                Msg::Model(m) => m,
                _ => return Task::none(),
            });
        }
        self.jobs().with_session(
            move |s| super::jobs::comment(s, session, act, &doc),
            move |r| done(r.unwrap_or_else(super::died)),
        )
    }
}

impl DiffPane {
    fn editing_card(&self, l: Look, session: SessionId, pair: (u64, u64)) -> Element<'_, Msg> {
        let area = kit::input::area(l, &self.comment_box, &PLACEHOLDER, AREA_ROWS)
            .id(COMMENT_ID)
            .key_binding(move |kp| comment_keys(session, pair, kp))
            .on_action(Msg::CommentBox);
        let review = |m| -> Msg { model::Msg::Review(m).into() };
        let buttons = row![
            space::horizontal(),
            kit::button::ghost(l, "Cancel", Some(review(ReviewMsg::CancelDraft(session)))),
            kit::button::secondary(
                l,
                "Save",
                Some(review(ReviewMsg::SaveDraft { session, pair }))
            ),
        ]
        .spacing(GAP)
        .height(l.ctrl())
        .align_y(iced::alignment::Vertical::Center);
        kit::card::card(l, column![area, buttons].spacing(GAP))
    }
}

fn comment_card<'a>(
    l: Look,
    card: &'a CommentCard,
    lines: &'a [String],
    (session, pair): (SessionId, (u64, u64)),
    width: f32,
    mode: Mode,
) -> Element<'a, Msg> {
    let c = &card.comment;
    let (_, w) = card_box(mode, c.side, width, l);
    let room = text_room(w);
    let review = |m| -> Msg { model::Msg::Review(m).into() };
    let edit = review(ReviewMsg::EditComment {
        session,
        pair,
        id: c.id,
    });
    let delete = review(ReviewMsg::DeleteComment {
        session,
        pair,
        id: c.id,
    });
    let tools = row![
        kit::button::small_tool(l, Ui::PencilSimple, "Edit comment".into(), Some(edit)),
        kit::button::small_tool(l, Ui::Trash, "Delete comment".into(), Some(delete)),
    ]
    .spacing(TOOLS_GAP);
    let tag_w = if c.outdated {
        kit::chip::tag_width(l, OUTDATED, false) + GAP
    } else {
        0.0
    };
    let tools_w = 2.0 * l.chip() + TOOLS_GAP;
    let meta_room = (room - tools_w - tag_w - GAP).max(0.0);
    let measure = |t: &str| ui_width(t, l.meta());
    let tone = if c.outdated {
        l.ink_faint()
    } else {
        l.ink_muted()
    };
    let meta = l
        .text(elide_to(&meta_words(card), meta_room, &measure))
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::None);
    let mut head = row![meta, space::horizontal()]
        .spacing(GAP)
        .height(l.chip())
        .align_y(iced::alignment::Vertical::Center);
    if c.outdated {
        head = head.push(kit::chip::tag(l, None, OUTDATED));
    }
    let mut col = column![head.push(tools)].spacing(GAP);
    let lh = LineHeight::Absolute(line_h(l).into());
    let body = lines.iter().map(|t| {
        l.text(t.as_str())
            .color(color(l.ink()))
            .line_height(lh)
            .wrapping(Wrapping::None)
            .into()
    });
    col = col.push(column(body));
    if c.outdated {
        let mono = |t: &str| mono_width(t, l.meta());
        let anchor = l
            .text(elide_to(&c.anchor, room, &mono))
            .font(theme::mono_font())
            .size(l.meta())
            .line_height(LineHeight::Absolute(meta_h(l).into()))
            .color(color(l.ink_muted()))
            .wrapping(Wrapping::None);
        col = col.push(anchor);
    }
    kit::card::card(l, col)
}

#[cfg(test)]
mod tests;
