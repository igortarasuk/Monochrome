mod about;
mod controls;
mod effects;
pub(crate) mod embed;
pub(crate) mod env;
mod jobs;
pub(crate) mod model;
mod profiles;
mod repos;
mod rows;
mod sections;
pub(crate) mod speech;
pub(crate) mod sync;
#[cfg(test)]
mod tests;
pub(crate) mod tools;
mod watch;

use std::path::PathBuf;
use std::sync::Arc;

use iced::Task;
use mono_core::domain::RepoId;
use mono_core::settings::{GeneralSettings, Overview, Scope, Settings};

use self::effects::run_effect;
use self::model::{Effect, SettingsModel};
use self::watch::watch_policy;

use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::virtual_list::{Port, VirtualList};
use crate::wiring::AgentWiring;

const SEARCH_ID: &str = "settings-search";
const REPO_LIST: &str = "settings-repos";
const ENV_LIST: &str = "settings-env";
const NOT_OPEN: &str = "the settings database is not open";

#[derive(Clone)]
pub(crate) struct SettingsRef(pub(crate) Arc<Settings>);

impl std::fmt::Debug for SettingsRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Settings")
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Env(env::Msg),
    Monos(crate::views::monos::editor::Msg),
    MonosChanged,
    Sync(sync::Msg),
    Embed(embed::Msg),
    Speech(speech::Msg),
    Tools(tools::Msg),
    CopyAbout,
    Fetched {
        job: u64,
        result: Result<(SettingsRef, Overview), String>,
    },
    Scrolled(Port),
    PolicyChanged,
    LintChanged(Scope),
    AgentsChanged(Scope),
    GroupsChanged,
    SetAvatar(RepoId, Option<&'static str>),
    AvatarStored(Result<(), String>),
    RefreshChanged,
    Booted(u64, Result<(SettingsRef, GeneralSettings), String>),
    LookChanged,
    GeneralRead(u64, GeneralSettings),
    General(GeneralSettings),
    StoreWrap(bool),
    WrapStored(Result<(), String>),
    OpenFolder(PathBuf),
    FolderOpened,
    OpenAlertSettings,
}

pub(crate) struct SettingsView {
    pool: Pool,
    wiring: AgentWiring,
    settings: Option<SettingsRef>,
    db: Option<PathBuf>,
    pub(crate) model: SettingsModel,
    repo_list: VirtualList,
    env: env::EnvModel,
    env_list: VirtualList,
    monos: crate::views::monos::editor::Editor,
    pub(crate) sync: sync::SyncView,
    pub(crate) embed: embed::EmbedView,
    pub(crate) speech: speech::SpeechView,
    tools: tools::ToolsView,
    look_asked: u64,
    look_shown: u64,
    search_path: Option<std::ffi::OsString>,
    alert_permission: Option<crate::notify::Permission>,
}

impl SettingsView {
    pub(crate) fn new(pool: Pool, wiring: AgentWiring) -> Self {
        let sync = sync::SyncView::new(pool.clone()).with_binary(
            wiring
                .launch
                .exe
                .as_deref()
                .map(mono_sync::local::binary_beside),
        );
        let search_path = wiring.launch.path.clone();
        let embed = embed::EmbedView::new(pool.clone(), wiring.vectors.clone());
        let tools = tools::ToolsView::new(pool.clone(), wiring.clone());
        let speech = speech::SpeechView::new(pool.clone(), wiring.clone());
        Self {
            pool,
            wiring,
            settings: None,
            db: None,
            model: SettingsModel::default(),
            repo_list: VirtualList::rows(REPO_LIST),
            env: env::EnvModel::default(),
            env_list: VirtualList::rows(ENV_LIST),
            monos: crate::views::monos::editor::Editor::default(),
            sync,
            embed,
            speech,
            tools,
            look_asked: 0,
            look_shown: 0,
            search_path,
            alert_permission: None,
        }
    }

    pub(crate) fn set_alert_permission(&mut self, p: crate::notify::Permission) {
        self.alert_permission = Some(p);
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.repo_list.follow(look);
        self.env_list.follow(look);
        self.monos.follow(look);
    }

    fn general(&mut self, seq: u64, g: GeneralSettings) -> Task<Msg> {
        if seq <= self.look_shown {
            return Task::none();
        }
        self.look_shown = seq;
        Task::done(Msg::General(g))
    }

    pub(crate) fn boot(&mut self, db: Option<PathBuf>) -> Task<Msg> {
        self.look_asked += 1;
        let seq = self.look_asked;
        let pool = self.pool.clone();
        self.db.clone_from(&db);
        Task::future(async move {
            let r = pool.run(move || jobs::boot(db)).await;
            Msg::Booted(seq, r.unwrap_or(Err("the settings job stopped".into())))
        })
    }

    fn adopt(&mut self, settings: SettingsRef) -> Task<Msg> {
        if self.settings.is_some() {
            return Task::none();
        }
        let watching = watch_policy(&settings.0);
        self.settings = Some(settings);
        watching
    }

