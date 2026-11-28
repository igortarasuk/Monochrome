use mono_core::domain::RepoId;
use mono_core::layout::splits::Dir;

use crate::layout::Pane;
use crate::pages::Page;
use crate::views::board::model::BoardAction;
use crate::views::calendar::model::CalendarAction;
use crate::views::repo::model::{Primary, RepoAction, SearchMsg, Toggle, WorkspaceTab};
use crate::views::search::model::{Mode as SearchMode, Nav as SearchNav};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Action {
    OpenPalette,
    OpenSettings,
    CloseOverlay,
    OpenProjects,
    SelectProject(RepoId),
    Workspace(WorkspaceTab),
    FocusExplorer,
    History,
    HistoryHead,
    CloseTab,
    OpenPage(Page),
    TogglePane(Pane),
    ToggleHud,
    Repo(RepoAction),
    Primary(Primary),
    Group(GroupAction),
    Board(BoardAction),
    Calendar(CalendarAction),
    NewFile,
    OpenFile,
    FindFile,
    SearchProject,
    Branches,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum GroupAction {
    SplitRight,
    SplitDown,
    SplitLeft,
    SplitUp,
    Zoom,
    Focus(Dir),
    MoveTab(Dir),
    Close,
}

impl GroupAction {
    const ALL: [GroupAction; 12] = [
        GroupAction::SplitRight,
        GroupAction::SplitDown,
        GroupAction::Zoom,
        GroupAction::Focus(Dir::Left),
        GroupAction::Focus(Dir::Right),
        GroupAction::Focus(Dir::Up),
        GroupAction::Focus(Dir::Down),
        GroupAction::MoveTab(Dir::Left),
        GroupAction::MoveTab(Dir::Right),
        GroupAction::MoveTab(Dir::Up),
        GroupAction::MoveTab(Dir::Down),
        GroupAction::Close,
    ];

    fn title(self) -> String {
        let dir = |d| match d {
            Dir::Left => "left",
            Dir::Right => "right",
            Dir::Up => "up",
            Dir::Down => "down",
        };
        match self {
            GroupAction::SplitRight => "Split right".into(),
            GroupAction::SplitDown => "Split down".into(),
            GroupAction::SplitLeft => "Split left".into(),
            GroupAction::SplitUp => "Split up".into(),
            GroupAction::Zoom => "Zoom the tab group".into(),
            GroupAction::Focus(d) => format!("Focus the group {}", dir(d)),
            GroupAction::MoveTab(d) => format!("Move the tab to the group {}", dir(d)),
            GroupAction::Close => "Close the tab group".into(),
        }
    }

    fn chord(self) -> Option<Chord> {
        let arrow = |d| match d {
            Dir::Left => Key::Left,
            Dir::Right => Key::Right,
            Dir::Up => Key::Up,
            Dir::Down => Key::Down,
        };
        Some(match self {
            GroupAction::SplitRight => Chord::ctrl(Key::Char('\\')),
            GroupAction::SplitDown => Chord::ctrl_shift(Key::Char('\\')),
            GroupAction::SplitLeft | GroupAction::SplitUp => return None,
            GroupAction::Zoom => Chord::ctrl_shift(Key::Enter),
            GroupAction::Focus(d) => Chord {
                ctrl: true,
                shift: false,
                alt: true,
                key: arrow(d),
            },
            GroupAction::MoveTab(d) => Chord::ctrl_shift(arrow(d)),
            GroupAction::Close => Chord::ctrl_shift(Key::Char('w')),
        })
    }
}

impl Action {
    pub(crate) fn title(self) -> String {
        match self {
            Action::OpenPalette => "Command palette".into(),
            Action::OpenSettings => "Settings".into(),
            Action::CloseOverlay => "Close overlay".into(),
            Action::OpenProjects => "Switch project".into(),
            Action::SelectProject(_) => "Show project".into(),
            Action::Workspace(t) => format!("Show {}", t.title()),
            Action::FocusExplorer => "Focus Explorer".into(),
            Action::History => "Git history".into(),
            Action::HistoryHead => "Git history at HEAD".into(),
            Action::CloseTab => "Close tab".into(),
            Action::OpenPage(p) => format!("Open {}", p.name()),
            Action::TogglePane(Pane::Rail) => "Toggle project rail".into(),
            Action::TogglePane(pane) => format!("Toggle {} pane", pane.name()),
            Action::ToggleHud => "Toggle frame-time HUD".into(),
            Action::Repo(a) => format!("Repo: {}", a.title()),
            Action::Primary(p) => format!("Git: {}", p.title()),
            Action::Group(g) => g.title(),
            Action::Board(b) => format!("Board: {}", b.title()),
            Action::Calendar(c) => format!("Calendar: {}", c.title()),
            Action::NewFile => "New file".into(),
            Action::OpenFile => "Open file".into(),
            Action::FindFile => "Go to file".into(),
            Action::SearchProject => "Search project".into(),
            Action::Branches => "Branches and stashes".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Char(char),
    Escape,
    Enter,
    Up,
    Down,
    Left,
    Right,
    F(u8),
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: Key,
}

impl Chord {
    pub(crate) const fn plain(key: Key) -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: false,
            key,
        }
    }

    pub(crate) const fn ctrl(key: Key) -> Self {
        Self {
            ctrl: true,
            shift: false,
            alt: false,
            key,
        }
    }

    pub(crate) const fn ctrl_alt(key: Key) -> Self {
        Self {
            ctrl: true,
            shift: false,
            alt: true,
            key,
        }
    }

    pub(crate) const fn alt(key: Key) -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: true,
            key,
        }
    }

    pub(crate) const fn ctrl_shift(key: Key) -> Self {
        Self {
            ctrl: true,
            shift: true,
            alt: false,
            key,
        }
    }

    pub(crate) fn label(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, PRIMARY),
            (self.alt, ALT),
            (self.shift, "Shift+"),
        ] {
            if on {
                out.push_str(name);
            }
        }
        match self.key {
            Key::Char(c) => out.extend(c.to_uppercase()),
            Key::Escape => out.push_str("Esc"),
            Key::Enter => out.push_str("Enter"),
            Key::Up => out.push('↑'),
            Key::Down => out.push('↓'),
            Key::Left => out.push('←'),
            Key::Right => out.push('→'),
            Key::F(n) => {
                out.push('F');
                out.push_str(&n.to_string());
            }
            Key::Delete => out.push_str("Delete"),
        }
        out
    }
}

