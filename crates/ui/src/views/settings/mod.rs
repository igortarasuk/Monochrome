mod about;
pub(crate) mod embed;
pub(crate) mod env;
mod jobs;
pub(crate) mod model;
pub(crate) mod sync;
pub(crate) mod tools;

use std::path::PathBuf;
use std::sync::Arc;

use crate::widgets::virtual_list::Port;
use iced::alignment::Vertical;
use iced::futures::{Stream, stream};
use iced::widget::text::Wrapping;
use iced::widget::{checkbox, column, container, row, space};
use iced::{Border, Element, Length, Task};
use mono_agents::harness::models::ModelChoices;
use mono_core::diagnostics::Tool;
use mono_core::settings::{
    GeneralSettings, Kind, Overview, Scope, ScopeKind, Section, Setting, Settings,
};

use self::model::{AvatarChoice, Card, Effect, Field, Masked, SectionRows, SettingsModel, Target};
use crate::glyphs;
use crate::icons::ui::Ui;
use crate::kit;
use crate::kit::avatar;
use crate::kit::row::RowState;
use crate::pool::Pool;
use crate::theme::{self, Look, color};
use crate::widgets::pixmap::Pixmap;
use crate::widgets::virtual_list::{VirtualList, px};
use mono_core::domain::RepoId;

pub(crate) const SEARCH_ID: &str = "settings-search";
const REPO_LIST: &str = "settings-repos";
const ENV_LIST: &str = "settings-env";
const REPO_ROWS: usize = 5;
const LABEL_EM: f32 = 14.6;
const NAME_EM: f32 = 11.5;
const BRANCH_EM: f32 = 9.2;
const MODE_EM: f32 = 8.5;
const TEXT_FIELD_EM: f32 = 36.0;
const PROFILE_NAME_EM: f32 = 12.0;
const NAV_EM: f32 = 9.0;
const PANEL_W: f32 = 1000.0;
const PANEL_H: f32 = 740.0;
const TOP: f32 = 24.0;
const TITLE_UP: f32 = 2.0;
const ROW_GAP: f32 = 4.0;
const NOT_OPEN: &str = "the settings database is not open";
const LINTERS_HEAD: &str = "Linters";
const LINTERS_NOTE: &str = "one repository, one linter; a new repository starts with all on";
const LINT_CELL_EM: f32 = 8.5;
const PROJECT_LINT_NOTE: &str = "this project only";

fn label_w(l: Look) -> f32 {
    (l.ui * LABEL_EM).round()
}

fn em_w(l: Look, em: f32) -> f32 {
    (l.ui * em).round()
}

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
    settings: Option<SettingsRef>,
    db: Option<PathBuf>,
    pub(crate) model: SettingsModel,
    repo_list: VirtualList,
    env: env::EnvModel,
    env_list: VirtualList,
    monos: crate::views::monos::editor::Editor,
    pub(crate) sync: sync::SyncView,
    pub(crate) embed: embed::EmbedView,
    pub(crate) tools: tools::ToolsView,
    look_asked: u64,
    look_shown: u64,
    search_path: Option<std::ffi::OsString>,
    alert_permission: Option<crate::notify::Permission>,
}

#[allow(clippy::disallowed_methods, reason = "boot-time read")]
fn search_path() -> Option<std::ffi::OsString> {
    std::env::var_os("PATH")
}

impl SettingsView {
    pub(crate) fn new(pool: Pool) -> Self {
        let sync = sync::SyncView::new(pool.clone());
        let embed = embed::EmbedView::new(pool.clone());
        let tools = tools::ToolsView::new(pool.clone());
        Self {
            pool,
            settings: None,
            db: None,
            model: SettingsModel::default(),
            repo_list: VirtualList::rows(REPO_LIST),
            env: env::EnvModel::default(),
            env_list: VirtualList::rows(ENV_LIST),
            monos: crate::views::monos::editor::Editor::default(),
            sync,
            embed,
            tools,
            look_asked: 0,
            look_shown: 0,
            search_path: search_path(),
            alert_permission: None,
        }
    }

    pub(crate) fn set_alert_permission(&mut self, p: crate::notify::Permission) {
        self.alert_permission = Some(p);
    }

    fn banners_control<'a>(&self, l: Look, target: &Target, field: &Field) -> Element<'a, Msg> {
        use crate::notify::Permission;
        let toggle = control(l, target, field);
        let on = field.text.trim() == "true"
            || (field.text.trim().is_empty() && field.inherited.as_deref() == Some("true"));
        let extra: Option<Element<'a, Msg>> = match self.alert_permission {
            Some(Permission::Denied) if on => Some(
                row![
                    meta(l, ALERT_DENIED, theme::WARNING),
                    kit::button::secondary(l, ALERT_OPEN, Some(Msg::OpenAlertSettings)),
                ]
                .spacing(ROW_GAP)
                .align_y(Vertical::Center)
                .into(),
            ),
            Some(Permission::Unsupported) if on => {
                Some(meta(l, ALERT_UNSUPPORTED, theme::TEXT_MUTED).into())
            }
            _ => None,
        };
        row![toggle]
            .push(extra)
            .spacing(theme::MAX_PAD)
            .align_y(Vertical::Center)
            .wrap()
            .into()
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
            self.embed.update(embed::Msg::Load, store).map(Msg::Embed),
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
                let watching = self.adopt(settings);
                Task::batch([watching, self.general(seq, general)])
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
        let home = crate::wiring::current().home;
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
                            .run(move || jobs::env_edit(&s.0, &s2, op))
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

