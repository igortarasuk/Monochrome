use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, checkbox, column, container, row, space, tooltip};
use iced::{Element, Length, Point};
use mono_git::state::HeadState;

use super::model::{
    self, Binding, Card, Pick, PopMsg, PopRow, PopTab, Popover, RemoteBranch, StashLine, StashRow,
    StashVerb,
};
use super::{List, Msg, RepoView, faint, mr_view};
use crate::icons::ui::{self, Ui};
use crate::kit::row::{RowState, meta_line, tones, two_line_row, two_line_row_at};
use crate::kit::{self, popover};
use crate::theme::{self, Look, color};
use crate::widgets::menu::{self, Placement, Trigger};
use crate::widgets::tag;
use crate::widgets::virtual_list::rows_in;

pub(super) const BOX_ID: &str = "repo-popover-box";
const STASH_BOX_ID: &str = "repo-popover-stash";
pub(crate) const CARD_ID: &str = "repo-popover";
pub(crate) const SESSION_TAG: &str = "session";
const WIDTH: f32 = 460.0;
const LEAST_ROWS: usize = 3;
const GAP: f32 = 4.0;
const TAG_GAP: f32 = 6.0;

fn msg(m: PopMsg) -> Msg {
    model::Msg::Pop(m).into()
}

fn muted<'a>(l: Look, s: impl Into<String>) -> iced::widget::Text<'a> {
    l.text(s.into()).color(color(l.ink_muted()))
}

fn row_state(on: bool) -> RowState {
    RowState::of(on, true, false)
}

fn line<'a>(l: Look, inner: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(inner)
        .height(l.row2())
        .width(Length::Fill)
        .align_y(Vertical::Center)
        .clip(true)
        .into()
}

fn detail<'a>(l: Look, subject: &str, facts: String) -> Element<'a, Msg> {
    container(column![l.text(subject.to_owned()), muted(l, facts).size(l.meta())].spacing(2))
        .padding([2, 6])
        .max_width(WIDTH)
        .style(move |_| popover::card_style(l))
        .into()
}

fn lead<'a>(l: Look, current: bool) -> Element<'a, Msg> {
    let (icon, tone) = if current {
        (Ui::Check, theme::COMMIT)
    } else {
        (Ui::GitBranch, l.ink_faint())
    };
    ui::bare(icon, l.icon()).color(color(tone)).into()
}

fn name<'a>(l: Look, text: &str, on: bool) -> iced::widget::Text<'a> {
    l.text(text.to_owned())
        .color(tones(l, row_state(on).selected(), true).label)
        .wrapping(Wrapping::None)
}

pub(super) fn local_row(
    l: Look,
    c: &Card,
    on: bool,
    live: Option<u64>,
    drawn: u64,
) -> Element<'_, Msg> {
    let mut words = row![name(l, &c.name, on)]
        .spacing(TAG_GAP)
        .align_y(Vertical::Center);
    if c.default {
        words = words.push(tag::tag(l, "default", l.ink_muted(), true));
    }
    if c.merged && !c.default && !c.current {
        words = words.push(tag::tag(l, "merged", l.ink_muted(), false));
    }
    match &c.binding {
        Binding::Task { identifier, mr, .. } => {
            let id = identifier.clone().unwrap_or_else(|| "task".into());
            words = words.push(tag::tag(l, id, l.ink_muted(), false));
            if let Some(mr) = mr {
                let press = live.map(|generation| {
                    model::Msg::OpenMr {
                        generation,
                        url: mr.url.clone(),
                    }
                    .into()
                });
                words = words.push(mr_view::mr_chip(l, mr, press));
            }
        }
        Binding::Orphan if !c.default => {
            words = words.push(tag::tag(l, "orphan", theme::MODIFIED, false));
        }
        Binding::Session => {
            words = words.push(tag::tag(l, SESSION_TAG, l.ink_muted(), false));
        }
        Binding::Orphan | Binding::NoStore => {}
    }
    let meta = meta_line(&[&c.age, &c.tracking, &c.subject]);
    let press = Some(msg(PopMsg::Pick {
        generation: drawn,
        pick: Pick::Local(c.name.clone()),
        at: None,
    }));
    let face = two_line_row(
        l,
        lead(l, c.current),
        words.into(),
        meta,
        None,
        row_state(on),
        press,
    );
    let tip = detail(l, &c.subject, format!("{} · {}", c.date, c.tracking));
    let shown = tooltip(face, tip, tooltip::Position::Top);
    with_menu(l, shown.into(), c.name.clone(), false, live)
}

