use std::sync::Arc;

use iced::{Element, Task};

use super::model::{self, WorkspaceTab};
use super::start::{self, Pick, RowKey};
use super::{Msg, RepoView, job, jobs};
use crate::tabs::Tab;
use crate::theme::Look;
use crate::views::projects::Counter;
use crate::views::session::agent::{Out, OwnWorktree};
use crate::views::session::choice::Pick::Project;
use crate::views::session::model::{RunState, TabId};
use crate::views::session::{self, resolve};
use crate::widgets::menu;
use mono_agents::harness::SessionEvent;
use mono_core::domain::SessionId;
use mono_core::settings::Checkout;

impl RepoView {
    pub(super) fn start_opened(&mut self) -> Task<Msg> {
        Task::batch([self.reload_start(), self.load_models(false)])
    }

    pub(crate) fn agents_changed(&mut self) -> Task<Msg> {
        let seq = self.start.next_knob_load();
        self.load_start(seq)
    }

    fn repo_id(&self) -> Option<mono_core::domain::RepoId> {
        let s = self.session.as_ref()?;
        s.repo_row.as_ref().map(|r| r.id)
    }

    pub(super) fn reload_start(&mut self) -> Task<Msg> {
        let seq = self.start.next_load();
        self.load_start(seq)
    }

    fn load_start(&mut self, seq: u64) -> Task<Msg> {
        let mut spec = start::LoadSpec {
            db: self.db.clone(),
            repo: self.repo_id(),
            session: self.session.clone(),
            audit: self.wiring.audit.clone(),
            gate: self.wiring.gate.clone(),
            now: 0,
            known: self.start.loaded.known(),
            sync: self.sync_dir(),
            home: self.wiring.home.clone(),
        };
        job(
            &self.pool,
            move || {
                spec.now = jobs::now_unix();
                Arc::new(start::load(&spec))
            },
            move |r| Msg::Start(start::Msg::Loaded(seq, r.unwrap_or_default())),
        )
    }

    pub(super) fn load_models(&mut self, again: bool) -> Task<Msg> {
        if !again && let Some(c) = self.wiring.cached_models() {
            self.session_page.set_choices(c.clone());
            self.start.models = Some(c);
            return Task::none();
        }
        let seq = self.start.next_models();
        let path = self.session_page.path_env();
        let cwd = self.path.clone();
        let profile = self
            .session_page
            .default_profile()
            .and_then(|n| self.session_page.profile_named(n));
        let config = self.wiring.home.dir_for(profile.as_ref());
        job(
            &self.pool,
            move || {
                let runner = mono_agents::harness::models::HelpRunner { config };
                let r = mono_agents::harness::models::load(&runner, &path, &cwd);
                r.map_err(mono_core::err::text)
            },
            move |r| {
                let r = r.unwrap_or_else(|| Err("the models job was lost".into()));
                Msg::Start(start::Msg::Models(seq, r))
            },
        )
    }

    pub(super) fn refresh_rows(&mut self) {
        let live = self.session_page.model.live();
        let face = self.session_page.model.face;
        let mut rows = start::rows(&self.name, &live, &self.start.loaded);
        if let Some(w) = self.session_page.window_profile() {
            rows.retain(|r| session::same_profile(r.profile.as_deref(), w));
        }
        for r in rows
            .iter_mut()
            .filter(|r| matches!(r.key, start::RowKey::Stored(_)))
        {
            r.face = face;
        }
        self.model.sessions = rows;
    }

