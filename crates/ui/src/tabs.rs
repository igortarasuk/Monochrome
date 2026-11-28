use mono_core::layout::splits::{Axis, Dir, Edge, Splits};
use serde::{Deserialize, Serialize};

use crate::icons::Icon;
use crate::icons::ui::Ui;
use crate::layout::chars_in;
use crate::pages::Page;
use crate::views::repo::diff::DiffKey;
use crate::views::repo::model::short_id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabIcon {
    File(Icon),
    Glyph(Ui),
}

pub(crate) fn page_glyph(page: Page) -> Ui {
    match page {
        Page::Board => Ui::SquaresFour,
        Page::Infra => Ui::HardDrives,
        Page::Vault => Ui::Vault,
        Page::Skills => Ui::Lightbulb,
        Page::Audit => Ui::ShieldCheck,
        Page::Calendar => Ui::CalendarBlank,
        Page::Search => Ui::MagnifyingGlass,
        Page::Monos => Ui::Robot,
        Page::Memory => Ui::Diamond,
        Page::Notes => Ui::Notepad,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Tab {
    File(String),
    Diff(DiffKey),
    Page(Page),
    Search,
    Preview(String),
    History,
    Session,
}

impl Tab {
    pub(crate) fn title(&self) -> String {
        let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_owned();
        match self {
            Tab::File(p) | Tab::Diff(DiffKey::Path { path: p, .. }) => name(p),
            Tab::Diff(DiffKey::Commit(id)) => short_id(id),
            Tab::Diff(DiffKey::CommitFile { id, path }) => {
                format!("{} {}", short_id(id), name(path))
            }
            Tab::Diff(DiffKey::Session(id)) => {
                let hex = id.0.simple().to_string();
                format!("Review {}", &hex[hex.len() - 8..])
            }
            Tab::Diff(DiffKey::Changes) => "Changes".to_owned(),
            Tab::History => "History".to_owned(),
            Tab::Page(p) => p.name().to_owned(),
            Tab::Search => "Project Search".to_owned(),
            Tab::Preview(p) => format!("Preview {}", name(p)),
            Tab::Session => "Sessions".to_owned(),
        }
    }
}

pub(crate) const TAB_MIN: f32 = 120.0;
pub(crate) const TAB_MAX: f32 = 240.0;
pub(crate) const TAB_PAD: f32 = 12.0;
pub(crate) const CLOSE_HIT: f32 = 20.0;
pub(crate) const TAB_GAP: f32 = crate::theme::MAX_PAD;
pub(crate) const TAB_SPACING: f32 = 1.0;

pub(crate) fn tab_height(l: crate::theme::Look) -> f32 {
    l.tab()
}

fn tab_chrome(icon_w: f32) -> f32 {
    2.0 * TAB_PAD + icon_w + 2.0 * TAB_GAP + CLOSE_HIT
}

#[allow(clippy::cast_precision_loss, reason = "a title is a few words")]
pub(crate) fn tab_width(chars: usize, size: f32, icon_w: f32) -> f32 {
    (tab_chrome(icon_w) + chars as f32 * size * 0.6).clamp(TAB_MIN, TAB_MAX)
}

pub(crate) fn title_room(size: f32, icon_w: f32) -> usize {
    chars_in(TAB_MAX - tab_chrome(icon_w), size)
}

pub(crate) const TITLE_FLOOR: usize = 4;

#[allow(clippy::cast_precision_loss, reason = "a title is a few words")]
pub(crate) fn tab_floor(chars: usize, size: f32, icon_w: f32) -> f32 {
    tab_chrome(icon_w) + chars.min(TITLE_FLOOR + 1) as f32 * size * 0.6
}

pub(crate) fn title_chars(width: f32, size: f32, icon_w: f32) -> usize {
    chars_in(width - tab_chrome(icon_w) + 0.5, size)
}

#[allow(clippy::cast_precision_loss, reason = "a strip holds a few dozen tabs")]
pub(crate) fn fit_widths(natural: &[f32], floors: &[f32], room: f32, gap: f32) -> Vec<f32> {
    let gaps = gap * natural.len() as f32;
    let total = |cap: f32| {
        natural
            .iter()
            .zip(floors)
            .map(|(w, f)| w.min(cap).max(*f))
            .sum::<f32>()
            + gaps
    };
    if total(f32::MAX) <= room {
        return natural.to_vec();
    }
    let (mut lo, mut hi) = (0.0_f32, natural.iter().fold(0.0_f32, |a, b| a.max(*b)));
    for _ in 0..32 {
        let mid = f32::midpoint(lo, hi);
        if total(mid) <= room {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    natural
        .iter()
        .zip(floors)
        .map(|(w, f)| w.min(lo).max(*f).floor())
        .collect()
}

pub(crate) fn elide_middle(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let tail = (max - 1) / 2;
    let head = max - 1 - tail;
    let start: String = s.chars().take(head).collect();
    let end: String = s.chars().skip(n - tail).collect();
    format!("{start}…{end}")
}

pub(crate) fn close_rect(w: f32, h: f32) -> iced::Rectangle {
    iced::Rectangle {
        x: w - TAB_PAD - CLOSE_HIT,
        y: (h - CLOSE_HIT) / 2.0,
        width: CLOSE_HIT,
        height: CLOSE_HIT,
    }
}

pub(crate) fn reveal_offset(widths: &[f32], active: usize, offset: f32, view: f32) -> Option<f32> {
    let w = *widths.get(active)?;
    let starts: Vec<f32> = widths
        .iter()
        .scan(0.0, |at, w| {
            let s = *at;
            *at += w + TAB_SPACING;
            Some(s)
        })
        .collect();
    let start = starts[active];
    let end = start + w;
    if start < offset {
        Some(start)
    } else if end > offset + view {
        let fits = starts[..=active].iter().find(|s| **s >= end - view);
        Some(fits.copied().unwrap_or(start))
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SplitAct {
    Split(Axis),
    SplitBefore(Axis),
    Zoom,
    Focus(Dir),
    MoveTab(Dir),
    CloseGroup,
    Resize { split: u32, first: f32, total: f32 },
    Press { group: u32, ix: usize },
    Drop(Option<(u32, Edge)>),
    FocusGroup(u32),
    Close { group: u32, ix: usize },
    CloseOthers { group: u32, ix: usize },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Tabs {
    splits: Splits<Tab>,
    page: Option<Tab>,
    drag: Option<(u32, Tab)>,
    preview: Option<Tab>,
    zoomed: Option<u32>,
}

impl Tabs {
    pub(crate) fn open(&mut self, tab: Tab) -> bool {
        if matches!(tab, Tab::Page(_)) {
            self.page = Some(tab);
            return false;
        }
        self.page = None;
        let opened = self.splits.open(tab);
        self.tidy();
        opened
    }

    pub(crate) fn open_preview(&mut self, tab: Tab) -> Option<Tab> {
        if matches!(tab, Tab::Page(_)) || self.shows(&tab) {
            self.open(tab);
            return None;
        }
        let old = self.preview.take();
        self.open(tab.clone());
        self.preview = Some(tab);
        let focus = self.splits.focus();
        let old = old.filter(|o| self.splits.find(o) == Some(focus))?;
        self.close(&old);
        Some(old)
    }

    pub(crate) fn rename(&mut self, f: impl Fn(&Tab) -> Option<Tab>) {
        self.splits.map_tabs(&f);
        if let Some(new) = self.preview.as_ref().and_then(&f) {
            self.preview = Some(new);
        }
        if let Some((group, new)) = self.drag.as_ref().and_then(|(g, t)| Some((*g, f(t)?))) {
            self.drag = Some((group, new));
        }
    }

    pub(crate) fn replace_in(&mut self, group: u32, from: &Tab, to: Tab) -> bool {
        if !self.splits.replace_in(group, from, to) {
            return false;
        }
        self.pin(from);
        self.page = None;
        self.tidy();
        true
    }

    pub(crate) fn pin(&mut self, tab: &Tab) {
        if self.preview.as_ref() == Some(tab) {
            self.preview = None;
        }
    }

    pub(crate) fn is_preview(&self, tab: &Tab) -> bool {
        self.preview.as_ref() == Some(tab)
    }

    pub(crate) fn zoomed(&self) -> Option<u32> {
        self.zoomed
    }

    fn tidy(&mut self) {
        if self.preview.as_ref().is_some_and(|t| !self.shows(t)) {
            self.preview = None;
        }
        if self.zoomed.is_some_and(|g| g != self.splits.focus()) {
            self.zoomed = None;
        }
    }

    pub(crate) fn focus(&mut self, tab: &Tab) -> bool {
        if matches!(tab, Tab::Page(_)) {
            self.page = Some(tab.clone());
            return true;
        }
        let Some(group) = self.splits.find(tab) else {
            return false;
        };
        let ix = self
            .splits
            .group(group)
            .and_then(|g| g.tabs.iter().position(|t| t == tab))
            .unwrap_or(0);
        self.page = None;
        let shown = self.splits.activate(group, ix);
        self.tidy();
        shown
    }

    pub(crate) fn close(&mut self, tab: &Tab) -> Option<&Tab> {
        if matches!(tab, Tab::Page(_)) {
            if self.page.as_ref() == Some(tab) {
                self.page = None;
            }
            return self.active();
        }
        if let Some(group) = self.splits.find(tab)
            && let Some(ix) = self
                .splits
                .group(group)
                .and_then(|g| g.tabs.iter().position(|t| t == tab))
        {
            self.splits.close_tab(group, ix);
        }
        self.tidy();
        self.active()
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&Tab) -> bool) {
        self.splits.retain(keep);
        self.tidy();
    }

    pub(crate) fn active(&self) -> Option<&Tab> {
        self.page
            .as_ref()
            .or_else(|| self.splits.focused().active_tab())
    }

    #[cfg(test)]
    pub(crate) fn list(&self) -> &[Tab] {
        &self.splits.focused().tabs
    }

    pub(crate) fn focus_group(&self) -> u32 {
        self.splits.focus()
    }

    pub(crate) fn focus_in(&mut self, group: u32) -> bool {
        let known = self.splits.set_focus(group);
        if known {
            self.page = None;
        }
        self.tidy();
        known
    }

    pub(crate) fn shows(&self, tab: &Tab) -> bool {
        self.splits.find(tab).is_some()
    }

    pub(crate) fn layout(&self) -> &Splits<Tab> {
        &self.splits
    }

    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(crate) fn restore(&mut self, splits: Splits<Tab>) -> bool {
        let fresh = self.splits.groups().iter().all(|g| g.tabs.is_empty());
        if fresh {
            self.splits = splits;
            self.tidy();
        }
        fresh
    }

    pub(crate) fn act(&mut self, act: SplitAct) -> Vec<Tab> {
        let mut closed = Vec::new();
        match act {
            SplitAct::Split(axis) => {
                self.page = None;
                self.splits.split(axis);
            }
            SplitAct::SplitBefore(axis) => {
                self.page = None;
                let origin = self.splits.focus();
                let new = self.splits.split(axis);
                let edge = match axis {
                    Axis::Row => Edge::Left,
                    Axis::Column => Edge::Top,
                };
                if new != origin && self.splits.group(new).is_some_and(|g| !g.tabs.is_empty()) {
                    self.splits.drop_on_edge(new, 0, origin, edge);
                }
            }
            SplitAct::Zoom => {
                self.zoomed = match self.zoomed {
                    Some(_) => None,
                    None => Some(self.splits.focus()),
                };
            }
            SplitAct::Focus(dir) => {
                if self.splits.focus_neighbour(dir) {
                    self.page = None;
                }
            }
            SplitAct::MoveTab(dir) => {
                if self.page.is_none() {
                    self.splits.move_tab(dir);
                }
            }
            SplitAct::CloseGroup => closed = self.splits.close_group(self.splits.focus()),
            SplitAct::Resize {
                split,
                first,
                total,
            } => {
                self.splits
                    .resize(split, first, total, crate::widgets::splits::MIN_PANE);
            }
            SplitAct::Press { group, ix } => {
                if self.splits.activate(group, ix) {
                    self.page = None;
                    self.drag = self
                        .splits
                        .focused()
                        .active_tab()
                        .map(|t| (group, t.clone()));
                }
            }
            SplitAct::Drop(zone) => {
                if let (Some((from, tab)), Some((onto, edge))) = (self.drag.take(), zone)
                    && let Some(ix) = self
                        .splits
                        .group(from)
                        .and_then(|g| g.tabs.iter().position(|t| *t == tab))
                {
                    self.splits.drop_on_edge(from, ix, onto, edge);
                }
            }
            SplitAct::FocusGroup(group) => {
                self.focus_in(group);
            }
            SplitAct::Close { group, ix } => closed.extend(self.splits.close_tab(group, ix)),
            SplitAct::CloseOthers { group, ix } => {
                let keep = self
                    .splits
                    .group(group)
                    .and_then(|g| g.tabs.get(ix))
                    .cloned();
                if let Some(keep) = keep {
                    self.page = None;
                    while let Some(at) = self
                        .splits
                        .group(group)
                        .and_then(|g| g.tabs.iter().position(|t| *t != keep))
                    {
                        closed.extend(self.splits.close_tab(group, at));
                    }
                    self.splits.activate(group, 0);
                }
            }
        }
        self.tidy();
        closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::repo::model::Section;
    use mono_core::layout::splits::Node;

    fn diff(p: &str) -> Tab {
        Tab::Diff(DiffKey::Path {
            section: Section::Unstaged,
            path: p.into(),
        })
    }

    #[test]
    fn titles() {
        let file = Tab::File("src/main.rs".into());
        assert_eq!(file.title(), "main.rs");
        assert_eq!(diff("a/b.rs").title(), "b.rs");
        let commit = Tab::Diff(DiffKey::Commit("0123456789abcdef".into()));
        let file = Tab::Diff(DiffKey::CommitFile {
            id: "0123456789abcdef".into(),
            path: "docs/guide.md".into(),
        });
        assert_eq!(file.title(), "0123456 guide.md");
        assert_eq!(Tab::History.title(), "History");
        assert_eq!(commit.title(), "0123456");
        assert_eq!(Tab::Page(Page::Board).title(), "Board");
        let id = mono_core::domain::SessionId::parse("00000000-0000-7000-8000-00000a0b0c0d");
        let id = id.unwrap();
        let review = Tab::Diff(DiffKey::Session(id));
        assert_eq!(review.title(), "Review 0a0b0c0d", "the slot's eight hex");
    }

    #[test]
    fn the_search_tab_is_one_tab_found_again_and_not_a_preview() {
        let search = Tab::Search;
        assert_eq!(search.title(), "Project Search");
        let mut t = Tabs::default();
        assert!(t.open(Tab::Search));
        t.open(diff("a"));
        assert!(!t.open(Tab::Search), "reopened in place, not twice");
        assert_eq!(t.active(), Some(&Tab::Search));
        assert_eq!(t.list().iter().filter(|x| **x == Tab::Search).count(), 1);
        assert!(!t.is_preview(&Tab::Search));
    }

    #[test]
    fn opening_an_open_thing_focuses_it() {
        let mut t = Tabs::default();
        assert!(t.open(diff("a")));
        assert!(t.open(Tab::File("b".into())));
        assert!(!t.open(diff("a")), "already open");
        assert_eq!(t.list().len(), 2);
        assert_eq!(t.active(), Some(&diff("a")));
        assert!(!t.open(Tab::Page(Page::Vault)));
        assert_eq!(t.list().len(), 2);
        assert_eq!(t.active(), Some(&Tab::Page(Page::Vault)));
    }

    #[test]
    fn focus_needs_an_open_tab_or_a_page() {
        let mut t = Tabs::default();
        assert!(!t.focus(&diff("a")));
        assert_eq!(t.active(), None);
        t.open(diff("a"));
        t.open(diff("b"));
        assert!(t.focus(&diff("a")));
        assert_eq!(t.active(), Some(&diff("a")));
        assert!(t.focus(&Tab::Page(Page::Audit)));
        assert!(t.focus(&diff("b")));
        assert_eq!(t.active(), Some(&diff("b")));
        t.close(&Tab::Page(Page::Board));
        assert_eq!(t.active(), Some(&diff("b")), "closing a page not shown");
    }

    #[test]
    fn split_acts_change_the_groups() {
        let mut t = Tabs::default();
        t.open(diff("a"));
        t.open(diff("b"));
        assert!(t.act(SplitAct::Split(Axis::Row)).is_empty());
        assert_eq!(t.layout().groups().len(), 2);
        let right = t.focus_group();
        t.act(SplitAct::Focus(Dir::Left));
        assert_ne!(t.focus_group(), right);
        t.act(SplitAct::MoveTab(Dir::Right));
        assert_eq!(t.layout().group(right).unwrap().tabs, [diff("b")]);
        assert_eq!(t.layout().groups()[0].tabs, [diff("a")]);
        let left = t.layout().groups()[0].id;
        t.act(SplitAct::Press { group: left, ix: 0 });
        assert!(t.dragging());
        t.act(SplitAct::Drop(Some((right, Edge::Bottom))));
        assert!(!t.dragging());
        assert_eq!(
            t.layout().groups().len(),
            2,
            "the emptied left group closed"
        );
        let g = t.focus_group();
        t.act(SplitAct::Press { group: g, ix: 0 });
        t.act(SplitAct::Drop(None));
        assert_eq!(t.layout().groups().len(), 2);
        let Node::Split { id, .. } = t.layout().root() else {
            panic!()
        };
        t.act(SplitAct::Resize {
            split: *id,
            first: 300.0,
            total: 1000.0,
        });
        let closed = t.act(SplitAct::CloseGroup);
        assert!(!closed.is_empty());
        let g = t.focus_group();
        t.act(SplitAct::FocusGroup(g));
        let closed = t.act(SplitAct::Close { group: g, ix: 0 });
        assert_eq!(closed.len(), 1);
        t.open(diff("c"));
        t.open(Tab::Page(Page::Board));
        t.act(SplitAct::MoveTab(Dir::Right));
        assert_eq!(t.active(), Some(&Tab::Page(Page::Board)));
    }

    #[test]
    fn a_renamed_tab_is_renamed_in_a_drag_too() {
        let mut t = Tabs::default();
        t.open(diff("a"));
        t.open(diff("b"));
        t.act(SplitAct::Split(Axis::Row));
        let right = t.focus_group();
        t.act(SplitAct::Focus(Dir::Left));
        let left = t.focus_group();
        t.act(SplitAct::Press { group: left, ix: 0 });
        assert!(t.dragging());
        t.rename(|tab| (*tab == diff("a")).then(|| diff("z")));
        t.act(SplitAct::Drop(Some((right, Edge::Right))));
        let all: Vec<Tab> = t
            .layout()
            .groups()
            .iter()
            .flat_map(|g| g.tabs.clone())
            .collect();
        assert!(
            all.contains(&diff("z")) && !all.contains(&diff("a")),
            "{all:?}"
        );
    }

    #[test]
    fn a_dragged_tab_closed_before_the_drop_moves_nothing() {
        let mut t = Tabs::default();
        t.open(diff("a"));
        t.open(diff("b"));
        t.open(diff("c"));
        t.act(SplitAct::Split(Axis::Row));
        let right = t.focus_group();
        t.act(SplitAct::Focus(Dir::Left));
        let left = t.focus_group();
        t.act(SplitAct::Press { group: left, ix: 0 });
        t.close(&diff("a"));
        t.act(SplitAct::Drop(Some((right, Edge::Right))));
        let shape: Vec<Vec<Tab>> = t.layout().groups().iter().map(|g| g.tabs.clone()).collect();
        assert_eq!(
            shape,
            [vec![diff("b"), diff("c")], vec![diff("c")]],
            "b was never dragged"
        );
    }

    #[test]
    fn a_stored_layout_is_taken_only_before_tabs_are_opened() {
        let mut stored = Tabs::default();
        stored.open(diff("x"));
        stored.act(SplitAct::Split(Axis::Column));
        let mut t = Tabs::default();
        assert!(t.restore(stored.layout().clone()));
        assert_eq!(t.layout().groups().len(), 2);
        let mut busy = Tabs::default();
        busy.open(diff("y"));
        assert!(!busy.restore(stored.layout().clone()));
        assert_eq!(busy.list(), [diff("y")]);
    }

    #[test]
    fn groups_focus_and_show_their_tabs() {
        let mut t = Tabs::default();
        t.open(diff("a"));
        assert_eq!(t.focus_group(), 0);
        assert!(t.shows(&diff("a")) && !t.shows(&diff("z")));
        t.open(Tab::Page(Page::Board));
        assert!(t.focus_in(0), "a press in a group");
        assert_eq!(t.active(), Some(&diff("a")), "the page is left");
        assert!(!t.focus_in(7));
    }

    #[test]
    fn closing_the_active_tab_focuses_a_neighbour() {
        let mut t = Tabs::default();
        for p in ["a", "b", "c"] {
            t.open(diff(p));
        }
        t.focus(&diff("b"));
        assert_eq!(t.close(&diff("b")), Some(&diff("c")));
        assert_eq!(t.close(&diff("c")), Some(&diff("a")));
        t.open(diff("d"));
        assert_eq!(t.close(&diff("a")), Some(&diff("d")));
        assert_eq!(t.close(&diff("d")), None);
        assert!(t.list().is_empty());
        t.open(diff("e"));
        t.open(Tab::Page(Page::Board));
        assert_eq!(t.close(&Tab::Page(Page::Board)), Some(&diff("e")));
    }

    #[test]
    fn retain_drops_tabs_and_moves_the_focus() {
        let mut t = Tabs::default();
        t.open(diff("gone"));
        t.open(Tab::File("kept".into()));
        t.focus(&diff("gone"));
        t.retain(|tab| *tab != diff("gone"));
        assert_eq!(t.list(), [Tab::File("kept".into())]);
        assert_eq!(t.active(), Some(&Tab::File("kept".into())));
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "the widths compared are exact")]
    fn a_tab_is_between_its_minimum_and_maximum_width() {
        assert_eq!(tab_height(crate::theme::Look::DEFAULT), 34.0);
        let icon = 20.0;
        assert_eq!(tab_width(1, 13.0, icon), TAB_MIN, "a short title");
        assert_eq!(tab_width(200, 13.0, icon), TAB_MAX, "a long title");
        let mid = tab_width(12, 13.0, icon);
        assert!(mid > TAB_MIN && mid < TAB_MAX, "{mid}");
        assert_eq!(
            mid,
            2.0 * TAB_PAD + icon + 2.0 * TAB_GAP + CLOSE_HIT + 12.0 * 7.8
        );
        let room = title_room(13.0, icon);
        assert!(tab_width(room, 13.0, icon) <= TAB_MAX);
        assert!(tab_width(room, 13.0, icon) > TAB_MAX - 8.0);
        assert_eq!(tab_width(room + 1, 13.0, icon), TAB_MAX);
    }

    #[test]
    fn tabs_shrink_to_fit_the_room_but_keep_four_letters_of_a_title() {
        let icon = 21.0;
        let names = ["teleport-rescue", "ansible-prod", "zsh", "lint_view.rs"];
        let natural: Vec<f32> = names
            .iter()
            .map(|n| tab_width(n.len(), 13.0, icon))
            .collect();
        let floors: Vec<f32> = names
            .iter()
            .map(|n| tab_floor(n.len(), 13.0, icon))
            .collect();
        let roomy = fit_widths(&natural, &floors, 2000.0, TAB_SPACING);
        assert_eq!(roomy, natural, "room enough: natural widths");
        let tight = fit_widths(&natural, &floors, 500.0, TAB_SPACING);
        let used: f32 = tight.iter().map(|w| w + TAB_SPACING).sum();
        assert!(used <= 500.0, "the tabs fit: {tight:?}");
        assert!(
            tight.iter().zip(&natural).any(|(t, n)| t < n),
            "something shrank"
        );
        let none = fit_widths(&natural, &floors, 50.0, TAB_SPACING);
        for (w, n) in none.iter().zip(names) {
            let shown = elide_middle(n, title_chars(*w, 13.0, icon));
            assert!(
                shown.chars().filter(|c| *c != '…').count() >= TITLE_FLOOR.min(n.len()),
                "{n} shows {shown}"
            );
        }
    }

    #[test]
    fn a_long_title_is_cut_in_the_middle() {
        assert_eq!(elide_middle("main.rs", 7), "main.rs");
        assert_eq!(elide_middle("a_very_long_name.rs", 9), "a_ve…e.rs");
        assert_eq!(elide_middle("a_very_long_name.rs", 9).chars().count(), 9);
        assert_eq!(elide_middle("abcdef", 1), "…");
        assert_eq!(elide_middle("abcdef", 0), "");
        assert_eq!(
            elide_middle("ƒáĵľ_ďóŵĝýĵ.rs", 6),
            "ƒáĵ…rs",
            "chars, not bytes"
        );
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "the rectangle compared is exact")]
    fn the_close_mark_is_a_twenty_pixel_square_at_the_right() {
        let r = close_rect(160.0, 34.0);
        assert_eq!((r.width, r.height), (CLOSE_HIT, CLOSE_HIT));
        assert_eq!(r.x + r.width, 160.0 - TAB_PAD);
        assert_eq!(r.y, 7.0);
        assert!(r.contains(iced::Point::new(140.0, 17.0)));
        assert!(!r.contains(iced::Point::new(100.0, 17.0)));
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "the offsets compared are exact")]
    fn the_strip_scrolls_the_least_to_show_the_active_tab() {
        let w = [120.0, 120.0, 120.0, 120.0];
        assert_eq!(reveal_offset(&w, 0, 0.0, 300.0), None);
        assert_eq!(reveal_offset(&w, 2, 0.0, 300.0), Some(121.0));
        assert_eq!(reveal_offset(&w, 2, 121.0, 300.0), None);
        assert_eq!(reveal_offset(&w, 0, 121.0, 300.0), Some(0.0));
        assert_eq!(reveal_offset(&w, 2, 0.0, 250.0), Some(121.0));
        assert_eq!(reveal_offset(&w, 3, 0.0, 50.0), Some(363.0));
        assert_eq!(reveal_offset(&w, 9, 0.0, 300.0), None);
    }

    #[test]
    fn a_preview_tab_is_replaced_by_the_next_and_pinned_by_an_edit() {
        let file = |p: &str| Tab::File(p.into());
        let mut t = Tabs::default();
        t.open(diff("kept"));
        assert_eq!(t.open_preview(file("a")), None);
        assert!(t.is_preview(&file("a")));
        assert_eq!(t.open_preview(file("b")), Some(file("a")));
        assert_eq!(t.list(), [diff("kept"), file("b")]);
        assert!(t.is_preview(&file("b")) && !t.is_preview(&file("a")));
        assert_eq!(t.open_preview(diff("kept")), None);
        assert_eq!(t.active(), Some(&diff("kept")));
        assert!(t.is_preview(&file("b")));
        t.pin(&file("b"));
        assert!(!t.is_preview(&file("b")));
        assert_eq!(t.open_preview(file("c")), None);
        assert_eq!(t.list(), [diff("kept"), file("b"), file("c")]);
        t.close(&file("c"));
        assert!(!t.is_preview(&file("c")));
        assert_eq!(t.open_preview(file("d")), None);
        assert_eq!(t.list().len(), 3);
        let mut t = Tabs::default();
        t.open(diff("x"));
        t.act(SplitAct::Split(Axis::Row));
        t.act(SplitAct::Focus(Dir::Left));
        t.open_preview(file("f"));
        t.act(SplitAct::Focus(Dir::Right));
        assert_eq!(t.open_preview(file("g")), None);
        assert!(t.shows(&file("f")) && t.is_preview(&file("g")));
    }

    #[test]
    fn zoom_shows_the_focused_group_until_it_closes_or_loses_focus() {
        let mut t = Tabs::default();
        t.open(diff("a"));
        t.act(SplitAct::Split(Axis::Row));
        let right = t.focus_group();
        t.act(SplitAct::Zoom);
        assert_eq!(t.zoomed(), Some(right));
        t.act(SplitAct::Zoom);
        assert_eq!(t.zoomed(), None, "and back");
        t.act(SplitAct::Zoom);
        t.act(SplitAct::Focus(Dir::Left));
        assert_eq!(t.zoomed(), None, "the focus left it");
        t.act(SplitAct::Zoom);
        let left = t.focus_group();
        assert_eq!(t.zoomed(), Some(left));
        t.act(SplitAct::CloseGroup);
        assert_eq!(t.zoomed(), None, "its group closed");
    }

    #[test]
    fn split_before_puts_the_copy_left_or_above_and_focuses_it() {
        let mut t = Tabs::default();
        t.open(diff("a"));
        t.open(diff("b"));
        let origin = t.focus_group();
        t.act(SplitAct::SplitBefore(Axis::Row));
        let groups = t.layout().groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].tabs, [diff("b")], "the copy is first");
        assert_eq!(groups[1].id, origin);
        assert_eq!(groups[1].tabs, [diff("a"), diff("b")]);
        assert_eq!(t.focus_group(), groups[0].id);
        let Node::Split { axis, .. } = t.layout().root() else {
            panic!()
        };
        assert_eq!(*axis, Axis::Row);
        let mut up = Tabs::default();
        up.open(diff("a"));
        up.act(SplitAct::SplitBefore(Axis::Column));
        let Node::Split { axis, .. } = up.layout().root() else {
            panic!()
        };
        assert_eq!(*axis, Axis::Column);
        assert_eq!(up.layout().groups()[0].tabs, [diff("a")]);
        let mut empty = Tabs::default();
        empty.act(SplitAct::SplitBefore(Axis::Row));
        assert!(empty.layout().groups().iter().all(|g| g.tabs.is_empty()));
    }

    #[test]
    fn a_preview_tab_is_titled_by_its_file_and_one_per_file() {
        let p = Tab::Preview("docs/guide.md".into());
        assert_eq!(p.title(), "Preview guide.md");
        let mut t = Tabs::default();
        t.open(Tab::File("docs/guide.md".into()));
        assert!(t.open(p.clone()));
        assert!(!t.open(p.clone()), "focused, not opened twice");
        assert_eq!(t.list().iter().filter(|x| **x == p).count(), 1);
    }

    #[test]
    fn a_failed_replace_changes_nothing_and_a_good_one_clears_the_page() {
        let (a, b) = (Tab::File("a.rs".into()), Tab::File("b.rs".into()));
        let page = Tab::Page(crate::pages::Page::Board);
        let mut t = Tabs::default();
        t.open_preview(a.clone());
        t.focus(&page);
        assert!(
            !t.replace_in(0, &b, Tab::File("c.rs".into())),
            "no such tab"
        );
        assert_eq!(t.active(), Some(&page), "the page stays");
        assert!(!t.replace_in(9, &a, b.clone()), "no such group");
        assert!(t.is_preview(&a), "still the italic preview");
        assert!(t.replace_in(0, &a, b.clone()));
        assert_eq!(t.list(), [b]);
        assert!(!t.is_preview(&a));
        assert_ne!(t.active(), Some(&page));
    }
}