    fn profiles_block(&self, l: Look, target: &Target, field: &Field) -> Element<'_, Msg> {
        let stored: Vec<ProfileRow> = self
            .model
            .stored_text(target)
            .unwrap_or_default()
            .lines()
            .map(ProfileRow::parse)
            .collect();
        let status = |row: &ProfileRow| -> Option<Element<'_, Msg>> {
            let name = row.name.trim();
            let same = |s: &ProfileRow| {
                s.name == name && s.dir == row.dir.trim() && s.git == row.git.trim()
            };
            if !stored.iter().any(same) {
                return Some(meta(l, PROFILE_UNSAVED, theme::WARNING).into());
            }
            let count = meta(
                l,
                sessions_word(self.model.sessions_of(name)),
                theme::TEXT_MUTED,
            );
            let scan = self.model.scan(name).map(|c| scan_line(l, c));
            Some(
                row![container(scan).width(Length::Fill), count]
                    .spacing(ROW_GAP)
                    .align_y(Vertical::Center)
                    .into(),
            )
        };
        let guard = Guard {
            armed: self.model.armed(),
            count: &|n: &str| self.model.sessions_of(n),
        };
        profiles_rows(l, target, field, &status, Some(&guard))
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let header = row![
            l.text("Settings")
                .size(l.ui + TITLE_UP)
                .font(semibold())
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::None)
                .width(Length::Fill),
            meta(l, m.status().unwrap_or(""), theme::TEXT_MUTED),
            meta(l, "Esc closes", theme::TEXT_FAINT),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        let search = kit::input::input(
            l,
            SEARCH_ID,
            Some(Ui::MagnifyingGlass),
            "Search sections and labels",
            m.query(),
            |q| Msg::Model(model::Msg::Query(q)),
        );
        let mut body = column![].spacing(ROW_GAP).width(Length::Fill);
        if m.is_loaded() {
            let sections = m.sections();
            let about = about::matches(m.query());
            if sections.is_empty() && !about {
                body = body.push(inset(muted(l, "No section or label matches.")));
            }
            for section in &sections {
                body = body.push(self.section(l, section));
            }
            if about {
                body = body.push(
                    column![
                        kit::section::section_label(l, about::TITLE, None),
                        inset(about::view(l)),
                    ]
                    .spacing(ROW_GAP),
                );
            }
        } else {
            body = body.push(inset(muted(
                l,
                m.status().unwrap_or("Settings are not loaded."),
            )));
        }
        let top = column![header, search]
            .spacing(theme::MAX_PAD)
            .padding(kit::popover::PAD);
        let mut page = column![kit::block::bar(l, top)].spacing(kit::block::GAP);
        if let Some(card) = m.card() {
            page = page.push(card_view(l, card));
        }
        let nav = kit::block::block(
            l,
            kit::block::Level::Body,
            container(self.nav(l)).padding(theme::MAX_PAD),
        )
        .height(Length::Fill);
        let middle = row![
            nav,
            kit::block::body(
                l,
                container(crate::kit::scroll::vertical(body).height(Length::Fill))
                    .padding(theme::MAX_PAD)
            ),
        ]
        .spacing(kit::block::GAP)
        .height(Length::Fill);
        page = page.push(middle);
        let panel = container(page)
            .width(Length::Fill)
            .max_width(PANEL_W)
            .height(PANEL_H)
            .padding(kit::block::GAP)
            .style(move |_| container::Style {
                background: Some(color(kit::block::ground(l)).into()),
                ..kit::popover::card_style(l)
            });
        column![
            space().height(TOP),
            container(iced::widget::opaque(panel))
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Center),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn nav(&self, l: Look) -> Element<'_, Msg> {
        let q = self.model.query().trim();
        let titles = Section::ALL.iter().map(|s| s.title()).chain([about::TITLE]);
        let rows = titles.map(|title| {
            let on = q.eq_ignore_ascii_case(title);
            let query = if on { String::new() } else { title.into() };
            let t = kit::row::tones(on, true);
            kit::row::list_button(
                l,
                l.text(title).color(t.label).wrapping(Wrapping::None),
                RowState::of(on, false, false),
                Some(Msg::Model(model::Msg::Query(query))),
            )
        });
        column(rows).width(em_w(l, NAV_EM)).into()
    }

    fn section(&self, l: Look, rows: &SectionRows) -> Element<'_, Msg> {
        let mut col =
            column![kit::section::section_label(l, rows.section.title(), None)].spacing(ROW_GAP);
        if rows.section == Section::Repositories {
            col = col.push(self.repositories(l));
        } else {
            for setting in &rows.settings {
                if setting.scope_kind() != ScopeKind::Repo {
                    col = col.push(inset(self.setting_row(l, &Target::global(*setting))));
                }
            }
            if let Some(more) = self.advanced(l, rows) {
                col = col.push(more);
            }
            if rows.section == Section::Notifications {
                col = col.push(inset(self.per_project(l, rows)));
            }
            if rows.section == Section::Monos {
                col = col.push(inset(self.monos.view(l).map(Msg::Monos)));
            }
            if rows.section == Section::Sync {
                col = col.push(inset(self.sync.view(l).map(Msg::Sync)));
            }
            if rows.section == Section::Tools {
                col = col.push(inset(self.tools.view(l).map(Msg::Tools)));
            }
            if rows.section == Section::General
                && let Some(e) = self.embed.view(l)
            {
                col = col.push(inset(e.map(Msg::Embed)));
            }
            if rows.section == Section::Agents {
                col = col.push(inset(self.project_knobs(l, rows)));
                let name = self
                    .model
                    .selected_repo()
                    .and_then(|id| self.model.repo_name(id));
                let block = env::view(l, &self.env, &self.env_list, name).map(Msg::Env);
                col = col.push(inset(block));
            }
        }
        col.width(Length::Fill).into()
    }

    fn advanced(&self, l: Look, rows: &SectionRows) -> Option<Element<'_, Msg>> {
        if rows.advanced.is_empty() {
            return None;
        }
        let open = self.model.advanced_open();
        let head = kit::section::fold_label(
            l,
            open,
            kit::section::label_text(l, "Advanced").into(),
            None,
            l.row_h(),
            Msg::Model(model::Msg::ToggleAdvanced),
        );
        let mut col = column![head].spacing(ROW_GAP);
        if open {
            for setting in &rows.advanced {
                col = col.push(inset(self.setting_row(l, &Target::global(*setting))));
            }
        }
        Some(col.into())
    }

    fn per_project(&self, l: Look, rows: &SectionRows) -> Element<'_, Msg> {
        let m = &self.model;
        let Some((id, name)) = m
            .selected_repo()
            .and_then(|id| Some((id, m.repo_name(id)?)))
        else {
            return muted(l, "No repositories registered.").into();
        };
        let mut col = column![muted(l, format!("Project {name}"))].spacing(ROW_GAP);
        for setting in &rows.settings {
            col = col.push(self.project_row(l, &Target::repo(id, *setting)));
        }
        col.into()
    }

    fn project_knobs(&self, l: Look, rows: &SectionRows) -> Element<'_, Msg> {
        let m = &self.model;
        let Some((id, name)) = m
            .selected_repo()
            .and_then(|id| Some((id, m.repo_name(id)?)))
        else {
            return muted(l, "No repositories registered.").into();
        };
        let mut col = column![muted(
            l,
            format!("Project {name}: what its sessions start with")
        )]
        .spacing(ROW_GAP);
        for setting in PROJECT_ROWS
            .into_iter()
            .filter(|s| rows.settings.contains(s))
        {
            col = col.push(self.setting_row(l, &Target::repo(id, setting)));
        }
        if let Some(choice) = self.model.repo_avatar(id) {
            col = col.push(inset(avatar_row(l, id, &choice)));
        }
        col.into()
    }

    fn repositories(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let count = m.repo_count();
        if count == 0 {
            return inset(muted(l, "No repositories registered."));
        }
        let list = self
            .repo_list
            .view(count, |ix| self.repo_row(l, ix), Msg::Scrolled);
        let mut col =
            column![container(list).height(px(count.min(REPO_ROWS), l.row_h()))].spacing(ROW_GAP);
        let Some(id) = m.selected_repo() else {
            return col.into();
        };
        if let Some(table) = self.linter_table(l) {
            col = col.push(inset(table));
        }
        if let Some(name) = m.repo_name(id) {
            col = col.push(inset(muted(l, format!("Project {name}: git"))));
        }
        for setting in Setting::ALL {
            if setting.scope_kind() == ScopeKind::Both && setting.section() == Section::Git {
                col = col.push(inset(self.project_row(l, &Target::repo(id, setting))));
            }
        }
        col.into()
    }

    fn linter_table(&self, l: Look) -> Option<Element<'_, Msg>> {
        let m = &self.model;
        let tools = m.lint_settings();
        if tools.is_empty() || m.repo_count() == 0 {
            return None;
        }
        let mut head = row![lint_name(l, space())];
        for setting in &tools {
            let title = model::lint_tool(*setting).map_or("", Tool::binary);
            head = head.push(lint_cell(l, muted(l, title).wrapping(Wrapping::None)));
        }
        let mut col = column![
            muted(l, LINTERS_HEAD),
            meta(l, LINTERS_NOTE, theme::TEXT_MUTED),
            head.spacing(theme::MAX_PAD).align_y(Vertical::Center),
        ]
        .spacing(ROW_GAP);
        for ix in 0..m.repo_count() {
            let Some(r) = m.repo_row(ix) else { continue };
            let name = l
                .text(r.name)
                .color(color(theme::TEXT))
                .wrapping(Wrapping::None);
            let mut line = row![lint_name(l, name)];
            for setting in &tools {
                let target = Target::repo(r.id, *setting);
                let on = m.lint_on(&target);
                let msg = move |v: bool| Msg::Model(model::Msg::Set(target.clone(), v.to_string()));
                let id = format!(
                    "lint-{}-{}",
                    r.id.0,
                    model::lint_tool(*setting).map_or("", Tool::binary)
                );
                line = line.push(lint_cell(l, lint_check(l, id, on, msg)));
            }
            col = col.push(line.spacing(theme::MAX_PAD).align_y(Vertical::Center));
        }
        Some(col.into())
    }

    fn repo_row(&self, l: Look, ix: usize) -> Element<'_, Msg> {
        let Some(r) = self.model.repo_row(ix) else {
            return space().height(l.row_h()).into();
        };
        let t = kit::row::tones(r.selected, true);
        let clipped = |t: String, tone: iced::Color, em: f32| {
            container(l.text(t).color(tone).wrapping(Wrapping::None))
                .width(em_w(l, em))
                .clip(true)
        };
        let mode: Element<'_, Msg> = match r.mr {
            Some(true) => kit::chip::tag_in(l, None, "MR", theme::DONE),
            Some(false) => kit::chip::tag(l, None, "direct"),
            None => space().into(),
        };
        let cells = row![
            clipped(r.name, t.label, NAME_EM),
            container(meta(l, r.path, theme::TEXT_MUTED))
                .width(Length::Fill)
                .clip(true),
            clipped(r.branch.unwrap_or_default(), t.label, BRANCH_EM),
            container(mode).width(em_w(l, MODE_EM)).clip(true),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        kit::row::list_button(
            l,
            cells,
            RowState::of(r.selected, false, false),
            Some(Msg::Model(model::Msg::SelectRepo(r.id))),
        )
    }

    fn setting_row(&self, l: Look, target: &Target) -> Element<'_, Msg> {
        let setting = target.setting;
        let field = self.model.field(target);
        let control = if setting.kind() == Kind::Secret {
            self.token_control(l)
        } else if setting == Setting::LinearTeam && self.model.teams().len() > 1 {
            self.team_control(l, target, &field)
        } else if matches!(setting, Setting::AgentModel | Setting::AgentEffort) {
            let w = crate::wiring::current();
            let help = w.cached_models().and_then(Result::ok);
            let offered = suggestions(setting, help.as_ref(), &w.reported_models());
            suggested_control(l, target, &field, offered)
        } else if self.bypass_refused(target) {
            refused_modes(l, target, &field)
        } else if setting == Setting::AgentProfiles {
            self.profiles_block(l, target, &field)
        } else if setting == Setting::Banners {
            self.banners_control(l, target, &field)
        } else {
            control(l, target, &field)
        };
        let unstable = setting == Setting::Glass && crate::glass::UNSTABLE;
        let control: Element<'_, Msg> = if unstable {
            let tag = kit::chip::tag_mini(l, crate::glass::UNSTABLE_TAG, theme::WARNING);
            row![control, tag]
                .spacing(theme::MAX_PAD)
                .align_y(Vertical::Center)
                .into()
        } else {
            control
        };
        let note = match &field.error {
            Some(e) => meta(l, e.clone(), theme::ERROR),
            None if unstable => meta(l, crate::glass::UNSTABLE_HINT, theme::TEXT_MUTED),
            None if self.bypass_refused(target) => {
                let why = crate::views::session::choice::BYPASS_OFF;
                meta(l, why, theme::TEXT_MUTED)
            }
            None => meta(l, setting.hint(), theme::TEXT_MUTED),
        };
        let cap = match setting.kind() {
            Kind::Text | Kind::Secret => Some(TEXT_FIELD_EM),
            Kind::List => Some(f32::MAX),
            _ => None,
        };
        if let Some(cap) = cap {
            stacked(l, setting.label(), control, note, cap)
        } else {
            line(l, setting.label(), control, note)
        }
    }

    fn project_row(&self, l: Look, target: &Target) -> Element<'_, Msg> {
        let setting = target.setting;
        let mut field = self.model.field(target);
        if field.text.trim().is_empty()
            && let Some(value) = field.inherited.take()
        {
            field.text = value;
        }
        field.inherited = None;
        let control = control(l, target, &field);
        let hint = setting.hint();
        let note = match &field.error {
            Some(e) => meta(l, e.clone(), theme::ERROR),
            None if hint.is_empty() => meta(l, PROJECT_LINT_NOTE, theme::TEXT_MUTED),
            None => meta(
                l,
                format!("{PROJECT_LINT_NOTE} · {hint}"),
                theme::TEXT_MUTED,
            ),
        };
        match setting.kind() {
            Kind::Text | Kind::Secret => {
                let field = container(control).max_width(em_w(l, TEXT_FIELD_EM));
                line(l, setting.label(), field, note)
            }
            Kind::List => stacked(l, setting.label(), control, note, f32::MAX),
            _ => line(l, setting.label(), control, note),
        }
    }

    fn bypass_refused(&self, target: &Target) -> bool {
        let Scope::Repo(id) = target.scope else {
            return false;
        };
        let allowed = self.model.field(&Target::repo(id, Setting::AgentBypass));
        target.setting == Setting::AgentMode && allowed.text.trim() != "true"
    }

    fn token_control(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let typed = m.token_typed();
        let hint = if m.token_set() {
            "a token is set; type a new one to replace it"
        } else {
            "paste the token"
        };
        let edit = |t: String| Msg::Model(model::Msg::TokenEdit(Masked::new(t)));
        let input = kit::input::field(l, hint, typed.expose(), edit)
            .secure(true)
            .on_submit(Msg::Model(model::Msg::TokenSet));
        let set = kit::button::secondary(
            l,
            "Set",
            (!typed.is_empty()).then(|| Msg::Model(model::Msg::TokenSet)),
        );
        let clear = kit::button::secondary(
            l,
            "Clear",
            m.token_set().then(|| Msg::Model(model::Msg::TokenClear)),
        );
        row![input, set, clear]
            .spacing(ROW_GAP)
            .align_y(Vertical::Center)
            .into()
    }

    fn team_control(&self, l: Look, target: &Target, field: &Field) -> Element<'_, Msg> {
        let pick = |text: String| Msg::Model(model::Msg::Set(target.clone(), text));
        let chosen = field.text.trim();
        let mut items = vec![("first".to_owned(), chosen.is_empty(), pick(String::new()))];
        for team in self.model.teams() {
            items.push((team.key.clone(), chosen == team.key, pick(team.key.clone())));
        }
        kit::tabs::pill_wrap(l, items.into_iter().map(|(t, on, m)| (t, on, Some(m))))
    }
}

fn changes(
    rx: tokio::sync::watch::Receiver<mono_core::settings::Change>,
    msg: Msg,
) -> impl Stream<Item = Msg> {
    stream::unfold(rx, move |mut rx| {
        let msg = msg.clone();
        async move {
            rx.changed().await.ok()?;
            Some((msg, rx))
        }
    })
}

fn lint_changes(
    rx: tokio::sync::watch::Receiver<mono_core::settings::Change>,
) -> impl Stream<Item = Msg> {
    scoped(rx, Msg::LintChanged)
}

fn scoped(
    rx: tokio::sync::watch::Receiver<mono_core::settings::Change>,
    msg: fn(Scope) -> Msg,
) -> impl Stream<Item = Msg> {
    stream::unfold(rx, move |mut rx| async move {
        rx.changed().await.ok()?;
        let scope = rx.borrow_and_update().scope.clone();
        Some((msg(scope), rx))
    })
}

fn watch_policy(settings: &Settings) -> Task<Msg> {
    let lint = Tool::ALL.map(|t| Task::stream(lint_changes(settings.watch_setting(t.setting()))));
    let agents = [
        Setting::AgentModel,
        Setting::AgentMode,
        Setting::AgentEffort,
        Setting::AgentBypass,
    ]
    .map(|s| Task::stream(scoped(settings.watch_setting(s), Msg::AgentsChanged)));
    let look = [
        Setting::Theme,
        Setting::Glass,
        Setting::GlassOpacity,
        Setting::UiFontSize,
        Setting::MonoFontSize,
        Setting::TrailingNewline,
        Setting::InlineBlame,
        Setting::DiffWrap,
        Setting::SoftWrap,
        Setting::FileIcons,
        Setting::Minimap,
        Setting::Motion,
        Setting::TerminalCopy,
    ]
    .map(|s| Task::stream(changes(settings.watch_setting(s), Msg::LookChanged)));
    Task::batch(look.into_iter().chain(lint).chain(agents).chain([
        Task::stream(changes(
            settings.watch_setting(Setting::DefaultBranch),
            Msg::PolicyChanged,
        )),
        Task::stream(changes(
            settings.watch_setting(Setting::AllowDirectCommits),
            Msg::PolicyChanged,
        )),
        Task::stream(changes(
            settings.watch_setting(Setting::ForgeRefreshSecs),
            Msg::RefreshChanged,
        )),
    ]))
}

async fn run_effect(
    pool: Pool,
    open: Option<SettingsRef>,
    path_of: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    effect: Effect,
) -> Msg {
    match effect {
        Effect::Load { job } => {
            let r = pool.run(move || jobs::fetch(open, path_of())).await;
            Msg::Fetched {
                job,
                result: r.unwrap_or_else(|| Err("the settings job stopped".into())),
            }
        }
        Effect::Save { job, writes } => {
            let results = match open {
                None => writes.iter().map(|_| Err(NOT_OPEN.into())).collect(),
                Some(s) => pool
                    .run(move || jobs::save(&s.0, &writes))
                    .await
                    .unwrap_or_default(),
            };
            Msg::Model(model::Msg::Saved { job, results })
        }
        Effect::SetToken { job, value } => {
            let result = match open {
                None => Err(NOT_OPEN.into()),
                Some(s) => pool
                    .run(move || jobs::set_token(&s.0, &value))
                    .await
                    .unwrap_or_else(|| Err("the token job stopped".into())),
            };
            Msg::Model(model::Msg::TokenDone {
                job,
                result: result.map(|()| true),
            })
        }
        Effect::ClearToken { job } => {
            let result = match open {
                None => Err(NOT_OPEN.into()),
                Some(s) => pool
                    .run(move || jobs::clear_token(&s.0))
                    .await
                    .unwrap_or_else(|| Err("the token job stopped".into())),
            };
            Msg::Model(model::Msg::TokenDone {
                job,
                result: result.map(|()| false),
            })
        }
        Effect::LoadTeams { seq } => {
            let result = match open {
                None => Err(NOT_OPEN.into()),
                Some(s) => pool
                    .run(move || jobs::teams(&s.0))
                    .await
                    .unwrap_or_else(|| Err("the teams job stopped".into())),
            };
            Msg::Model(model::Msg::Teams { seq, result })
        }
    }
}