fn remote_row(
    l: Look,
    r: &RemoteBranch,
    on: bool,
    live: Option<u64>,
    drawn: u64,
) -> Element<'_, Msg> {
    let press = Some(msg(PopMsg::Pick {
        generation: drawn,
        pick: Pick::Remote(r.name.clone()),
        at: None,
    }));
    let face = two_line_row(
        l,
        lead(l, false),
        name(l, &r.name, on).into(),
        meta_line(&[&r.age, &r.subject]),
        None,
        row_state(on),
        press,
    );
    let tip = detail(l, &r.subject, r.date.clone());
    let shown = tooltip(face, tip, tooltip::Position::Top);
    with_menu(l, shown.into(), r.name.clone(), true, live)
}

fn with_menu(
    l: Look,
    row_el: Element<'_, Msg>,
    name: String,
    remote: bool,
    live: Option<u64>,
) -> Element<'_, Msg> {
    let Some(generation) = live else {
        return row_el;
    };
    let ask = move |name: String| {
        move |p: Point| {
            msg(PopMsg::RowMenu {
                generation,
                name: name.clone(),
                remote,
                at: (p.x, p.y),
            })
        }
    };
    let dots = kit::button::icon_menu(l, Ui::DotsThree, ask(name.clone()));
    let right = Trigger::new(row_el, ask(name));
    row![right, dots]
        .spacing(GAP)
        .align_y(Vertical::Center)
        .into()
}

fn create_row<'a>(
    l: Look,
    label: String,
    pick: Pick,
    on: bool,
    live: Option<u64>,
) -> Element<'a, Msg> {
    let plus: Element<'a, Msg> = ui::bare(Ui::Plus, l.icon())
        .color(color(theme::ACCENT))
        .into();
    let text: Element<'a, Msg> = l
        .text(label)
        .color(color(theme::ACCENT))
        .wrapping(Wrapping::None)
        .into();
    match live {
        Some(generation) => {
            two_line_row_at(l, plus, text, String::new(), row_state(on), move |p| {
                msg(PopMsg::Pick {
                    generation,
                    pick: pick.clone(),
                    at: Some((p.x, p.y)),
                })
            })
        }
        None => two_line_row(l, plus, text, String::new(), None, row_state(on), None),
    }
}

fn branch_row<'a>(
    l: Look,
    doc: &'a model::BranchDoc,
    r: &PopRow,
    on: bool,
    (live, drawn): (Option<u64>, u64),
) -> Element<'a, Msg> {
    match r {
        PopRow::Head(title) => container(kit::section::section_label(l, title, None))
            .height(l.row2())
            .align_y(Vertical::Bottom)
            .into(),
        PopRow::Local(i) => doc
            .cards
            .get(*i)
            .map_or_else(|| line(l, space()), |c| local_row(l, c, on, live, drawn)),
        PopRow::Remote(i) => doc
            .remotes
            .get(*i)
            .map_or_else(|| line(l, space()), |r| remote_row(l, r, on, live, drawn)),
        PopRow::CreateTask(name) => {
            let label = format!("Create branch “{name}” for a task…");
            create_row(l, label, Pick::CreateTask(name.clone()), on, live)
        }
        PopRow::CreateOrphan(name) => {
            let label = format!("Create orphan branch “{name}”");
            create_row(l, label, Pick::CreateOrphan(name.clone()), on, live)
        }
    }
}

#[derive(Clone)]
struct StashCtx {
    live: Option<u64>,
    refusal: Option<String>,
    armed: Option<(u32, String)>,
}

fn stash_action<'a>(
    l: Look,
    label: &'static str,
    r: &StashRow,
    verb: StashVerb,
    ctx: &StashCtx,
) -> Element<'a, Msg> {
    let risky = verb == StashVerb::Drop;
    let armed = risky && ctx.armed == Some((r.index, r.oid.clone()));
    let off = if risky { None } else { ctx.refusal.clone() };
    let text = if armed { "Confirm drop" } else { label };
    let tone = match (&off, ctx.live, armed) {
        (Some(_), _, _) | (_, None, _) => l.ink_faint(),
        (_, _, true) => theme::ERROR,
        _ => theme::ACCENT,
    };
    let word = l.text(text).size(l.meta()).color(color(tone));
    let base = button(word).padding([0, 4]).style(button::text);
    match (off, ctx.live) {
        (None, Some(generation)) => base
            .on_press(msg(PopMsg::StashAct {
                generation,
                index: r.index,
                oid: r.oid.clone(),
                verb,
            }))
            .into(),
        (Some(why), _) => {
            tooltip(base, detail(l, &why, String::new()), tooltip::Position::Top).into()
        }
        (None, None) => base.into(),
    }
}

fn stash_height(l: Look, line: &StashLine) -> f32 {
    match line {
        StashLine::Row(_) => l.row2(),
        StashLine::Note { .. } => l.row_h(),
    }
}

