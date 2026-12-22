use iced::Task;

use super::{App, Message, keyed};
use crate::layout;
use crate::views;
use crate::views::projects;
use crate::views::repo::{self, RepoView};

impl App {
    pub(super) fn profile_names(&self) -> Vec<String> {
        let rail = self.rail.model.profiles();
        if !rail.is_empty() {
            return rail.to_vec();
        }
        self.projects
            .values()
            .map(RepoView::profile_names)
            .find(|n| !n.is_empty())
            .unwrap_or_default()
    }

    pub(super) fn shelve_rail(&mut self) -> Task<Message> {
        if !self.rail.model.is_loaded() {
            return Task::none();
        }
        let want = self
            .window_profile()
            .filter(|p| self.rail.model.profiles().contains(p));
        if self.rail.model.profile() == want.as_deref() {
            return Task::none();
        }
        let msg = projects::Msg::Model(projects::model::Msg::Profile(want));
        self.rail.update(msg).map(Message::Rail)
    }

    pub(crate) fn window_profile(&self) -> Option<String> {
        let names = self.profile_names();
        let known = |n: &String| names.contains(n);
        self.profiles
            .window_profile
            .clone()
            .filter(known)
            .or_else(|| {
                self.selected()
                    .and_then(|v| v.session_page.default_profile().map(str::to_owned))
                    .filter(known)
                    .or_else(|| names.first().cloned())
            })
    }

    pub(super) fn profile_bar(&self) -> Option<projects::profile_bar::Bar> {
        let window = self.window_profile()?;
        let live: Vec<_> = self
            .projects
            .values()
            .flat_map(RepoView::live_by_profile)
            .collect();
        Some(projects::profile_bar::Bar {
            window,
            loads: projects::profile_bar::loads(&self.profile_names(), &live),
            open: self.profiles.profile_menu,
        })
    }

    pub(crate) fn pick_profile(&mut self, name: String) -> Task<Message> {
        self.profiles.window_profile = Some(name.clone());
        let Some(db) = self.db.clone() else {
            return Task::none();
        };
        let (seq, gate) = self.profiles.window_profile_write.next();
        self.pool.task(
            move || layout::write_window_profile(&db, &name, seq, &gate),
            |r| Message::WindowProfileSaved(r.unwrap_or(Err("profile writer died".into()))),
        )
    }

    pub(super) fn window_who(&self) -> mono_core::store::profiles::Profiled {
        use mono_core::store::profiles::Profiled;
        let Some(name) = self.window_profile() else {
            return Profiled::Any;
        };
        let profile = self
            .projects
            .values()
            .find_map(|v| v.session_page.profile_named(&name));
        let who = mono_agents::harness::profiles::identity(profile.as_ref(), &self.agents.home);
        Profiled::Only(who)
    }

    pub(super) fn profile_pages(&mut self) -> Task<Message> {
        self.profiles.pages_profile = self.window_profile();
        let who = self.window_who();
        let step = self.pages.profile(&who, self.front_page());
        self.run_step(step)
    }

    pub(super) fn sync_place(&mut self) -> Task<Message> {
        let place = (self.window_profile(), self.window_who());
        self.settings
            .sync
            .place(self.db.clone(), place)
            .map(|m| Message::Settings(views::settings::Msg::Sync(m)))
    }

    pub(super) fn spread_leases(&mut self) -> Task<Message> {
        self.pages.memory.log_locked = matches!(
            views::settings::sync::log_of(self.settings.sync.status()),
            views::settings::sync::Log::Locked(_)
        );
        let sessions: Vec<String> = self
            .settings
            .sync
            .status()
            .map(|s| s.leases.iter().map(|l| l.session.clone()).collect())
            .unwrap_or_default();
        for s in sessions {
            if !self.settings.sync.titles.contains_key(&s) {
                let t = self.session_title(&s);
                self.settings.sync.titles.insert(s, t);
            }
        }
        let lost = self.settings.sync.lost();
        if lost == self.profiles.leases_sent {
            return Task::none();
        }
        self.profiles.leases_sent.clone_from(&lost);
        Task::batch(self.projects.keys().map(|id| {
            let msg = repo::Msg::Session(views::session::Msg::LeasesLost(lost.clone()));
            Task::done(Message::Project(*id, msg))
        }))
    }

    pub(crate) fn session_title(&self, session: &str) -> String {
        self.projects
            .values()
            .find_map(|v| v.session_page.model.title_of_session(session))
            .unwrap_or_else(|| session.chars().take(8).collect())
    }

    pub(super) fn spread_profile(&mut self) -> Task<Message> {
        let window = self.window_profile();
        let reads = self
            .projects
            .iter_mut()
            .map(|(id, v)| keyed(*id, v.set_window_profile(window.clone())));
        Task::batch(reads.collect::<Vec<_>>())
    }
}
