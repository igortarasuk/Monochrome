use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, mouse_area, row, space, text_input, tooltip};
use std::collections::HashMap;

use iced::{Border, Element, Length};

use super::model::{self, ExplorerId, Line, Mark, Prompt, PromptKind, lines};
use super::{List, Msg, PROMPT_ID, RepoView, error_card, faint};
use crate::icons::{self, Icon};
use crate::kit::row::{RowState, caret as kit_caret, guides as kit_guides, list_row};
use crate::theme::{self, Look, color};
use crate::widgets::menu::{self, Placement, Trigger};
use crate::widgets::tree::{self, Row};

pub(super) fn name_colour(l: Look, id: &ExplorerId) -> u32 {
    if id.ignored {
        return l.ink_faint();
    }
    if id.dir {
        return l.ink();
    }
    match id.mark {
        Some(Mark::Added) => theme::ADDED,
        Some(Mark::Modified | Mark::Renamed | Mark::TypeChanged) => theme::MODIFIED,
        Some(Mark::Deleted | Mark::Conflicted) => theme::REMOVED,
        Some(Mark::Untracked) => theme::UNTRACKED,
        None => l.ink(),
    }
}

pub(super) fn has_dot(id: &ExplorerId) -> bool {
    id.dir && !id.ignored && id.mark.is_some()
}

pub(super) fn letter(id: &ExplorerId) -> Option<(&'static str, u32)> {
    if id.dir || id.ignored {
        return None;
    }
    id.mark.map(|m| (m.letter(), theme::marker(m.letter())))
}

const DOT: f32 = 4.0;
const CARET_GAP: f32 = 4.0;
const ICON_GAP: f32 = 6.0;
const LETTER_GAP: f32 = 4.0;
const COMMITTED_ALPHA: f32 = 0.6;

pub(super) fn ahead_line(c: &mono_git::committed::Committed) -> String {
    let noun = if c.commits == 1 { "commit" } else { "commits" };
    if c.upstream {
        format!("↑ {} {noun}", c.commits)
    } else {
        format!("↑ {} {noun} since {}", c.commits, c.label)
    }
}

struct Ctx<'a> {
    l: Look,
    rows: &'a [Row<ExplorerId>],
    selected: Option<&'a str>,
    hovered: Option<&'a str>,
    focused: bool,
    strong: Option<(usize, std::ops::Range<usize>)>,
    live: bool,
    prompt: Option<&'a Prompt>,
    committed: &'a HashMap<String, Mark>,
}

impl Ctx<'_> {
    fn state(&self, path: &str) -> RowState {
        RowState::of(
            self.selected == Some(path),
            self.focused,
            self.hovered == Some(path),
        )
    }
}

fn caret<'a>(l: Look, r: &Row<ExplorerId>) -> Element<'a, Msg> {
    kit_caret(l, r.has_children, r.expanded, None)
}

fn row_icon<'a>(l: Look, id: &ExplorerId, open: bool) -> Element<'a, Msg> {
    if id.dir {
        icons::folder(l, open, l.ui, id.ignored)
    } else {
        icons::view(l, icons::for_file(&id.path, None), l.ui, id.ignored)
    }
}

fn prompt_field<'a>(l: Look, p: &Prompt) -> Element<'a, Msg> {
    let hint = match p.kind {
        PromptKind::NewFile => "file name",
        PromptKind::NewFolder => "folder name",
        PromptKind::Rename => "new name",
    };
    text_input(hint, &p.text)
        .id(PROMPT_ID)
        .on_input(|t| model::Msg::PromptEdit(t).into())
        .on_submit(model::Msg::PromptSubmit.into())
        .size(l.ui)
        .padding([0, 4])
        .width(Length::Fill)
        .into()
}

pub(super) fn lead<'a>(
    l: Look,
    depth: usize,
    strong: Option<usize>,
    caret: Element<'a, Msg>,
    icon: Element<'a, Msg>,
) -> iced::widget::Row<'a, Msg> {
    row![
        kit_guides(l, depth, strong),
        caret,
        space().width(CARET_GAP),
        icon,
        space().width(ICON_GAP),
    ]
    .height(l.row_h())
    .align_y(Vertical::Center)
}

pub(super) fn state_letter(l: Look, mark: &str, tone: u32) -> Element<'_, Msg> {
    row![
        l.text(mark)
            .font(theme::mono_font())
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None),
        space().width(LETTER_GAP),
    ]
    .into()
}