fn control<'a>(l: Look, target: &Target, field: &Field) -> Element<'a, Msg> {
    let pick = |t: &Target, text: String| Msg::Model(model::Msg::Set(t.clone(), text));
    if let Kind::Number { min, max } = target.setting.kind()
        && target.setting == Setting::GlassOpacity
    {
        let value = field
            .text
            .trim()
            .parse::<u16>()
            .unwrap_or(max)
            .clamp(min, max);
        let t = target.clone();
        let slider = kit::input::slider(
            l,
            min..=max,
            value,
            5,
            (
                move |v: u16| Msg::Model(model::Msg::Edit(t.clone(), v.to_string())),
                Msg::Model(model::Msg::Commit(target.clone())),
            ),
        );
        let label = l
            .text(format!("{value}%"))
            .font(theme::mono_font())
            .size(l.meta())
            .color(theme::color(theme::TEXT_STRONG));
        return row![slider, label]
            .spacing(ROW_GAP)
            .align_y(iced::alignment::Vertical::Center)
            .into();
    }
    match target.setting.kind() {
        Kind::Text | Kind::Number { .. } => {
            let placeholder = placeholder(target, field);
            let t = target.clone();
            kit::input::field(l, &placeholder, &field.text, {
                let t = t.clone();
                move |v| Msg::Model(model::Msg::Edit(t.clone(), v))
            })
            .on_submit(Msg::Model(model::Msg::Commit(t)))
            .into()
        }
        Kind::List if target.setting == Setting::AgentProfiles => {
            profiles_rows(l, target, field, &|_| None, None)
        }
        Kind::List => {
            let entries: Vec<String> = field.text.lines().map(str::to_owned).collect();
            let mut col = column![].spacing(ROW_GAP);
            for ix in 0..=entries.len() {
                let (t, all) = (target.clone(), entries.clone());
                let hint = if ix == entries.len() {
                    "add a command"
                } else {
                    ""
                };
                let value = entries.get(ix).map_or("", String::as_str);
                col = col.push(
                    kit::input::field(l, hint, value, move |v| {
                        let mut now = all.clone();
                        match now.get_mut(ix) {
                            Some(slot) => *slot = v,
                            None => now.push(v),
                        }
                        Msg::Model(model::Msg::Edit(t.clone(), now.join("\n")))
                    })
                    .on_submit(Msg::Model(model::Msg::Commit(target.clone()))),
                );
            }
            col.into()
        }
        Kind::Choice(words) => {
            let pills = choice_pills(target, field, words);
            kit::tabs::pill_wrap(l, pills.into_iter().map(|(t, on, m)| (t, on, Some(m))))
        }
        Kind::Secret => space::horizontal().into(),
        Kind::Bool => {
            let own = field.text.trim();
            let inherited = own.is_empty() && field.inherited.is_some();
            let on = if inherited {
                field.inherited.as_deref().map(str::trim) == Some("true")
            } else {
                own == "true"
            };
            let (yes, no) = match target.setting {
                Setting::AllowDirectCommits | Setting::AgentBypass => ("allowed", "refused"),
                _ => ("on", "off"),
            };
            let t = target.clone();
            let toggle = checkbox(on)
                .label(if on { yes } else { no })
                .text_size(l.ui)
                .font(theme::ui_font())
                .style(move |_, status| kit::input::check_style(l, status))
                .on_toggle(move |v| Msg::Model(model::Msg::Set(t.clone(), v.to_string())));
            if field.inherited.is_none() {
                return toggle.into();
            }
            row![
                toggle,
                kit::tabs::pill_tabs(
                    l,
                    [("inherit".to_owned(), inherited, pick(target, String::new()))]
                )
            ]
            .spacing(theme::MAX_PAD)
            .align_y(Vertical::Center)
            .wrap()
            .into()
        }
    }
}

fn refused_modes<'a>(l: Look, target: &Target, field: &Field) -> Element<'a, Msg> {
    let Kind::Choice(words) = target.setting.kind() else {
        return control(l, target, field);
    };
    let pills = choice_pills(target, field, words);
    let pills = pills.into_iter().map(|(label, on, m)| {
        let inert = !on && label == mono_agents::harness::claude::BYPASS_MODE;
        (label, on, (!inert).then_some(m))
    });
    kit::tabs::pill_wrap(l, pills)
}

const NOT_SET: &str = "not set";

fn placeholder(target: &Target, field: &Field) -> String {
    match &field.inherited {
        Some(i) => format!("inherits: {i}"),
        None if KNOBS.contains(&target.setting) => NOT_SET.to_owned(),
        None => String::new(),
    }
}

fn choice_pills(target: &Target, field: &Field, words: &[&str]) -> Vec<(String, bool, Msg)> {
    let pick = |text: String| Msg::Model(model::Msg::Set(target.clone(), text));
    let chosen = field.text.trim();
    let mut items = Vec::new();
    if field.inherited.is_some() {
        items.push(("inherit".to_owned(), chosen.is_empty(), pick(String::new())));
    } else if target.setting.parse("").is_ok() {
        items.push((NOT_SET.to_owned(), chosen.is_empty(), pick(String::new())));
    }
    for word in words {
        items.push(((*word).to_owned(), chosen == *word, pick((*word).into())));
    }
    items
}

const KNOBS: [Setting; 4] = [
    Setting::AgentModel,
    Setting::AgentMode,
    Setting::AgentEffort,
    Setting::AgentBypass,
];

const PROJECT_ROWS: [Setting; 4] = [
    Setting::AgentModel,
    Setting::AgentMode,
    Setting::AgentEffort,
    Setting::AgentBypass,
];

fn suggestions(setting: Setting, help: Option<&ModelChoices>, reported: &[String]) -> Vec<String> {
    let mut out: Vec<String> = match (setting, help) {
        (Setting::AgentModel, Some(h)) => h.aliases.clone(),
        (Setting::AgentEffort, Some(h)) => h.efforts.clone(),
        _ => Vec::new(),
    };
    if setting == Setting::AgentModel {
        for m in reported {
            if !out.contains(m) {
                out.push(m.clone());
            }
        }
    }
    out
}

fn suggested_control<'a>(
    l: Look,
    target: &Target,
    field: &Field,
    offered: Vec<String>,
) -> Element<'a, Msg> {
    let input = control(l, target, field);
    if offered.is_empty() {
        return input;
    }
    let typed = field.text.trim().to_owned();
    let pills = offered.into_iter().map(|v| {
        let on = v == typed;
        let pick = Msg::Model(model::Msg::Set(target.clone(), v.clone()));
        (v, on, Some(pick))
    });
    column![input, kit::tabs::pill_wrap(l, pills)]
        .spacing(ROW_GAP)
        .into()
}

struct Guard<'g> {
    armed: Option<&'g str>,
    count: &'g dyn Fn(&str) -> usize,
}

fn sessions_word(n: usize) -> String {
    match n {
        1 => "1 session".to_owned(),
        n => format!("{n} sessions"),
    }
}

pub(crate) fn remove_question(name: &str, n: usize) -> String {
    format!(
        "Delete {name}? Its {} stay in history, read-only.",
        sessions_word(n)
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProfileRow {
    name: String,
    dir: String,
    git: String,
}

impl ProfileRow {
    fn parse(line: &str) -> Self {
        let Some((name, rest)) = line.split_once('=') else {
            return Self {
                name: line.trim().to_owned(),
                ..Self::default()
            };
        };
        let (dir, git) = rest.split_once('|').unwrap_or((rest, ""));
        Self {
            name: name.trim().to_owned(),
            dir: dir.trim().to_owned(),
            git: git.trim().to_owned(),
        }
    }

    fn line(&self) -> String {
        let (name, dir, git) = (self.name.as_str(), self.dir.trim(), self.git.trim());
        match (dir, git) {
            ("", "") => name.to_owned(),
            (d, "") => format!("{name} = {d}"),
            (d, g) => format!("{name} = {d} | {g}"),
        }
    }
}

fn joined(rows: &[ProfileRow]) -> String {
    rows.iter()
        .map(ProfileRow::line)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) const ALERT_DENIED: &str = "Permission needed";
pub(crate) const ALERT_OPEN: &str = "Open System Settings";
pub(crate) const ALERT_UNSUPPORTED: &str = "Not available on this system";
pub(crate) const PROFILE_GIT_HINT: &str = "Name <email>";
pub(crate) const PROFILE_UNSAVED: &str = "not saved: press Enter in the field to store it";

fn scan_line<'a>(l: Look, c: &mono_agents::harness::scan::Checked) -> Element<'a, Msg> {
    use mono_agents::harness::scan::Health;
    let (text, tone) = match &c.health {
        Health::Ok { account, method } => {
            let who = account
                .as_deref()
                .map_or(String::new(), |a| format!(" as {a}"));
            (format!("signed in{who} ({method})"), theme::ADDED)
        }
        Health::Problem(why) => (why.clone(), theme::WARNING),
    };
    let mark = match c.health {
        Health::Ok { .. } => "✓",
        Health::Problem(_) => "!",
    };
    let open: Element<'a, Msg> = match c.dir.as_ref().filter(|d| d.is_absolute()) {
        Some(d) => kit::button::tool_button(
            l,
            Ui::Folder,
            "Open folder".into(),
            Some(Msg::OpenFolder(d.clone())),
        ),
        None => space().width(l.ctrl()).into(),
    };
    row![
        meta(l, mark, tone),
        container(meta(l, text, tone).wrapping(Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        open,
    ]
    .spacing(ROW_GAP)
    .align_y(Vertical::Center)
    .into()
}

fn profiles_rows<'a>(
    l: Look,
    target: &Target,
    field: &Field,
    status: &dyn Fn(&ProfileRow) -> Option<Element<'a, Msg>>,
    guard: Option<&Guard<'_>>,
) -> Element<'a, Msg> {
    let entries: Vec<ProfileRow> = field.text.lines().map(ProfileRow::parse).collect();
    let mut col = column![].spacing(ROW_GAP);
    for ix in 0..=entries.len() {
        let row = entries.get(ix).cloned().unwrap_or_default();
        let name = row.name.clone();
        let edit = |set: fn(&mut ProfileRow, String)| {
            let (t, all) = (target.clone(), entries.clone());
            move |v: String| {
                let mut now = all.clone();
                if now.len() <= ix {
                    now.push(ProfileRow::default());
                }
                set(&mut now[ix], v);
                Msg::Model(model::Msg::Edit(t.clone(), joined(&now)))
            }
        };
        let hint = if ix == entries.len() {
            "add a profile"
        } else {
            "name"
        };
        let commit = Msg::Model(model::Msg::Commit(target.clone()));
        let without = || {
            let rest: Vec<ProfileRow> = entries
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != ix)
                .map(|(_, r)| r.clone())
                .collect();
            Msg::Model(model::Msg::Set(target.clone(), joined(&rest)))
        };
        let end: Element<'a, Msg> = if ix < entries.len() {
            let sessions = guard.map_or(0, |g| (g.count)(name.trim()));
            let press = if sessions == 0 {
                without()
            } else {
                Msg::Model(model::Msg::ArmRemove(Some(name.trim().to_owned())))
            };
            kit::button::tool_button(l, Ui::Trash, "Remove profile".into(), Some(press))
        } else {
            space().width(l.ctrl()).into()
        };
        let line = row![
            kit::input::field(l, hint, &row.name, edit(|r, v| r.name = v))
                .width(em_w(l, PROFILE_NAME_EM))
                .on_submit(commit.clone()),
            kit::input::field(l, "config dir", &row.dir, edit(|r, v| r.dir = v))
                .width(Length::Fill)
                .on_submit(commit.clone()),
            end,
        ]
        .spacing(ROW_GAP)
        .align_y(Vertical::Center);
        col = col.push(line);
        if ix < entries.len() {
            let git = row![
                container(meta(l, "commits as", theme::TEXT_MUTED)).width(em_w(l, PROFILE_NAME_EM)),
                kit::input::field(l, PROFILE_GIT_HINT, &row.git, edit(|r, v| r.git = v))
                    .width(Length::Fill)
                    .on_submit(commit),
                space().width(l.ctrl()),
            ]
            .spacing(ROW_GAP)
            .align_y(Vertical::Center);
            col = col.push(git);
        }
        if ix < entries.len() {
            col = col.push(status(&row));
        }
        let armed = guard.filter(|g| ix < entries.len() && g.armed == Some(name.trim()));
        if let Some(g) = armed {
            let ask = remove_question(name.trim(), (g.count)(name.trim()));
            col = col.push(
                row![
                    container(meta(l, ask, theme::WARNING)).width(Length::Fill),
                    kit::button::secondary(l, "Delete", Some(without())),
                    kit::button::ghost(l, "Cancel", Some(Msg::Model(model::Msg::ArmRemove(None)))),
                ]
                .spacing(ROW_GAP)
                .align_y(Vertical::Center),
            );
        }
    }
    col.into()
}