    pub(super) fn session_hooked(&mut self, m: session::Msg) -> Task<Msg> {
        if let session::Msg::Review(tab) = &m {
            return self.open_review(*tab, None);
        }
        if let session::Msg::Menu(menu::Msg::Act(Project(knob, value))) = &m {
            let save = self.start.set_knob(*knob, value.clone());
            let done = self.session_msg(m);
            return Task::batch([done, self.save_choice(save)]);
        }
        let gone = match &m {
            session::Msg::Retired(id, Ok(mono_agents::session_checkout::Retired::Removed)) => {
                Some(*id)
            }
            _ => None,
        };
        let close = match gone.filter(|id| self.model.review(*id).is_some()) {
            Some(id) => {
                let tab = Tab::Diff(super::diff::DiffKey::Session(id));
                self.apply(model::Msg::CloseTab(tab))
            }
            None => Task::none(),
        };
        let prompt = match &m {
            session::Msg::AgentStarted(id, _, r, _) => {
                let mine = self.start.pending.take_if(|(p, _)| p == id);
                mine.map(|(id, text)| (id, text, r.is_ok()))
            }
            _ => None,
        };
        let reload = match &m {
            session::Msg::AgentStarted(id, _, r, _) => {
                let fresh = self.session_page.model.agent(*id).is_some_and(|a| a.fresh);
                if let (true, Err(e)) = (fresh, r) {
                    self.start.notice = Some(e.text.clone());
                    let own = self.start.loaded.checkout == Checkout::Worktree;
                    self.start.offer_current = own && e.current_helps;
                }
                true
            }
            session::Msg::Finished(_) | session::Msg::Retired(..) => true,
            _ => false,
        };
        let count = counted_on(&m);
        let done = Task::batch([self.session_msg(m), close]);
        let lines = count.map_or_else(Task::none, |tab| self.count_lines(tab));
        let mut saves = vec![done, lines];
        if let Some(save) = self.start.fill(self.session_page.take_fills()) {
            saves.push(self.save_choice(save));
        }
        let done = Task::batch(saves);
        self.add_prompt(prompt);
        self.refresh_rows();
        if reload {
            Task::batch([done, self.reload_start()])
        } else {
            done
        }
    }

    fn sync_dir(&self) -> Option<std::path::PathBuf> {
        let data = self.db.as_deref()?.parent()?;
        let profile = self.session_page.window_launch_profile();
        let home = &self.wiring.home;
        let identity = mono_agents::harness::profiles::identity(profile.as_ref(), home)?;
        Some(mono_sync::local::dir(data, Some(identity.as_str())))
    }

    fn continue_here(&mut self, session: String) -> Task<Msg> {
        let picks = &self.start.remote;
        let row = self
            .start
            .loaded
            .remote
            .iter()
            .find(|r| r.session == session);
        let Some(row) = row.filter(|r| super::remote::off_reason(r, picks).is_none()) else {
            return Task::none();
        };
        if picks.busy.is_some() {
            return Task::none();
        }
        let Some(dir) = self.sync_dir() else {
            self.start.notice = Some("the store is not open".into());
            return Task::none();
        };
        let asked = row.session.clone();
        self.start.remote.busy = Some(asked.clone());
        self.start.remote.refused.remove(&asked);
        job(
            &self.pool,
            move || {
                mono_sync::control::continue_here(&dir, &asked)
                    .map(Arc::new)
                    .map_err(|e| e.to_string())
            },
            move |r| {
                let r = r.unwrap_or_else(|| Err("the continue job was lost".into()));
                Msg::Start(start::Msg::Continued(session, r))
            },
        )
    }

    fn continued(
        &mut self,
        session: String,
        r: Result<Arc<mono_sync::control::Continued>, String>,
    ) -> Task<Msg> {
        self.start.remote.busy = None;
        let c = match r {
            Ok(c) => c,
            Err(why) => {
                self.start.remote.refused.insert(session, why);
                return Task::none();
            }
        };
        let Ok(id) = c.session.parse().map(SessionId) else {
            self.start
                .remote
                .refused
                .insert(session, format!("not a session id: {}", c.session));
            return Task::none();
        };
        if c.repo != self.id.0.to_string() {
            self.start.notice = Some(super::remote::ELSEWHERE.to_owned());
            return self.reload_start();
        }
        let started = SessionEvent::Started {
            model: c.model.clone(),
            mode: String::new(),
            session: c.conversation.clone(),
            commands: Vec::new(),
        };
        let replayed = vec![mono_agents::harness::Replayed::Event(started)];
        let origin = session::model::Origin {
            cwd: Some(c.cwd.clone()),
            gone: None,
            profile: self.session_page.window_launch_profile(),
        };
        let title = c
            .title
            .clone()
            .unwrap_or_else(|| start::title(c.branch.as_deref()));
        let shown = self.show_sessions_page();
        let open = self.with_session_ctx(None, |p, ctx| {
            p.open_stored(ctx, title, id, replayed, origin)
        });
        self.start.remote.pick = None;
        let reload = self.reload_start();
        Task::batch([shown, open, reload])
    }