    pub(crate) fn open(&mut self) -> Task<Msg> {
        let store = self.settings.as_ref().map(|s| s.0.clone());
        Task::batch([
            self.apply(model::Msg::Opened),
            self.scan_profiles(),
            self.embed
                .update(embed::Msg::Load, store.clone())
                .map(Msg::Embed),
            self.speech
                .update(speech::Msg::Load, store)
                .map(Msg::Speech),
            self.tools_update(tools::Msg::Load),
            iced::widget::operation::focus(SEARCH_ID),
        ])
    }

    #[cfg(test)]
    fn settled(&self) -> bool {
        self.model.is_loaded() && self.model.is_idle()
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Monos(m) => self.monos_update(m),
            Msg::Sync(m) => self.sync.update(m).map(Msg::Sync),
            Msg::Embed(m) => {
                let store = self.settings.as_ref().map(|s| s.0.clone());
                self.embed.update(m, store).map(Msg::Embed)
            }
            Msg::Speech(m) => {
                let store = self.settings.as_ref().map(|s| s.0.clone());
                self.speech.update(m, store).map(Msg::Speech)
            }
            Msg::Tools(m) => self.tools_update(m),
            Msg::CopyAbout => iced::clipboard::write(about::text()),
            Msg::Env(m) => {
                if let env::Msg::Scrolled(p) = &m {
                    self.env_list.scrolled(*p);
                }
                let effects = self.env.update(m);
                Task::batch(effects.into_iter().map(|e| self.run_env(e)))
            }
            Msg::Fetched { job, result } => {
                let mut watching = Task::none();
                let result = result.map(|(settings, overview)| {
                    watching = self.adopt(settings);
                    overview
                });
                let ok = result.is_ok();
                let loaded = self.apply(model::Msg::Loaded { job, result });
                let (teams, vars) = if ok {
                    let reads = self.env.read(self.model.selected_repo());
                    let vars = Task::batch(reads.into_iter().map(|e| self.run_env(e)));
                    let monos = self.monos_update(crate::views::monos::editor::Msg::Opened);
                    (
                        self.apply(model::Msg::RefreshTeams),
                        Task::batch([vars, monos, self.read_facts()]),
                    )
                } else {
                    (Task::none(), Task::none())
                };
                Task::batch([watching, loaded, teams, vars])
            }
            Msg::Booted(seq, Ok((settings, general))) => {
                let store = Some(settings.0.clone());
                let watching = self.adopt(settings);
                let speech = self
                    .speech
                    .update(speech::Msg::Load, store)
                    .map(Msg::Speech);
                Task::batch([watching, self.general(seq, general), speech])
            }
            Msg::GeneralRead(seq, g) => self.general(seq, g),
            Msg::Booted(_, Err(e)) => {
                tracing::info!("no settings at startup, defaults apply: {e}");
                Task::none()
            }
            Msg::LookChanged => match self.settings.clone() {
                Some(s) => {
                    self.look_asked += 1;
                    let seq = self.look_asked;
                    let pool = self.pool.clone();
                    Task::future(async move {
                        match pool.run(move || GeneralSettings::load(&s.0)).await {
                            Some(Ok(g)) => Some(Msg::GeneralRead(seq, g)),
                            Some(Err(e)) => {
                                tracing::warn!("general settings: {e}");
                                None
                            }
                            None => None,
                        }
                    })
                    .and_then(Task::done)
                }
                None => Task::none(),
            },
            Msg::StoreWrap(on) => match self.settings.clone() {
                Some(s) => {
                    let pool = self.pool.clone();
                    Task::future(async move {
                        let r = pool.run(move || jobs::store_diff_wrap(&s.0, on)).await;
                        Msg::WrapStored(r.unwrap_or(Err("the wrap job stopped".into())))
                    })
                }
                None => Task::done(Msg::WrapStored(Err(NOT_OPEN.into()))),
            },
            Msg::SetAvatar(id, name) => match self.settings.clone() {
                Some(s) => {
                    let pool = self.pool.clone();
                    Task::future(async move {
                        let r = pool.run(move || jobs::set_avatar(&s.0, id, name)).await;
                        Msg::AvatarStored(r.unwrap_or(Err("the avatar job stopped".into())))
                    })
                }
                None => Task::done(Msg::AvatarStored(Err(NOT_OPEN.into()))),
            },
            Msg::AvatarStored(Ok(())) => Task::batch([
                self.apply(model::Msg::Opened),
                Task::done(Msg::GroupsChanged),
            ]),
            Msg::AvatarStored(Err(e)) => {
                tracing::warn!("avatar not saved: {e}");
                Task::none()
            }
            Msg::OpenFolder(dir) => self.open_folder(dir),
            Msg::OpenAlertSettings => {
                if let Err(e) = crate::notify::open_settings() {
                    tracing::warn!("notification settings not opened: {e}");
                }
                Task::none()
            }
            Msg::WrapStored(result) => {
                if let Err(e) = result {
                    tracing::warn!("diff.wrap not saved: {e}");
                }
                Task::none()
            }
            Msg::PolicyChanged
            | Msg::LintChanged(_)
            | Msg::AgentsChanged(_)
            | Msg::GroupsChanged
            | Msg::RefreshChanged
            | Msg::MonosChanged
            | Msg::FolderOpened
            | Msg::General(_) => Task::none(),
            Msg::Scrolled(viewport) => {
                self.repo_list.scrolled(viewport);
                Task::none()
            }
        }
    }

    fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        let effects = self.model.update(msg);
        let mut tasks: Vec<Task<Msg>> = effects.into_iter().map(|e| self.run(e)).collect();
        let picked = self.model.selected_repo();
        if self.settings.is_some() && picked != self.env.repo() {
            let reads = self.env.read(picked);
            tasks.extend(reads.into_iter().map(|e| self.run_env(e)));
        }
        if self.model.scan_due() {
            tasks.push(self.scan_profiles());
        }
        Task::batch(tasks)
    }

    fn scan_profiles(&mut self) -> Task<Msg> {
        let seq = self.model.next_scan();
        let (pool, open) = (self.pool.clone(), self.settings.clone());
        let path = self.search_path.clone().unwrap_or_default();
        let home = self.wiring.home.clone();
        Task::future(async move {
            let r = pool
                .run(move || jobs::scan_profiles(open.as_ref().map(|s| &*s.0), &path, &home))
                .await;
            let result = r.unwrap_or_else(|| Err("the profile scan stopped".into()));
            Msg::Model(model::Msg::Scanned { seq, result })
        })
    }

    fn tools_update(&mut self, m: tools::Msg) -> Task<Msg> {
        let store = self.settings.as_ref().map(|s| s.0.clone());
        let path = self.search_path.clone().unwrap_or_default();
        self.tools.update(m, store, path).map(Msg::Tools)
    }

    fn read_facts(&mut self) -> Task<Msg> {
        let seq = self.model.next_facts();
        let (pool, open) = (self.pool.clone(), self.settings.clone());
        let path = self.search_path.clone().unwrap_or_default();
        let repos = self.model.fact_targets();
        Task::future(async move {
            pool.run(move || jobs::repo_facts(open.as_ref().map(|s| &*s.0), &repos, &path))
                .await
                .map(|facts| Msg::Model(model::Msg::Facts { seq, facts }))
        })
        .and_then(Task::done)
    }

    fn open_folder(&self, dir: PathBuf) -> Task<Msg> {
        let pool = self.pool.clone();
        let path = self.search_path.clone();
        Task::future(async move {
            let r = pool
                .run(move || {
                    crate::views::projects::jobs::open_folder(&dir, path.as_deref()).map(drop)
                })
                .await;
            if let Some(Err(e)) = r {
                tracing::warn!("profile folder not opened: {e}");
            }
            Msg::FolderOpened
        })
    }

    fn run_env(&self, effect: env::Effect) -> Task<Msg> {
        let (pool, open) = (self.pool.clone(), self.settings.clone());
        let gate = self.wiring.gate.clone();
        Task::future(async move {
            let stopped = || Err("the settings job stopped".to_owned());
            let msg = match effect {
                env::Effect::Read { seq, ended, scope } => {
                    let s2 = scope.clone();
                    let result = match open {
                        None => Err(NOT_OPEN.into()),
                        Some(s) => pool
                            .run(move || jobs::env_rows(&s.0, &s2))
                            .await
                            .unwrap_or_else(stopped),
                    };
                    env::Msg::Read {
                        seq,
                        ended,
                        scope,
                        result,
                    }
                }
                env::Effect::Edit { job, scope, op } => {
                    let s2 = scope.clone();
                    let result = match open {
                        None => Err(NOT_OPEN.into()),
                        Some(s) => pool
                            .run(move || jobs::env_edit(&s.0, &s2, op, gate.as_deref()))
                            .await
                            .unwrap_or_else(stopped),
                    };
                    env::Msg::Done { job, scope, result }
                }
            };
            Msg::Env(msg)
        })
    }

    fn monos_update(&mut self, m: crate::views::monos::editor::Msg) -> Task<Msg> {
        let fx = self.monos.update(m);
        let open = self.settings.as_ref().map(|s| s.0.clone());
        Task::batch(fx.into_iter().map(|e| {
            crate::views::monos::editor::run(
                &self.pool,
                open.clone(),
                e,
                Msg::Monos,
                Msg::MonosChanged,
            )
        }))
    }

    fn run(&self, effect: Effect) -> Task<Msg> {
        let db = self.db.clone();
        Task::future(run_effect(
            self.pool.clone(),
            self.settings.clone(),
            move || db,
            effect,
        ))
    }
}