fn avatar_row(l: Look, id: RepoId, choice: &AvatarChoice) -> Element<'static, Msg> {
    let plate = choice.colour.as_deref().and_then(theme::project_colour);
    let auto = avatar::auto_pick(&choice.auto_from);
    let stored = choice.glyph.as_deref().and_then(avatar::animal_for);
    let mut cells = row![avatar_cell(
        l,
        "avatar-auto",
        &glyphs::avatar(auto, plate, 1),
        (0.45, stored.is_none()),
        Msg::SetAvatar(id, None),
    )]
    .spacing(ROW_GAP);
    for name in avatar::NAMES {
        let Some(animal) = avatar::animal_for(name) else {
            continue;
        };
        cells = cells.push(avatar_cell(
            l,
            &format!("avatar-{name}"),
            &glyphs::avatar(animal, plate, 1),
            (1.0, stored == Some(animal)),
            Msg::SetAvatar(id, Some(name)),
        ));
    }
    let note = format!(
        "its tab, rows and header; auto is the {} (from the name)",
        auto.name()
    );
    line(l, "Avatar", cells, meta(l, note, theme::TEXT_MUTED))
}

fn avatar_cell(
    l: Look,
    id: &str,
    pix: &Arc<Pixmap>,
    (alpha, on): (f32, bool),
    press: Msg,
) -> Element<'static, Msg> {
    let side = f32::from(u16::try_from(pix.size().0).unwrap_or(0));
    let b = iced::widget::button(
        container(pix.view(side, alpha))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(l.ctrl())
    .height(l.ctrl())
    .padding(0)
    .style(move |_, _| iced::widget::button::Style {
        border: Border {
            color: color(if on { theme::TEXT_STRONG } else { l.border() }),
            width: if on { 2.0 } else { 1.0 },
            radius: l.radius_row().into(),
        },
        ..Default::default()
    })
    .on_press(press);
    container(b).id(id.to_owned()).into()
}

fn lint_name<'a>(l: Look, el: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(el).width(em_w(l, NAME_EM)).clip(true).into()
}

fn lint_cell<'a>(l: Look, el: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(el)
        .width(em_w(l, LINT_CELL_EM))
        .align_x(iced::alignment::Horizontal::Center)
        .into()
}

fn lint_check<'a>(
    l: Look,
    id: String,
    on: bool,
    msg: impl Fn(bool) -> Msg + 'a,
) -> Element<'a, Msg> {
    let check = checkbox(on)
        .text_size(l.ui)
        .font(theme::ui_font())
        .style(move |_, status| kit::input::check_style(l, status))
        .on_toggle(msg);
    container(check).id(id).into()
}

fn line<'a>(
    l: Look,
    label: impl iced::widget::text::IntoFragment<'a>,
    control: impl Into<Element<'a, Msg>>,
    note: iced::widget::Text<'a>,
) -> Element<'a, Msg> {
    row![
        l.text(label)
            .color(color(theme::TEXT))
            .width(label_w(l))
            .height(l.ctrl())
            .align_y(Vertical::Center),
        column![
            container(row![space().height(l.ctrl()), control.into()].align_y(Vertical::Center))
                .width(Length::Fill)
                .max_width(TEXT_FIELD_EM * l.ui),
            container(note.wrapping(Wrapping::WordOrGlyph)).width(Length::Fill),
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .spacing(theme::MAX_PAD)
    .into()
}

fn stacked<'a>(
    l: Look,
    label: &'a str,
    control: impl Into<Element<'a, Msg>>,
    note: iced::widget::Text<'a>,
    wide: f32,
) -> Element<'a, Msg> {
    column![
        l.text(label).color(color(theme::TEXT)),
        container(note.wrapping(Wrapping::WordOrGlyph)).width(Length::Fill),
        container(control)
            .width(Length::Fill)
            .max_width(wide * l.ui),
    ]
    .spacing(ROW_GAP)
    .into()
}

fn card_view(l: Look, card: &Card) -> Element<'_, Msg> {
    let mut col = column![l.text(card.title.as_str()).color(color(theme::TEXT_STRONG))].spacing(2);
    for line in &card.lines {
        col = col.push(l.text(line.as_str()).color(color(theme::TEXT)));
    }
    let outline = if card.error {
        theme::ERROR
    } else {
        l.border_strong()
    };
    container(
        row![
            col.width(Length::Fill),
            kit::button::ghost(l, "Dismiss", Some(Msg::Model(model::Msg::DismissCard))),
        ]
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(theme::MAX_PAD)
    .style(move |_| container::Style {
        background: Some(color(l.bg()).into()),
        border: Border {
            color: color(outline),
            width: 1.0,
            radius: l.radius_row().into(),
        },
        ..Default::default()
    })
    .into()
}

fn muted<'a>(l: Look, t: impl Into<String>) -> iced::widget::Text<'a> {
    l.text(t.into()).color(color(theme::TEXT_MUTED))
}

fn meta<'a>(l: Look, t: impl Into<String>, tone: u32) -> iced::widget::Text<'a> {
    l.text(t.into()).size(l.meta()).color(color(tone))
}

fn inset<'a>(el: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(el)
        .width(Length::Fill)
        .padding([0.0, kit::row::PAD])
        .into()
}