    fn adopt_stored(&mut self, id: SessionId) {
        let page = &self.session_page.model;
        let Some(tab) = page.tab_of(id) else {
            return;
        };
        let row = self.start.loaded.stored.iter().find(|s| s.listed.id == id);
        let Some(row) = row.filter(|r| r.listed.removed_worktree.is_none()) else {
            return;
        };
        let Some(path) = row.listed.worktree.clone().filter(|p| p.is_dir()) else {
            return;
        };
        let Some(repo) = self.session.as_ref().and_then(|s| s.repo_row.clone()) else {
            return;
        };
        let own = OwnWorktree {
            repo: repo.id,
            session: id,
            path,
            project: repo.path,
            default_branch: repo.default_branch,
            branch: row.listed.branch.clone(),
        };
        self.session_page.model.adopt_worktree(tab, own);
    }

    pub(crate) fn rail_counter(&self) -> Option<Counter> {
        let page = &self.session_page.model;
        let running: Vec<TabId> = page
            .tabs
            .iter()
            .map(|t| t.id)
            .filter(|id| {
                page.agent(*id)
                    .is_some_and(|a| matches!(a.state, RunState::Running | RunState::Starting))
            })
            .collect();
        let main = self.model.dirty_lines();
        match running[..] {
            [] => main.map(Counter::lines),
            [one] => {
                let own = page.agent(one).is_some_and(|a| a.origin.worktree.is_some());
                let lines = self.session_state.session_lines.get(&one).filter(|_| own);
                lines.copied().or(main).map(Counter::lines)
            }
            _ => Some(Counter {
                parallel: true,
                ..Counter::lines(main.unwrap_or((0, 0)))
            }),
        }
    }

    pub(super) fn count_lines(&mut self, tab: TabId) -> Task<Msg> {
        let own = self.session_page.model.agent(tab);
        let Some(wt) = own
            .and_then(|a| a.origin.worktree.as_ref())
            .map(|w| w.path.clone())
        else {
            return Task::none();
        };
        if self.session.is_none() {
            return Task::none();
        }
        if let Some(again) = self.session_state.lines_reading.get_mut(&tab) {
            *again = true;
            return Task::none();
        }
        self.session_state.lines_reading.insert(tab, false);
        let s = self.session.clone();
        let pool = self.pool.clone();
        job(
            &pool,
            move || s.and_then(|s| jobs::session_numstat(&s, &wt)),
            move |r| Msg::SessionLines(tab, r.flatten()),
        )
    }

    pub(super) fn lines_counted(&mut self, tab: TabId, lines: Option<(u64, u64)>) -> Task<Msg> {
        let again = self
            .session_state
            .lines_reading
            .remove(&tab)
            .unwrap_or(false);
        if let Some(l) = lines {
            self.session_state.session_lines.insert(tab, l);
        }
        if again {
            self.count_lines(tab)
        } else {
            Task::none()
        }
    }

    fn add_prompt(&mut self, prompt: Option<(session::model::TabId, String, bool)>) {
        match prompt {
            Some((id, text, true)) => self.session_page.put_prompt(id, &text),
            Some((_, text, false)) => {
                let prompt = iced::widget::text_editor::Content::with_text(&text);
                self.start.card = Some(start::Card { prompt });
            }
            None => {}
        }
    }

    pub(super) fn start_escape(&mut self) -> bool {
        self.model.workspace == WorkspaceTab::Sessions && self.start.escape()
    }

    pub(super) fn open_review(
        &mut self,
        tab: session::model::TabId,
        file: Option<String>,
    ) -> Task<Msg> {
        let own = self.session_page.model.agent(tab);
        let Some(w) = own.and_then(|a| a.origin.worktree.clone()) else {
            return Task::none();
        };
        let open = model::ReviewMsg::Open {
            session: w.session,
            path: w.path,
            file,
        };
        self.apply(model::Msg::Review(open))
    }

