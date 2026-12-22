use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;
use mono_core::redact::Masked;
use mono_core::store::profiles::Profiled;
use mono_sync::cert::CertInfo;
use mono_sync::client::ClientError;
use mono_sync::control::{ControlError, Keys, Zeroizing};
use mono_sync::leave::Left;
use mono_sync::proto::{Members, Reason, Target};
use mono_sync::queue::Status;

use crate::pool::Pool;
use crate::views::share;

mod cert;
mod view;

use self::cert::{import_ca, pick_ca, refused_info};
pub(super) use self::view::{FIELD_EM, head, note, row_of};

const NO_LABEL: &str = "name this window's profile in Settings → Agents before enrolling";

const UNLINKING: &str = "unlinking…";
const UNLINKED: &str = "unlinked; sessions and memory stay on this device";
const INVITE_HOURS: u64 = 24;
const POLL: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snap {
    pub(crate) dir: PathBuf,
    pub(crate) enrolled: bool,
    pub(crate) addr: Option<String>,
    pub(crate) device: Option<String>,
    pub(crate) user: Option<String>,
    pub(crate) tenants: Vec<String>,
    pub(crate) status: Option<Status>,
    pub(crate) keys: Option<Result<Keys, ControlError>>,
    pub(crate) ca: Option<(PathBuf, CertInfo)>,
}

impl Snap {
    fn personal(&self) -> Option<String> {
        self.tenants
            .iter()
            .find(|t| t.starts_with("personal:"))
            .cloned()
            .or_else(|| self.user.as_ref().map(|u| format!("personal:{u}")))
    }

