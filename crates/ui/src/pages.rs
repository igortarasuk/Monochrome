use mono_core::events::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Page {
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

    pub(crate) fn about(self) -> &'static str {
        match self {
            Page::Board => "Task board",
            Page::Infra => "Infrastructure",
            Page::Vault => "Secrets: vault and session variables",
            Page::Skills => "Agent skills",
            Page::Audit => "Agent action audit",
            Page::Calendar => "Cycle calendar",
            Page::Search => "Search projects, files and sessions",
            Page::Monos => "Named assistants",
            Page::Memory => "Project memory",
            Page::Notes => "Project notes",
        }
    }

    fn index(self) -> usize {
        Page::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    pub(crate) fn for_event(event: &Event) -> Option<Page> {
        match event {
            Event::TaskChanged(_) => Some(Page::Board),
            Event::SkillsStale { .. } => Some(Page::Skills),
            Event::RepoChanged { .. }
            | Event::LintChanged { .. }
            | Event::SessionOutput(_)
            | Event::Audit(_)
            | Event::MonoRun(_)
            | Event::Quick(_)
            | Event::SessionEnded(_)
            | Event::WeekPlan(_) => None,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct PageEvents([u64; Page::ALL.len()]);

impl PageEvents {
    pub(crate) fn dispatch(&mut self, event: &Event) {
        if let Some(p) = Page::for_event(event) {
            self.0[p.index()] += 1;
        }
    }

    pub(crate) fn seen(&self, page: Page) -> u64 {
        self.0[page.index()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_core::domain::{RepoId, TaskId};

    #[test]
    fn eight_pages_with_distinct_names() {
        let names: std::collections::HashSet<_> = Page::ALL.iter().map(|p| p.name()).collect();
        assert_eq!(names.len(), Page::ALL.len());
        for (ix, p) in Page::ALL.iter().enumerate() {
            assert_eq!(p.index(), ix);
            assert!(!p.about().is_empty());
        }
    }

    #[test]
    fn events_are_counted_for_their_page() {
        let mut seen = PageEvents::default();
        let repo = RepoId::new();
        seen.dispatch(&Event::RepoChanged {
            repo,
            generation: 1,
        });
        seen.dispatch(&Event::SkillsStale {
            repo,
            generation: 1,
            count: 2,
        });
        seen.dispatch(&Event::TaskChanged(TaskId::new()));
        assert_eq!(seen.seen(Page::Skills), 1);
        assert_eq!(seen.seen(Page::Board), 1);
        assert_eq!(seen.seen(Page::Vault), 0);
    }
}