pub(crate) const PRIMARY: &str = if cfg!(target_os = "macos") {
    "Cmd+"
} else {
    "Ctrl+"
};

pub(crate) const ALT: &str = if cfg!(target_os = "macos") {
    "Option+"
} else {
    "Alt+"
};

pub(crate) fn keys(linux: &str) -> String {
    linux.replace("Ctrl+", PRIMARY).replace("Alt+", ALT)
}

pub(crate) fn bindings() -> Vec<(Action, Option<Chord>)> {
    let ctrl = |c| Some(Chord::ctrl(Key::Char(c)));
    let shift = |c| Some(Chord::ctrl_shift(Key::Char(c)));
    let mut table = vec![
        (Action::OpenPalette, shift('p')),
        (Action::OpenProjects, ctrl('p')),
    ];
    for (tab, digit) in WorkspaceTab::ALL.iter().zip('1'..='9') {
        table.push((Action::Workspace(*tab), ctrl(digit)));
    }
    table.extend([
        (Action::FocusExplorer, ctrl('e')),
        (Action::HistoryHead, ctrl('g')),
        (Action::History, shift('g')),
        (Action::CloseTab, ctrl('w')),
        (Action::OpenSettings, ctrl(',')),
        (Action::TogglePane(Pane::Workspace), ctrl('b')),
        (
            Action::TogglePane(Pane::Detail),
            Some(Chord::ctrl_shift(Key::Char('b'))),
        ),
        (
            Action::TogglePane(Pane::Rail),
            Some(Chord::ctrl_alt(Key::Char('p'))),
        ),
        (Action::ToggleHud, Some(Chord::plain(Key::F(12)))),
        (
            Action::Primary(Primary::Fetch),
            Some(Chord::ctrl_alt(Key::Char('f'))),
        ),
        (Action::Primary(Primary::Pull), shift('l')),
        (Action::Primary(Primary::Push), None),
        (Action::Primary(Primary::CreateMr), shift('m')),
        (Action::CloseOverlay, Some(Chord::plain(Key::Escape))),
    ]);
    table.extend(
        GroupAction::ALL
            .iter()
            .chain(&[GroupAction::SplitLeft, GroupAction::SplitUp])
            .map(|g| (Action::Group(*g), g.chord())),
    );
    table.extend([
        (Action::NewFile, ctrl('n')),
        (Action::OpenFile, ctrl('o')),
        (Action::FindFile, ctrl('t')),
        (Action::SearchProject, shift('f')),
    ]);
    let popover = Chord {
        ctrl: true,
        shift: false,
        alt: true,
        key: Key::Char('g'),
    };
    table.push((Action::Branches, Some(popover)));
    let board = Chord {
        ctrl: true,
        shift: false,
        alt: true,
        key: Key::Char('b'),
    };
    table.extend(Page::ALL.iter().map(|p| {
        let chord = match p {
            Page::Board => Some(board),
            Page::Calendar => Some(Chord::ctrl_shift(Key::Char('s'))),
            Page::Search => Some(Chord::ctrl(Key::Char('k'))),
            Page::Audit => Some(Chord::ctrl_shift(Key::Char('a'))),
            _ => None,
        };
        (Action::OpenPage(*p), chord)
    }));
    table.extend(BoardAction::ALL.iter().map(|a| (Action::Board(*a), None)));
    table.extend(
        CalendarAction::ALL
            .iter()
            .map(|a| (Action::Calendar(*a), None)),
    );
    table.extend(
        RepoAction::ALL
            .iter()
            .map(|a| (Action::Repo(*a), repo_chord(*a))),
    );
    table
}