pub(super) fn committed_letter(id: &ExplorerId, marks: &HashMap<String, Mark>) -> Option<Mark> {
    if id.dir || id.ignored {
        return None;
    }
    marks.get(&id.path).copied()
}

pub(super) fn has_ring(id: &ExplorerId, marks: &HashMap<String, Mark>) -> bool {
    id.dir && !id.ignored && marks.contains_key(&id.path)
}

pub(super) fn boxed_letter<'a>(l: Look, mark: Mark) -> Element<'a, Msg> {
    let tone = color(theme::marker(mark.letter())).scale_alpha(COMMITTED_ALPHA);
    row![
        container(
            l.text(mark.letter())
                .font(theme::mono_font())
                .size(l.meta())
                .color(tone)
                .wrapping(Wrapping::None),
        )
        .padding([0.0, 2.0])
        .style(move |_| container::Style {
            border: Border {
                color: tone,
                width: 1.0,
                radius: l.radius_row().into(),
            },
            ..Default::default()
        }),
        space().width(LETTER_GAP),
    ]
    .align_y(Vertical::Center)
    .into()
}

pub(super) fn ring<'a>() -> Element<'a, Msg> {
    let tone = color(theme::MODIFIED).scale_alpha(COMMITTED_ALPHA);
    container(space().width(DOT).height(DOT))
        .style(move |_| container::Style {
            border: Border {
                color: tone,
                width: 1.0,
                radius: (DOT / 2.0).into(),
            },
            ..Default::default()
        })
        .into()
}

fn dot<'a>() -> Element<'a, Msg> {
    container(space().width(DOT).height(DOT))
        .style(|_| container::Style {
            background: Some(color(theme::MODIFIED).into()),
            border: Border {
                radius: (DOT / 2.0).into(),
                ..Border::default()
            },
            ..Default::default()
        })
        .into()
}

fn line_view<'a>(c: &Ctx<'a>, line: Line) -> Element<'a, Msg> {
    let l = c.l;
    let r = match line {
        Line::Prompt { depth } => {
            let Some(p) = c.prompt else {
                return space().height(l.row_h()).into();
            };
            let glyph = if p.kind == PromptKind::NewFolder {
                icons::folder(l, false, l.ui, false)
            } else {
                icons::view(l, Icon::File, l.ui, false)
            };
            let caret = space().width(l.meta()).into();
            let body = lead(l, depth, None, caret, glyph).push(prompt_field(l, p));
            return list_row(l, body, RowState::Rest);
        }
        Line::Row(r) => &c.rows[r],
    };
    let strong = c
        .strong
        .as_ref()
        .filter(|(_, range)| range.contains(&row_index(line)))
        .map(|(level, _)| *level);
    let path = r.id.path.as_str();
    let state = c.state(path);
    let renaming = c
        .prompt
        .filter(|p| p.kind == PromptKind::Rename && p.target == r.id.path);
    let name: Element<'a, Msg> = if let Some(p) = renaming {
        prompt_field(l, p)
    } else {
        let tone = if state.selected() {
            l.ink_strong()
        } else {
            name_colour(l, &r.id)
        };
        let text = l
            .text(if r.id.lossy {
                format!("{} · not UTF-8", r.label)
            } else {
                r.label.clone()
            })
            .color(color(tone))
            .wrapping(Wrapping::None);
        let mut named = row![text].spacing(DOT).align_y(Vertical::Center);
        if has_dot(&r.id) {
            named = named.push(dot());
        }
        if has_ring(&r.id, c.committed) {
            named = named.push(ring());
        }
        container(named).width(Length::Fill).clip(true).into()
    };
    let mut body = lead(
        l,
        r.depth,
        strong,
        caret(l, r),
        row_icon(l, &r.id, r.expanded),
    )
    .push(name);
    if let Some(mark) = committed_letter(&r.id, c.committed) {
        body = body.push(boxed_letter(l, mark));
    }
    if let Some((mark, tone)) = letter(&r.id) {
        body = body.push(state_letter(l, mark, tone));
    }
    let mut area = mouse_area(list_row(l, body, state))
        .on_enter(Msg::Hover(r.id.path.clone(), true))
        .on_exit(Msg::Hover(r.id.path.clone(), false));
    let acts = c.live && !r.id.lossy && renaming.is_none();
    if acts {
        let p = r.id.path.clone();
        area = if r.id.dir {
            area.on_press(model::Msg::ExpandDir(p).into())
        } else {
            area.on_press(model::Msg::OpenFile(p.clone()).into())
                .on_double_click(model::Msg::PinFile(p).into())
        };
    }
    if acts {
        let p = r.id.path.clone();
        Trigger::new(area, move |at| {
            model::Msg::ExplorerMenu {
                path: Some(p.clone()),
                at: (at.x, at.y),
            }
            .into()
        })
        .into()
    } else {
        area.into()
    }
}

