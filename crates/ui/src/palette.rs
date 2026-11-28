use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use iced::{Element, Length};
use mono_core::domain::RepoId;

use crate::keymap::{self, Action};
use crate::kit::{self, popover, row::RowState};
use crate::theme::{self, Look, color};
use crate::widgets::virtual_list::{Port, VirtualList};

pub(crate) const INPUT_ID: &str = "palette-input";
const LIST_ID: &str = "palette-list";
pub(crate) const CARD_ID: &str = "palette";
pub(crate) const WIDTH: f32 = 560.0;
const DROP: f32 = 4.0;
const GAP: f32 = 4.0;

pub(crate) fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let wanted: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let mut score = 0;
    let mut want = wanted.iter().peekable();
    let mut prev_matched = false;
    let mut prev: Option<char> = None;
    let mut gap = 0;
    for c in candidate.chars() {
        let Some(w) = want.peek() else { break };
        let word_start = prev.is_none_or(|p| !p.is_alphanumeric());
        if c.to_lowercase().eq(std::iter::once(**w)) {
            score += 1;
            if prev_matched {
                score += 5;
            }
            if word_start {
                score += 8;
            }
            score -= gap.min(3);
            gap = 0;
            prev_matched = true;
            want.next();
        } else {
            prev_matched = false;
            if score > 0 {
                gap += 1;
            }
        }
        prev = Some(c);
    }
    want.peek().is_none().then_some(score)
}

pub(crate) fn filter<S: AsRef<str>>(query: &str, candidates: &[S]) -> Vec<usize> {
    let mut scored: Vec<(usize, i32)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(ix, c)| fuzzy_score(query, c.as_ref()).map(|s| (ix, s)))
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(ix, _)| ix).collect()
}

#[derive(Clone, Debug)]
struct Entry {
    action: Action,
    title: String,
    chord: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Actions,
    Projects,
}

#[derive(Debug)]
pub(crate) struct Palette {
    mode: Mode,
    entries: Vec<Entry>,
    titles: Vec<String>,
    query: String,
    enabled: Vec<bool>,
    matches: Vec<usize>,
    selected: usize,
    list: VirtualList,
}

impl Palette {
    pub(crate) fn new() -> Self {
        let mut palette = Self {
            mode: Mode::Actions,
            entries: Vec::new(),
            titles: Vec::new(),
            enabled: Vec::new(),
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            list: VirtualList::rows(LIST_ID),
        };
        palette.open(|_| true);
        palette
    }

    fn fill(&mut self, mode: Mode, entries: Vec<Entry>) {
        self.mode = mode;
        self.titles = entries.iter().map(|e| e.title.clone()).collect();
        self.entries = entries;
    }

    pub(crate) fn open(&mut self, enabled: impl Fn(Action) -> bool) {
        let entries = keymap::bindings()
            .into_iter()
            .map(|(action, chord)| Entry {
                action,
                title: action.title(),
                chord: chord.map(|c| c.label()).unwrap_or_default(),
            })
            .collect();
        self.fill(Mode::Actions, entries);
        self.enabled = self.entries.iter().map(|e| enabled(e.action)).collect();
        self.set_query(String::new());
    }

    pub(crate) fn open_projects(&mut self, projects: Vec<(RepoId, String)>) {
        let entries = projects
            .into_iter()
            .map(|(id, name)| Entry {
                action: Action::SelectProject(id),
                title: name,
                chord: String::new(),
            })
            .collect();
        self.fill(Mode::Projects, entries);
        self.enabled = vec![true; self.entries.len()];
        self.set_query(String::new());
    }

    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    #[cfg(test)]
    pub(crate) fn actions(&self) -> Vec<Action> {
        self.entries.iter().map(|e| e.action).collect()
    }

    #[cfg(test)]
    pub(crate) fn matching(&self) -> Vec<Action> {
        self.matches
            .iter()
            .map(|ix| self.entries[*ix].action)
            .collect()
    }

    pub(crate) fn set_query(&mut self, query: String) {
        self.matches = filter(&query, &self.titles);
        self.matches.retain(|ix| self.enabled[*ix]);
        self.query = query;
        self.selected = 0;
        // The first row is the selection: the list starts there too.
        drop(self.list.scroll_to_row::<()>(0, self.matches.len()));
    }