fn repo_chord(a: RepoAction) -> Option<Chord> {
    match a {
        RepoAction::PreviewMarkdown => Some(Chord::ctrl_shift(Key::Char('v'))),
        RepoAction::SavePreview => Some(Chord::ctrl(Key::Char('s'))),
        RepoAction::OpenDiffFile => Some(open_file_chord()),
        RepoAction::ToggleSoftWrap => Some(wrap_chord()),
        RepoAction::ToggleTerminal => Some(Chord::ctrl(Key::Char('j'))),
        RepoAction::SendToTerminal => Some(Chord::ctrl_shift(Key::Char('j'))),
        _ => fold_chord(a),
    }
}

fn fold_chord(a: RepoAction) -> Option<Chord> {
    let (key, alt) = match a {
        RepoAction::FoldAtCursor => ('[', false),
        RepoAction::UnfoldAtCursor => (']', false),
        RepoAction::FoldAll => ('[', true),
        RepoAction::UnfoldAll => (']', true),
        _ => return None,
    };
    Some(Chord {
        ctrl: true,
        shift: true,
        alt,
        key: Key::Char(key),
    })
}

pub(crate) fn wrap_chord() -> Chord {
    Chord::alt(Key::Char('z'))
}

pub(crate) fn editor_takes(chord: &Chord) -> bool {
    let folds = RepoAction::ALL.into_iter().filter_map(fold_chord);
    // Replace on macOS has no other key, so it shadows Fetch in the editor.
    (cfg!(target_os = "macos") && *chord == Chord::ctrl_alt(Key::Char('f')))
        || *chord == Chord::ctrl(Key::Char('g'))
        || *chord == Chord::ctrl(Key::Char('s'))
        || *chord == wrap_chord()
        || folds.into_iter().any(|c| c == *chord)
}

fn aliases() -> [(Chord, Action); 1] {
    [(Chord::ctrl(Key::Char('`')), Action::History)]
}

pub(crate) fn action_for(chord: &Chord) -> Option<Action> {
    bindings()
        .into_iter()
        .find(|(_, c)| c.as_ref() == Some(chord))
        .map(|(action, _)| action)
        .or_else(|| {
            aliases()
                .into_iter()
                .find(|(c, _)| c == chord)
                .map(|(_, a)| a)
        })
}

