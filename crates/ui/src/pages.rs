use std::collections::HashMap;
use std::path::PathBuf;

use iced::{Element, Subscription, Task};
use mono_core::domain::{RepoId, SessionId, SkillId};
use mono_core::events::{Bus, Event};
use mono_core::store::profiles::Profiled;
use mono_core::zone::LocalZone;

use crate::keymap::{Chord, Key};
use crate::pool::Pool;
use crate::theme::Look;
use crate::views::audit::AuditView;
use crate::views::board::BoardView;
use crate::views::calendar::{self, CalendarView};
use crate::views::infra::InfraView;
use crate::views::memory::MemoryView;
use crate::views::monos::{self, MonosView};
use crate::views::notes::NotesView;
use crate::views::projects::model::{Project, RailModel};
use crate::views::repo::RepoView;
use crate::views::search::SearchView;
use crate::views::secrets::SecretsView;
use crate::views::skills::SkillsView;
use crate::widgets::menu;
use crate::wiring::AgentWiring;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) enum Page {
    Board,
    Infra,
    Vault,
    Skills,
    Audit,
    Calendar,
    Search,
    Monos,
    Memory,
    Notes,
}

impl Page {
    pub(crate) const ALL: [Page; 10] = [
        Page::Board,
        Page::Infra,
        Page::Vault,
        Page::Skills,
        Page::Audit,
        Page::Calendar,
        Page::Search,
        Page::Monos,
        Page::Memory,
        Page::Notes,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Page::Board => "Board",
            Page::Infra => "Infra",
            Page::Vault => "Secrets",
            Page::Skills => "Skills",
            Page::Audit => "Audit",
            Page::Calendar => "Calendar",
            Page::Search => "Search",
            Page::Monos => "Monos",
            Page::Memory => "Memory",
            Page::Notes => "Notes",
        }
    }
}

/// What a page is built from.
pub(crate) struct Env {
    pub(crate) pool: Pool,
    pub(crate) db: Option<PathBuf>,
    pub(crate) zone: LocalZone,
    pub(crate) wiring: AgentWiring,
    pub(crate) bus: Bus,
}

/// What the shell knows about projects, read-only, for a page's hooks.
#[derive(Clone, Copy)]
pub(crate) struct Roster<'a> {
    rail: &'a RailModel,
    repos: &'a HashMap<RepoId, RepoView>,
}

impl<'a> Roster<'a> {
    pub(crate) fn new(rail: &'a RailModel, repos: &'a HashMap<RepoId, RepoView>) -> Self {
        Self { rail, repos }
    }

    pub(crate) fn list(&self) -> Vec<(RepoId, String)> {
        self.rail.projects()
    }

    pub(crate) fn selected(&self) -> Option<RepoId> {
        self.rail.selected()
    }

    pub(crate) fn searchable(&self) -> Vec<(&'a Project, Option<&'a str>)> {
        self.rail.searchable()
    }

    pub(crate) fn generation(&self, id: RepoId) -> u64 {
        self.repos.get(&id).map_or(0, |v| v.model.latest())
    }
}

/// The page's standing in the window after one message. `was` and `now` say whether its tab was
/// in front before and after; `covered` that an overlay is up.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stage {
    pub(crate) was: bool,
    pub(crate) now: bool,
    pub(crate) covered: bool,
}

pub(crate) struct Keys<'a> {
    pub(crate) chord: &'a Chord,
    pub(crate) captured: bool,
    pub(crate) overlay: bool,
}

/// What a page asks the shell to do, because the shell owns the other side of it.
#[derive(Clone, Debug)]
pub(crate) enum Ask {
    Jump { repo: RepoId, branch: String },
    SkillMade { repo: RepoId, skill: SkillId },
    SendToAgent(calendar::model::detail::Handoff),
    Planner,
    StartMono(monos::page::Handoff),
    MonoRows(Vec<crate::views::projects::monos::MonoRow>),
    Session { repo: RepoId, id: SessionId },
    Sessions { repo: RepoId },
    ShowProject { repo: RepoId, close: Option<Page> },
    ShowFile { repo: RepoId, path: String },
    Copy(String),
    Settings(&'static str),
}

pub(crate) struct Step<M> {
    pub(crate) task: Task<M>,
    pub(crate) asks: Vec<Ask>,
}

impl<M> Step<M> {
    pub(crate) fn none() -> Self {
        Task::none().into()
    }

