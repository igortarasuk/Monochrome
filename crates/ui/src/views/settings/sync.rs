use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Element, Length, Task};
use mono_core::redact::Masked;
use mono_core::store::profiles::Profiled;
use mono_sync::cert::CertInfo;
use mono_sync::client::ClientError;
use mono_sync::control::{ControlError, KeyView, Keys, Zeroizing};
use mono_sync::proto::{Members, Reason};
use mono_sync::queue::{Live, Status};
use mono_sync::store::Target;

use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::pool::Pool;
use crate::theme::{self, Look, color};
use crate::views::share::{self, Badge};

pub(crate) const PROFILE: &str = "Profile";
pub(crate) const PROFILE_NOTE: &str =
    "enrolment, personal log and tenants of this profile only; switch the profile in the rail";
pub(crate) const SERVICE: &str = "Service";
pub(crate) const SERVER: &str = "Server";
pub(crate) const THIS_DEVICE: &str = "This device";
pub(crate) const PERSONAL_LOG: &str = "Personal log";
pub(crate) const TENANTS: &str = "Tenants";
pub(crate) const RUNNING: &str = "running";
pub(crate) const NOT_RUNNING: &str = "not running";
pub(crate) const START: &str = "Start";
pub(crate) const WAIT_NOTE: &str = "writes wait in the app until it runs";
pub(crate) const ENROLLED: &str = "enrolled";
pub(crate) const NOT_ENROLLED: &str = "not enrolled";
pub(crate) const JOIN: &str = "Join";
pub(crate) const ENROLL: &str = "Enroll";
pub(crate) const CODE_NOTE: &str = "enrolls this device or joins a tenant";
pub(crate) const CA_NOTE: &str = "the server's CA (PEM), printed by `mono-sync ca` on the server";
pub(crate) const IMPORT: &str = "Import…";
pub(crate) const SERVER_ID: &str = "sync-server";
pub(crate) const CA_OK: &str = "CA for mTLS";
pub(crate) const CA_BAD: &str = "not usable";
pub(crate) const UNCONSTRAINED: &str = "CA without name constraints — checked on first connection";
pub(crate) const IMPORT_AGAIN: &str = "Import another…";
pub(crate) const UNLOCKED: &str = "unlocked";
pub(crate) const LOCKED: &str = "locked";
pub(crate) const NOT_SET_UP: &str = "not set up";
pub(crate) const LOG_NOTE: &str = "encrypted here; syncs only to your own devices";
pub(crate) const INVITE: &str = "Invite…";
pub(crate) const REVOKE: &str = "Revoke";
pub(crate) const REVOKE_AGAIN: &str = "Revoke? Press again";
pub(crate) const COPY: &str = "Copy";
pub(crate) const NO_LABEL: &str =
    "name this window's profile in Settings → Agents before enrolling";
pub(crate) const SHOWN_ONCE: &str = "for this user and tenant; shown once";
pub(crate) const THIS: &str = "this device";
pub(crate) const KEY: &str = "Key";
pub(crate) const NOT_USABLE: &str = "Not usable";
pub(crate) const UNLOCK: &str = "Unlock";
pub(crate) const PHRASE_NOTE: &str = "asked once per start; never stored";
pub(crate) const NO_KEY: &str =
    "no usable SSH key; this device works without other devices' history";
pub(crate) const PHRASE_ID: &str = "sync-passphrase";

const LABEL_EM: f32 = 11.0;
pub(crate) const FIELD_EM: f32 = 26.0;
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
    pub(crate) fn personal(&self) -> Option<String> {
        self.tenants
            .iter()
            .find(|t| t.starts_with("personal:"))
            .cloned()
            .or_else(|| self.user.as_ref().map(|u| format!("personal:{u}")))
    }

    pub(crate) fn teams(&self) -> Vec<String> {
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

pub(crate) fn key_line(k: &KeyView) -> String {
    let algo = k.algorithm.strip_prefix("ssh-").unwrap_or(&k.algorithm);
    let algo = algo.split('-').next().unwrap_or(algo).to_uppercase();
    let fp = k
        .fingerprint
        .strip_prefix("SHA256:")
        .unwrap_or(&k.fingerprint);
    let chars: Vec<char> = fp.chars().collect();
    let short = if chars.len() > 8 {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}…{tail}")
    } else {
        fp.to_owned()
    };
    let from = if k.agent {
        "ssh-agent"
    } else {
        k.name.as_str()
    };
    format!("{from} · {algo} SHA256:{short}")
}