    /// A query typed in the open palette: also scrolls the list to its top,
    /// so the selected first row is the one on screen.
    pub(crate) fn typed<M: Send + 'static>(&mut self, query: String) -> iced::Task<M> {
        self.set_query(query);
        self.list.scroll_to_row(0, self.matches.len())
    }

    pub(crate) fn move_selection<M: Send + 'static>(&mut self, delta: isize) -> iced::Task<M> {
        if self.matches.is_empty() {
            return iced::Task::none();
        }
        let last = self.matches.len() - 1;
        self.selected = self.selected.saturating_add_signed(delta).min(last);
        self.list.reveal(self.selected, self.matches.len())
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
    }

    pub(crate) fn selected(&self) -> Option<Action> {
        self.matches
            .get(self.selected)
            .map(|ix| self.entries[*ix].action)
    }

    pub(crate) fn scrolled(&mut self, viewport: Port) {
        self.list.scrolled(viewport);
    }

    pub(crate) fn view<'a, M: Clone + 'a>(
        &'a self,
        l: Look,
        on_input: impl Fn(String) -> M + 'a,
        on_pick: impl Fn(Action) -> M + 'a,
        on_scroll: impl Fn(Port) -> M + 'a,
        close: M,
    ) -> Element<'a, M> {
        let on_input = std::rc::Rc::new(on_input);
        let on_pick = std::rc::Rc::new(on_pick);
        let on_scroll = std::rc::Rc::new(on_scroll);
        popover::centred(top(l), WIDTH, close, move |cap| {
            self.card(l, cap, on_input.clone(), &*on_pick, on_scroll.clone())
        })
    }

    fn card<'a, M: Clone + 'a>(
        &'a self,
        l: Look,
        cap: f32,
        on_input: std::rc::Rc<impl Fn(String) -> M + 'a>,
        on_pick: &dyn Fn(Action) -> M,
        on_scroll: std::rc::Rc<impl Fn(Port) -> M + 'a>,
    ) -> Element<'a, M> {
        let key = keymap::chord_for(Action::OpenPalette).map_or_else(String::new, |c| c.label());
        let hint = match self.mode() {
            Mode::Actions => format!("Action or command…  {key}"),
            Mode::Projects => "Project…".to_owned(),
        };
        let input = kit::input::input(l, INPUT_ID, None, &hint, &self.query, move |q| on_input(q));
        let rows = self.list.view(
            self.matches.len(),
            |ix| {
                let entry = &self.entries[self.matches[ix]];
                let state = RowState::of(ix == self.selected, true, false);
                entry_row(l, entry, state, on_pick(entry.action))
            },
            move |p| on_scroll(p),
        );
        let height = popover::list_height(l.row_h(), self.matches.len(), cap, chrome(l));
        let body = column![input, container(rows).height(height)].spacing(GAP);
        popover::card(l, CARD_ID, body, WIDTH, cap)
    }
}

pub(crate) fn top(l: Look) -> f32 {
    l.header() + DROP
}

pub(crate) fn chrome(l: Look) -> f32 {
    2.0 * popover::PAD + l.ctrl() + GAP
}