    pub(super) fn start_msg(&mut self, m: start::Msg) -> Task<Msg> {
        match m {
            start::Msg::Press => self.start_agent(),
            start::Msg::New => {
                if self.start.toggle_card() {
                    iced::widget::operation::focus(start::PROMPT_ID)
                } else {
                    Task::none()
                }
            }
            start::Msg::Cancel => {
                self.start.card = None;
                Task::none()
            }
            start::Msg::Prompt(act) => {
                if let Some(c) = &mut self.start.card {
                    c.prompt.perform(act);
                }
                Task::none()
            }
            start::Msg::Chip(chip, at) => {
                self.start.toggle(chip, at);
                Task::none()
            }
            start::Msg::Menu(menu::Msg::Act(pick)) => self.picked(&pick),
            start::Msg::Menu(menu::Msg::Hover(path) | menu::Msg::Open(path)) => {
                if let Some(o) = &mut self.start.open {
                    o.nav.hover(&path);
                }
                Task::none()
            }
            start::Msg::Menu(menu::Msg::Dismiss) => {
                self.start.open = None;
                Task::none()
            }
            start::Msg::Models(seq, r) => {
                if self.start.models_read(seq, r.clone()) {
                    self.session_page.set_choices(r.clone());
                    self.wiring.cache_models(r);
                }
                Task::none()
            }
            start::Msg::Loaded(seq, l) => {
                if !self.start.loaded(seq, l) {
                    return Task::none();
                }
                self.session_page.choose(self.start.launch());
                self.refresh_rows();
                Task::batch([self.read_window_usage(), self.unpark()])
            }
            start::Msg::Saved(save, r) => {
                if let Err(e) = r {
                    self.start.notice = Some(format!("not saved: {e}"));
                    if let start::Save::Fill(values) = &save {
                        self.session_page.unpropose(values.iter().map(|(k, _)| *k));
                    }
                }
                self.agents_changed()
            }
            start::Msg::Row(key) => self.open_row(key),
            start::Msg::Remote(super::remote::Act::Pick(session)) => {
                self.start.remote.pick = Some(session);
                Task::none()
            }
            start::Msg::Remote(super::remote::Act::Continue(session)) => {
                self.continue_here(session)
            }
            start::Msg::Continued(session, r) => self.continued(session, r),
            start::Msg::Drop(id) => self.drop_worktree(id),
            start::Msg::RowMenu(id, at) => {
                self.start.renaming = None;
                self.start.open = Some(start::Open {
                    chip: start::Chip::Row(id),
                    at,
                    nav: menu::Nav::default(),
                });
                Task::none()
            }
            start::Msg::RenameEdit(text) => {
                if let Some((_, draft)) = &mut self.start.renaming {
                    *draft = text;
                }
                Task::none()
            }
            start::Msg::RenameDone(keep) => self.rename_done(keep),
            start::Msg::Changed(r) => {
                self.start.notice = r.err();
                self.reload_start()
            }
            start::Msg::DeleteAnswer(yes) => self.delete_answer(yes),
            start::Msg::Deleted(id, r) => {
                self.start.notice = match r {
                    Ok(start::Retired::Removed) => None,
                    Ok(start::Retired::Kept(why)) => Some(format!("not deleted: worktree {why}")),
                    Err(e) => Some(e),
                };
                if self.start.notice.is_none() {
                    self.start.confirm_drop.take_if(|(s, _)| *s == id);
                }
                self.reload_start()
            }
            start::Msg::Dropped(id, r) => {
                match r {
                    Ok(start::Retired::Removed) => {
                        self.start.confirm_drop = None;
                        self.start.notice = None;
                    }
                    Ok(start::Retired::Kept(why)) if why.loses_work() => {
                        let n = format!("worktree has {why}: press Drop worktree again to discard");
                        self.start.notice = Some(n);
                        self.start.confirm_drop = Some((id, why));
                        return Task::none();
                    }
                    Ok(start::Retired::Kept(why)) => {
                        self.start.notice = Some(format!("worktree kept: {why}"));
                    }
                    Err(e) => self.start.notice = Some(e),
                }
                self.reload_start()
            }
            start::Msg::Replayed(id, title, r) => match r {
                Ok(events) => {
                    let shown = self.show_sessions_page();
                    let replayed = events.as_ref().clone();
                    let origin = self.start.origin(id);
                    let open = self.with_session_ctx(None, |p, c| {
                        p.open_stored(c, title, id, replayed, origin)
                    });
                    self.adopt_stored(id);
                    self.refresh_rows();
                    Task::batch([shown, open])
                }
                Err(e) => {
                    self.start.notice = Some(e);
                    Task::none()
                }
            },
        }
    }