pub(crate) fn in_use(k: &Keys) -> Option<&KeyView> {
    let usable = |x: &&KeyView| x.refused.is_none();
    k.keys
        .iter()
        .filter(usable)
        .find(|x| x.unlocked)
        .or_else(|| {
            k.keys
                .iter()
                .filter(usable)
                .find(|x| x.agent || !x.passphrase)
        })
}

pub(crate) fn asks_phrase(k: &Keys) -> Option<&KeyView> {
    k.keys
        .iter()
        .find(|x| x.refused.is_none() && x.passphrase && !x.unlocked && !x.agent)
}

pub(crate) fn refused_lines(k: &Keys) -> Vec<String> {
    k.keys
        .iter()
        .filter_map(|x| Some(format!("{} · {}", x.name, x.refused.as_deref()?)))
        .collect()
}

#[derive(Default)]
pub(crate) struct Phrase(Zeroizing<String>);

impl Phrase {
    pub(crate) fn is_empty(&self) -> bool {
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

pub(crate) fn service_line(s: &Status) -> String {
    let mut parts = Vec::new();
    if let Some(pid) = s.pid.filter(|_| s.running) {
        parts.push(format!("pid {pid}"));
    }
    parts.push(format!("queue {}", s.queued));
    if let Some(at) = &s.last_push_at {
        parts.push(format!("last push {}", hhmm(at)));
    }
    parts.join(" · ")
}

pub(crate) fn lease_line(l: &Live, title: &dyn Fn(&str) -> String) -> (String, u32) {
    let name = title(&l.session);
    match (&l.problem, l.ended) {
        (Some(why), _) => (format!("{name} · lost: {why}"), theme::WARNING),
        (None, true) => (format!("{name} · ended"), theme::TEXT_MUTED),
        (None, false) => {
            let renewed = l
                .expires_at
                .as_deref()
                .map_or_else(String::new, |at| format!(" · until {}", hhmm(at)));
            (format!("{name} · live here{renewed}"), theme::TEXT)
        }
    }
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
pub(crate) struct Invite {
    pub(crate) tenant: String,
    pub(crate) user: String,
    pub(crate) got: Option<Result<(String, String), String>>,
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
}

#[derive(Debug)]
pub(crate) struct SyncView {
    pool: Pool,
    db: Option<PathBuf>,
    pub(crate) profile: Option<String>,
    who: Profiled,
    pub(crate) snap: Option<Result<Arc<Snap>, String>>,
    pub(crate) members: BTreeMap<String, Result<Members, String>>,
    pub(crate) server: String,
    pub(crate) ca: String,
    pub(crate) code: String,
    pub(crate) busy: bool,
    pub(crate) notice: Option<(String, bool)>,
    pub(crate) invite: Option<Invite>,
    pub(crate) confirm: Option<(String, String)>,
    pub(crate) titles: BTreeMap<String, String>,
    pub(crate) phrase: Phrase,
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

pub(crate) fn load(dir: &Path) -> Result<Arc<Snap>, String> {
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

fn host_of(addr: &str) -> String {
    let rest = addr.split("://").nth(1).unwrap_or(addr);
    let host = rest.split(['/', ':']).next().unwrap_or(rest);
    host.to_owned()
}

impl SyncView {
    pub(crate) fn new(pool: Pool) -> Self {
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
            titles: BTreeMap::new(),
            phrase: Phrase::default(),
            ca_info: None,
            asked: 0,
            binary: None,
        }
    }

    #[must_use]
    pub(crate) fn with_binary(mut self, binary: Option<PathBuf>) -> Self {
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
        self.update(Msg::Refresh)
    }

    pub(crate) fn dir(&self) -> Option<PathBuf> {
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
            Msg::Refresh => {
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
            Msg::Loaded(r) => {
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
                        move |r| {
                            Msg::Members(again, r.unwrap_or_else(|| Err("the job stopped".into())))
                        },
                    )
                });
                Task::batch(members.chain([poll]))
            }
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
            Msg::Picked(Some(src)) => {
                let Some(dir) = self.dir() else {
                    return Task::none();
                };
                self.pool.task(
                    move || import_ca(&dir, &src),
                    |r| {
                        Msg::Imported(r.unwrap_or_else(|| {
                            Err(Box::new(refused_info("the import job stopped")))
                        }))
                    },
                )
            }
            Msg::Imported(r) => {
                match r {
                    Ok((path, info)) => {
                        self.ca = path.display().to_string();
                        self.ca_info = Some(info);
                    }
                    Err(info) => self.ca_info = Some(*info),
                }
                Task::none()
            }
            Msg::Code(s) => {
                self.code = s;
                Task::none()
            }
            Msg::Join => self.join(),
            Msg::Joined(r) => {
                self.busy = false;
                if r.is_ok() {
                    self.code.clear();
                    self.members.clear();
                }
                self.say(r);
                self.update(Msg::Refresh)
            }
            Msg::Start => {
                let (Some(dir), Some(binary)) = (self.dir(), self.binary.clone()) else {
                    return Task::none();
                };
                let db = self.db.clone();
                self.busy = true;
                self.pool.task(
                    move || {
                        mono_sync::daemon::ensure_running(&binary, &dir, db.as_deref())
                            .map(|s| match s {
                                mono_sync::daemon::Started::Already => {
                                    "the sync service runs".to_owned()
                                }
                                mono_sync::daemon::Started::Spawned(pid) => {
                                    format!("the sync service started, pid {pid}")
                                }
                            })
                            .map_err(line)
                    },
                    |r| Msg::Started(r.unwrap_or_else(|| Err("the job stopped".into()))),
                )
            }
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
            Msg::Unlocked(r) => {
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

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let mut col = column![].spacing(theme::MAX_PAD);
        if let Some(name) = &self.profile {
            col = col.push(row_of(
                l,
                PROFILE,
                kit::chip::knob_still(
                    l,
                    kit::chip::Size::Chip,
                    Ui::UserCircle,
                    name.clone(),
                    theme::TEXT,
                ),
                Some(note(l, PROFILE_NOTE, theme::TEXT_MUTED)),
            ));
        }
        if let Some((text, error)) = &self.notice {
            let tone = if *error {
                theme::ERROR
            } else {
                theme::TEXT_MUTED
            };
            col = col.push(note(l, text, tone));
        }
        let snap = match &self.snap {
            None => return col.push(note(l, "reading…", theme::TEXT_FAINT)).into(),
            Some(Err(e)) => return col.push(note(l, e, theme::ERROR)).into(),
            Some(Ok(s)) => s.as_ref(),
        };
        if snap.enrolled {
            col = col.push(self.service(l, snap));
        }
        col = col.push(self.server_block(l, snap));
        col = col.push(self.device(l, snap));
        col = col.push(self.log_block(l, snap));
        if snap.enrolled {
            col = col.push(self.tenants(l, snap));
        }
        col.width(Length::Fill).into()
    }

    fn service(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, SERVICE)].spacing(4);
        let Some(st) = &s.status else {
            return col.into();
        };
        let control: Element<'_, Msg> = if st.running {
            row![
                kit::chip::tag_mini(l, RUNNING, theme::ADDED),
                mono(l, service_line(st), theme::TEXT_MUTED)
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        } else {
            row![
                kit::chip::tag_mini(l, NOT_RUNNING, theme::WARNING),
                kit::button::secondary(l, START, (!self.busy).then_some(Msg::Start)),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        };
        let why = (!st.running).then(|| note(l, WAIT_NOTE, theme::TEXT_MUTED));
        col = col.push(row_of(l, "Sync service", control, why));
        let title = |s: &str| {
            self.titles
                .get(s)
                .cloned()
                .unwrap_or_else(|| s.chars().take(8).collect())
        };
        let leases = column(st.leases.iter().map(|lease| {
            let (t, tone) = lease_line(lease, &title);
            mono(l, t, tone)
        }));
        if !st.leases.is_empty() {
            col = col.push(row_of(l, "Leases", leases, None));
        }
        if let Some(e) = &st.last_error {
            col = col.push(row_of(
                l,
                "Last error",
                mono(l, e.clone(), theme::ERROR),
                None,
            ));
        }
        col.into()
    }

    fn server_block(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, SERVER)].spacing(4);
        if let Some(addr) = &s.addr {
            col = col.push(row_of(
                l,
                "Server URL",
                mono(l, addr.clone(), theme::TEXT),
                Some(note(
                    l,
                    "mTLS with this device's certificate",
                    theme::TEXT_MUTED,
                )),
            ));
            if let Some(st) = &s.status {
                let conn = match (&st.last_error, &st.last_push_at) {
                    (Some(e), _) => (format!("error · {e}"), theme::ERROR),
                    (None, Some(at)) => (
                        format!("connected · last sync {} · queue {}", hhmm(at), st.queued),
                        theme::TEXT,
                    ),
                    (None, None) => (format!("queue {}", st.queued), theme::TEXT_MUTED),
                };
                col = col.push(row_of(l, "Connection", mono(l, conn.0, conn.1), None));
            }
            return col.into();
        }
        col = col.push(row_of(
            l,
            "Server URL",
            container(kit::input::input_mono(
                l,
                SERVER_ID,
                "https://sync.example:8443",
                &self.server,
                Msg::Server,
                None,
            ))
            .width(FIELD_EM * l.ui),
            Some(note(
                l,
                "mTLS with this device's certificate",
                theme::TEXT_MUTED,
            )),
        ));
        col.push(self.ca_row(l)).into()
    }