pub(crate) fn toggle_chord(t: Toggle) -> Chord {
    let alt = |c| Chord::alt(Key::Char(c));
    match t {
        Toggle::Case => alt('c'),
        Toggle::Word => alt('w'),
        Toggle::Pattern => alt('r'),
        Toggle::Filters => alt('f'),
        Toggle::Replace => Chord {
            ctrl: true,
            shift: true,
            alt: true,
            key: Key::Char('h'),
        },
    }
}

pub(crate) fn search_mode_chord(mode: SearchMode) -> Chord {
    let digit = SearchMode::ALL
        .iter()
        .zip('1'..='4')
        .find_map(|(m, d)| (*m == mode).then_some(d));
    Chord::alt(Key::Char(digit.unwrap_or('1')))
}

pub(crate) fn search_mode_for(chord: &Chord) -> Option<SearchMode> {
    SearchMode::ALL
        .into_iter()
        .find(|m| search_mode_chord(*m) == *chord)
}

pub(crate) fn search_page_nav(chord: &Chord, captured: bool) -> Option<SearchNav> {
    if chord.ctrl || chord.shift || chord.alt {
        return None;
    }
    match chord.key {
        Key::Up => Some(SearchNav::Up),
        Key::Down => Some(SearchNav::Down),
        Key::Enter if !captured => Some(SearchNav::Enter),
        _ => None,
    }
}

pub(crate) fn open_file_chord() -> Chord {
    Chord::alt(Key::Enter)
}