    fn picked(&mut self, pick: &Pick) -> Task<Msg> {
        if *pick == Pick::Refresh {
            self.start.open = None;
            return self.load_models(true);
        }
        match *pick {
            Pick::Rename(id) => {
                self.start.open = None;
                let row = self.model.sessions.iter().find(|r| r.session == Some(id));
                let draft = row.map(|r| r.title.clone()).unwrap_or_default();
                self.start.renaming = Some((id, draft));
                return iced::widget::operation::focus(start::RENAME_ID);
            }
            Pick::Archive(id, on) => {
                self.start.open = None;
                return self.archive_row(id, on);
            }
            Pick::Delete(id) => {
                self.start.open = None;
                self.start.ask_delete(id, &self.model.sessions);
                return Task::none();
            }
            _ => {}
        }
        let Some(save) = self.start.pick(pick) else {
            return Task::none();
        };
        self.session_page.choose(self.start.launch());
        self.save_choice(save)
    }

    fn save_choice(&mut self, save: start::Save) -> Task<Msg> {
        let (Some(db), Some(repo)) = (self.db.clone(), self.repo_id()) else {
            self.start.notice = Some("not saved: the project is not registered".into());
            return Task::none();
        };
        let back = save.clone();
        job(
            &self.pool,
            move || start::save(&db, repo, &save),
            move |r| {
                let r = r.unwrap_or_else(|| Err("the save job was lost".into()));
                Msg::Start(start::Msg::Saved(back, r))
            },
        )
    }

    fn rename_done(&mut self, keep: bool) -> Task<Msg> {
        let Some((id, draft)) = self.start.renaming.take() else {
            return Task::none();
        };
        let name = draft.trim().to_owned();
        let (true, false, Some(repo)) = (keep, name.is_empty(), self.session.clone()) else {
            return Task::none();
        };
        if let Some(tab) = self.session_page.model.tab_of(id) {
            self.session_page.model.retitle(tab, name.clone());
        }
        job(
            &self.pool,
            move || start::rename(&repo, id, &name),
            |r| Msg::Start(start::Msg::Changed(r.unwrap_or_else(|| Err(LOST.into())))),
        )
    }

    fn archive_row(&mut self, id: SessionId, on: bool) -> Task<Msg> {
        let Some(repo) = self.session.clone() else {
            self.start.notice = Some("the store is not open".into());
            return Task::none();
        };
        let close = match self.session_page.model.tab_of(id).filter(|_| on) {
            Some(tab) => self.session_msg(session::Msg::Close(tab)),
            None => Task::none(),
        };
        let write = job(
            &self.pool,
            move || start::archive(&repo, id, on),
            |r| Msg::Start(start::Msg::Changed(r.unwrap_or_else(|| Err(LOST.into())))),
        );
        Task::batch([close, write])
    }

    fn delete_answer(&mut self, yes: bool) -> Task<Msg> {
        let Some(d) = self.start.deleting.take().filter(|_| yes) else {
            return Task::none();
        };
        if self.session_page.model.tab_of(d.id).is_some() {
            self.start.notice = Some(start::CLOSE_TAB_FIRST.into());
            return Task::none();
        }
        let store_dir = self.db.as_deref().and_then(std::path::Path::parent);
        let (Some(repo), Some(dir)) = (self.session.clone(), store_dir.map(ToOwned::to_owned))
        else {
            self.start.notice = Some("the store is not open".into());
            return Task::none();
        };
        let gate = self.wiring.gate.clone();
        let id = d.id;
        job(
            &self.pool,
            move || start::delete_session(&repo, gate.as_deref(), &d, &dir),
            move |r| {
                Msg::Start(start::Msg::Deleted(
                    id,
                    r.unwrap_or_else(|| Err(LOST.into())),
                ))
            },
        )
    }