    pub(crate) fn asking(asks: Vec<Ask>) -> Self {
        Self {
            task: Task::none(),
            asks,
        }
    }

    pub(crate) fn with(task: Task<M>, asks: Vec<Ask>) -> Self {
        Self { task, asks }
    }
}

impl<M> From<Task<M>> for Step<M> {
    fn from(task: Task<M>) -> Self {
        Self {
            task,
            asks: Vec::new(),
        }
    }
}

impl<M> From<Ask> for Step<M> {
    fn from(ask: Ask) -> Self {
        Self::asking(vec![ask])
    }
}

impl<M: Send + 'static> Step<M> {
    fn map<N: Send + 'static>(self, f: fn(M) -> N) -> Step<N> {
        Step {
            task: self.task.map(f),
            asks: self.asks,
        }
    }
}

/// The contract between the shell and one page. A page implements the hooks it has an opinion
/// about; the rest do nothing.
pub(crate) trait Host {
    type Msg: Clone + std::fmt::Debug + Send + 'static;

    /// When the tab is in front, the page owns the keys and the workspace behind it stays quiet.
    const COVERS: bool = false;

    fn build(env: &Env) -> Self;

    fn look(&mut self, look: Look);

    fn page(&self, look: Look) -> Element<'_, Self::Msg>;