    pub(crate) fn ca_ready(&self) -> bool {
        !self.ca.trim().is_empty() && self.ca_info.as_ref().is_some_and(CertInfo::usable)
    }

    fn ca_row(&self, l: Look) -> Element<'_, Msg> {
        let Some(info) = &self.ca_info else {
            return row_of(
                l,
                "Server CA",
                kit::button::secondary(l, IMPORT, Some(Msg::Import)),
                Some(note(l, CA_NOTE, theme::TEXT_MUTED)),
            );
        };
        let ok = info.usable();
        let tone = if ok { theme::ADDED } else { theme::FAILED };
        let chip = kit::chip::tag_mini(l, if ok { CA_OK } else { CA_BAD }, tone);
        let mut body = column![
            row![chip, note(l, &subject_of(info), theme::TEXT_MUTED)]
                .spacing(6)
                .align_y(Vertical::Center)
        ]
        .spacing(2);
        let (names, open) = names_of(info, &self.server);
        for (k, v) in names {
            body = body.push(kv(l, k, v, theme::TEXT_STRONG));
        }
        let late = info
            .problems
            .iter()
            .any(|p| p == mono_sync::cert::EXPIRED || p == mono_sync::cert::NOT_YET);
        body = body.push(kv(
            l,
            "Valid",
            valid_line(info),
            if late {
                theme::FAILED
            } else {
                theme::TEXT_STRONG
            },
        ));
        let fp = info
            .fingerprint_sha256
            .strip_prefix("SHA256:")
            .unwrap_or(&info.fingerprint_sha256);
        body = body.push(kv(l, "SHA256", fp.to_owned(), theme::TEXT_STRONG));
        if open {
            body = body.push(note(l, UNCONSTRAINED, theme::TEXT_MUTED));
        }
        for p in &info.problems {
            body = body.push(note(l, p, theme::FAILED));
        }
        let card = kit::card::lined(l, tone, body);
        let again = kit::button::ghost(l, IMPORT_AGAIN, Some(Msg::Import));
        row_of(
            l,
            "Server CA",
            column![container(card).width(FIELD_EM * l.ui), again].spacing(4),
            None,
        )
    }

    fn device(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, THIS_DEVICE)].spacing(4);
        let cert: Element<'_, Msg> = if s.enrolled {
            row![
                kit::chip::tag_mini(l, ENROLLED, theme::ADDED),
                mono(
                    l,
                    format!(
                        "{} · {}",
                        s.device.clone().unwrap_or_default(),
                        s.user.clone().unwrap_or_default()
                    ),
                    theme::TEXT
                ),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        } else {
            kit::chip::tag_mini(l, NOT_ENROLLED, theme::TEXT_MUTED)
        };
        col = col.push(row_of(l, "Certificate", cert, None));
        let ready = !self.busy
            && !self.code.trim().is_empty()
            && (s.enrolled || (!self.server.trim().is_empty() && self.ca_ready()));
        let word = if s.enrolled { JOIN } else { ENROLL };
        let control = row![
            field(l, "sync-code", "code from an invite", &self.code, Msg::Code),
            kit::button::secondary(l, word, ready.then_some(Msg::Join)),
        ]
        .spacing(6)
        .align_y(Vertical::Center);
        col.push(row_of(
            l,
            "Join code",
            control,
            Some(note(l, CODE_NOTE, theme::TEXT_MUTED)),
        ))
        .into()
    }

    fn tenants(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, TENANTS)].spacing(6);
        let all: Vec<String> = s.personal().into_iter().chain(s.teams()).collect();
        for t in all {
            col = col.push(self.tenant(l, s, &t));
        }
        col.into()
    }

    fn tenant(&self, l: Look, s: &Snap, t: &str) -> Element<'_, Msg> {
        let badge = Badge::of(t);
        let got = self.members.get(t);
        let admin = got
            .and_then(|r| r.as_ref().ok())
            .and_then(|m| m.members.iter().find(|x| Some(&x.user) == s.user.as_ref()))
            .is_some_and(|me| me.admin);
        let mut head_row = row![share::chip(l, badge)]
            .spacing(6)
            .align_y(Vertical::Center);
        if badge == Badge::Team {
            head_row = head_row.push(l.text(t.to_owned()).color(color(theme::TEXT_STRONG)));
        }
        let count = got.and_then(|r| r.as_ref().ok()).map(|m| {
            let you = if badge == Badge::MyDevices {
                "you".to_owned()
            } else if admin {
                "admin".to_owned()
            } else {
                "member".to_owned()
            };
            let n = m.members.len();
            let word = if n == 1 { "member" } else { "members" };
            format!("{you} · {n} {word}")
        });
        head_row = head_row.push(note(l, &count.unwrap_or_default(), theme::TEXT_MUTED));
        head_row = head_row.push(space().width(Length::Fill));
        if admin && badge == Badge::Team {
            head_row = head_row.push(kit::button::ghost(
                l,
                INVITE,
                (!self.busy).then(|| Msg::InviteOpen(t.to_owned())),
            ));
        }
        let mut col = column![head_row].spacing(4);
        match got {
            None => col = col.push(note(l, "reading members…", theme::TEXT_FAINT)),
            Some(Err(e)) => col = col.push(note(l, e, theme::ERROR)),
            Some(Ok(m)) => {
                for member in &m.members {
                    if badge == Badge::Team {
                        col = col.push(note(l, &member.user, theme::TEXT_MUTED));
                    }
                    for d in &member.devices {
                        col = col.push(self.device_row(
                            l,
                            (s, t),
                            (d, admin || badge == Badge::MyDevices),
                        ));
                    }
                }
            }
        }
        if let Some(i) = self.invite.as_ref().filter(|i| i.tenant == t) {
            col = col.push(self.invite_card(l, i));
        }
        kit::card::card(l, col)
    }

    fn device_row(
        &self,
        l: Look,
        (s, t): (&Snap, &str),
        (d, may): (&mono_sync::store::MemberDevice, bool),
    ) -> Element<'_, Msg> {
        let me = s.device.as_deref() == Some(d.id.as_str());
        let mut r = row![
            ui::bare(Ui::Laptop, l.icon_sm()).color(color(theme::TEXT_MUTED)),
            mono(l, d.id.clone(), theme::TEXT),
        ]
        .spacing(6)
        .align_y(Vertical::Center);
        let state = if me {
            Some(THIS)
        } else if d.revoked {
            Some("revoked")
        } else if d.banned {
            Some("removed from the tenant")
        } else {
            None
        };
        if let Some(w) = state {
            r = r.push(note(l, w, theme::TEXT_MUTED));
        }
        r = r.push(space().width(Length::Fill));
        if may && !me && !d.revoked && !d.banned {
            let key = (t.to_owned(), d.id.clone());
            let word = if self.confirm.as_ref() == Some(&key) {
                REVOKE_AGAIN
            } else {
                REVOKE
            };
            r = r.push(kit::button::ghost(
                l,
                word,
                (!self.busy).then(|| Msg::Revoke(t.to_owned(), d.id.clone())),
            ));
        }
        r.into()
    }

    fn invite_card<'a>(&'a self, l: Look, i: &'a Invite) -> Element<'a, Msg> {
        let mut col = column![row_of(
            l,
            "User",
            row![
                field(l, "sync-invite-user", "user", &i.user, Msg::InviteUser),
                kit::button::secondary(
                    l,
                    "Create code",
                    (!self.busy && !i.user.trim().is_empty()).then_some(Msg::InviteSend)
                ),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            None,
        )]
        .spacing(4);
        match &i.got {
            None => {}
            Some(Err(e)) => col = col.push(note(l, e, theme::ERROR)),
            Some(Ok((code, until))) => {
                col = col.push(row_of(
                    l,
                    "Join code",
                    row![
                        mono(l, code.clone(), theme::TEXT_STRONG),
                        kit::button::ghost(l, COPY, Some(Msg::Copy(code.clone()))),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    Some(note(
                        l,
                        &format!("{SHOWN_ONCE}; valid until {}", hhmm(until)),
                        theme::TEXT_MUTED,
                    )),
                ));
            }
        }
        kit::card::card(l, col)
    }

    fn log_block(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, PERSONAL_LOG)].spacing(4);
        let state = log_of(s.status.as_ref());
        let chip = match &state {
            Log::NotSetUp => kit::chip::tag_mini(l, NOT_SET_UP, theme::TEXT_MUTED),
            Log::Ready => kit::chip::tag_mini(l, UNLOCKED, theme::ADDED),
            Log::Locked(_) => kit::chip::tag_mini(l, LOCKED, theme::WARNING),
        };
        col = col.push(row_of(
            l,
            "State",
            chip,
            Some(note(l, LOG_NOTE, theme::TEXT_MUTED)),
        ));
        let keys = match &s.keys {
            Some(Ok(k)) => k,
            Some(Err(e)) => {
                col = col.push(row_of(
                    l,
                    KEY,
                    note(l, &e.to_string(), theme::TEXT_MUTED),
                    None,
                ));
                if let Log::Locked(why) = state {
                    col = col.push(not_usable(l, why));
                }
                return col.into();
            }
            None => {
                if let Log::Locked(why) = state {
                    col = col.push(not_usable(l, why));
                }
                return col.into();
            }
        };
        let open = matches!(state, Log::Ready);
        let key: Element<'_, Msg> = match (open, in_use(keys), asks_phrase(keys)) {
            (true, Some(k), _) => row![
                ui::bare(Ui::Key, l.icon_sm()).color(color(theme::TEXT_MUTED)),
                mono(l, key_line(k), theme::TEXT),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into(),
            (false, _, Some(k)) => {
                return col
                    .push(self.phrase_row(l, k))
                    .push(refusals(l, keys))
                    .into();
            }
            (false, Some(k), None) => mono(l, key_line(k), theme::TEXT),
            _ => note(l, NO_KEY, theme::TEXT_MUTED),
        };
        col.push(row_of(l, KEY, key, None))
            .push(refusals(l, keys))
            .into()
    }

    fn phrase_row(&self, l: Look, k: &KeyView) -> Element<'_, Msg> {
        let go =
            (!self.busy && !self.phrase.is_empty()).then(|| Msg::Unlock(k.fingerprint.clone()));
        let hint = format!("passphrase for {}", k.name);
        let mut input = kit::input::field(l, &hint, self.phrase.0.as_str(), |t| {
            Msg::Phrase(Masked::new(t))
        })
        .id(PHRASE_ID)
        .secure(true);
        if let Some(m) = go.clone() {
            input = input.on_submit(m);
        }
        let control = row![
            container(input)
                .width(Length::Fill)
                .height(l.ctrl())
                .center_y(l.ctrl()),
            kit::button::secondary(l, UNLOCK, go),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        row_of(
            l,
            KEY,
            container(control).width(FIELD_EM * l.ui),
            Some(note(l, PHRASE_NOTE, theme::TEXT_MUTED)),
        )
    }
}