pub(crate) fn search_msg(chord: &Chord, captured: bool) -> Option<SearchMsg> {
    if let Some(t) = Toggle::ALL.into_iter().find(|t| toggle_chord(*t) == *chord) {
        return Some(SearchMsg::Toggle(t));
    }
    if *chord == open_file_chord() {
        return Some(SearchMsg::OpenCurrent);
    }
    match *chord {
        Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key,
        } => match key {
            Key::Up => Some(SearchMsg::Step { back: true }),
            Key::Down => Some(SearchMsg::Step { back: false }),
            Key::Enter if !captured => Some(SearchMsg::Submit),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn chord_for(action: Action) -> Option<Chord> {
    bindings()
        .into_iter()
        .find(|(a, _)| *a == action)
        .and_then(|(_, c)| c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_fold_actions_have_their_chords_and_the_editor_takes_them() {
        let chord = |c, alt| Chord {
            ctrl: true,
            shift: true,
            alt,
            key: Key::Char(c),
        };
        let table = [
            (RepoAction::FoldAtCursor, chord('[', false)),
            (RepoAction::UnfoldAtCursor, chord(']', false)),
            (RepoAction::FoldAll, chord('[', true)),
            (RepoAction::UnfoldAll, chord(']', true)),
        ];
        for (a, c) in table {
            assert_eq!(chord_for(Action::Repo(a)), Some(c), "{a:?}");
            assert_eq!(action_for(&c), Some(Action::Repo(a)));
            assert!(editor_takes(&c), "a focused editor folds itself");
            assert_eq!(c.label().starts_with(&keys("Ctrl+Alt+Shift+")), c.alt);
        }
        assert!(!editor_takes(&Chord::ctrl_shift(Key::Char('f'))));
        assert_eq!(fold_chord(RepoAction::Stage), None);
    }

    #[test]
    fn ctrl_j_toggles_the_terminal_and_ctrl_shift_j_sends_to_it() {
        let toggle = Chord::ctrl(Key::Char('j'));
        let send = Chord::ctrl_shift(Key::Char('j'));
        let repo = |a| Some(Action::Repo(a));
        assert_eq!(action_for(&toggle), repo(RepoAction::ToggleTerminal));
        assert_eq!(action_for(&send), repo(RepoAction::SendToTerminal));
        assert!(!editor_takes(&send), "the editor sends, not keeps it");
    }

    #[test]
    fn alt_z_toggles_soft_wrap_and_the_editor_takes_it() {
        let a = Action::Repo(RepoAction::ToggleSoftWrap);
        assert_eq!(chord_for(a), Some(wrap_chord()));
        assert_eq!(action_for(&wrap_chord()), Some(a));
        assert!(editor_takes(&wrap_chord()));
        assert_eq!(wrap_chord().label(), keys("Alt+Z"));
        assert!(!editor_takes(&Chord::alt(Key::Char('c'))), "search's own");
    }

    #[test]
    fn ctrl_s_saves_a_preview_and_a_focused_editor_keeps_it() {
        let chord = Chord::ctrl(Key::Char('s'));
        assert_eq!(
            action_for(&chord),
            Some(Action::Repo(RepoAction::SavePreview))
        );
        assert!(editor_takes(&chord));
    }

    #[test]
    fn no_duplicate_chords_or_actions() {
        let table = bindings();
        let chords: Vec<_> = table.iter().filter_map(|(_, c)| *c).collect();
        let unique: HashSet<_> = chords.iter().collect();
        assert_eq!(unique.len(), chords.len());
        let actions: HashSet<_> = table.iter().map(|(a, _)| *a).collect();
        assert_eq!(actions.len(), table.len());
        let titles: HashSet<_> = table.iter().map(|(a, _)| a.title()).collect();
        assert_eq!(titles.len(), table.len(), "palette titles are distinct");
    }

    #[test]
    fn required_chords() {
        let ctrl = |c| Chord::ctrl(Key::Char(c));
        for (chord, action) in [
            (Chord::ctrl_shift(Key::Char('p')), Action::OpenPalette),
            (ctrl('k'), Action::OpenPage(Page::Search)),
            (ctrl('p'), Action::OpenProjects),
            (ctrl('1'), Action::Workspace(WorkspaceTab::Sessions)),
            (ctrl('2'), Action::Workspace(WorkspaceTab::Explorer)),
            (ctrl('3'), Action::Workspace(WorkspaceTab::Changes)),
            (ctrl('e'), Action::FocusExplorer),
            (ctrl('g'), Action::HistoryHead),
            (Chord::ctrl_shift(Key::Char('g')), Action::History),
            (ctrl('w'), Action::CloseTab),
            (ctrl(','), Action::OpenSettings),
            (ctrl('b'), Action::TogglePane(Pane::Workspace)),
            (
                Chord::ctrl_shift(Key::Char('b')),
                Action::TogglePane(Pane::Detail),
            ),
            (ctrl('`'), Action::History),
            (
                Chord::ctrl_alt(Key::Char('p')),
                Action::TogglePane(Pane::Rail),
            ),
            (Chord::plain(Key::F(12)), Action::ToggleHud),
            (Chord::plain(Key::Escape), Action::CloseOverlay),
            (
                Chord::ctrl_alt(Key::Char('f')),
                Action::Primary(Primary::Fetch),
            ),
            (Chord::ctrl_shift(Key::Char('f')), Action::SearchProject),
            (
                Chord::ctrl_shift(Key::Char('l')),
                Action::Primary(Primary::Pull),
            ),
            (
                Chord::ctrl_shift(Key::Char('m')),
                Action::Primary(Primary::CreateMr),
            ),
        ] {
            assert_eq!(action_for(&chord), Some(action), "{}", chord.label());
        }
        let alt = |key| Chord {
            ctrl: true,
            shift: false,
            alt: true,
            key,
        };
        for (chord, action) in [
            (ctrl('\\'), GroupAction::SplitRight),
            (Chord::ctrl_shift(Key::Char('\\')), GroupAction::SplitDown),
            (alt(Key::Left), GroupAction::Focus(Dir::Left)),
            (alt(Key::Down), GroupAction::Focus(Dir::Down)),
            (
                Chord::ctrl_shift(Key::Right),
                GroupAction::MoveTab(Dir::Right),
            ),
            (Chord::ctrl_shift(Key::Up), GroupAction::MoveTab(Dir::Up)),
            (Chord::ctrl_shift(Key::Char('w')), GroupAction::Close),
            (Chord::ctrl_shift(Key::Enter), GroupAction::Zoom),
        ] {
            assert_eq!(
                action_for(&chord),
                Some(Action::Group(action)),
                "{}",
                chord.label()
            );
        }
        assert_eq!(
            Action::Group(GroupAction::Focus(Dir::Up)).title(),
            "Focus the group up"
        );
        assert_eq!(
            chord_for(Action::Group(GroupAction::MoveTab(Dir::Left)))
                .unwrap()
                .label(),
            keys("Ctrl+Shift+←")
        );
        assert_eq!(
            chord_for(Action::Group(GroupAction::Focus(Dir::Right)))
                .unwrap()
                .label(),
            keys("Ctrl+Alt+→")
        );
        assert_eq!(action_for(&Chord::plain(Key::Char('k'))), None);
        assert_eq!(action_for(&ctrl('n')), Some(Action::NewFile));
        assert_eq!(action_for(&ctrl('o')), Some(Action::OpenFile));
        assert_eq!(action_for(&ctrl('t')), Some(Action::FindFile));
        for g in [GroupAction::SplitLeft, GroupAction::SplitUp] {
            assert_eq!(chord_for(Action::Group(g)), None, "palette only");
        }
        assert_eq!(Chord::ctrl(Key::Delete).label(), keys("Ctrl+Delete"));
        for digit in ['4', '5', '6', '7'] {
            assert_eq!(action_for(&ctrl(digit)), None);
        }
    }

    #[test]
    fn the_rail_toggle_has_a_key_and_a_palette_title_and_leaves_the_board_its_key() {
        let chord = chord_for(Action::TogglePane(Pane::Rail)).unwrap();
        assert_eq!(chord.label(), keys("Ctrl+Alt+P"));
        assert_eq!(action_for(&chord), Some(Action::TogglePane(Pane::Rail)));
        assert_eq!(
            Action::TogglePane(Pane::Rail).title(),
            "Toggle project rail"
        );
        assert_eq!(
            action_for(&Chord::ctrl_alt(Key::Char('b'))),
            Some(Action::OpenPage(Page::Board)),
            "the Board keeps Ctrl+Alt+B"
        );
        assert!(!editor_takes(&chord));
    }

    #[test]
    fn history_has_ctrl_shift_g_and_the_backtick_and_head_has_ctrl_g() {
        let chord = chord_for(Action::History).unwrap();
        assert_eq!(chord.label(), keys("Ctrl+Shift+G"));
        assert_eq!(Action::History.title(), "Git history");
        assert_eq!(
            action_for(&Chord::ctrl(Key::Char('`'))),
            Some(Action::History)
        );
        assert!(
            bindings()
                .iter()
                .all(|(_, c)| *c != Some(Chord::ctrl(Key::Char('`')))),
            "the alias is not a palette row"
        );
        assert_eq!(
            chord_for(Action::HistoryHead).unwrap().label(),
            keys("Ctrl+G")
        );
        assert_eq!(Action::HistoryHead.title(), "Git history at HEAD");
    }

    #[test]
    fn the_popover_takes_ctrl_alt_g_and_leaves_its_neighbours_alone() {
        let chord = chord_for(Action::Branches).unwrap();
        assert_eq!(chord.label(), keys("Ctrl+Alt+G"));
        assert_eq!(action_for(&chord), Some(Action::Branches));
        assert_eq!(Action::Branches.title(), "Branches and stashes");
        assert_eq!(
            action_for(&Chord::ctrl(Key::Char('g'))),
            Some(Action::HistoryHead)
        );
        assert_eq!(
            action_for(&Chord::ctrl_shift(Key::Char('b'))),
            Some(Action::TogglePane(Pane::Detail)),
            "the detail pane toggle stays"
        );
        assert!(!editor_takes(&chord), "the editor keeps only Ctrl+G");
    }

    #[test]
    fn every_page_is_in_the_palette_and_four_have_a_chord() {
        let table = bindings();
        for page in Page::ALL
            .into_iter()
            .filter(|p| !matches!(p, Page::Board | Page::Calendar | Page::Search | Page::Audit))
        {
            assert!(table.contains(&(Action::OpenPage(page), None)));
        }
        let board = chord_for(Action::OpenPage(Page::Board)).unwrap();
        assert_eq!(board.label(), keys("Ctrl+Alt+B"));
        assert_eq!(
            action_for(&Chord::ctrl(Key::Char('b'))),
            Some(Action::TogglePane(Pane::Workspace)),
            "Ctrl+B stays the workspace pane"
        );
        assert_eq!(
            action_for(&Chord::ctrl_shift(Key::Char('s'))),
            Some(Action::OpenPage(Page::Calendar)),
            "the Calendar page opens on Ctrl+Shift+S"
        );
        assert_eq!(
            chord_for(Action::OpenPage(Page::Calendar)).unwrap().label(),
            keys("Ctrl+Shift+S")
        );
        assert_eq!(
            chord_for(Action::OpenPage(Page::Audit)).unwrap().label(),
            keys("Ctrl+Shift+A")
        );
        for a in BoardAction::ALL {
            assert!(table.contains(&(Action::Board(a), None)));
        }
        for a in CalendarAction::ALL {
            assert!(table.contains(&(Action::Calendar(a), None)));
        }
        assert_eq!(
            Action::Calendar(CalendarAction::PlanWeek).title(),
            "Calendar: Plan week"
        );
        assert_eq!(
            Action::Board(BoardAction::Pull).title(),
            "Board: Pull from Linear"
        );
        assert_eq!(Action::OpenPage(Page::Board).title(), "Open Board");
        assert_eq!(Action::SelectProject(RepoId::new()).title(), "Show project");
    }

    #[test]
    fn search_takes_ctrl_shift_f_and_fetch_moves_to_ctrl_alt_f() {
        let fetch = chord_for(Action::Primary(Primary::Fetch)).unwrap();
        assert_eq!(fetch.label(), keys("Ctrl+Alt+F"));
        let search = chord_for(Action::SearchProject).unwrap();
        assert_eq!(search.label(), keys("Ctrl+Shift+F"));
        assert_eq!(action_for(&search), Some(Action::SearchProject));
        assert_eq!(Action::SearchProject.title(), "Search project");
        assert_eq!(chord_for(Action::FindFile).unwrap().label(), keys("Ctrl+T"));
        assert_eq!(Action::FindFile.title(), "Go to file");
        assert_eq!(Action::OpenFile.title(), "Open file");
        assert!(!editor_takes(&search));
        assert_eq!(editor_takes(&fetch), cfg!(target_os = "macos"));
    }

    #[test]
    fn the_search_toggles_have_the_keys_the_empty_state_lists() {
        let labels: Vec<String> = Toggle::ALL
            .iter()
            .map(|t| toggle_chord(*t).label())
            .collect();
        assert_eq!(
            labels,
            [
                keys("Alt+F"),
                keys("Ctrl+Alt+Shift+H"),
                keys("Alt+R"),
                keys("Alt+C"),
                keys("Alt+W")
            ]
        );
        assert_eq!(open_file_chord().label(), keys("Alt+Enter"));
        for t in Toggle::ALL {
            assert_eq!(action_for(&toggle_chord(t)), None, "{t:?}");
        }
        let open = Some(Action::Repo(RepoAction::OpenDiffFile));
        assert_eq!(action_for(&open_file_chord()), open);
    }

    #[test]
    fn a_chord_in_the_search_tab_is_a_toggle_a_step_enter_or_open_file() {
        let msg = |c: Chord, captured| search_msg(&c, captured);
        assert!(matches!(
            msg(Chord::alt(Key::Char('c')), false),
            Some(SearchMsg::Toggle(Toggle::Case))
        ));
        assert!(matches!(
            msg(Chord::alt(Key::Char('w')), true),
            Some(SearchMsg::Toggle(Toggle::Word))
        ));
        assert!(matches!(
            msg(Chord::alt(Key::Char('r')), false),
            Some(SearchMsg::Toggle(Toggle::Pattern))
        ));
        assert!(matches!(
            msg(Chord::alt(Key::Char('f')), false),
            Some(SearchMsg::Toggle(Toggle::Filters))
        ));
        let replace = toggle_chord(Toggle::Replace);
        assert!(matches!(
            msg(replace, false),
            Some(SearchMsg::Toggle(Toggle::Replace))
        ));
        assert!(matches!(
            msg(Chord::plain(Key::Up), false),
            Some(SearchMsg::Step { back: true })
        ));
        assert!(matches!(
            msg(Chord::plain(Key::Down), true),
            Some(SearchMsg::Step { back: false })
        ));
        assert!(matches!(
            msg(open_file_chord(), false),
            Some(SearchMsg::OpenCurrent)
        ));
        assert!(matches!(
            msg(Chord::plain(Key::Enter), false),
            Some(SearchMsg::Submit)
        ));
        assert!(msg(Chord::plain(Key::Enter), true).is_none());
        assert!(msg(Chord::ctrl(Key::Char('c')), false).is_none());
        assert!(msg(Chord::plain(Key::Char('c')), false).is_none());
        assert!(msg(Chord::ctrl(Key::Up), false).is_none());
    }

    #[test]
    fn ctrl_k_opens_the_search_page_and_the_palette_moved_to_ctrl_shift_p() {
        let k = Chord::ctrl(Key::Char('k'));
        assert_eq!(action_for(&k), Some(Action::OpenPage(Page::Search)));
        let p = Chord::ctrl_shift(Key::Char('p'));
        assert_eq!(action_for(&p), Some(Action::OpenPalette));
        assert_eq!(chord_for(Action::OpenPalette), Some(p));
        assert_eq!(
            chord_for(Action::Primary(Primary::Push)),
            None,
            "Push gave its key to the palette and stays in it"
        );
        assert_eq!(
            action_for(&Chord::ctrl(Key::Char('p'))),
            Some(Action::OpenProjects),
            "Ctrl+P keeps the project switcher"
        );
        assert!(!editor_takes(&k));
    }

    #[test]
    fn alt_digits_pick_the_search_modes_and_nothing_else_does() {
        let labels: Vec<String> = SearchMode::ALL
            .into_iter()
            .map(|m| search_mode_chord(m).label())
            .collect();
        assert_eq!(
            labels,
            [keys("Alt+1"), keys("Alt+2"), keys("Alt+3"), keys("Alt+4")]
        );
        for m in SearchMode::ALL {
            assert_eq!(search_mode_for(&search_mode_chord(m)), Some(m));
        }
        assert_eq!(search_mode_for(&Chord::alt(Key::Char('5'))), None);
        assert_eq!(search_mode_for(&Chord::ctrl(Key::Char('1'))), None);
        assert!(
            bindings()
                .iter()
                .all(|(_, c)| c.is_none_or(|c| search_mode_for(&c).is_none())),
            "no action takes an Alt digit"
        );
    }

    #[test]
    fn the_search_list_takes_plain_arrows_and_an_uncaptured_enter() {
        let plain = |key| Chord::plain(key);
        assert_eq!(search_page_nav(&plain(Key::Up), false), Some(SearchNav::Up));
        assert_eq!(
            search_page_nav(&plain(Key::Down), true),
            Some(SearchNav::Down)
        );
        assert_eq!(
            search_page_nav(&plain(Key::Enter), false),
            Some(SearchNav::Enter)
        );
        assert_eq!(search_page_nav(&plain(Key::Enter), true), None);
        assert_eq!(search_page_nav(&Chord::ctrl(Key::Up), false), None);
        assert_eq!(search_page_nav(&plain(Key::Char('a')), false), None);
    }

    #[test]
    fn chord_labels() {
        assert_eq!(
            chord_for(Action::OpenPalette).unwrap().label(),
            keys("Ctrl+Shift+P")
        );
        assert_eq!(
            chord_for(Action::OpenPage(Page::Search)).unwrap().label(),
            keys("Ctrl+K")
        );
        assert_eq!(
            chord_for(Action::OpenProjects).unwrap().label(),
            keys("Ctrl+P")
        );
        assert_eq!(
            chord_for(Action::Workspace(WorkspaceTab::Changes))
                .unwrap()
                .label(),
            keys("Ctrl+3")
        );
        assert_eq!(
            chord_for(Action::TogglePane(Pane::Detail)).unwrap().label(),
            keys("Ctrl+Shift+B")
        );
        assert_eq!(
            chord_for(Action::OpenSettings).unwrap().label(),
            keys("Ctrl+,")
        );
        assert_eq!(chord_for(Action::ToggleHud).unwrap().label(), "F12");
        assert_eq!(chord_for(Action::CloseOverlay).unwrap().label(), "Esc");
        assert_eq!(chord_for(Action::OpenPage(Page::Vault)), None);
        assert_eq!(
            chord_for(Action::Primary(Primary::CreateMr))
                .unwrap()
                .label(),
            keys("Ctrl+Shift+M")
        );
        assert_eq!(Action::Primary(Primary::Pull).title(), "Git: Pull");
    }
}