fn stash_line<'a>(
    l: Look,
    doc: &'a model::StashDoc,
    lines: &StashLine,
    open: bool,
    ctx: &StashCtx,
) -> Element<'a, Msg> {
    match lines {
        StashLine::Note { text, error } => {
            let tone = if *error { theme::ERROR } else { l.ink_muted() };
            let t = l
                .text(text.clone())
                .size(l.meta())
                .font(theme::mono_font())
                .color(color(tone))
                .wrapping(Wrapping::None);
            let indent = kit::row::PAD + l.icon() + kit::row::GAP;
            container(row![space().width(indent), t])
                .height(l.row_h())
                .width(Length::Fill)
                .align_y(Vertical::Center)
                .clip(true)
                .into()
        }
        StashLine::Row(ix) => {
            let r = &doc.rows[*ix];
            let caret = if open { Ui::CaretDown } else { Ui::CaretRight };
            let chevron =
                kit::button::glyph_button(l, caret, msg(PopMsg::StashOpen(r.oid.clone())));
            let text = l
                .text(r.message.as_str())
                .color(color(l.ink()))
                .wrapping(Wrapping::None);
            let acts = [
                ("Apply", StashVerb::Apply),
                ("Pop", StashVerb::Pop),
                ("Drop", StashVerb::Drop),
            ];
            let actions = row(acts
                .into_iter()
                .map(|(label, verb)| stash_action(l, label, r, verb, ctx)))
            .spacing(GAP)
            .align_y(Vertical::Center);
            two_line_row(
                l,
                chevron,
                text.into(),
                meta_line(&[&r.age]),
                Some(actions.into()),
                RowState::Rest,
                None,
            )
        }
    }
}

fn list_px(row: f32, n: usize, cap: f32, chrome: f32) -> f32 {
    let room = (cap - chrome).max(row * 3.0);
    let most = rows_in(room, row, f32::floor).max(LEAST_ROWS);
    mr_view::rows_px(row, n, most)
}

fn sized_px(heights: &[f32], cap: f32, chrome: f32, least: f32) -> f32 {
    let all: f32 = heights.iter().sum();
    all.min((cap - chrome).max(least))
}