fn not_usable<'a>(l: Look, why: Vec<String>) -> Element<'a, Msg> {
    let lines = column(why.into_iter().map(|w| mono(l, w, theme::TEXT)));
    row_of(l, NOT_USABLE, lines, None)
}

fn refusals<'a>(l: Look, k: &Keys) -> Option<Element<'a, Msg>> {
    let lines = refused_lines(k);
    (!lines.is_empty()).then(|| not_usable(l, lines))
}

pub(crate) fn refused_info(why: &str) -> CertInfo {
    CertInfo {
        subject: String::new(),
        dns: Vec::new(),
        ips: Vec::new(),
        not_before: None,
        not_after: None,
        is_ca: false,
        constrained: false,
        permitted_dns: Vec::new(),
        permitted_ips: Vec::new(),
        fingerprint_sha256: String::new(),
        problems: vec![why.to_owned()],
    }
}

pub(crate) fn import_ca(dir: &Path, src: &Path) -> Result<(PathBuf, CertInfo), Box<CertInfo>> {
    let now = time::OffsetDateTime::now_utc();
    let info = mono_sync::cert::inspect_file(src, now);
    if !info.usable() {
        return Err(Box::new(info));
    }
    mono_sync::cert::import(dir, src, now).map_err(|e| {
        Box::new(CertInfo {
            problems: vec![e.to_string()],
            ..info
        })
    })
}