    fn drop_worktree(&mut self, id: mono_core::domain::SessionId) -> Task<Msg> {
        let path = self
            .start
            .loaded
            .stored
            .iter()
            .find(|s| s.listed.id == id)
            .and_then(|s| s.listed.worktree.clone());
        let (Some(path), Some(repo)) = (path, self.session.clone()) else {
            self.start.notice = Some("the worktree is not known here".into());
            return Task::none();
        };
        let asked = self.start.confirm_drop.take();
        let confirmed = asked.filter(|(s, _)| *s == id).map(|(_, k)| k);
        let gate = self.wiring.gate.clone();
        job(
            &self.pool,
            move || start::drop_worktree(&repo, gate.as_deref(), id, &path, confirmed.as_ref()),
            move |r| {
                let r = r.unwrap_or_else(|| Err("the drop job was lost".into()));
                Msg::Start(start::Msg::Dropped(id, r))
            },
        )
    }

    pub(super) fn show_sessions_page(&mut self) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        self.apply(model::Msg::FocusTab(Tab::Session))
    }

    fn start_agent(&mut self) -> Task<Msg> {
        self.start.open = None;
        self.start.offer_current = false;
        if self.session_page.model.fresh_starting().is_some() {
            self.start.notice = Some(session::model::START_IN_FLIGHT.into());
            return Task::none();
        }
        let Some(snapshot) = self.model.snapshot.clone() else {
            self.start.notice = Some("the repository is not open yet".into());
            return Task::none();
        };
        self.start.notice = None;
        let branch = resolve::branch_of(&snapshot.head);
        let title = start::title(branch.as_deref());
        self.session_page.choose(self.start.launch());
        let shown = self.show_sessions_page();
        let mut refused = None;
        let started = self.with_session_ctx(None, |page, ctx| {
            page.start_fresh(ctx, title, branch).unwrap_or_else(|e| {
                refused = Some(e);
                Task::none()
            })
        });
        if let Some(e) = refused {
            self.start.notice = Some(e.into());
        } else {
            let prompt = self.start.take_prompt();
            let id = self.session_page.model.fresh_starting();
            self.start.pending = id.filter(|_| !prompt.is_empty()).map(|id| (id, prompt));
        }
        self.refresh_rows();
        Task::batch([shown, started])
    }

    pub(super) fn open_row(&mut self, key: RowKey) -> Task<Msg> {
        let tab = match key {
            RowKey::Tab(id) => Some(id),
            RowKey::Stored(sid) => self.session_page.model.tab_of(sid),
        };
        if let Some(id) = tab {
            let shown = self.show_sessions_page();
            let select = self.session_msg(session::Msg::Select(id));
            return Task::batch([shown, select]);
        }
        let RowKey::Stored(sid) = key else {
            return Task::none();
        };
        if self.session.is_none() {
            self.pending_row = Some(key);
            return Task::none();
        }
        let title = self
            .model
            .sessions
            .iter()
            .find(|r| r.key == key)
            .map_or_else(|| start::title(None), |r| r.title.clone());
        let store_dir = self.db.as_deref().and_then(std::path::Path::parent);
        let (Some(repo), Some(dir)) = (self.session.clone(), store_dir.map(ToOwned::to_owned))
        else {
            self.start.notice = Some("the store is not open".into());
            return Task::none();
        };
        job(
            &self.pool,
            move || {
                let read = |s: &mono_core::store::Store| start::replay(s, &dir, sid);
                jobs::with_store(&repo, read).unwrap_or_else(|| Err("the store is not open".into()))
            },
            move |r| {
                let r = r.unwrap_or_else(|| Err("the transcript job was lost".into()));
                Msg::Start(start::Msg::Replayed(sid, title, r.map(Arc::new)))
            },
        )
    }

    pub(crate) fn start_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if self.model.workspace != WorkspaceTab::Sessions {
            return None;
        }
        start::menu_view(l, &self.start, &self.model.sessions).map(|e| e.map(Msg::Start))
    }

    pub(crate) fn session_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if !self.session_shown() {
            return None;
        }
        self.session_page.menu_view(l).map(|e| e.map(Msg::Session))
    }
}

const LOST: &str = "the job was lost";

fn counted_on(m: &session::Msg) -> Option<TabId> {
    match m {
        session::Msg::AgentStarted(id, ..)
        | session::Msg::Agent(
            id,
            _,
            _,
            _,
            Out::Event(SessionEvent::ToolResult { .. } | SessionEvent::Diff { .. }) | Out::Ended,
        ) => Some(*id),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