fn semibold() -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Semibold,
        ..theme::ui_font()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::geometry::{disjoint, uncut_ui};
    use crate::testing::ph;
    use iced::futures::executor::block_on;
    use mono_core::domain::{Repo, RepoId};
    use mono_core::store::{Store, repos};

    fn pool() -> (Pool, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        (Pool::new(rt.handle().clone()), rt)
    }

    fn repo(path: &str) -> Repo {
        Repo {
            id: RepoId::new(),
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: mono_core::domain::RepoMeta::default(),
        }
    }

    fn open_with(rs: &[Repo]) -> (SettingsRef, Overview) {
        let store = Store::open_in_memory().unwrap();
        for r in rs {
            repos::insert(store.conn(), r).unwrap();
        }
        let s = Settings::new(store);
        let overview = s.overview().unwrap();
        (SettingsRef(Arc::new(s)), overview)
    }

    fn from_disk(open: &SettingsRef) -> (SettingsView, tokio::runtime::Runtime) {
        let (pool, rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let result = Ok((open.clone(), open.0.overview().unwrap()));
        let _ = v.update(Msg::Fetched { job: 1, result });
        assert!(v.model.is_loaded(), "the load was taken");
        (v, rt)
    }

    fn own_row(open: &SettingsRef, s: Setting) -> Option<String> {
        let o = open.0.overview().unwrap();
        let rows = &o.repos[0].overrides;
        rows.iter().find(|(k, _)| *k == s).map(|(_, t)| t.clone())
    }

    fn ready(rs: &[Repo]) -> (SettingsView, tokio::runtime::Runtime) {
        let (pool, rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let _ = v.update(Msg::Fetched {
            job: 1,
            result: Ok(open_with(rs)),
        });
        (v, rt)
    }

    fn with_facts(v: &mut SettingsView, tools: &[Tool], repos: &[(RepoId, &str, bool)]) {
        let seq = v.model.next_facts();
        let facts = model::Facts {
            installed: tools.to_vec(),
            repos: repos
                .iter()
                .map(|(id, branch, mr)| {
                    let branch = Some((*branch).to_owned());
                    (*id, model::RepoFacts { branch, mr: *mr })
                })
                .collect(),
        };
        let _ = v.update(Msg::Model(model::Msg::Facts { seq, facts }));
    }

    fn messages(
        v: &SettingsView,
        act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>),
    ) -> Vec<String> {
        let size = iced::Size::new(1024.0, 900.0);
        let el = v.view(Look::DEFAULT);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
        act(&mut ui);
        ui.into_messages().map(|m| format!("{m:?}")).collect()
    }

    #[test]
    fn boot_reads_the_general_section_and_look_changes_read_it_again() {
        use crate::testing::drain;
        let dir = tempfile::tempdir().unwrap();
        let (pool, _rt) = pool();
        let mut v = SettingsView::new(pool);
        let booted = drain(v.boot(Some(dir.path().join("m.db"))));
        assert!(
            matches!(booted.as_slice(), [Msg::Booted(1, Ok(_))]),
            "{booted:?}"
        );
        let _ = v.update(booted.into_iter().next().unwrap());
        assert!(format!("{:?}", v.settings.clone().unwrap()).starts_with("Settings"));
        let again = drain(v.update(Msg::LookChanged));
        assert!(
            matches!(again.as_slice(), [Msg::GeneralRead(2, _)]),
            "{again:?}"
        );
        let g = general_of(&again);
        let passed = drain(v.update(Msg::GeneralRead(3, g.clone())));
        assert!(matches!(passed.as_slice(), [Msg::General(_)]), "{passed:?}");
        assert!(drain(v.update(Msg::GeneralRead(2, g.clone()))).is_empty());
        assert!(drain(v.update(Msg::General(g))).is_empty());
        let (pool, _rt2) = self::pool();
        let mut none = SettingsView::new(pool);
        let failed = drain(none.boot(None));
        assert!(matches!(failed.as_slice(), [Msg::Booted(_, Err(_))]));
        assert!(drain(none.update(failed.into_iter().next().unwrap())).is_empty());
        assert!(drain(none.update(Msg::LookChanged)).is_empty());
    }

    #[test]
    fn store_wrap_writes_the_setting_and_without_a_database_says_so() {
        use crate::testing::drain;
        let (mut v, _rt) = ready(&[]);
        let done = drain(v.update(Msg::StoreWrap(false)));
        assert!(
            matches!(done.as_slice(), [Msg::WrapStored(Ok(()))]),
            "{done:?}"
        );
        let s = v.settings.clone().unwrap();
        assert!(!GeneralSettings::load(&s.0).unwrap().diff_wrap);
        assert!(drain(v.update(Msg::WrapStored(Ok(())))).is_empty());
        assert!(drain(v.update(Msg::WrapStored(Err("disk".into())))).is_empty());
        let (pool, _rt2) = self::pool();
        let mut none = SettingsView::new(pool);
        let failed = drain(none.update(Msg::StoreWrap(true)));
        assert!(
            matches!(failed.as_slice(), [Msg::WrapStored(Err(e))] if e == NOT_OPEN),
            "{failed:?}"
        );
    }

    #[test]
    fn the_wrap_setting_has_no_row_on_the_page() {
        let (v, _rt) = ready(&[]);
        let rows = v.model.sections();
        assert!(rows.iter().all(|s| !s.settings.contains(&Setting::DiffWrap)
            && !s.advanced.contains(&Setting::DiffWrap)));
    }

    fn general_of(msgs: &[Msg]) -> mono_core::settings::GeneralSettings {
        match &msgs[0] {
            Msg::General(g) | Msg::GeneralRead(_, g) => g.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn jobs_that_stop_are_reported_as_failed() {
        let (pool, rt) = pool();
        rt.shutdown_background();
        let load = block_on(run_effect(pool, None, || None, Effect::Load { job: 1 }));
        assert!(format!("{load:?}").contains("the settings job stopped"));
    }

    #[test]
    fn token_and_team_jobs_that_stop_are_reported_as_failed() {
        let (pool, rt) = pool();
        rt.shutdown_background();
        let (open, _) = open_with(&[]);
        let run = |effect| {
            block_on(run_effect(
                pool.clone(),
                Some(open.clone()),
                || None,
                effect,
            ))
        };
        let set = Effect::SetToken {
            job: 1,
            value: Masked::new("lin_api_secret"),
        };
        let done = format!("{:?}", run(set));
        assert!(done.contains("the token job stopped"), "{done}");
        assert!(!done.contains("lin_api_secret"));
        let done = format!("{:?}", run(Effect::ClearToken { job: 2 }));
        assert!(done.contains("the token job stopped"), "{done}");
        let done = format!("{:?}", run(Effect::LoadTeams { seq: 3 }));
        assert!(done.contains("the teams job stopped"), "{done}");
    }

    #[test]
    fn typing_in_the_token_box_sends_a_masked_edit() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
        let sent = messages(&v, |ui| {
            ui.click("paste the token").unwrap();
            ui.typewrite("k");
        });
        assert!(
            sent.iter().any(|m| m.starts_with("Model(TokenEdit(")),
            "{sent:?}"
        );
        assert!(sent.iter().all(|m| !m.contains("\"k\"")), "{sent:?}");
    }

    #[test]
    fn before_the_first_read_the_overlay_says_so() {
        let (pool, _rt) = pool();
        let v = SettingsView::new(pool);
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Settings are not loaded.").is_ok());
        assert!(!v.settled());
        let (mut v, _rt) = ready(&[]);
        let _ = v.open();
        let ui_text = |v: &SettingsView| {
            let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
            ui.find("reading…").is_ok()
        };
        assert!(ui_text(&v), "a reload shows its status");
        assert!(!v.settled());
    }

    #[test]
    fn the_three_sections_and_their_labels_are_shown() {
        let r = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&r));
        with_facts(&mut v, &[], &[(r.id, "trunk", true)]);
        assert!(v.settled());
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for text in [
            "Settings",
            "General",
            "Repositories",
            "Git",
            "External editor command",
            "Theme",
            "UI font size",
            "Mono font size",
            "Git binary path",
            "Branch name pattern",
            "acme",
            "/src/acme",
            "trunk",
            "MR",
            "one",
        ] {
            assert!(ui.find(text).is_ok(), "{text} is not on screen");
        }
        for gone in [
            "Default branch",
            "Commits and pushes to main",
            "Project group",
            "protected",
        ] {
            assert!(ui.find(gone).is_err(), "{gone} is still on screen");
        }
        assert!(ui.snapshot(&theme::Look::DEFAULT.iced_theme()).is_ok());
    }

    #[test]
    fn no_registered_repository_is_said_plainly() {
        let (v, _rt) = ready(&[]);
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("No repositories registered.").is_ok());
        assert!(ui.find("Default branch").is_err());
    }

    #[test]
    fn the_trailing_newline_policy_is_a_general_choice() {
        let (v, _rt) = ready(&[]);
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Trailing newline").is_ok());
        let msgs = messages(&v, |ui| ui.click("ensure").map(|_| ()).unwrap());
        assert!(
            msgs[0].contains("TrailingNewline") && msgs[0].contains("\"ensure\""),
            "{msgs:?}"
        );
    }

    #[test]
    fn pressing_a_choice_sends_an_edit() {
        let (v, _rt) = ready(&[]);
        let msgs = messages(&v, |ui| ui.click("black").map(|_| ()).unwrap());
        assert_eq!(msgs.len(), 1);
        assert!(
            msgs[0].contains("Set(") && msgs[0].contains("Theme") && msgs[0].contains("\"black\""),
            "{msgs:?}"
        );
    }

    #[test]
    fn typing_in_a_field_sends_the_whole_text() {
        let (v, _rt) = ready(&[]);
        let msgs = messages(&v, |ui| {
            ui.click("13").unwrap();
            ui.typewrite("5");
        });
        let last = msgs.last().unwrap();
        assert!(
            last.contains("UiFontSize") && last.contains("\"135\""),
            "{msgs:?}"
        );
    }

    #[test]
    fn enter_in_a_text_field_commits_it() {
        let (v, _rt) = ready(&[]);
        let msgs = messages(&v, |ui| {
            ui.click("13").unwrap();
            ui.tap_key(iced::keyboard::key::Named::Enter);
        });
        let last = msgs.last().unwrap();
        assert!(
            last.contains("Commit") && last.contains("UiFontSize"),
            "{msgs:?}"
        );
    }

    #[test]
    fn the_search_box_sends_the_query() {
        let (v, _rt) = ready(&[]);
        let msgs = messages(&v, |ui| {
            ui.click("Search sections and labels").unwrap();
            ui.typewrite("git");
        });
        assert!(msgs.last().unwrap().contains("Query(\"git\")"), "{msgs:?}");
    }

    #[test]
    fn the_bypass_switch_shows_its_value_and_sends_the_projects_edit() {
        let acme = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        let size = iced::Size::new(1024.0, 1600.0);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            v.view(Look::DEFAULT),
        );
        assert!(ui.find("Allow Bypass permissions").is_ok());
        ui.click("refused").unwrap();
        let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        let id = format!("{:?}", acme.id);
        assert!(
            msgs.iter()
                .any(|m| m.contains("AgentBypass") && m.contains(&id) && m.contains("\"true\"")),
            "{msgs:?}"
        );
    }

    #[test]
    fn the_agents_section_has_an_avatar_row_with_auto_and_the_eight_animals() {
        let acme = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        let size = iced::Size::new(1024.0, 1600.0);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            v.view(Look::DEFAULT),
        );
        assert!(ui.find("Avatar").is_ok());
        for id in std::iter::once("avatar-auto".to_owned())
            .chain(avatar::NAMES.map(|n| format!("avatar-{n}")))
        {
            assert!(ui.find(iced::widget::Id::from(id.clone())).is_ok(), "{id}");
        }
        let auto = avatar::auto_pick("acme").name();
        assert!(
            ui.find(format!(
                "its tab, rows and header; auto is the {auto} (from the name)"
            ))
            .is_ok()
        );
        ui.click(iced::widget::Id::from("avatar-fox")).unwrap();
        ui.click(iced::widget::Id::from("avatar-auto")).unwrap();
        let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        let id = format!("{:?}", acme.id);
        assert!(
            msgs.iter()
                .any(|m| m.contains("SetAvatar") && m.contains(&id) && m.contains("Some(\"fox\")")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("SetAvatar") && m.ends_with("None)")),
            "{msgs:?}"
        );
    }

    #[test]
    fn an_avatar_is_stored_in_the_pool_then_the_overlay_reads_again_and_the_rail_is_told() {
        use crate::testing::drain;
        let acme = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let done = drain(v.update(Msg::SetAvatar(acme.id, Some("owl"))));
        assert!(
            matches!(done.as_slice(), [Msg::AvatarStored(Ok(()))]),
            "{done:?}"
        );
        let s = v.settings.clone().unwrap();
        assert_eq!(
            mono_core::settings::RepositorySettings::list(&s.0).unwrap()[0]
                .meta
                .glyph
                .as_deref(),
            Some("owl")
        );
        let after = drain(v.update(Msg::AvatarStored(Ok(()))));
        assert!(
            after.iter().any(|m| matches!(m, Msg::GroupsChanged)),
            "the rail reads the registry again: {after:?}"
        );
        assert!(drain(v.update(Msg::AvatarStored(Err("disk".into())))).is_empty());
        let (pool, _rt2) = self::pool();
        let mut none = SettingsView::new(pool);
        let failed = drain(none.update(Msg::SetAvatar(acme.id, None)));
        assert!(
            matches!(failed.as_slice(), [Msg::AvatarStored(Err(e))] if e == NOT_OPEN),
            "{failed:?}"
        );
    }

    #[test]
    fn the_agents_section_has_the_projects_three_knobs_and_the_fixed_modes() {
        let acme = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        let size = iced::Size::new(1024.0, 1600.0);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            v.view(Look::DEFAULT),
        );
        for text in [
            "Project acme: what its sessions start with",
            "Agent model",
            "Agent permission mode",
            "Agent effort",
        ] {
            assert!(ui.find(text).is_ok(), "{text} is not on screen");
        }
        let Kind::Choice(modes) = Setting::AgentMode.kind() else {
            panic!("a fixed list");
        };
        for m in modes {
            assert!(ui.find(*m).is_ok(), "{m} is not a pill");
        }
        for gone in ["default", "harness default", "inherit"] {
            assert!(ui.find(gone).is_err(), "{gone} is offered");
        }
        let why = crate::views::session::choice::BYPASS_OFF;
        assert!(ui.find(why).is_ok());
        ui.click("bypassPermissions").unwrap();
        ui.click("auto").unwrap();
        let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        let id = format!("{:?}", acme.id);
        let set = |word: &str| {
            msgs.iter().any(|m| {
                m.contains("Set(") && m.contains("AgentMode") && m.contains(&id) && m.contains(word)
            })
        };
        assert!(!set("\"bypassPermissions\""), "{msgs:?}");
        assert!(set("\"auto\""), "{msgs:?}");
    }

    #[test]
    fn an_allowed_project_offers_bypass_among_its_modes() {
        let acme = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let allow = Target::repo(acme.id, Setting::AgentBypass);
        let _ = v.update(Msg::Model(model::Msg::Edit(allow, "true".into())));
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        let size = iced::Size::new(1024.0, 1600.0);
        let el = v.view(Look::DEFAULT);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
        ui.click("bypassPermissions").unwrap();
        let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("AgentMode") && m.contains("\"bypassPermissions\"")),
            "{msgs:?}"
        );
    }

    #[test]
    fn suggestions_are_what_the_harness_reported_and_a_pill_sets_the_field() {
        let help = include_str!("../../../../../tests/fixtures/claude/help.txt");
        let h = mono_agents::harness::models::parse_help(help).unwrap();
        let seen = ["claude-haiku-5-5".to_owned(), "opus".to_owned()];
        assert_eq!(
            suggestions(Setting::AgentModel, Some(&h), &seen),
            ["fable", "opus", "sonnet", "claude-haiku-5-5"]
        );
        assert_eq!(
            suggestions(Setting::AgentEffort, Some(&h), &seen),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            suggestions(Setting::AgentModel, None, &seen),
            seen,
            "without --help, only what init lines said"
        );
        assert!(suggestions(Setting::AgentEffort, None, &seen).is_empty());
        let t = Target::repo(RepoId::new(), Setting::AgentEffort);
        let field = Field {
            text: "high".into(),
            inherited: None,
            error: None,
            pending: false,
        };
        let el = suggested_control(Look::DEFAULT, &t, &field, h.efforts);
        let mut ui = crate::testing::simulator(el);
        ui.click("max").unwrap();
        let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("Set(") && m.contains("\"max\"")),
            "{msgs:?}"
        );
        let bare = suggested_control(Look::DEFAULT, &t, &field, Vec::new());
        assert!(crate::testing::simulator(bare).find("max").is_err());
    }

    #[test]
    fn a_nav_row_shows_its_section_alone_and_again_shows_them_all() {
        let (mut v, _rt) = ready(&[]);
        let row = crate::testing::simulator(v.view(Look::DEFAULT))
            .find("Agents")
            .unwrap()
            .bounds();
        let msgs = messages(&v, |ui| ui.click("Agents").map(|_| ()).unwrap());
        assert_eq!(msgs, ["Model(Query(\"Agents\"))"]);
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        assert!(
            v.model
                .sections()
                .iter()
                .all(|s| s.section == Section::Agents)
        );
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        let label = ui.find("Claude profiles").unwrap().bounds();
        assert!(row.x + row.width < label.x, "{row:?} {label:?}");
        drop(ui);
        let msgs = messages(&v, |ui| {
            ui.point_at(row.center());
            let _ = ui.simulate(iced_test::simulator::click());
        });
        assert_eq!(msgs, ["Model(Query(\"\"))"], "the selected row lets go");
    }

    #[test]
    fn a_search_narrows_the_sections_on_screen() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("theme".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Theme").is_ok());
        assert!(ui.find("Branch name pattern").is_err());
        assert!(v.model.sections().iter().all(|s| s.section != Section::Git));
        let (git, theme_label) = (
            ui.find("Git").unwrap().bounds(),
            ui.find("Theme").unwrap().bounds(),
        );
        assert!(git.x + git.width < theme_label.x, "{git:?} in the nav");
        drop(ui);
        let _ = v.update(Msg::Model(model::Msg::Query("zzz".into())));
        assert!(
            crate::testing::simulator(v.view(Look::DEFAULT))
                .find("No section or label matches.")
                .is_ok()
        );
    }

    #[test]
    fn the_agents_section_reads_and_edits_session_variables_in_the_pool() {
        use crate::testing::drain;
        let (a, b) = (repo("/src/acme"), repo("/src/beta"));
        let (pool, _rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let _ = v.update(Msg::Fetched {
            job: 1,
            result: Ok(open_with(&[a, b.clone()])),
        });
        let first = v.env.repo();
        let picked = v.update(Msg::Model(model::Msg::SelectRepo(b.id)));
        assert_eq!(v.env.repo(), Some(b.id), "a new project is read: {first:?}");
        for m in drain(picked) {
            let _ = v.update(m);
        }
        let _ = v.update(Msg::Env(env::Msg::Name("RUST_LOG".into())));
        let _ = v.update(Msg::Env(env::Msg::Source(false)));
        let _ = v.update(Msg::Env(env::Msg::Value(Masked::new("hunter22"))));
        let _ = v.update(Msg::Env(env::Msg::Where(env::Where::Any)));
        let added = v.update(Msg::Env(env::Msg::Add));
        for m in drain(added) {
            let _ = v.update(m);
        }
        assert_eq!(v.env.rows()[0].1.name, "RUST_LOG");
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Environment").is_ok() && ui.find("any branch").is_ok());
        assert!(ui.find("hunter22").is_ok(), "a public value is shown");
        drop(ui);
        let scrolled = Port {
            offset: 0.0,
            height: 10.0,
            width: 10.0,
            content: 10.0,
        };
        assert!(drain(v.update(Msg::Env(env::Msg::Scrolled(scrolled)))).is_empty());
    }

    #[test]
    fn a_repo_row_selects_and_its_fields_follow() {
        let (a, b) = (repo("/src/acme"), repo("/src/beta"));
        let (mut v, _rt) = ready(&[a, b.clone()]);
        let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
        let msgs = messages(&v, |ui| ui.click("beta").map(|_| ()).unwrap());
        assert!(msgs[0].contains("SelectRepo"), "{msgs:?}");
        let _ = v.update(Msg::Model(model::Msg::SelectRepo(b.id)));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(
            ui.find("Project beta: git").is_ok(),
            "the picked project's own block"
        );
        assert!(ui.find("Project acme: git").is_err());
    }

    #[test]
    fn the_linter_table_edits_one_cell_of_one_project() {
        let (a, b) = (repo("/src/acme"), repo("/src/beta"));
        let (mut v, _rt) = ready(&[a.clone(), b]);
        let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
        {
            let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
            assert!(ui.find(LINTERS_HEAD).is_err(), "nothing before the read");
        }
        with_facts(&mut v, &[Tool::Tflint], &[(a.id, "main", false)]);
        let msgs = messages(&v, |ui| {
            assert!(ui.find("Commits and pushes to main").is_err());
            assert!(ui.find("Project acme: linters").is_err());
            assert!(ui.find(LINTERS_HEAD).is_ok());
            assert!(ui.find("tflint").is_ok());
            assert!(ui.find("ansible-lint").is_err(), "not installed");
            ui.click(iced::widget::Id::from(format!("lint-{}-tflint", a.id.0)))
                .unwrap();
        });
        let want = format!("Repo({:?})", a.id);
        assert!(
            msgs[0].contains("LintTflint")
                && msgs[0].contains(&want)
                && msgs[0].contains("\"false\""),
            "{msgs:?}"
        );
    }

    #[test]
    fn a_repository_has_no_editable_branch_mode_or_group_only_the_read_values() {
        let r = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&r));
        let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
        with_facts(&mut v, &[], &[(r.id, "trunk", true)]);
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("trunk").is_ok() && ui.find("MR").is_ok());
        for gone in ["Default branch", "Allow direct commits", "Project group"] {
            assert!(ui.find(gone).is_err(), "{gone}");
        }
    }

    #[test]
    fn a_card_is_shown_and_dismissed() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::TokenEdit(Masked::new("tok"))));
        let _ = v.update(Msg::Model(model::Msg::TokenSet));
        let _ = v.update(Msg::Model(model::Msg::TokenDone {
            job: 2,
            result: Err("disk full".into()),
        }));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Could not save the token").is_ok());
        assert!(
            ui.snapshot(&crate::theme::Look::DEFAULT.iced_theme())
                .is_ok()
        );
        ui.click("Dismiss").unwrap();
        let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(msgs[0].contains("DismissCard"));
        let _ = v.update(Msg::Model(model::Msg::DismissCard));
        assert!(
            crate::testing::simulator(v.view(Look::DEFAULT))
                .find("Dismiss")
                .is_err()
        );
    }

    #[test]
    fn an_invalid_value_shows_its_reason_instead_of_the_hint() {
        let (mut v, _rt) = ready(&[]);
        let t = model::Target::global(Setting::UiFontSize);
        let _ = v.update(Msg::Model(model::Msg::Edit(t, "99".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("between 8 and 32").is_ok());
    }

    #[test]
    fn a_failed_fetch_leaves_the_card() {
        let (pool, _rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let _ = v.update(Msg::Fetched {
            job: 1,
            result: Err("no data directory".into()),
        });
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Cannot read settings").is_ok());
        assert!(ui.find("no data directory").is_ok());
        assert!(!v.settled());
    }

    #[test]
    fn a_load_opens_the_database_and_later_jobs_reuse_it() {
        let (pool, _rt) = pool();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("x/mono.db");
        let path = db.clone();
        let msg = block_on(run_effect(
            pool.clone(),
            None,
            move || Some(path),
            Effect::Load { job: 4 },
        ));
        let Msg::Fetched {
            job: 4,
            result: Ok((open, _)),
        } = msg
        else {
            panic!("{msg:?}")
        };
        assert!(db.exists());
        let msg = block_on(run_effect(
            pool,
            Some(open),
            || None,
            Effect::Save {
                job: 5,
                writes: vec![],
            },
        ));
        assert!(
            matches!(msg, Msg::Model(model::Msg::Saved { job: 5, .. })),
            "{msg:?}"
        );
    }

    #[test]
    fn jobs_without_an_open_database_report_it() {
        let (pool, _rt) = pool();
        let t = model::Target::global(Setting::Theme);
        let write = model::Planned {
            write: model::Write::Set(Setting::Theme.parse("black").unwrap()),
            target: t,
            sent: "black".into(),
        };
        let run = |effect| block_on(run_effect(pool.clone(), None, || None, effect));
        let Msg::Model(model::Msg::Saved { results, .. }) = run(Effect::Save {
            job: 1,
            writes: vec![write],
        }) else {
            panic!("not a save result")
        };
        assert_eq!(results, vec![Err(NOT_OPEN.to_string())]);
        let Msg::Fetched { result, .. } = run(Effect::Load { job: 4 }) else {
            panic!("not a fetch result")
        };
        assert!(result.unwrap_err().contains("no data directory"));
    }

    #[test]
    fn an_edit_shows_at_once_and_is_pending() {
        let (mut v, _rt) = ready(&[]);
        let t = model::Target::global(Setting::Theme);
        let _ = v.update(Msg::Model(model::Msg::Edit(t.clone(), "black".into())));
        assert_eq!(v.model.field(&t).text, "black");
        assert!(v.model.field(&t).pending);
    }

    #[test]
    fn writing_a_repo_policy_becomes_a_message_and_the_stream_ends_with_the_settings() {
        use iced::futures::StreamExt;
        use mono_core::settings::RepositorySettings;
        let r = repo("/src/acme");
        let (open, _) = open_with(std::slice::from_ref(&r));
        let mut stream = Box::pin(changes(
            open.0.watch_setting(Setting::DefaultBranch),
            Msg::PolicyChanged,
        ));
        RepositorySettings::set_default_branch(&open.0, r.id, "trunk").unwrap();
        assert!(matches!(block_on(stream.next()), Some(Msg::PolicyChanged)));
        let mut refresh = Box::pin(changes(
            open.0.watch_setting(Setting::ForgeRefreshSecs),
            Msg::RefreshChanged,
        ));
        let secs = Setting::ForgeRefreshSecs.parse("30").unwrap();
        open.0
            .write(
                &mono_core::settings::Scope::Global,
                Setting::ForgeRefreshSecs,
                &secs,
            )
            .unwrap();
        assert!(matches!(
            block_on(refresh.next()),
            Some(Msg::RefreshChanged)
        ));
        drop(open);
        assert!(block_on(stream.next()).is_none());
    }

    #[test]
    fn a_lint_write_streams_its_scope_for_each_tool() {
        use iced::futures::StreamExt;
        use iced::futures::executor::block_on;
        let r = repo("/src/acme");
        let (open, _) = open_with(std::slice::from_ref(&r));
        for tool in Tool::ALL {
            let mut stream = Box::pin(lint_changes(open.0.watch_setting(tool.setting())));
            let off = tool.setting().parse("false").unwrap();
            let repo_scope = Scope::Repo(r.id);
            open.0.write(&repo_scope, tool.setting(), &off).unwrap();
            let Some(Msg::LintChanged(scope)) = block_on(stream.next()) else {
                panic!("{tool:?}: no message");
            };
            assert_eq!(scope, repo_scope);
            open.0.clear(&repo_scope, tool.setting()).unwrap();
            let Some(Msg::LintChanged(scope)) = block_on(stream.next()) else {
                panic!("{tool:?}: no message after clear");
            };
            assert_eq!(scope, Scope::Repo(r.id), "inherit is a change too");
            let on = tool.setting().parse("true").unwrap();
            open.0.write(&Scope::Global, tool.setting(), &on).unwrap();
            let Some(Msg::LintChanged(scope)) = block_on(stream.next()) else {
                panic!("{tool:?}: no global message");
            };
            assert_eq!(scope, Scope::Global);
        }
    }

    #[test]
    fn an_agent_knob_write_streams_its_project_scope() {
        use iced::futures::StreamExt;
        use iced::futures::executor::block_on;
        use mono_core::settings::AgentSettings;
        let r = repo("/src/acme");
        let (open, _) = open_with(std::slice::from_ref(&r));
        let knobs = [
            Setting::AgentModel,
            Setting::AgentMode,
            Setting::AgentEffort,
        ];
        let mut streams =
            knobs.map(|s| Box::pin(scoped(open.0.watch_setting(s), Msg::AgentsChanged)));
        AgentSettings::choose_model(&open.0, r.id, Some("opus")).unwrap();
        AgentSettings::choose_mode(&open.0, r.id, Some("plan")).unwrap();
        AgentSettings::choose_effort(&open.0, r.id, Some("high")).unwrap();
        for (s, stream) in knobs.iter().zip(&mut streams) {
            let Some(Msg::AgentsChanged(scope)) = block_on(stream.next()) else {
                panic!("{s:?}: no message");
            };
            assert_eq!(scope, Scope::Repo(r.id), "{s:?}");
        }
        drop(open);
        assert!(
            block_on(streams[0].next()).is_none(),
            "ends with the settings"
        );
    }

    #[test]
    fn general_holds_no_linters_and_the_table_shows_only_the_found_ones() {
        let (mut v, _rt) = ready(&[repo("/src/acme")]);
        with_facts(&mut v, &[Tool::Tflint, Tool::AnsibleLint], &[]);
        let _ = v.update(Msg::Model(model::Msg::Query("General".into())));
        {
            let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
            assert!(ui.find(LINTERS_HEAD).is_err());
            for tool in Tool::ALL {
                let label = tool.setting().label();
                assert!(ui.find(label).is_err(), "{label}");
            }
        }
        let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for tool in [Tool::Tflint, Tool::AnsibleLint] {
            assert!(ui.find(tool.binary()).is_ok(), "{tool:?}");
        }
        for tool in [Tool::GolangciLint, Tool::Govulncheck] {
            assert!(ui.find(tool.binary()).is_err(), "{tool:?} has no binary");
        }
        assert!(ui.find("inherit").is_err());
        drop(ui);
        assert!(v.settled(), "the overlay leaves the routing to the app");
    }

    #[test]
    fn the_first_fetch_starts_watching_and_a_policy_message_is_inert_here() {
        let (pool, _rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let _ = v.update(Msg::Fetched {
            job: 1,
            result: Ok(open_with(&[])),
        });
        let _ = v.update(Msg::PolicyChanged);
        let _ = v.update(Msg::GroupsChanged);
        let _ = v.update(Msg::RefreshChanged);
        assert!(v.settled());
    }

    #[test]
    fn the_notifications_section_shows_the_defaults_and_the_selected_projects_overrides() {
        let r = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&r));
        let _ = v.update(Msg::Model(model::Msg::ShowNotifications(r.id)));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for text in [
            "Notifications",
            "Agent finished",
            "Agent needs input",
            "CI failed",
            "Project acme",
        ] {
            assert!(ui.find(text).is_ok(), "{text}");
        }
        assert!(ui.find("Default branch").is_err(), "only that section");
        assert!(
            ui.find("on").is_ok() && ui.find("inherit").is_err(),
            "U1: the project's own value, no inherit"
        );
        assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
    }

    #[test]
    fn a_project_flag_shows_the_projects_value_and_sets_it() {
        let r = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&r));
        let _ = v.update(Msg::Model(model::Msg::ShowNotifications(r.id)));
        let target = Target::repo(r.id, Setting::NotifyAgentDone);
        let _ = v.update(Msg::Model(model::Msg::Set(target, "false".into())));
        let sent = messages(&v, |ui| {
            ui.click("off").unwrap();
        });
        assert!(
            sent.iter().any(|m| m.contains("Set(")
                && m.contains("NotifyAgentDone")
                && m.contains("Repo(")
                && m.contains("\"true\"")),
            "{sent:?}"
        );
    }

    #[test]
    fn on_linux_the_glass_row_says_it_is_unstable() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Glass".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        let shown = |ui: &mut iced_test::Simulator<'_, Msg>, t: &str| ui.find(t).is_ok();
        if !crate::glass::PLATFORM {
            return;
        }
        assert!(shown(&mut ui, "Glass"));
        let linux = cfg!(target_os = "linux");
        assert_eq!(shown(&mut ui, crate::glass::UNSTABLE_TAG), linux);
        assert_eq!(shown(&mut ui, crate::glass::UNSTABLE_HINT), linux);
        assert_eq!(
            shown(&mut ui, Setting::Glass.hint()),
            !linux,
            "one hint line, the warning replaces it on Linux"
        );
    }

    #[test]
    fn on_macos_and_linux_the_glass_row_says_it_applies_at_next_start() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Glass".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        if !crate::glass::PLATFORM {
            return;
        }
        let note = if crate::glass::UNSTABLE {
            crate::glass::UNSTABLE_HINT
        } else {
            Setting::Glass.hint()
        };
        assert!(ui.find(note).is_ok(), "{note}");
        assert!(
            note.to_lowercase().starts_with("applies at next start"),
            "{note}"
        );
    }

    #[test]
    fn without_registered_projects_the_notifications_section_says_so() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Notifications".into())));
        assert!(
            crate::testing::simulator(v.view(Look::DEFAULT))
                .find("No repositories registered.")
                .is_ok()
        );
    }

    #[test]
    fn a_profile_with_sessions_asks_before_it_goes() {
        let target = Target::global(Setting::AgentProfiles);
        let field = Field {
            text: "Work = /srv/w\nSpare = /srv/s".into(),
            inherited: None,
            error: None,
            pending: false,
        };
        let count = |n: &str| if n == "Work" { 27 } else { 0 };
        let press = |armed: Option<&str>| {
            let guard = Guard {
                armed,
                count: &count,
            };
            let el = profiles_rows(Look::DEFAULT, &target, &field, &|_| None, Some(&guard));
            crate::testing::simulator(el)
        };
        let trash = crate::testing::ph(Ui::Trash);
        let mut ui = press(None);
        ui.click(trash.as_str()).unwrap();
        let msgs: Vec<Msg> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Msg::Model(model::Msg::ArmRemove(Some(n)))] if n == "Work"),
            "{msgs:?}"
        );
        let ask = remove_question("Work", 27);
        assert_eq!(
            ask,
            "Delete Work? Its 27 sessions stay in history, read-only."
        );
        let mut ui = press(Some("Work"));
        assert!(ui.find(ask.as_str()).is_ok());
        ui.click("Delete").unwrap();
        let msgs: Vec<Msg> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Msg::Model(model::Msg::Set(_, rest))] if rest == "Spare = /srv/s"),
            "{msgs:?}"
        );
    }

    #[test]
    fn system_notifications_say_when_macos_refuses_them() {
        use crate::notify::Permission;
        let (mut v, _rt) = ready(&[]);
        let target = Target::global(Setting::Banners);
        let field = |text: &str| Field {
            text: text.into(),
            inherited: None,
            error: None,
            pending: false,
        };
        let shown = |v: &SettingsView, text: &str| {
            let mut ui =
                crate::testing::simulator(v.banners_control(Look::DEFAULT, &target, &field(text)));
            ui.find(ALERT_DENIED).is_ok()
        };
        assert!(!shown(&v, "true"), "not asked yet");
        v.set_alert_permission(Permission::Denied);
        assert!(!shown(&v, "false"), "off: nothing to ask for");
        assert!(shown(&v, "true"));
        let mut ui =
            crate::testing::simulator(v.banners_control(Look::DEFAULT, &target, &field("true")));
        ui.click(ALERT_OPEN).unwrap();
        assert!(
            ui.into_messages()
                .any(|m| matches!(m, Msg::OpenAlertSettings)),
            "the button opens System Settings"
        );
        v.set_alert_permission(Permission::Granted);
        assert!(!shown(&v, "true"));
        v.set_alert_permission(Permission::Unsupported);
        let mut ui =
            crate::testing::simulator(v.banners_control(Look::DEFAULT, &target, &field("true")));
        assert!(ui.find(ALERT_UNSUPPORTED).is_ok());
    }

    #[test]
    fn a_profiles_commit_identity_is_typed_under_its_folder() {
        let target = Target::global(Setting::AgentProfiles);
        let field = Field {
            text: "Work = /srv/w".into(),
            inherited: None,
            error: None,
            pending: false,
        };
        let el = profiles_rows(Look::DEFAULT, &target, &field, &|_| None, None);
        let mut ui = crate::testing::simulator(el);
        ui.click(PROFILE_GIT_HINT).unwrap();
        let _ = ui.typewrite("A <a@x.io>");
        let last = ui.into_messages().filter_map(|m| match m {
            Msg::Model(model::Msg::Edit(_, text)) => Some(text),
            _ => None,
        });
        assert_eq!(last.last().as_deref(), Some("Work = /srv/w | A <a@x.io>"));
    }

    #[test]
    fn a_profile_row_typed_but_not_stored_says_so() {
        let (mut v, _rt) = ready(&[]);
        let target = Target::global(Setting::AgentProfiles);
        let _ = v.update(Msg::Model(model::Msg::Query("Claude profiles".into())));
        let text = "work = /srv/acme/cfg";
        let _ = v.update(Msg::Model(model::Msg::Edit(target, text.into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find(PROFILE_UNSAVED).is_ok());
    }

    #[test]
    fn claude_profiles_have_a_name_and_a_path_field_and_remove() {
        let row = |n: &str, d: &str, g: &str| ProfileRow {
            name: n.into(),
            dir: d.into(),
            git: g.into(),
        };
        assert_eq!(row("work", " /cfg ", "").line(), "work = /cfg");
        assert_eq!(row("bare", "", "").line(), "bare");
        assert_eq!(
            row("me", "/cfg", " Me <me@x.io> ").line(),
            "me = /cfg | Me <me@x.io>"
        );
        assert_eq!(ProfileRow::parse("work = /cfg"), row("work", "/cfg", ""));
        assert_eq!(ProfileRow::parse("bare"), row("bare", "", ""));
        assert_eq!(
            ProfileRow::parse("me = /cfg | Me <me@x.io>"),
            row("me", "/cfg", "Me <me@x.io>")
        );
        let (mut v, _rt) = ready(&[]);
        let target = Target::global(Setting::AgentProfiles);
        let text = "work = /srv/acme/cfg\nbare";
        let _ = v.update(Msg::Model(model::Msg::Edit(target, text.into())));
        let _ = v.update(Msg::Model(model::Msg::Query("Claude profiles".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for label in [
            "Claude profiles",
            "work",
            "/srv/acme/cfg",
            "bare",
            "add a profile",
        ] {
            assert!(ui.find(label).is_ok(), "{label}");
        }
        ui.click("/srv/acme/cfg").unwrap();
        ui.tap_key(iced::keyboard::key::Named::End);
        ui.typewrite("2");
        let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            sent.iter().any(|m| m.contains("work = /srv/acme/")
                && m.contains('2')
                && m.contains("\\nbare")),
            "{sent:?}"
        );
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        ui.click("add a profile").unwrap();
        ui.typewrite("n");
        let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            sent.iter().any(|m| m.contains("\\nn")),
            "a new name is a new line: {sent:?}"
        );
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        ui.click(Ui::Trash.glyph().to_string().as_str()).unwrap();
        let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            sent.iter()
                .any(|m| m.contains("Set(") && m.contains("\"bare\"")),
            "{sent:?}"
        );
    }

    #[test]
    fn the_more_editors_setting_is_a_list_with_a_row_per_command_and_one_to_add() {
        let (mut v, _rt) = ready(&[]);
        let target = Target::global(Setting::MoreEditors);
        let _ = v.update(Msg::Model(model::Msg::Edit(target, "zed\nkate -b".into())));
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("zed").is_ok() && ui.find("kate -b").is_ok());
        assert!(ui.find("add a command").is_ok(), "the empty row to add one");
        ui.click("zed").unwrap();
        ui.typewrite("2");
        let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            sent.iter().any(|m| m.contains("Edit(")
                && m.contains("MoreEditors")
                && m.contains("zed2\\nkate -b")),
            "{sent:?}"
        );
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        ui.click("add a command").unwrap();
        ui.typewrite("x");
        ui.tap_key(iced::keyboard::key::Named::Enter);
        let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            sent.iter().any(|m| m.contains("zed\\nkate -b\\nx")),
            "{sent:?}"
        );
        assert!(sent.iter().any(|m| m.contains("Commit(")), "{sent:?}");
    }

    fn sees(v: &SettingsView, texts: &[&str]) {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for t in texts {
            assert!(ui.find(*t).is_ok(), "missing {t}");
        }
    }

    fn lacks(v: &SettingsView, texts: &[&str]) {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for t in texts {
            assert!(ui.find(*t).is_err(), "unexpected {t}");
        }
    }

    #[test]
    fn linear_shows_one_token_row_and_a_collapsed_advanced_group() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
        let (closed, open) = (ph(Ui::CaretRight), ph(Ui::CaretDown));
        sees(
            &v,
            &["Linear API token", "Set", "Clear", "Advanced", &closed],
        );
        lacks(&v, &[&open]);
        lacks(
            &v,
            &[
                "Linear endpoint",
                "Linear key file",
                "Linear team key",
                "Week target (hours)",
                "Default labels for new issues",
            ],
        );
        let sent = messages(&v, |ui| {
            ui.click("Advanced").unwrap();
        });
        assert_eq!(sent, ["Model(ToggleAdvanced)"]);
        let _ = v.update(Msg::Model(model::Msg::ToggleAdvanced));
        sees(
            &v,
            &["Advanced", &open, "Linear endpoint", "Linear key file"],
        );
        lacks(&v, &[&closed]);
    }

    #[test]
    fn the_token_box_is_masked_and_set_waits_for_text() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
        let sent = messages(&v, |ui| {
            let _ = ui.click("Set");
        });
        assert!(sent.is_empty(), "nothing typed, nothing to set: {sent:?}");
        let _ = v.update(Msg::Model(model::Msg::TokenEdit(Masked::new(
            "lin_api_secret",
        ))));
        let sent = messages(&v, |ui| {
            ui.click("Set").unwrap();
        });
        assert_eq!(sent, ["Model(TokenSet)"]);
        assert!(
            sent.iter().all(|m| !m.contains("lin_api_secret")),
            "the message does not print the token"
        );
        lacks(&v, &["lin_api_secret"]);
    }

    #[test]
    fn clear_needs_a_stored_token() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
        let sent = messages(&v, |ui| {
            let _ = ui.click("Clear");
        });
        assert!(sent.is_empty(), "{sent:?}");
        let s = Settings::new(Store::open_in_memory().unwrap());
        s.set_secret(Setting::LinearToken, "tok").unwrap();
        let o = s.overview().unwrap();
        let (pool, _rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let _ = v.update(Msg::Fetched {
            job: 1,
            result: Ok((SettingsRef(Arc::new(s)), o)),
        });
        let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
        let sent = messages(&v, |ui| {
            ui.click("Clear").unwrap();
        });
        assert_eq!(sent, ["Model(TokenClear)"]);
        lacks(&v, &["tok"]);
    }

    #[test]
    fn the_team_choice_shows_with_several_teams_and_picks_by_key() {
        let (mut v, _rt) = ready(&[]);
        let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
        let seq = 1;
        assert!(
            v.model.update(model::Msg::RefreshTeams).is_empty(),
            "the open already asked"
        );
        lacks(&v, &["Linear team key"]);
        let teams = ["ENG", "OPS"]
            .into_iter()
            .map(|k| model::TeamChoice {
                key: k.into(),
                name: k.into(),
            })
            .collect();
        let _ = v.update(Msg::Model(model::Msg::Teams {
            seq,
            result: Ok(teams),
        }));
        sees(&v, &["Linear team key", "first", "ENG", "OPS"]);
        let sent = messages(&v, |ui| {
            ui.click("OPS").unwrap();
        });
        assert_eq!(sent.len(), 1);
        assert!(
            sent[0].contains("Set(") && sent[0].contains("OPS"),
            "{sent:?}"
        );
    }

    #[test]
    fn the_teams_effect_over_an_open_store_without_a_key_answers_with_an_error() {
        let (pool, _rt) = pool();
        let (open, _) = open_with(&[]);
        let done = block_on(run_effect(
            pool,
            Some(open),
            || None,
            Effect::LoadTeams { seq: 5 },
        ));
        assert!(matches!(
            done,
            Msg::Model(model::Msg::Teams {
                seq: 5,
                result: Err(_)
            })
        ));
    }

    #[test]
    fn the_token_effects_run_in_the_pool_and_answer_with_the_model_message() {
        let (pool, _rt) = pool();
        let (open, _) = open_with(&[]);
        let done = block_on(run_effect(
            pool.clone(),
            Some(open.clone()),
            || None,
            Effect::SetToken {
                job: 4,
                value: Masked::new("lin_api_secret"),
            },
        ));
        assert!(matches!(
            done,
            Msg::Model(model::Msg::TokenDone {
                job: 4,
                result: Ok(true)
            })
        ));
        assert_eq!(
            open.0.secret(Setting::LinearToken).unwrap().as_deref(),
            Some("lin_api_secret")
        );
        let done = block_on(run_effect(
            pool.clone(),
            Some(open),
            || None,
            Effect::ClearToken { job: 5 },
        ));
        assert!(matches!(
            done,
            Msg::Model(model::Msg::TokenDone {
                job: 5,
                result: Ok(false)
            })
        ));
        let done = block_on(run_effect(
            pool,
            None,
            || None,
            Effect::LoadTeams { seq: 3 },
        ));
        assert!(matches!(
            done,
            Msg::Model(model::Msg::Teams {
                seq: 3,
                result: Err(_)
            })
        ));
    }

    #[test]
    fn not_set_empties_the_projects_mode_and_its_chip_falls_back() {
        use crate::views::session::choice::{self, Choice, Knob, Source};
        use iced_test::selector::{Candidate, Target as Hit};
        use mono_core::settings::AgentSettings;
        let acme = repo("/src/acme");
        let (open, _) = open_with(std::slice::from_ref(&acme));
        AgentSettings::choose_mode(&open.0, acme.id, Some("plan")).unwrap();
        let overview = open.0.overview().unwrap();
        let (pool, _rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let result = Ok((open.clone(), overview));
        let _ = v.update(Msg::Fetched { job: 1, result });
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        let size = iced::Size::new(1024.0, 1600.0);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            v.view(Look::DEFAULT),
        );
        assert!(ui.find("default").is_err(), "never that word");
        let pill = |c: Candidate<'_>| match c {
            Candidate::Text { content, .. } if content == NOT_SET => Some(Hit::from(c)),
            _ => None,
        };
        ui.click(pill).unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        let said = format!("{sent:?}");
        assert!(
            said.contains("AgentMode") && said.contains("\"\""),
            "{said}"
        );
        for m in sent {
            for done in crate::testing::drain(v.update(m)) {
                let _ = v.update(done);
            }
        }
        let chosen = AgentSettings::chosen(&open.0, acme.id).unwrap();
        assert_eq!(chosen.mode, None, "nothing saved");
        let project = Choice {
            mode: chosen.mode.clone(),
            ..Choice::default()
        };
        let none = Choice::default();
        let chip = choice::shown(Knob::Mode, &none, &none, &project);
        assert_eq!(
            (chip.text.as_str(), chip.source),
            ("Auto", Source::Fallback),
            "the launch's fallback"
        );
        assert!(chosen.is_unset(Setting::AgentMode), "the fill refuses it");
        let (disk, _rt2) = from_disk(&open);
        assert_eq!(own_row(&open, Setting::AgentMode), Some(String::new()));
        let mode = Target::repo(acme.id, Setting::AgentMode);
        assert_eq!(disk.model.field(&mode).text, "");
        let on: Vec<String> = choice_pills(&mode, &disk.model.field(&mode), &[])
            .into_iter()
            .filter_map(|(label, on, _)| on.then_some(label))
            .collect();
        assert_eq!(on, [NOT_SET], "reads back not set");
    }

    #[test]
    fn an_emptied_model_field_is_not_set_and_shows_so() {
        use mono_core::settings::AgentSettings;
        let acme = repo("/src/acme");
        let (open, _) = open_with(std::slice::from_ref(&acme));
        let name = Target::repo(acme.id, Setting::AgentModel);
        let effort = Target::repo(acme.id, Setting::AgentEffort);
        AgentSettings::choose_model(&open.0, acme.id, Some("opus")).unwrap();
        let (pool, _rt) = pool();
        let mut v = SettingsView::new(pool);
        let _ = v.open();
        let result = Ok((open.clone(), open.0.overview().unwrap()));
        let _ = v.update(Msg::Fetched { job: 1, result });
        assert_eq!(placeholder(&effort, &v.model.field(&effort)), NOT_SET);
        assert_eq!(placeholder(&name, &v.model.field(&name)), NOT_SET);
        let _ = v.update(Msg::Model(model::Msg::Edit(name.clone(), String::new())));
        for done in crate::testing::drain(v.update(Msg::Model(model::Msg::Commit(name.clone())))) {
            let _ = v.update(done);
        }
        let chosen = AgentSettings::chosen(&open.0, acme.id).unwrap();
        assert_eq!(chosen.model, None, "emptied");
        assert!(chosen.is_unset(Setting::AgentModel), "the engineer's act");
        assert!(!chosen.is_unset(Setting::AgentEffort), "never saved");
        let (disk, _rt2) = from_disk(&open);
        assert_eq!(own_row(&open, Setting::AgentModel), Some(String::new()));
        assert_eq!(own_row(&open, Setting::AgentEffort), None, "no row");
        let field = disk.model.field(&name);
        assert_eq!((field.text.as_str(), field.inherited), ("", None));
        assert_eq!(placeholder(&name, &disk.model.field(&name)), NOT_SET);
        let inherit = Target::repo(acme.id, Setting::BranchPattern);
        let push = v.model.field(&inherit);
        assert!(placeholder(&inherit, &push).starts_with("inherits: "));
        let theme = Target::global(Setting::Theme);
        assert_eq!(placeholder(&theme, &v.model.field(&theme)), "");
    }

    fn agents_at(v: &SettingsView, width: f32) -> iced_test::Simulator<'_, Msg> {
        let size = iced::Size::new(width, 1600.0);
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT))
    }

    fn found(ui: &mut iced_test::Simulator<'_, Msg>, t: &str) -> iced::Rectangle {
        ui.find(t)
            .unwrap_or_else(|_| panic!("{t} is drawn"))
            .bounds()
    }

    #[test]
    fn a_rows_note_never_overlaps_its_control_at_any_width() {
        let acme = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
        let why = crate::views::session::choice::BYPASS_OFF;
        let bypass = Setting::AgentBypass.hint();
        for width in [640.0, 1024.0] {
            let mut ui = agents_at(&v, width);
            let note = found(&mut ui, why);
            for pill in ["not set", "acceptEdits", "auto", "bypassPermissions"] {
                let p = found(&mut ui, pill);
                assert!(disjoint(p, note), "{width}: {pill} {p:?} under {note:?}");
                assert!(
                    uncut_ui(Look::DEFAULT, pill, p),
                    "{width}: {pill} squeezed to {p:?}"
                );
            }
            let note = found(&mut ui, bypass);
            let check = found(&mut ui, "refused");
            assert!(disjoint(check, note), "{width}: {check:?} {note:?}");
            assert!(note.x <= check.x + 0.5, "{width}: {note:?} floats");
        }
    }

    #[test]
    fn a_line_puts_its_note_under_a_control_wider_than_the_room() {
        let words: Vec<(String, bool, Option<Msg>)> = (0..12)
            .map(|i| (format!("choice{i}"), false, Some(Msg::LookChanged)))
            .collect();
        let pills = kit::tabs::pill_wrap(Look::DEFAULT, words);
        let el = line(
            Look::DEFAULT,
            "Label",
            pills,
            meta(Look::DEFAULT, "the note", 0),
        );
        let size = iced::Size::new(480.0, 400.0);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
        let note = found(&mut ui, "the note");
        for i in 0..12 {
            let p = found(&mut ui, &format!("choice{i}"));
            assert!(disjoint(p, note), "choice{i} {p:?} {note:?}");
            assert!(
                uncut_ui(Look::DEFAULT, &format!("choice{i}"), p),
                "choice{i} squeezed"
            );
            assert!(p.x + p.width <= size.width + 0.5, "choice{i} off the edge");
        }
    }

    const ELSEWHERE: [(Setting, &str); 14] = [
        (Setting::LinearPlanner, "Calendar → Plan with agent"),
        (Setting::LintTflint, "the linter table of Repositories"),
        (Setting::LintAnsibleLint, "the linter table of Repositories"),
        (
            Setting::LintGolangciLint,
            "the linter table of Repositories",
        ),
        (Setting::LintGovulncheck, "the linter table of Repositories"),
        (
            Setting::DefaultBranch,
            "the repository row's branch, read from git",
        ),
        (
            Setting::AllowDirectCommits,
            "the repository row's MR or direct, from the server",
        ),
        (Setting::DiffWrap, "the diff toolbar's Wrap"),
        (
            Setting::LinearTeam,
            "team pills once the key sees two teams",
        ),
        (
            Setting::LinearWeekTargetHours,
            "the Calendar page's week target",
        ),
        (Setting::AgentProfile, "the Start control's profile chip"),
        (Setting::AgentCheckout, "the Start control's checkout chip"),
        (Setting::SessionEnv, "the session variables block of Agents"),
        (Setting::AuditRules, "the Audit page's rules editor"),
    ];

    #[test]
    fn about_shows_this_builds_commit_and_its_nav_row_opens_it() {
        let acme = repo("/src/acme");
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let size = iced::Size::new(1024.0, 4000.0);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            v.view(Look::DEFAULT),
        );
        let _ = ui.click(about::TITLE);
        let asked: Vec<Msg> = ui.into_messages().collect();
        assert!(
            asked
                .iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::Query(q)) if q == about::TITLE)),
            "{asked:?}"
        );
        let _ = v.update(Msg::Model(model::Msg::Query("commit".into())));
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            v.view(Look::DEFAULT),
        );
        assert!(ui.find(env!("MONO_COMMIT")).is_ok(), "the commit is shown");
        assert!(ui.find(about::COPY).is_ok());
        assert!(about::text().contains(env!("MONO_COMMIT")));
        drop(ui);
        let _ = v.update(Msg::Model(model::Msg::Query("General".into())));
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            v.view(Look::DEFAULT),
        );
        assert!(
            ui.find(env!("MONO_COMMIT")).is_err(),
            "another search hides it"
        );
    }

    #[test]
    fn every_setting_has_a_row_or_a_named_place() {
        let acme = repo("/src/acme");
        let mut missing = Vec::new();
        for section in mono_core::settings::Section::ALL {
            let (mut v, _rt) = ready(std::slice::from_ref(&acme));
            let _ = v.update(Msg::Model(model::Msg::Query(section.title().into())));
            let _ = v.update(Msg::Model(model::Msg::ToggleAdvanced));
            with_facts(&mut v, &Tool::ALL, &[]);
            let size = iced::Size::new(1024.0, 4000.0);
            let el = v.view(Look::DEFAULT);
            let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
            for s in Setting::ALL.into_iter().filter(|s| s.section() == section) {
                if ELSEWHERE.iter().any(|(e, _)| *e == s)
                    || (s == Setting::Glass && !crate::glass::PLATFORM)
                {
                    continue;
                }
                if ui.find(s.label()).is_err() {
                    missing.push(s);
                }
            }
        }
        assert!(missing.is_empty(), "no row and no named place: {missing:?}");
    }
}