pub(crate) fn subject_of(info: &CertInfo) -> String {
    match info.subject.strip_prefix("CN=") {
        Some(cn) if !cn.contains(", ") => cn.to_owned(),
        _ => info.subject.clone(),
    }
}

pub(crate) fn names_of(info: &CertInfo, server: &str) -> (Vec<(&'static str, String)>, bool) {
    if !info.is_ca {
        let mut out = Vec::new();
        if !info.dns.is_empty() {
            out.push(("Domains", info.dns.join(", ")));
        }
        if !info.ips.is_empty() {
            out.push(("IPs", info.ips.join(", ")));
        }
        return (out, false);
    }
    if info.constrained {
        let mut out = Vec::new();
        if !info.permitted_dns.is_empty() {
            out.push(("Domains", info.permitted_dns.join(", ")));
        }
        if !info.permitted_ips.is_empty() {
            out.push(("IPs", info.permitted_ips.join(", ")));
        }
        return (out, false);
    }
    let host = host_of(server.trim());
    if server.trim().is_empty() || host.is_empty() {
        return (Vec::new(), true);
    }
    let key = if host.parse::<std::net::IpAddr>().is_ok() {
        "IPs"
    } else {
        "Domains"
    };
    (vec![(key, host)], true)
}

pub(crate) fn valid_line(info: &CertInfo) -> String {
    let day = |t: Option<time::OffsetDateTime>| {
        t.map_or_else(
            || "?".to_owned(),
            |t| format!("{:04}-{:02}-{:02}", t.year(), u8::from(t.month()), t.day()),
        )
    };
    format!("{} → {}", day(info.not_before), day(info.not_after))
}

fn kv<'a, M: 'a>(l: Look, k: &str, v: String, tone: u32) -> Element<'a, M> {
    row![
        l.text(k.to_owned())
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .width(8.0 * l.meta()),
        mono(l, v, tone),
    ]
    .spacing(6)
    .into()
}

