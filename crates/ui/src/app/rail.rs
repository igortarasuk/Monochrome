use iced::Task;

use super::{App, Message, keyed};
use crate::keymap::Action;
use crate::pages::Page;
use crate::views::projects;
use crate::views::repo::model::WorkspaceTab;
use crate::views::repo::start;
use crate::views::settings;

impl App {
    pub(super) fn rail_msg(&mut self, msg: projects::Msg) -> Task<Message> {
        match msg {
            projects::Msg::Open(id) => self.open_project(id),
            projects::Msg::Stop(id) => self.stop_project(id),
            projects::Msg::Leave(id, profile) => {
                let task = self
                    .projects
                    .get_mut(&id)
                    .map_or_else(Task::none, |v| v.close_profile(&profile));
                keyed(id, task)
            }
            projects::Msg::Guard(id, intent) => self.guard_project(id, intent),
            projects::Msg::ProjectSettings(id) => self.show_repository_settings(id),
            projects::Msg::Notifications(id) => {
                let open = self.perform(Action::OpenSettings);
                let show = self
                    .settings
                    .update(settings::Msg::Model(
                        settings::model::Msg::ShowNotifications(id),
                    ))
                    .map(Message::Settings);
                Task::batch([open, show])
            }
            projects::Msg::OpenSearch => self.perform(Action::OpenPage(Page::Search)),
            projects::Msg::OpenMonos => self.perform(Action::OpenPage(Page::Monos)),
            projects::Msg::OpenMono(id) => self.open_mono(id),
            projects::Msg::OpenSession(repo, tab) => {
                let shown = self.show_project(repo);
                let sessions = self.perform(Action::Workspace(WorkspaceTab::Sessions));
                let row = self.session_row(repo, start::RowKey::Tab(tab));
                Task::batch([shown, sessions, row])
            }
            projects::Msg::OpenCalendar => self.perform(Action::OpenPage(Page::Calendar)),
            projects::Msg::OpenAudit => self.perform(Action::OpenPage(Page::Audit)),
            projects::Msg::OpenNotes => self.perform(Action::OpenPage(Page::Notes)),
            projects::Msg::OpenMemory => self.perform(Action::OpenPage(Page::Memory)),
            projects::Msg::OpenSecrets => self.perform(Action::OpenPage(Page::Vault)),
            projects::Msg::ProfileMenu => {
                self.profiles.profile_menu = !self.profiles.profile_menu;
                Task::none()
            }
            projects::Msg::PickProfile(name) => {
                self.profiles.profile_menu = false;
                self.pick_profile(name)
            }
            projects::Msg::ProfileSettings => {
                self.profiles.profile_menu = false;
                self.open_settings_at("Agents")
            }
            msg => {
                let loaded = matches!(
                    &msg,
                    projects::Msg::Model(projects::model::Msg::Loaded { .. })
                );
                let task = self.rail.update(msg).map(Message::Rail);
                self.sync_names();
                if loaded {
                    Task::batch([task, self.sync_refresher()])
                } else {
                    task
                }
            }
        }
    }

    pub(super) fn working(&self) -> Vec<projects::working::Working> {
        let mut out: Vec<projects::working::Working> = self
            .projects
            .iter()
            .flat_map(|(repo, v)| {
                let project = v.name().to_owned();
                v.session_page
                    .model
                    .live()
                    .into_iter()
                    .filter(|t| (t.working || t.hidden) && v.session_page.shows_id(t.tab))
                    .map(move |t| projects::working::Working {
                        repo: *repo,
                        tab: t.tab,
                        title: t.about.unwrap_or(t.title),
                        project: project.clone(),
                        avatar: t.avatar,
                        face: t.face,
                    })
            })
            .collect();
        out.sort_by(|a, b| (&a.project, a.tab).cmp(&(&b.project, b.tab)));
        out
    }
}