fn row_index(line: Line) -> usize {
    match line {
        Line::Row(r) => r,
        Line::Prompt { .. } => usize::MAX,
    }
}

fn tip_box<'a>(l: Look, text: String) -> Element<'a, Msg> {
    container(l.text(text).size(l.mono))
        .padding([2, 6])
        .style(move |_| container::Style {
            background: Some(color(l.surface()).into()),
            border: Border {
                color: color(l.border()),
                width: 1.0,
                radius: 0.0.into(),
            },
            ..Default::default()
        })
        .into()
}

impl RepoView {
    pub(super) fn explorer_view(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let x = &m.explorer;
        let mut col = column![].spacing(4);
        if let Some(c) = m
            .diff_state
            .committed
            .get()
            .and_then(|c| c.as_ref().as_ref())
        {
            col = col.push(
                l.text(ahead_line(c))
                    .size(l.meta())
                    .color(color(l.ink_muted()))
                    .wrapping(Wrapping::None),
            );
        }
        if let Some(notice) = &x.notice {
            col = col.push(l.text(notice.clone()).color(color(theme::ERROR)));
        }
        if let Some(path) = &x.confirm_delete {
            let answer = |label: &'static str, yes: bool, tone: u32| {
                button(l.text(label).color(color(tone)))
                    .padding([1, 8])
                    .style(button::text)
                    .on_press(model::Msg::ConfirmDelete(yes).into())
            };
            col = col.push(
                row![
                    l.text(format!("Delete {path} for good?"))
                        .color(color(theme::ERROR)),
                    answer("Delete", true, theme::ERROR),
                    answer("Cancel", false, l.ink_muted()),
                ]
                .spacing(6)
                .align_y(iced::alignment::Vertical::Center),
            );
        }
        if let Some(e) = &x.error {
            col = col.push(error_card(l, None, e));
        }
        let live = m.explorer_live();
        let body: Element<'_, Msg> = match (m.snapshot.as_ref(), x.doc.get()) {
            (None, _) if m.start_failed => faint(l, "no repository"),
            (None, _) | (_, None) => faint(l, "listing…"),
            (Some(_), Some(d)) if d.rows.is_empty() && x.prompt.is_none() => {
                faint(l, "empty directory")
            }
            (Some(_), Some(d)) => {
                let rows = d.rows.as_slice();
                let selected = x.selected.as_deref().or(match m.tabs.active() {
                    Some(model::Tab::File(rel)) => Some(rel.as_str()),
                    _ => None,
                });
                let depths: Vec<usize> = rows.iter().map(|r| r.depth).collect();
                let sel_ix = selected.and_then(|s| rows.iter().position(|r| r.id.path == s));
                let ctx = Ctx {
                    l,
                    rows,
                    selected,
                    hovered: self.pointer.explorer_hover.as_deref(),
                    focused: x.focused,
                    strong: tree::strong_guide(&depths, sel_ix),
                    live,
                    prompt: x.prompt.as_ref(),
                    committed: &m.diff_state.committed_marks,
                };
                let all = lines(rows, x.prompt.as_ref());
                self.lists.explorer.view(
                    all.len(),
                    move |ix| {
                        let el = line_view(&ctx, all[ix]);
                        match all[ix] {
                            Line::Row(r) => match x.tooltip(&rows[r].id) {
                                Some(t) => {
                                    tooltip(el, tip_box(l, t), tooltip::Position::Bottom).into()
                                }
                                None => el,
                            },
                            Line::Prompt { .. } => el,
                        }
                    },
                    |v| Msg::Scrolled(List::Explorer, v),
                )
            }
        };
        let body = container(body).height(Length::Fill).width(Length::Fill);
        let body: Element<'_, Msg> = if live {
            Trigger::new(body, |at| {
                model::Msg::ExplorerMenu {
                    path: None,
                    at: (at.x, at.y),
                }
                .into()
            })
            .into()
        } else {
            body.into()
        };
        mouse_area(col.push(body))
            .on_enter(Msg::InExplorer(true))
            .on_exit(Msg::InExplorer(false))
            .into()
    }

    pub(crate) fn changes_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if let Some(f) = self.session_state.follow.as_ref()
            && let Some(menu) = Self::changes_menu_of(l, &f.model)
        {
            return Some(menu.map(super::follow_act::to_follow(f.epoch())));
        }
        Self::changes_menu_of(l, &self.model)
    }

    fn changes_menu_of(l: Look, m: &model::RepoModel) -> Option<Element<'_, Msg>> {
        let open = m.changes.changes_menu.as_ref()?;
        let items = m.changes_menu_items()?;
        let (x, y) = open.at;
        let view = menu::view_plain(
            l,
            items,
            m.menu_nav.clone(),
            Placement::At(iced::Point::new(x, y)),
        );
        Some(view.map(|m| match m {
            menu::Msg::Act(act) => model::Msg::ChangesPick(act).into(),
            menu::Msg::Hover(path) | menu::Msg::Open(path) => model::Msg::MenuHover(path).into(),
            menu::Msg::Dismiss => model::Msg::Escape.into(),
        }))
    }

    pub(crate) fn explorer_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let open = self.model.explorer.menu.as_ref()?;
        let items = self.model.explorer.explorer_menu_items()?;
        let (x, y) = open.at;
        let view = menu::view_plain(
            l,
            items,
            self.model.menu_nav.clone(),
            Placement::At(iced::Point::new(x, y)),
        );
        Some(view.map(|m| match m {
            menu::Msg::Act(act) => model::Msg::ExplorerPick(act).into(),
            menu::Msg::Hover(path) | menu::Msg::Open(path) => model::Msg::MenuHover(path).into(),
            menu::Msg::Dismiss => model::Msg::Escape.into(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use iced::mouse;
    use mono_core::domain::RepoId;
    use mono_core::events::Bus;
    use mono_git::read::DirEntry;

    use super::super::model::fixtures::loaded;
    use super::super::model::{Counts, Effect, RepoModel};
    use super::*;
    use crate::icons::ui::Ui;
    use crate::pool::Pool;

    fn id(dir: bool, mark: Option<Mark>, ignored: bool) -> ExplorerId {
        ExplorerId {
            path: "x".into(),
            dir,
            ignored,
            lossy: false,
            mark,
            counts: None,
        }
    }

    #[test]
    fn a_name_takes_the_colour_of_its_git_state_and_nothing_else() {
        for (mark, want) in [
            (None, Look::DEFAULT.ink()),
            (Some(Mark::Added), theme::ADDED),
            (Some(Mark::Modified), theme::MODIFIED),
            (Some(Mark::Renamed), theme::MODIFIED),
            (Some(Mark::TypeChanged), theme::MODIFIED),
            (Some(Mark::Deleted), theme::REMOVED),
            (Some(Mark::Conflicted), theme::REMOVED),
            (Some(Mark::Untracked), theme::UNTRACKED),
        ] {
            assert_eq!(
                name_colour(Look::DEFAULT, &id(false, mark, false)),
                want,
                "{mark:?}"
            );
            assert_eq!(
                name_colour(Look::DEFAULT, &id(false, mark, true)),
                Look::DEFAULT.ink_faint()
            );
            assert_eq!(
                name_colour(Look::DEFAULT, &id(true, mark, false)),
                Look::DEFAULT.ink()
            );
            assert_eq!(has_dot(&id(true, mark, false)), mark.is_some());
            assert!(!has_dot(&id(false, mark, false)), "files have no dot");
        }
        assert!(!has_dot(&id(true, Some(Mark::Modified), true)), "ignored");
    }

    #[test]
    fn a_file_shows_its_state_letter_in_the_state_colour_and_a_folder_none() {
        for (mark, want) in [
            (Mark::Added, ("A", theme::ADDED)),
            (Mark::Modified, ("M", theme::MODIFIED)),
            (Mark::Renamed, ("R", theme::MODIFIED)),
            (Mark::TypeChanged, ("T", theme::MODIFIED)),
            (Mark::Deleted, ("D", theme::REMOVED)),
            (Mark::Conflicted, ("!", theme::REMOVED)),
            (Mark::Untracked, ("?", theme::UNTRACKED)),
        ] {
            let file = id(false, Some(mark), false);
            assert_eq!(letter(&file), Some(want), "{mark:?}");
            assert_eq!(want.1, name_colour(Look::DEFAULT, &file), "{mark:?}");
            assert_eq!(letter(&id(true, Some(mark), false)), None, "a folder");
            assert_eq!(letter(&id(false, Some(mark), true)), None, "ignored");
        }
        assert_eq!(letter(&id(false, None, false)), None);
    }

    #[test]
    fn a_row_is_selected_hovered_or_focused_as_the_list_says() {
        let l = Look::DEFAULT;
        let rows: [Row<ExplorerId>; 0] = [];
        let none = HashMap::new();
        let ctx = |selected, hovered, focused| Ctx {
            l,
            rows: &rows,
            selected,
            hovered,
            focused,
            strong: None,
            live: true,
            prompt: None,
            committed: &none,
        };
        assert_eq!(ctx(None, None, true).state("a"), RowState::Rest);
        assert_eq!(ctx(None, Some("a"), false).state("a"), RowState::Hover);
        assert_eq!(
            ctx(Some("a"), Some("a"), false).state("a"),
            RowState::Selected
        );
        assert_eq!(ctx(Some("a"), None, true).state("a"), RowState::Focused);
        assert_eq!(ctx(Some("b"), Some("a"), true).state("a"), RowState::Hover);
    }

    fn entry(name: &str, dir: bool, ignored: bool) -> DirEntry {
        DirEntry {
            name: name.into(),
            dir,
            ignored,
            lossy: false,
        }
    }

    fn listed() -> RepoModel {
        let mut m = loaded();
        m.workspace = model::WorkspaceTab::Explorer;
        let entries = vec![
            entry("src", true, false),
            entry("target", true, true),
            entry("c.txt", false, false),
            entry("letters.txt", false, false),
        ];
        let fx = m.update(model::Msg::Listed(
            1,
            0,
            String::new(),
            Ok(Some(Arc::new(entries))),
        ));
        for e in fx {
            if let Effect::LayoutExplorer(input) = e {
                let doc = model::layout(&input);
                m.update(model::Msg::ExplorerLaid(1, Arc::new(doc)));
            }
        }
        assert!(m.explorer_live());
        m
    }

    #[test]
    fn local_commits_wear_a_boxed_letter_a_ring_on_their_folder_and_an_ahead_line() {
        use mono_git::state::{Change, ChangeKind};
        let mut m = listed();
        let change = |path: &str, kind| Change {
            path: path.into(),
            kind,
            from: None,
        };
        m.update(model::Msg::Committed(
            1,
            Some(mono_git::committed::Committed {
                base: "0".repeat(40),
                label: "origin/main".into(),
                upstream: true,
                commits: 2,
                changes: vec![
                    change("src/lib.rs", ChangeKind::Modified),
                    change("c.txt", ChangeKind::Added),
                ],
            }),
        ));
        let rows = m.explorer.doc.get().unwrap().rows.clone();
        let id = |path: &str| rows.iter().find(|r| r.id.path == path).unwrap().id.clone();
        let marks = &m.diff_state.committed_marks;
        assert_eq!(committed_letter(&id("c.txt"), marks), Some(Mark::Added));
        assert_eq!(committed_letter(&id("letters.txt"), marks), None);
        assert!(
            has_ring(&id("src"), marks),
            "the folder of a committed file"
        );
        assert!(!has_ring(&id("target"), marks), "ignored");
        let (mut v, _rt) = view(m);
        let shown = |v: &RepoView| {
            let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
            ui.find("↑ 2 commits").is_ok()
        };
        assert!(shown(&v));
        v.model.update(model::Msg::Committed(2, None));
        assert!(
            v.model.diff_state.committed_marks.is_empty(),
            "pushed: the layer is gone"
        );
        assert!(!shown(&v));
    }

    fn view(m: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut v = RepoView::new(
            RepoId::new(),
            "r".into(),
            "/r".into(),
            None,
            Pool::new(rt.handle().clone()),
            Bus::new(),
            crate::testing::wiring(),
        );
        v.model = m;
        (v, rt)
    }

    fn messages(v: &RepoView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        act(&mut ui);
        ui.into_messages().collect()
    }

    #[test]
    fn presses_on_a_row_preview_pin_and_open_the_menu() {
        let (v, _rt) = view(listed());
        let press = messages(&v, |ui| {
            ui.click("c.txt").unwrap();
        });
        assert!(
            press
                .iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::OpenFile(p)) if p == "c.txt")),
            "{press:?}"
        );
        let twice = messages(&v, |ui| {
            ui.click("c.txt").unwrap();
            ui.click("c.txt").unwrap();
        });
        assert!(
            twice
                .iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::PinFile(p)) if p == "c.txt")),
            "{twice:?}"
        );
        let folder = messages(&v, |ui| {
            ui.click("src").unwrap();
        });
        assert!(
            folder
                .iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::ExpandDir(p)) if p == "src"))
        );
        let right = messages(&v, |ui| {
            let at = ui.find("letters.txt").unwrap();
            let p = iced_test::selector::Bounded::visible_bounds(&at)
                .unwrap()
                .center();
            ui.point_at(p);
            ui.simulate([iced::Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Right,
            ))]);
        });
        assert!(
            right.iter().any(|m| matches!(
                m,
                Msg::Model(model::Msg::ExplorerMenu { path: Some(p), .. }) if p == "letters.txt"
            )),
            "{right:?}"
        );
    }

    #[test]
    fn a_right_press_below_the_rows_opens_the_root_menu() {
        let (v, _rt) = view(listed());
        let msgs = messages(&v, |ui| {
            ui.point_at(iced::Point::new(100.0, 700.0));
            ui.simulate([iced::Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Right,
            ))]);
        });
        assert!(
            msgs.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::ExplorerMenu { path: None, .. }))),
            "{msgs:?}"
        );
    }

    #[test]
    fn the_prompt_notice_question_and_menu_are_drawn() {
        let mut m = listed();
        m.update(model::Msg::NewFile);
        m.update(model::Msg::PromptEdit("new.rs".into()));
        m.explorer.notice = Some("x already exists".into());
        m.explorer.confirm_delete = Some("c.txt".into());
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(ui.find("new.rs").is_ok(), "the prompt in place");
        assert!(ui.find("x already exists").is_ok());
        assert!(ui.find("Delete c.txt for good?").is_ok());
        ui.click("Delete").unwrap();
        assert!(
            ui.into_messages()
                .any(|m| matches!(m, Msg::Model(model::Msg::ConfirmDelete(true))))
        );
        let mut m = listed();
        m.update(model::Msg::ExplorerMenu {
            path: Some("c.txt".into()),
            at: (10.0, 10.0),
        });
        let (v, _rt) = view(m);
        let menu = v.explorer_menu_view(Look::DEFAULT).unwrap();
        let mut ui = crate::testing::simulator(menu);
        assert!(ui.find("Open in Terminal").is_ok());
        ui.click("Copy Relative Path").unwrap();
        assert!(ui.into_messages().any(|m| matches!(
            m,
            Msg::Model(model::Msg::ExplorerPick(
                model::explorer_menu::Act::CopyRelative
            ))
        )));
        let (closed, _rt) = view(listed());
        assert!(closed.explorer_menu_view(Look::DEFAULT).is_none());
    }

    #[test]
    fn the_changes_menu_over_the_window_sends_its_pick() {
        let mut m = listed();
        m.update(model::Msg::ChangesMenu {
            target: model::ChangesTarget::Row {
                section: model::Section::Untracked,
                path: "c.txt".into(),
            },
            at: (10.0, 10.0),
        });
        let (v, _rt) = view(m);
        let menu = v.changes_menu_view(Look::DEFAULT).unwrap();
        let mut ui = crate::testing::simulator(menu);
        ui.click("Why did this change?").unwrap();
        assert!(ui.into_messages().any(|m| matches!(
            m,
            Msg::Model(model::Msg::ChangesPick(model::ChangesAct::Why))
        )));
        let (closed, _rt) = view(listed());
        assert!(closed.changes_menu_view(Look::DEFAULT).is_none());
    }

    #[test]
    fn rows_draw_their_guides_dot_and_tooltip() {
        let mut m = listed();
        let doc = m.explorer.doc.get().unwrap();
        let mut rows = doc.rows.clone();
        rows[0].id.mark = Some(Mark::Modified);
        rows[0].id.counts = Some(Counts {
            modified: 1,
            ..Counts::default()
        });
        rows.push(Row {
            id: ExplorerId {
                path: "src/deep.rs".into(),
                dir: false,
                ignored: false,
                lossy: true,
                mark: Some(Mark::Added),
                counts: None,
            },
            label: "deep.rs".into(),
            depth: 2,
            has_children: false,
            expanded: false,
        });
        let seq = doc.seq + 1;
        m.update(model::Msg::ExplorerLaid(
            1,
            Arc::new(model::ExplorerDoc { seq, rows }),
        ));
        m.explorer.selected = Some("src/deep.rs".into());
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(ui.find("deep.rs · not UTF-8").is_ok());
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok(), "drawn");
        let lossy = messages(&v, |ui| {
            ui.click("deep.rs · not UTF-8").unwrap();
        });
        assert!(
            !lossy
                .iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::OpenFile(_)))),
            "{lossy:?}"
        );
    }

    #[test]
    fn typing_in_the_prompt_sends_its_text_and_the_tab_has_no_header() {
        let mut m = listed();
        m.update(model::Msg::NewFile);
        let (v, _rt) = view(m);
        let sent = messages(&v, |ui| {
            ui.click("file name").unwrap();
            ui.typewrite("n");
        });
        let edit = |m: &Msg| matches!(m, Msg::Model(model::Msg::PromptEdit(t)) if t == "n");
        assert!(sent.iter().any(edit), "{sent:?}");
        let (v, _rt) = view(listed());
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        for gone in ["Explorer", "Show ignored", "Show Ignored Files"] {
            assert!(ui.find(gone).is_err(), "{gone}: the pane header holds it");
        }
    }

    #[test]
    fn the_ignored_eye_is_open_while_shown_and_crossed_while_hidden() {
        let mut m = listed();
        m.explorer.show_ignored = true;
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.workspace(Look::DEFAULT));
        assert!(ui.find(crate::testing::ph(Ui::Eye).as_str()).is_ok());
        assert!(ui.find(crate::testing::ph(Ui::EyeSlash).as_str()).is_err());
    }

    #[test]
    fn the_pane_header_holds_the_ignored_eye_and_the_graph_and_no_dots() {
        let mut m = listed();
        m.explorer.show_ignored = false;
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.workspace(Look::DEFAULT));
        assert!(ui.find(crate::testing::ph(Ui::DotsThree).as_str()).is_err());
        assert!(
            ui.find(crate::testing::ph(Ui::Eye).as_str()).is_err(),
            "hidden: the crossed eye"
        );
        ui.click(crate::testing::ph(Ui::EyeSlash).as_str()).unwrap();
        ui.click(crate::testing::ph(Ui::GitCommit).as_str())
            .unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        assert!(
            matches!(
                sent[..],
                [
                    Msg::Model(model::Msg::ToggleIgnored),
                    Msg::Model(model::Msg::History(model::HistoryMsg::Open { head: false })),
                ]
            ),
            "{sent:?}"
        );
        let mut m = listed();
        m.workspace = model::WorkspaceTab::Sessions;
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.workspace(Look::DEFAULT));
        for icon in [Ui::Eye, Ui::EyeSlash, Ui::GitCommit] {
            assert!(ui.find(crate::testing::ph(icon).as_str()).is_err());
        }
    }

    #[test]
    fn a_selected_child_lights_its_guide_and_the_tooltip_box_is_drawn() {
        let mut m = listed();
        let doc = m.explorer.doc.get().unwrap();
        let mut rows = doc.rows.clone();
        rows.truncate(1);
        rows[0].has_children = true;
        rows[0].expanded = true;
        rows.push(Row {
            id: id_at("src/a.rs"),
            label: "a.rs".into(),
            depth: 1,
            has_children: false,
            expanded: false,
        });
        let seq = doc.seq + 1;
        m.update(model::Msg::ExplorerLaid(
            1,
            Arc::new(model::ExplorerDoc { seq, rows }),
        ));
        m.explorer.selected = Some("src/a.rs".into());
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        let tip = tip_box(Look::DEFAULT, "a tip".into());
        assert!(
            crate::testing::simulator(tip)
                .snapshot(&iced::Theme::Dark)
                .is_ok()
        );
        assert_eq!(row_index(Line::Prompt { depth: 0 }), usize::MAX);
    }

    fn id_at(path: &str) -> ExplorerId {
        ExplorerId {
            path: path.into(),
            ..id(false, None, false)
        }
    }

    #[test]
    fn a_new_folder_and_a_rename_ask_for_their_own_kind_of_name() {
        let mut m = listed();
        m.explorer.prompt = Some(Prompt {
            kind: PromptKind::NewFolder,
            dir: String::new(),
            target: String::new(),
            text: String::new(),
        });
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(
            ui.find("folder name").is_ok(),
            "a folder is named, not a file"
        );
        assert!(ui.find("file name").is_err());
        let mut m = listed();
        m.explorer.prompt = Some(Prompt {
            kind: PromptKind::Rename,
            dir: String::new(),
            target: "c.txt".into(),
            text: String::new(),
        });
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(ui.find("new name").is_ok(), "the renamed row is the field");
    }

    #[test]
    fn a_prompt_line_without_a_prompt_is_an_empty_row_of_the_list_height() {
        let l = Look::DEFAULT;
        let rows: [Row<ExplorerId>; 0] = [];
        let ctx = Ctx {
            l,
            rows: &rows,
            selected: None,
            hovered: None,
            focused: false,
            strong: None,
            live: true,
            prompt: None,
            committed: &HashMap::new(),
        };
        let el = line_view(&ctx, Line::Prompt { depth: 0 });
        let size = el.as_widget().size();
        assert_eq!(size.height, iced::Length::Fixed(l.row_h()));
    }

    #[test]
    fn a_listing_error_an_empty_directory_and_a_failed_start_are_each_said() {
        let mut m = listed();
        m.explorer.error = Some(model::ErrorCard::plain("Cannot list", "acme: no access"));
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(ui.find("Cannot list").is_ok());
        let mut m = listed();
        let fx = m.update(model::Msg::Listed(
            2,
            1,
            String::new(),
            Ok(Some(Arc::new(Vec::new()))),
        ));
        for e in fx {
            if let Effect::LayoutExplorer(input) = e {
                let doc = model::layout(&input);
                m.update(model::Msg::ExplorerLaid(input.generation, Arc::new(doc)));
            }
        }
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(ui.find("empty directory").is_ok(), "no rows, no prompt");
        let mut m = listed();
        m.snapshot = None;
        m.start_failed = true;
        let (v, _rt) = view(m);
        let mut ui = crate::testing::simulator(v.explorer_view(Look::DEFAULT));
        assert!(ui.find("no repository").is_ok());
    }

    #[test]
    fn the_row_menus_hover_and_dismiss_reach_the_model() {
        let at = iced::Point::new(20.0, 20.0);
        let sim = |el| crate::testing::simulator::<Msg>(el);
        let mut explorer = listed();
        explorer.update(model::Msg::ExplorerMenu {
            path: Some("c.txt".into()),
            at: (at.x, at.y),
        });
        let (v, _rt) = view(explorer);
        let mut ui = sim(v.explorer_menu_view(Look::DEFAULT).unwrap());
        ui.point_at(iced::Point::new(700.0, 500.0));
        ui.simulate(iced_test::simulator::click());
        assert!(
            ui.into_messages()
                .any(|m| matches!(m, Msg::Model(model::Msg::Escape))),
            "a press outside the menu closes it"
        );
        let mut ui = sim(v.explorer_menu_view(Look::DEFAULT).unwrap());
        ui.point_at(iced::Point::new(60.0, 29.0));
        ui.simulate([iced::Event::Mouse(mouse::Event::CursorMoved {
            position: iced::Point::new(60.0, 29.0),
        })]);
        assert!(
            ui.into_messages()
                .any(|m| matches!(m, Msg::Model(model::Msg::MenuHover(_)))),
            "the pointer over a row moves the menu's cursor"
        );
        let mut changes = listed();
        changes.update(model::Msg::ChangesMenu {
            target: model::ChangesTarget::Row {
                section: model::Section::Untracked,
                path: "c.txt".into(),
            },
            at: (at.x, at.y),
        });
        let (v, _rt) = view(changes);
        let mut ui = sim(v.changes_menu_view(Look::DEFAULT).unwrap());
        ui.point_at(iced::Point::new(700.0, 500.0));
        ui.simulate(iced_test::simulator::click());
        assert!(
            ui.into_messages()
                .any(|m| matches!(m, Msg::Model(model::Msg::Escape)))
        );
    }
}