    fn teams(&self) -> Vec<String> {
        self.tenants
            .iter()
            .filter(|t| !t.starts_with("personal:"))
            .cloned()
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Log {
    NotSetUp,
    Ready,
    Locked(Vec<String>),
}

pub(crate) fn log_of(s: Option<&Status>) -> Log {
    match s.and_then(|s| s.log.as_deref()) {
        None => Log::NotSetUp,
        Some("ready") => Log::Ready,
        Some(t) => Log::Locked(
            t.strip_prefix("locked:")
                .unwrap_or(t)
                .split(';')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect(),
        ),
    }
}

#[derive(Default)]
struct Phrase(Zeroizing<String>);

impl Phrase {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Phrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Phrase(..)")
    }
}

pub(crate) fn hhmm(stamp: &str) -> String {
    stamp
        .split('T')
        .nth(1)
        .map_or_else(|| stamp.to_owned(), |t| t.chars().take(5).collect())
}

pub(crate) fn trouble(s: &Status, title: &dyn Fn(&str) -> String) -> Option<String> {
    if !s.running {
        return Some("sync service not running".into());
    }
    if let Some(l) = s.leases.iter().find(|l| l.problem.is_some()) {
        return Some(format!("lease lost: {}", title(&l.session)));
    }
    s.last_error
        .as_ref()
        .filter(|_| s.queued > 0)
        .map(|_| format!("sync queue {} · stuck", s.queued))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Invite {
    tenant: String,
    pub(crate) user: String,
    got: Option<Result<(String, String), String>>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Refresh,
    Loaded(Result<Arc<Snap>, String>),
    Members(String, Result<Members, String>),
    Server(String),
    Import,
    Picked(Option<PathBuf>),
    Imported(Result<(PathBuf, CertInfo), Box<CertInfo>>),
    Code(String),
    Join,
    Joined(Result<String, String>),
    Start,
    Started(Result<String, String>),
    InviteOpen(String),
    InviteUser(String),
    InviteSend,
    Invited(Result<(String, String), String>),
    Copy(String),
    Revoke(String, String),
    Revoked(Result<String, String>),
    Poll(u64),
    Phrase(Masked),
    Unlock(String),
    Unlocked(Result<Keys, String>),
    UnlinkAsk(bool),
    Unlink,
    Unlinked(Result<Left, String>),
}

#[derive(Debug)]
pub(crate) struct SyncView {
    pool: Pool,
    db: Option<PathBuf>,
    pub(crate) profile: Option<String>,
    who: Profiled,
    pub(crate) snap: Option<Result<Arc<Snap>, String>>,
    members: BTreeMap<String, Result<Members, String>>,
    pub(crate) server: String,
    pub(crate) ca: String,
    code: String,
    busy: bool,
    notice: Option<(String, bool)>,
    invite: Option<Invite>,
    confirm: Option<(String, String)>,
    unlinking: bool,
    pub(crate) titles: BTreeMap<String, String>,
    phrase: Phrase,
    pub(crate) ca_info: Option<CertInfo>,
    asked: u64,
    binary: Option<PathBuf>,
}

fn line(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn join_failure(e: anyhow::Error, label: &str) -> String {
    let other_profile = e
        .downcast_ref::<ClientError>()
        .and_then(ClientError::reason)
        == Some(Reason::OtherProfile);
    let why = line(e);
    if other_profile {
        format!("{why}; this window is {label}")
    } else {
        why
    }
}

fn load(dir: &Path) -> Result<Arc<Snap>, String> {
    let enrolled = mono_sync::local::enrolled(dir);
    let mut snap = Snap {
        dir: dir.to_owned(),
        enrolled,
        ..Snap::default()
    };
    if !enrolled {
        let held = dir.join(mono_sync::cert::CA_FILE);
        let now = time::OffsetDateTime::now_utc();
        snap.ca = held
            .is_file()
            .then(|| (held.clone(), mono_sync::cert::inspect_file(&held, now)));
        return Ok(Arc::new(snap));
    }
    let (ep, id) = mono_sync::daemon::load(dir).map_err(line)?;
    snap.addr = Some(ep.addr);
    snap.device = Some(id.device);
    snap.user = Some(id.user);
    snap.tenants = id.tenants;
    let q = mono_sync::queue::Queue::open(dir).map_err(line)?;
    snap.status = Some(q.status().map_err(line)?);
    snap.keys = Some(mono_sync::control::keys(dir));
    Ok(Arc::new(snap))
}

fn left_line(left: &Left) -> Result<String, String> {
    let lost = match left.unsent {
        0 => String::new(),
        1 => "; 1 record was not sent".to_owned(),
        n => format!("; {n} records were not sent"),
    };
    match &left.kept_on_server {
        None => Ok(format!("{UNLINKED}{lost}")),
        Some(why) => Err(format!(
            "unlinked here{lost}; the server did not confirm, so {} stays in its list: revoke it from \
             another device ({why})",
            left.device
        )),
    }
}

fn host_of(addr: &str) -> String {
    let rest = addr.split("://").nth(1).unwrap_or(addr);
    let host = rest.split(['/', ':']).next().unwrap_or(rest);
    host.to_owned()
}

impl SyncView {
    pub(super) fn new(pool: Pool) -> Self {
        Self {
            pool,
            db: None,
            profile: None,
            who: Profiled::Any,
            snap: None,
            members: BTreeMap::new(),
            server: String::new(),
            ca: String::new(),
            code: String::new(),
            busy: false,
            notice: None,
            invite: None,
            confirm: None,
            unlinking: false,
            titles: BTreeMap::new(),
            phrase: Phrase::default(),
            ca_info: None,
            asked: 0,
            binary: None,
        }
    }

    #[must_use]
    pub(super) fn with_binary(mut self, binary: Option<PathBuf>) -> Self {
        self.binary = binary;
        self
    }

    pub(crate) fn place(
        &mut self,
        db: Option<PathBuf>,
        (profile, who): (Option<String>, Profiled),
    ) -> Task<Msg> {
        let same = self.db == db && self.profile == profile && self.who == who;
        self.db = db;
        self.profile = profile;
        self.who = who;
        if same {
            return Task::none();
        }
        self.snap = None;
        self.members.clear();
        self.invite = None;
        self.confirm = None;
        self.unlinking = false;
        self.update(Msg::Refresh)
    }

    fn dir(&self) -> Option<PathBuf> {
        let data = self.db.as_deref()?.parent()?;
        Some(share::sync_dir(data, &self.who))
    }

    fn snap(&self) -> Option<&Snap> {
        self.snap.as_ref()?.as_ref().ok().map(AsRef::as_ref)
    }

    fn say(&mut self, r: Result<String, String>) {
        self.notice = Some(match r {
            Ok(t) => (t, false),
            Err(e) => (e, true),
        });
    }

    fn spawn<T: Send + 'static>(
        &self,
        fut: impl std::future::Future<Output = T> + Send + 'static,
        done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        let job = self.pool.0.spawn(fut);
        Task::perform(async move { job.await.ok() }, done)
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Refresh => self.refresh_snap(),
            Msg::Loaded(r) => self.snap_loaded(r),
            Msg::Poll(g) if g == self.asked => self.update(Msg::Refresh),
            Msg::Poll(_) | Msg::Picked(None) => Task::none(),
            Msg::Members(t, r) => {
                self.members.insert(t, r);
                Task::none()
            }
            Msg::Server(s) => {
                self.server = s;
                Task::none()
            }
            Msg::Import => self.pool.task(pick_ca, |p| Msg::Picked(p.flatten())),
            Msg::Picked(Some(src)) => self.import_picked(src),
            Msg::Imported(r) => self.ca_imported(r),
            Msg::Code(s) => {
                self.code = s;
                Task::none()
            }
            Msg::Join => self.join(),
            Msg::Joined(r) => self.joined(r),
            Msg::Start => self.start_service(),
            Msg::Started(r) => {
                self.busy = false;
                self.say(r);
                self.update(Msg::Refresh)
            }
            Msg::InviteOpen(t) => {
                self.invite = Some(Invite {
                    tenant: t,
                    user: String::new(),
                    got: None,
                });
                Task::none()
            }
            Msg::InviteUser(u) => {
                if let Some(i) = self.invite.as_mut() {
                    i.user = u;
                }
                Task::none()
            }
            Msg::InviteSend => self.invite_send(),
            Msg::Invited(r) => {
                self.busy = false;
                if let Some(i) = self.invite.as_mut() {
                    i.got = Some(r);
                }
                Task::none()
            }
            Msg::Copy(text) => iced::clipboard::write(text),
            Msg::Revoke(tenant, device) => self.revoke(tenant, device),
            Msg::Revoked(r) => {
                self.busy = false;
                self.members.clear();
                self.say(r);
                self.update(Msg::Refresh)
            }
            Msg::Phrase(m) => {
                self.phrase = Phrase(Zeroizing::new(m.expose().to_owned()));
                Task::none()
            }
            Msg::Unlock(fingerprint) => self.unlock(fingerprint),
            Msg::Unlocked(r) => self.key_unlocked(r),
            Msg::UnlinkAsk(on) => {
                self.unlinking = on;
                Task::none()
            }
            Msg::Unlink => self.unlink(),
            Msg::Unlinked(r) => self.unlinked(r),
        }
    }

    fn unlock(&mut self, fingerprint: String) -> Task<Msg> {
        let Some(dir) = self.dir() else {
            return Task::none();
        };
        if self.busy || self.phrase.is_empty() {
            return Task::none();
        }
        let phrase = std::mem::take(&mut self.phrase).0;
        self.busy = true;
        self.pool.task(
            move || mono_sync::control::unlock_key(&dir, &fingerprint, phrase).map_err(line),
            |r| Msg::Unlocked(r.unwrap_or_else(|| Err("the job stopped".into()))),
        )
    }

    fn join(&mut self) -> Task<Msg> {
        let code = self.code.trim().to_owned();
        let Some(dir) = self.dir() else {
            return Task::none();
        };
        if self.busy || code.is_empty() {
            return Task::none();
        }
        let enrolled = self.snap().is_some_and(|s| s.enrolled);
        self.busy = true;
        if enrolled {
            return self.spawn(
                async move {
                    mono_sync::tenant::join(&dir, &code)
                        .await
                        .map(|j| format!("joined {}", j.tenant))
                        .map_err(line)
                },
                |r| Msg::Joined(r.unwrap_or_else(|| Err("the job stopped".into()))),
            );
        }
        let server = self.server.trim().to_owned();
        let ca = PathBuf::from(self.ca.trim());
        let db = self.db.clone();
        let profile = match &self.who {
            Profiled::Only(p) => p.clone(),
            Profiled::Any => None,
        };
        let Some(label) = self.profile.clone() else {
            self.busy = false;
            return Task::done(Msg::Joined(Err(NO_LABEL.into())));
        };
        let pool = self.pool.clone();
        let actor = pool.run(move || {
            let store = crate::views::board::jobs::open(db.as_deref())?;
            mono_core::store::shares::actor(store.conn()).map_err(line)
        });
        Task::perform(
            async move {
                let actor = actor.await.ok_or("the job stopped")??;
                let cmd = mono_sync::cli::Command::Join {
                    dir,
                    name: host_of(&server),
                    server,
                    ca,
                    code,
                    actor,
                    profile,
                    label: label.clone(),
                };
                let job = pool
                    .0
                    .spawn(async move { mono_sync::cli::join(&cmd).await });
                job.await
                    .map_err(line)?
                    .map_err(|e| join_failure(e, &label))
            },
            Msg::Joined,
        )
    }

    fn invite_send(&mut self) -> Task<Msg> {
        let (Some(dir), Some(i)) = (self.dir(), self.invite.clone()) else {
            return Task::none();
        };
        if self.busy || i.user.trim().is_empty() {
            return Task::none();
        }
        self.busy = true;
        self.spawn(
            async move {
                mono_sync::tenant::invite(&dir, &i.tenant, i.user.trim(), INVITE_HOURS)
                    .await
                    .map(|g| (g.code, g.expires_at))
                    .map_err(line)
            },
            |r| Msg::Invited(r.unwrap_or_else(|| Err("the job stopped".into()))),
        )
    }

    fn revoke(&mut self, tenant: String, device: String) -> Task<Msg> {
        let key = (tenant.clone(), device.clone());
        if self.confirm.as_ref() != Some(&key) {
            self.confirm = Some(key);
            return Task::none();
        }
        self.confirm = None;
        let Some(dir) = self.dir() else {
            return Task::none();
        };
        self.busy = true;
        self.spawn(
            async move {
                mono_sync::tenant::revoke(&dir, &tenant, Target::Device(device.clone()))
                    .await
                    .map(|_| format!("revoked {device} in {tenant}"))
                    .map_err(line)
            },
            |r| Msg::Revoked(r.unwrap_or_else(|| Err("the job stopped".into()))),
        )
    }

    fn unlink(&mut self) -> Task<Msg> {
        self.unlinking = false;
        let Some(dir) = self.dir().filter(|_| !self.busy) else {
            return Task::none();
        };
        let db = self.db.clone();
        self.busy = true;
        self.say(Ok(UNLINKING.into()));
        self.spawn(
            async move {
                mono_sync::leave::leave(&dir, db.as_deref())
                    .await
                    .map_err(line)
            },
            |r| Msg::Unlinked(r.unwrap_or_else(|| Err("the job stopped".into()))),
        )
    }

    fn unlinked(&mut self, r: Result<Left, String>) -> Task<Msg> {
        self.busy = false;
        if r.is_ok() {
            self.members.clear();
            self.invite = None;
        }
        self.say(r.and_then(|left| left_line(&left)));
        self.update(Msg::Refresh)
    }

    pub(crate) fn status(&self) -> Option<&Status> {
        self.snap()?.status.as_ref()
    }

    pub(crate) fn lost(&self) -> Vec<(String, String)> {
        self.status().map_or_else(Vec::new, |s| {
            s.leases
                .iter()
                .filter_map(|l| Some((l.session.clone(), l.problem.clone()?)))
                .collect()
        })
    }

    fn refresh_snap(&mut self) -> Task<Msg> {
        let Some(dir) = self.dir() else {
            self.snap = Some(Err("no Monochrome data folder".into()));
            return Task::none();
        };
        self.asked += 1;
        self.pool.task(
            move || load(&dir),
            |r| Msg::Loaded(r.unwrap_or_else(|| Err("the sync job stopped".into()))),
        )
    }

    fn snap_loaded(&mut self, r: Result<Arc<Snap>, String>) -> Task<Msg> {
        let tenants: Vec<String> = r
            .as_ref()
            .ok()
            .map(|s| s.personal().into_iter().chain(s.teams()).collect())
            .unwrap_or_default();
        let dir = r.as_ref().ok().map(|s| s.dir.clone());
        let held = r.as_ref().ok().and_then(|s| s.ca.clone());
        if let Some((path, info)) = held.filter(|_| self.ca_info.is_none()) {
            self.ca = path.display().to_string();
            self.ca_info = Some(info);
        }
        self.snap = Some(r);
        let Some(dir) = dir.filter(|_| self.snap().is_some_and(|s| s.enrolled)) else {
            return Task::none();
        };
        let asked = self.asked;
        let poll = Task::perform(self.pool.sleep(POLL), move |()| Msg::Poll(asked));
        let fresh = self.members.is_empty();
        if !fresh {
            return poll;
        }
        let members = tenants.into_iter().map(|t| {
            let (dir, again) = (dir.clone(), t.clone());
            self.spawn(
                async move { mono_sync::tenant::members(&dir, &t).await.map_err(line) },
                move |r| Msg::Members(again, r.unwrap_or_else(|| Err("the job stopped".into()))),
            )
        });
        Task::batch(members.chain([poll]))
    }

    fn import_picked(&mut self, src: PathBuf) -> Task<Msg> {
        let Some(dir) = self.dir() else {
            return Task::none();
        };
        self.pool.task(
            move || import_ca(&dir, &src),
            |r| {
                Msg::Imported(
                    r.unwrap_or_else(|| Err(Box::new(refused_info("the import job stopped")))),
                )
            },
        )
    }

    fn ca_imported(&mut self, r: Result<(PathBuf, CertInfo), Box<CertInfo>>) -> Task<Msg> {
        match r {
            Ok((path, info)) => {
                self.ca = path.display().to_string();
                self.ca_info = Some(info);
            }
            Err(info) => self.ca_info = Some(*info),
        }
        Task::none()
    }

    fn joined(&mut self, r: Result<String, String>) -> Task<Msg> {
        self.busy = false;
        if r.is_ok() {
            self.code.clear();
            self.members.clear();
        }
        self.say(r);
        self.update(Msg::Refresh)
    }

    fn start_service(&mut self) -> Task<Msg> {
        let (Some(dir), Some(binary)) = (self.dir(), self.binary.clone()) else {
            return Task::none();
        };
        let db = self.db.clone();
        self.busy = true;
        self.pool.task(
            move || {
                mono_sync::daemon::ensure_running(&binary, &dir, db.as_deref())
                    .map(|s| match s {
                        mono_sync::daemon::Started::Already => "the sync service runs".to_owned(),
                        mono_sync::daemon::Started::Spawned(pid) => {
                            format!("the sync service started, pid {pid}")
                        }
                    })
                    .map_err(line)
            },
            |r| Msg::Started(r.unwrap_or_else(|| Err("the job stopped".into()))),
        )
    }

    fn key_unlocked(&mut self, r: Result<Keys, String>) -> Task<Msg> {
        self.busy = false;
        self.say(r.map(|k| {
            if k.ready() {
                "personal log unlocked".to_owned()
            } else {
                "key unlocked; the log is still locked".to_owned()
            }
        }));
        self.update(Msg::Refresh)
    }
}

#[cfg(test)]
mod tests;