fn entry_row<'a, M: Clone + 'a>(
    l: Look,
    entry: &'a Entry,
    state: RowState,
    press: M,
) -> Element<'a, M> {
    let tones = kit::row::tones(state.selected(), true);
    let line = row![
        l.text(entry.title.as_str())
            .color(tones.label)
            .wrapping(Wrapping::None)
            .width(Length::Fill),
        l.text(entry.chord.as_str())
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
    ]
    .spacing(kit::row::GAP)
    .align_y(Vertical::Center);
    kit::row::list_button(l, line, state, Some(press))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;

    #[test]
    fn subsequence_matches_and_misses() {
        assert!(fuzzy_score("shrep", "Show Repo").is_some());
        assert!(fuzzy_score("SHOW", "Show Repo").is_some());
        assert!(fuzzy_score("show repo", "Show Repo").is_some());
        assert!(fuzzy_score("rs", "Show Repo").is_none());
        assert!(fuzzy_score("xyz", "Show Repo").is_none());
        assert_eq!(fuzzy_score("", "anything"), Some(0));
    }

    #[test]
    fn word_starts_and_runs_rank_higher() {
        let names = ["Assess", "Session", "Toggle frame-time HUD"];
        assert_eq!(filter("sess", &names), vec![1, 0]);
        assert_eq!(filter("hud", &names), vec![2]);
        let names = ["xvault", "Vault"];
        assert_eq!(filter("vault", &names), vec![1, 0]);
    }

    #[test]
    fn empty_query_keeps_order() {
        let names = ["b", "a", "c"];
        assert_eq!(filter("", &names), vec![0, 1, 2]);
    }

    #[test]
    fn accented_letters_match_case_insensitively() {
        assert!(fuzzy_score("řéð", "Řéðóźýťóříĵ").is_some());
    }

    #[test]
    fn palette_lists_every_keymap_action() {
        let palette = Palette::new();
        let listed = palette.actions();
        for (action, _) in keymap::bindings() {
            assert!(listed.contains(&action), "{action:?} missing");
        }
        assert_eq!(palette.matching(), listed);
    }

    #[test]
    fn typing_scrolls_the_list_back_to_the_selected_first_row() {
        let mut palette = Palette::new();
        palette.scrolled(Port {
            offset: 400.0,
            height: 200.0,
            width: 300.0,
            content: 2000.0,
        });
        assert!(palette.list.offset() > 0.0);
        let _: iced::Task<()> = palette.typed("a".into());
        assert_eq!(palette.selected(), palette.matching().first().copied());
        assert!(palette.list.offset() == 0.0, "the first row is in view");
        palette.scrolled(Port {
            offset: 400.0,
            height: 200.0,
            width: 300.0,
            content: 2000.0,
        });
        palette.open(|_| true);
        assert!(
            palette.list.offset() == 0.0,
            "a reopened palette starts at the top"
        );
    }

    #[test]
    fn query_selects_best_match_and_selection_clamps() {
        let mut palette = Palette::new();
        palette.set_query("open secrets".into());
        assert_eq!(palette.selected(), Some(Action::OpenPage(Page::Vault)));
        let _: iced::Task<()> = palette.move_selection(5);
        assert_eq!(palette.selected(), Some(Action::OpenPage(Page::Vault)));
        palette.set_query("zzzz".into());
        assert_eq!(palette.selected(), None);
        palette.open(|_| true);
        let _: iced::Task<()> = palette.move_selection(1);
        assert_eq!(palette.selected(), Some(palette.actions()[1]));
    }

    #[test]
    fn the_hint_names_the_palette_key() {
        let mut palette = Palette::new();
        palette.open(|_| true);
        let mut ui =
            crate::testing::simulator(palette.view(Look::DEFAULT, |_| None, Some, |_| None, None));
        assert!(
            ui.find(crate::keymap::keys("Action or command…  Ctrl+Shift+P"))
                .is_ok()
        );
    }

    #[test]
    fn the_selected_row_is_drawn_lit() {
        let mut palette = Palette::new();
        palette.open(|_| true);
        let mut ui =
            crate::testing::simulator(palette.view(Look::DEFAULT, |_| None, Some, |_| None, None));
        assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
    }

    #[test]
    fn disabled_actions_are_not_offered() {
        let mut palette = Palette::new();
        let hidden = Action::OpenPage(Page::Vault);
        palette.open(|a| a != hidden);
        assert!(!palette.matching().contains(&hidden));
        palette.set_query("secrets".into());
        assert_ne!(palette.selected(), Some(hidden));
        palette.open(|_| true);
        assert!(palette.matching().contains(&hidden));
    }

    #[test]
    fn the_projects_mode_lists_projects_and_picks_one() {
        let mut palette = Palette::new();
        let (a, b) = (RepoId::new(), RepoId::new());
        palette.open_projects(vec![(a, "ansible".into()), (b, "triton".into())]);
        assert_eq!(palette.mode(), Mode::Projects);
        assert_eq!(
            palette.matching(),
            [Action::SelectProject(a), Action::SelectProject(b)]
        );
        palette.set_query("tri".into());
        assert_eq!(palette.selected(), Some(Action::SelectProject(b)));
        let mut ui =
            crate::testing::simulator(palette.view(Look::DEFAULT, |_| None, Some, |_| None, None));
        assert!(
            ui.find("Project…").is_err(),
            "the query is shown, not the hint"
        );
        ui.click("triton").unwrap();
        assert!(
            ui.into_messages()
                .any(|m: Option<Action>| m == Some(Action::SelectProject(b)))
        );
        palette.open(|_| true);
        assert_eq!(palette.mode(), Mode::Actions);
        assert!(palette.matching().contains(&Action::OpenPalette));
    }

    #[test]
    fn the_palette_has_no_per_file_open_in_editor() {
        use crate::views::repo::model::RepoAction;
        let titles: Vec<_> = RepoAction::ALL.iter().map(|a| a.title()).collect();
        assert!(!titles.contains(&"Open in editor"), "{titles:?}");
    }

    #[test]
    fn every_repo_action_is_picked_from_the_palette() {
        use crate::views::repo::model::RepoAction;
        for a in RepoAction::ALL {
            let mut palette = Palette::new();
            palette.open(|_| true);
            let title = Action::Repo(a).title();
            palette.set_query(a.title().to_owned());
            let mut ui = crate::testing::simulator(palette.view(
                Look::DEFAULT,
                |_| None,
                Some,
                |_| None,
                None,
            ));
            ui.click(title.as_str()).unwrap();
            let picked: Vec<Option<Action>> = ui.into_messages().collect();
            assert!(picked.contains(&Some(Action::Repo(a))), "{a:?}: {picked:?}");
        }
    }

    #[test]
    fn typing_in_the_palette_sends_the_query_typed() {
        let mut palette = Palette::new();
        palette.open(|_| true);
        let el = palette.view(Look::DEFAULT, |q: String| Some(q), |_| None, |_| None, None);
        let mut ui = crate::testing::simulator(el);
        ui.click(crate::keymap::keys("Action or command…  Ctrl+Shift+P"))
            .unwrap();
        ui.typewrite("va");
        let sent: Vec<Option<String>> = ui.into_messages().collect();
        assert!(sent.contains(&Some("va".to_owned())), "{sent:?}");
    }
}