fn pick_ca() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Import the server's CA")
        .add_filter("PEM certificate", &["pem", "crt"])
        .pick_file()
}

pub(crate) fn head<'a, M: 'a>(l: Look, t: &str) -> Element<'a, M> {
    kit::section::label_text(l, t.to_owned()).into()
}

pub(crate) fn note<'a, M: 'a>(l: Look, t: &str, tone: u32) -> Element<'a, M> {
    l.text(t.to_owned())
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

fn mono<'a, M: 'a>(l: Look, t: String, tone: u32) -> Element<'a, M> {
    l.text(t)
        .size(l.meta())
        .font(theme::mono_font())
        .color(color(tone))
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

fn field<'a>(
    l: Look,
    id: &'static str,
    hint: &str,
    value: &str,
    on: impl Fn(String) -> Msg + 'a,
) -> Element<'a, Msg> {
    container(kit::input::input(l, id, None, hint, value, on))
        .width(FIELD_EM * l.ui)
        .into()
}

pub(crate) fn row_of<'a, M: 'a>(
    l: Look,
    label: &str,
    control: impl Into<Element<'a, M>>,
    under: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let right = column![control.into()]
        .push(under)
        .spacing(2)
        .width(Length::Fill);
    row![
        l.text(label.to_owned())
            .color(color(theme::TEXT))
            .width(LABEL_EM * l.ui)
            .wrapping(Wrapping::None),
        right,
    ]
    .spacing(theme::MAX_PAD)
    .into()
}

#[cfg(test)]
mod tests;