impl RepoView {
    pub(crate) fn branch_view(&self, l: Look, at: Point) -> Option<Element<'_, Msg>> {
        let pop = self.model.branch_state.popover()?;
        Some(popover::anchored(
            at,
            WIDTH,
            msg(PopMsg::Close),
            move |cap| self.popover_card(l, pop, cap),
        ))
    }

    fn popover_card<'a>(&'a self, l: Look, pop: &'a Popover, cap: f32) -> Element<'a, Msg> {
        let notice = pop.notice.as_ref().map(|n| {
            let tone = if n.neutral {
                l.ink_muted()
            } else {
                theme::ERROR
            };
            l.text(n.text.clone()).color(color(tone))
        });
        let lines = f32::from(u8::from(notice.is_some())) + f32::from(u8::from(pop.from.is_some()));
        let chrome = 2.0 * popover::PAD + 2.0 + l.pill() + l.ctrl() + 4.0 * GAP + lines * l.row_h();
        let body = match pop.tab {
            PopTab::Branches => self.branches_tab(l, pop, cap, chrome),
            PopTab::Stashes => self.stashes_tab(l, pop, cap, chrome),
        };
        let mut col = column![self.popover_head(l, pop)].spacing(GAP);
        if let Some(from) = &pop.from {
            let at = format!("from {}", model::short_id(from));
            col = col.push(muted(l, at).wrapping(Wrapping::None));
        }
        let mut col = col.push(body);
        if let Some(n) = notice {
            col = col.push(n);
        }
        popover::card(l, CARD_ID, col, WIDTH, cap)
    }

    fn popover_head<'a>(&'a self, l: Look, pop: &Popover) -> Element<'a, Msg> {
        let stashes = self
            .model
            .branch_state
            .stashes()
            .map_or(0, |d| d.rows.len());
        let tabs = kit::tabs::pill_tabs(
            l,
            [
                ("Branches".to_owned(), PopTab::Branches),
                (format!("Stashes ({stashes})"), PopTab::Stashes),
            ]
            .map(|(label, which)| (label, pop.tab == which, msg(PopMsg::Tab(which)))),
        );
        let mut head = row![tabs, space::horizontal()]
            .spacing(GAP)
            .align_y(Vertical::Center);
        if let (Some(words), Some(snap)) = (self.model.head_text(), &self.model.snapshot) {
            head = head.push(muted(l, words).size(l.meta()).wrapping(Wrapping::None));
            if !matches!(snap.head, HeadState::OnBranch { .. }) {
                head = head.push(
                    button(l.text("panel").size(l.meta()).color(color(theme::ACCENT)))
                        .padding([0, 4])
                        .style(button::text)
                        .on_press(Msg::ShowPanel),
                );
            }
        }
        head.into()
    }

    fn branches_tab<'a>(
        &'a self,
        l: Look,
        pop: &Popover,
        cap: f32,
        chrome: f32,
    ) -> Element<'a, Msg> {
        let input = kit::input::input(
            l,
            BOX_ID,
            None,
            "Switch or type to create a branch…",
            &pop.query,
            |t| msg(PopMsg::Query(t)),
        );
        let Some(doc) = self.model.branch_state.branches.get() else {
            let why = if self.model.no_repo() {
                model::NO_REPO
            } else {
                "reading branches…"
            };
            return column![input, faint(l, why)].spacing(GAP).into();
        };
        let rows = self.model.branch_state.pop_rows();
        let input = match &doc.remote_error {
            Some(why) => {
                column![input, l.text(why.clone()).color(color(theme::ERROR))].spacing(GAP)
            }
            None => column![input],
        };
        let cursor = self.model.branch_state.pop_cursor();
        let live = self
            .model
            .branches_live()
            .then(|| self.model.branch_state.branches.generation());
        let gens = (live, self.model.branch_state.branches.generation());
        let n = rows.len();
        if n == 0 {
            return column![input, faint(l, "no branches")].spacing(GAP).into();
        }
        let list = self.lists.branch.view(
            n,
            |ix| branch_row(l, doc, &rows[ix], cursor == Some(ix), gens),
            |v| Msg::Scrolled(List::Branches, v),
        );
        let h = list_px(l.row2(), n, cap, chrome);
        column![input, container(list).height(Length::Fixed(h))]
            .spacing(GAP)
            .into()
    }

    fn stashes_tab<'a>(
        &'a self,
        l: Look,
        pop: &Popover,
        cap: f32,
        chrome: f32,
    ) -> Element<'a, Msg> {
        let refusal = self.model.stash_push_refusal();
        let message = kit::input::input(
            l,
            STASH_BOX_ID,
            None,
            "Stash message (optional)",
            &pop.message,
            |t| msg(PopMsg::StashMessage(t)),
        );
        let toggle = checkbox(pop.untracked)
            .label("include untracked")
            .size(l.ui)
            .text_size(l.ui)
            .on_toggle(|on| msg(PopMsg::StashUntracked(on)));
        let tone = if refusal.is_none() {
            theme::ACCENT
        } else {
            l.ink_faint()
        };
        let mut go = button(l.text("Stash changes…").color(color(tone)))
            .padding([1, 8])
            .style(button::text);
        if refusal.is_none() {
            let generation = self.model.latest();
            go = go.on_press(msg(PopMsg::StashPush { generation }));
        }
        let bar = row![toggle, space::horizontal(), go].align_y(Vertical::Center);
        let mut head = column![message, bar].spacing(GAP);
        let mut chrome = chrome + l.row_h() + GAP;
        if let Some(why) = refusal {
            head = head.push(faint(l, &why));
            chrome += l.row_h() + GAP;
        }
        let Some(doc) = self.model.branch_state.stashes() else {
            let why = if self.model.no_repo() {
                model::NO_REPO
            } else {
                "reading stashes…"
            };
            return column![head, faint(l, why)].spacing(GAP).into();
        };
        if doc.rows.is_empty() {
            return column![head, faint(l, "no stashes")].spacing(GAP).into();
        }
        let lines = self.model.branch_state.stash_lines();
        let ctx = StashCtx {
            live: self.model.stashes_live(),
            refusal: self.model.stash_apply_refusal(),
            armed: pop.drop_armed.clone(),
        };
        let heights: Vec<f32> = lines.iter().map(|x| stash_height(l, x)).collect();
        let list = self.lists.stash.view_sized(
            &heights,
            |ix| {
                let open = matches!(&lines[ix], StashLine::Row(i) if pop.expanded.contains(&doc.rows[*i].oid));
                stash_line(l, doc, &lines[ix], open, &ctx)
            },
            |v| Msg::Scrolled(List::Stashes, v),
        );
        let h = sized_px(&heights, cap, chrome, l.row2() * 3.0);
        column![head, container(list).height(Length::Fixed(h))]
            .spacing(GAP)
            .into()
    }

    pub(crate) fn branch_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let open = self.model.branch_state.popover()?.row_menu.as_ref()?;
        let at = Placement::At(Point::new(open.at.0, open.at.1));
        let view = menu::view_plain(
            l,
            self.model.branch_state.row_menu_items(),
            self.model.menu_nav.clone(),
            at,
        );
        Some(view.map(|m| match m {
            menu::Msg::Act(act) => msg(PopMsg::RowAct(act)),
            menu::Msg::Hover(path) | menu::Msg::Open(path) => model::Msg::MenuHover(path).into(),
            menu::Msg::Dismiss => model::Msg::Escape.into(),
        }))
    }
}

#[cfg(test)]
mod tests;