    fn handle(&mut self, msg: Self::Msg, at: Roster<'_>) -> Step<Self::Msg>;

    /// The tab was opened or brought forward by the user.
    fn opened(&mut self, at: Roster<'_>, who: &Profiled) -> Step<Self::Msg>;

    /// The window's profile changed; `shown` says whether this page is in front.
    fn profile(&mut self, _who: &Profiled, _shown: bool) -> Step<Self::Msg> {
        Step::none()
    }

    fn bus(&mut self, _event: &Event) -> Step<Self::Msg> {
        Step::none()
    }

    fn closed(&mut self) {}

    fn stage(&mut self, _stage: Stage) -> Step<Self::Msg> {
        Step::none()
    }

    fn quit(&mut self) {}

    fn chord(&self, _keys: &Keys<'_>) -> Option<Self::Msg> {
        None
    }

    /// The message Escape sends while this page is in front and no overlay is up.
    fn escape(&self) -> Option<Self::Msg> {
        None
    }

    fn layer(&self, _look: Look) -> Option<Element<'_, Self::Msg>> {
        None
    }

    fn listen(&self) -> Option<Subscription<Self::Msg>> {
        None
    }
}

pub(crate) fn menu_key(chord: &Chord) -> Option<menu::Key> {
    use menu::Key as K;
    if chord.ctrl || chord.alt || chord.shift {
        return None;
    }
    match chord.key {
        Key::Up => Some(K::Up),
        Key::Down => Some(K::Down),
        Key::Left => Some(K::Left),
        Key::Right => Some(K::Right),
        Key::Enter => Some(K::Enter),
        _ => None,
    }
}

/// The profile directory a page filters its rows by; none when it reads every profile.
pub(crate) fn profile_dir(who: &Profiled) -> Option<String> {
    match who {
        Profiled::Only(dir) => dir.clone(),
        Profiled::Any => None,
    }
}

/// The one place pages are listed: a `Page`, the field that holds its view, the view. Everything
/// the shell does for every page, it does here.
macro_rules! registry {
    ($($page:ident $field:ident: $view:ty),+ $(,)?) => {
        #[derive(Clone, Debug)]
        pub(crate) enum Msg {
            $($page(<$view as Host>::Msg)),+
        }

        pub(crate) struct Pages {
            $(pub(crate) $field: $view),+
        }

        impl Pages {
            pub(crate) fn new(env: &Env) -> Self {
                Self { $($field: <$view as Host>::build(env)),+ }
            }

            pub(crate) fn look(&mut self, look: Look) {
                $(self.$field.look(look);)+
            }

            pub(crate) fn page(&self, page: Page, look: Look) -> Element<'_, Msg> {
                match page {
                    $(Page::$page => self.$field.page(look).map(Msg::$page)),+
                }
            }

            pub(crate) fn handle(&mut self, msg: Msg, at: Roster<'_>) -> Step<Msg> {
                match msg {
                    $(Msg::$page(m) => self.$field.handle(m, at).map(Msg::$page)),+
                }
            }

            pub(crate) fn opened(&mut self, page: Page, at: Roster<'_>, who: &Profiled) -> Step<Msg> {
                match page {
                    $(Page::$page => self.$field.opened(at, who).map(Msg::$page)),+
                }
            }

            pub(crate) fn profile(&mut self, who: &Profiled, front: Option<Page>) -> Step<Msg> {
                merge([$(self.$field.profile(who, front == Some(Page::$page)).map(Msg::$page)),+])
            }

            pub(crate) fn bus(&mut self, event: &Event) -> Step<Msg> {
                merge([$(self.$field.bus(event).map(Msg::$page)),+])
            }

            pub(crate) fn stage(&mut self, was: Option<Page>, now: Option<Page>, covered: bool) -> Step<Msg> {
                merge([$(
                    self.$field
                        .stage(Stage {
                            was: was == Some(Page::$page),
                            now: now == Some(Page::$page),
                            covered,
                        })
                        .map(Msg::$page)
                ),+])
            }

            pub(crate) fn closed(&mut self, page: Page) {
                match page {
                    $(Page::$page => self.$field.closed()),+
                }
            }

            pub(crate) fn quit(&mut self) {
                $(self.$field.quit();)+
            }

            pub(crate) fn covers(page: Option<Page>) -> bool {
                match page {
                    $(Some(Page::$page) => <$view as Host>::COVERS,)+
                    None => false,
                }
            }

            pub(crate) fn chord(&self, page: Option<Page>, keys: &Keys<'_>) -> Option<Msg> {
                match page? {
                    $(Page::$page => self.$field.chord(keys).map(Msg::$page)),+
                }
            }

            pub(crate) fn escape(&self, page: Option<Page>) -> Option<Msg> {
                match page? {
                    $(Page::$page => self.$field.escape().map(Msg::$page)),+
                }
            }

            pub(crate) fn layer(&self, page: Option<Page>, look: Look) -> Option<Element<'_, Msg>> {
                match page? {
                    $(Page::$page => self.$field.layer(look).map(|e| e.map(Msg::$page))),+
                }
            }

            pub(crate) fn listen(&self) -> Subscription<Msg> {
                Subscription::batch([$(
                    self.$field
                        .listen()
                        .map_or_else(Subscription::none, |s| s.map(Msg::$page))
                ),+])
            }
        }
    };
}

fn merge<const N: usize>(steps: [Step<Msg>; N]) -> Step<Msg> {
    let mut tasks = Vec::with_capacity(N);
    let mut asks = Vec::new();
    for s in steps {
        tasks.push(s.task);
        asks.extend(s.asks);
    }
    Step::with(Task::batch(tasks), asks)
}

registry! {
    Calendar calendar: CalendarView,
    Board board: BoardView,
    Vault secrets: SecretsView,
    Memory memory: MemoryView,
    Notes notes: NotesView,
    Skills skills: SkillsView,
    Audit audit: AuditView,
    Search search: SearchView,
    Monos monos: MonosView,
    Infra infra: InfraView,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_have_distinct_names() {
        let names: std::collections::HashSet<_> = Page::ALL.iter().map(|p| p.name()).collect();
        assert_eq!(names.len(), Page::ALL.len());
    }

    #[test]
    fn only_the_pages_that_own_the_keys_cover_the_workspace() {
        let covering: Vec<Page> = Page::ALL
            .into_iter()
            .filter(|p| Pages::covers(Some(*p)))
            .collect();
        assert_eq!(
            covering,
            [
                Page::Board,
                Page::Vault,
                Page::Audit,
                Page::Calendar,
                Page::Search
            ]
        );
        assert!(!Pages::covers(None));
    }
}
