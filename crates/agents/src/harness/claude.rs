use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mono_core::process::Program;
use serde_json::Value;
use tokio::sync::mpsc;

use super::profiles::{BASE_URL_ENV, CONFIG_ENV, Home};
use super::pty::{self, Pty};
use super::{
    Attachment, Change, Ended, EventKind, Harness, Hunk, Input, Permission, PermissionAsk, Session,
    SessionEvent, SpawnError, SpawnSpec, Task, TaskChange, TaskStatus, Usage, pump_masked,
};
use crate::rpc::proto;

const BINARY: &str = "claude";
const CHANNEL: usize = 256;
pub const FALLBACK_MODE: &str = "auto";
pub const BROKEN_ASK: &str = "Denied by Monochrome: the permission request could not be read.";
pub const DENIED: &str = "Denied by the engineer in Monochrome.";
pub const UNDELIVERED: &str = "input not delivered to claude";
const READ_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default)]
pub struct ClaudeHarness;

impl Harness for ClaudeHarness {
    fn name(&self) -> &'static str {
        BINARY
    }

    fn spawn(&self, spec: SpawnSpec<'_>) -> Result<Session, SpawnError> {
        spawn(spec)
    }
}

pub fn locate(path_env: &OsStr) -> Option<PathBuf> {
    mono_core::process::find_on_path(path_env, BINARY)
}

pub fn one_shot(path_env: &OsStr, config_dir: &Path) -> Option<Program> {
    if !config_dir.is_absolute() {
        return None;
    }
    Some(
        mono_git::run::git_environment(Program::new(locate(path_env)?))
            .with_env("PATH", path_env.to_owned())
            .with_env(CONFIG_ENV, config_dir.as_os_str().to_owned()),
    )
}

pub(crate) fn build_argv(spec: &SpawnSpec<'_>, bypass: bool) -> Vec<OsString> {
    let mut argv: Vec<OsString> = [
        "-p",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--thinking-display",
        "summarized",
        "--permission-prompt-tool",
        "stdio",
        "--strict-mcp-config",
        "--mcp-config",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    argv.push(spec.mcp_config.as_os_str().to_owned());
    let picked = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    if let Some(m) = picked(&spec.model) {
        argv.push(format!("--model={m}").into());
    }
    if let Some(id) = picked(&spec.resume) {
        argv.push(format!("--resume={id}").into());
        if spec.fork {
            argv.push("--fork-session".into());
        }
    }
    if spec.throwaway {
        argv.push("--no-session-persistence".into());
    }
    let mode = picked(&spec.mode)
        .filter(|m| bypass || m != BYPASS_MODE)
        .unwrap_or_else(|| FALLBACK_MODE.to_owned());
    argv.push(format!("--permission-mode={mode}").into());
    if bypass {
        argv.push("--allow-dangerously-skip-permissions".into());
    }
    if let Some(e) = picked(&spec.effort) {
        argv.push(format!("--effort={e}").into());
    }
    if let Some(text) = picked(&spec.system) {
        argv.push("--append-system-prompt".into());
        argv.push(system_text(&text).into());
    }
    for dir in &spec.plugins {
        argv.push("--plugin-dir".into());
        argv.push(dir.as_os_str().to_owned());
    }
    argv
}

pub const SYSTEM_MAX: usize = 32 * 1024;

pub fn system_text(text: &str) -> String {
    let masked = mono_core::redact::redact_text(text);
    match masked.char_indices().nth(SYSTEM_MAX) {
        Some((at, _)) => masked[..at].to_owned(),
        None => masked,
    }
}

pub(crate) fn user_message(text: &str, images: &[Attachment]) -> String {
    message_line(text, images, Bytes::Data)
}

pub(crate) fn marked_message(text: &str, images: &[Attachment]) -> String {
    message_line(text, images, Bytes::Mark)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bytes {
    Data,
    Mark,
}

fn message_line(text: &str, images: &[Attachment], bytes: Bytes) -> String {
    use base64::Engine as _;
    let mut content: Vec<Value> = images
        .iter()
        .map(|a| {
            let data = match bytes {
                Bytes::Data => base64::engine::general_purpose::STANDARD.encode(&a.bytes),
                Bytes::Mark => a.mark(),
            };
            serde_json::json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": a.media_type,
                    "data": data,
                },
            })
        })
        .collect();
    content.push(serde_json::json!({ "type": "text", "text": text }));
    serde_json::json!({
        "type": "user",
        "message": { "role": "user", "content": content },
    })
    .to_string()
}

pub(crate) fn control_line(n: u64, change: &Change) -> String {
    let request = match change {
        Change::Model(Some(m)) => serde_json::json!({ "subtype": "set_model", "model": m }),
        Change::Model(None) => serde_json::json!({ "subtype": "set_model" }),
        Change::Mode(m) => serde_json::json!({ "subtype": "set_permission_mode", "mode": m }),
        Change::Effort(e) => serde_json::json!({
            "subtype": "apply_flag_settings",
            "settings": { "effortLevel": e },
        }),
    };
    serde_json::json!({
        "type": "control_request",
        "request_id": format!("monochrome-{n}"),
        "request": request,
    })
    .to_string()
}

pub(crate) fn interrupt_line(n: u64) -> String {
    serde_json::json!({
        "type": "control_request",
        "request_id": format!("monochrome-{n}"),
        "request": { "subtype": "interrupt" },
    })
    .to_string()
}

pub(crate) fn permission_line(request_id: &str, answer: &Permission, input: &Value) -> String {
    let response = match answer {
        Permission::Allow => serde_json::json!({ "behavior": "allow", "updatedInput": input }),
        Permission::Answer(answers) => {
            serde_json::json!({ "behavior": "allow", "updatedInput": question_input(input, answers) })
        }
        Permission::Deny { message } => {
            serde_json::json!({ "behavior": "deny", "message": message })
        }
    };
    serde_json::json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": response,
        },
    })
    .to_string()
}

pub fn question_input(input: &Value, answers: &[(String, String)]) -> Value {
    let mut out = input.clone();
    let map: serde_json::Map<String, Value> = answers
        .iter()
        .map(|(q, a)| (q.clone(), Value::String(a.clone())))
        .collect();
    if let Some(o) = out.as_object_mut() {
        o.insert("answers".to_owned(), Value::Object(map));
    }
    out
}

struct Pending {
    raw: Value,
    shown: Option<Value>,
}

#[derive(Default)]
struct Asks(Mutex<HashMap<String, Pending>>);

impl Asks {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Pending>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn raw_line(&self, line: &str) -> Option<String> {
        if !line.contains("can_use_tool") {
            return None;
        }
        let v = serde_json::from_str::<Value>(line).ok()?;
        if v["request"]["subtype"].as_str() != Some("can_use_tool") {
            return None;
        }
        let tool = v["request"]["tool_name"]
            .as_str()
            .is_some_and(|t| !t.is_empty());
        match ask_parts(&v) {
            Some((id, input)) if tool => {
                let shown = None;
                let raw = input.clone();
                self.lock().insert(id.to_owned(), Pending { raw, shown });
                None
            }
            _ => v["request_id"].as_str().map(str::to_owned),
        }
    }

    fn shown(&self, e: &SessionEvent) {
        if let SessionEvent::PermissionAsked(a) = e
            && let Some(p) = self.lock().get_mut(&a.request_id)
        {
            p.shown = Some(a.input.clone());
        }
    }

    fn answer(&self, request_id: &str, answer: &Permission) -> std::io::Result<(String, String)> {
        let p = self.lock().remove(request_id).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "no such permission ask")
        })?;
        let wire = permission_line(request_id, answer, &p.raw);
        let shown = p.shown.unwrap_or(Value::Null);
        Ok((wire, permission_line(request_id, answer, &shown)))
    }
}

fn deny_broken(stdin: &pty::Stdin, recorder: Option<&super::Recorder>, id: &str) {
    let deny = Permission::Deny {
        message: BROKEN_ASK.to_owned(),
    };
    let line = permission_line(id, &deny, &Value::Null);
    if let Err(e) = stdin.queue_line(&line) {
        tracing::warn!("a broken permission ask not denied: {:?}", e.kind());
    }
    if let Some(r) = recorder
        && let Err(e) = r.append(&line)
    {
        tracing::warn!("a broken ask's denial not recorded: {:?}", e.kind());
    }
}

fn overlong_ask_id(prefix: &str) -> Option<String> {
    const KEY: &str = "\"request_id\":\"";
    if !prefix.contains("\"can_use_tool\"") {
        return None;
    }
    let rest = &prefix[prefix.find(KEY)? + KEY.len() - 1..];
    let mut end = 1;
    let bytes = rest.as_bytes();
    while *bytes.get(end)? != b'"' {
        end += if bytes[end] == b'\\' { 2 } else { 1 };
    }
    serde_json::from_str(rest.get(..=end)?).ok()
}

fn answer_overlong(stdin: &pty::Stdin, recorder: Option<&super::Recorder>, prefix: &str) {
    if !prefix.contains("\"can_use_tool\"") {
        return;
    }
    match overlong_ask_id(prefix) {
        Some(id) => deny_broken(stdin, recorder, &id),
        None => {
            if let Err(e) = stdin.queue_line(&interrupt_line(0)) {
                tracing::warn!(
                    "an unreadable permission ask not interrupted: {:?}",
                    e.kind()
                );
            }
        }
    }
}

pub fn spawn(spec: SpawnSpec<'_>) -> Result<Session, SpawnError> {
    let binary = locate(spec.path_env).ok_or(SpawnError::NotFound(BINARY))?;
    check_profile(&spec)?;
    let argv = build_argv(&spec, false);
    let path_env = spec.path_env.to_owned();
    let config = Home::default().dir_for(spec.profile.as_ref());
    launch(
        spec,
        &binary,
        &argv,
        &path_env,
        None,
        Notes::default(),
        config,
    )
}

fn check_profile(spec: &SpawnSpec<'_>) -> Result<(), SpawnError> {
    let reason = match &spec.profile {
        Some(p) => p.check().err(),
        None => Some(super::profiles::NO_PROFILE.to_owned()),
    };
    reason.map_or(Ok(()), |reason| {
        Err(SpawnError::Start {
            harness: BINARY,
            reason,
        })
    })
}

fn profile_outside(spec: &SpawnSpec<'_>) -> Result<(), SpawnError> {
    let Some(p) = spec.profile.as_ref() else {
        return Ok(());
    };
    let dir = &p.config_dir;
    let real = |d: &Path| d.canonicalize().unwrap_or_else(|_| d.to_owned());
    let at = real(dir);
    for (root, what) in [
        (spec.project, "the repository"),
        (spec.cwd, "the session's checkout"),
    ] {
        if at.starts_with(real(root)) {
            return Err(SpawnError::Start {
                harness: BINARY,
                reason: format!(
                    "profile {}: config dir {} lies inside {what}",
                    p.name,
                    dir.display()
                ),
            });
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Sandbox {
    pub monochrome: PathBuf,
    pub socket: Option<PathBuf>,
    pub gate: Option<Arc<crate::policy::Gatekeeper>>,
    pub home: Home,
    pub scan: bool,
}

#[derive(Clone, Debug)]
pub struct Sandboxed(pub Sandbox);

impl Harness for Sandboxed {
    fn name(&self) -> &'static str {
        BINARY
    }

    fn spawn(&self, spec: SpawnSpec<'_>) -> Result<Session, SpawnError> {
        spawn_sandboxed(spec, &self.0)
    }
}

struct Guard {
    gate: Option<(Arc<crate::policy::Gatekeeper>, String)>,
    proxy: Option<crate::proxy::Running>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some((gate, id)) = &self.gate {
            gate.unregister(id);
        }
    }
}

pub fn spawn_sandboxed(spec: SpawnSpec<'_>, sb: &Sandbox) -> Result<Session, SpawnError> {
    let start = |reason: String| SpawnError::Start {
        harness: BINARY,
        reason,
    };
    let claude = locate(spec.path_env).ok_or(SpawnError::NotFound(BINARY))?;
    check_profile(&spec)?;
    profile_outside(&spec)?;
    let id = spec.recorder.as_ref().map_or_else(
        || mono_core::domain::SessionId::new().0.to_string(),
        |r| r.id().0.to_string(),
    );
    let mut guard = Guard {
        gate: None,
        proxy: None,
    };
    let settings = sb
        .gate
        .as_ref()
        .and_then(|g| g.proxy()?.settings(spec.project).ok());
    let bypass = settings
        .as_ref()
        .is_some_and(|(_, audit)| audit.allow_bypass);
    let span = mono_core::logging::session_span(&id, settings.and_then(|(repo, _)| repo));
    let _in_session = span.enter();
    let mut notes = Notes::default();
    if sb.scan {
        let name = spec.profile.as_ref().map_or("", |p| p.name.as_str());
        let checked = super::scan::session(spec.path_env, &sb.home, name, spec.profile.as_ref());
        if let Some(why) = checked.notice() {
            return Err(SpawnError::Refused(why));
        }
    }
    let config = sb.home.dir_for(spec.profile.as_ref());
    let who = config.as_ref().map(|d| d.to_string_lossy().into_owned());
    let mut env: Vec<(OsString, OsString)> = vec![(proto::SESSION_ENV.into(), id.clone().into())];
    if let Some(gate) = &sb.gate {
        guard.gate = Some((gate.clone(), id.clone()));
        let (running, notice, injected) = egress(
            gate,
            spec.project,
            &id,
            spec.branch.as_deref(),
            &spec.allow,
            who.as_deref(),
        )
        .map_err(start)?;
        notes.first.extend(notice);
        if gate.rules_now(&id).is_some() {
            let own = structural(&id, spec.project, spec.cwd, spec.resume.as_deref());
            gate.keep_whole(&id, &own).map_err(start)?;
            let (gate, id) = (gate.clone(), id.clone());
            notes.protect = Some(Box::new(move |harness: &str| {
                if let Err(e) = gate.keep_whole(&id, &[harness.to_owned()]) {
                    tracing::warn!("cannot keep the harness session id whole: {e}");
                }
            }));
        }
        guard.proxy = running;
        notes.mask = crate::session_env::line_mask(&injected).map_err(start)?;
        notes.files = gate.rules_now(&id);
        notes.env = injected
            .env
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v.as_str())))
            .collect();
    }
    if let Some(p) = &guard.proxy {
        env.push((BASE_URL_ENV.into(), p.base_url().into()));
        notes.requests = Some(p.requests());
    }
    if let Some(s) = &sb.socket {
        env.push((proto::SOCKET_ENV.into(), s.clone().into_os_string()));
        if let Some(proof) = crate::broker::proof::mint(&id) {
            env.push((crate::broker::proof::ENV.into(), proof.expose().into()));
        }
    }
    notes.env.extend(env);
    let mut argv: Vec<OsString> = vec![super::clean::SUBCOMMAND.into(), "--".into()];
    argv.push(claude.into_os_string());
    argv.extend(build_argv(&spec, bypass));
    let path_env = spec.path_env.to_owned();
    let binary = sb.monochrome.clone();
    launch(
        spec,
        &binary,
        &argv,
        &path_env,
        Some(Box::new(guard)),
        notes,
        config,
    )
}

fn structural(id: &str, project: &Path, cwd: &Path, harness: Option<&str>) -> Vec<String> {
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let slot = cwd.parent().and_then(Path::file_name) == Some(mono_git::worktree::DIR.as_ref());
    let name = cwd
        .file_name()
        .filter(|_| slot)
        .map(|n| n.to_string_lossy().into_owned());
    [id.to_owned(), path(project), path(cwd)]
        .into_iter()
        .chain(name)
        .chain(harness.map(str::to_owned))
        .collect()
}

type Egress = (
    Option<crate::proxy::Running>,
    Vec<String>,
    crate::session_env::Injected,
);

fn egress(
    gate: &crate::policy::Gatekeeper,
    project: &Path,
    id: &str,
    branch: Option<&str>,
    allow: &[String],
    who: Option<&str>,
) -> Result<Egress, String> {
    let Some(hub) = gate.proxy() else {
        return Ok((None, Vec::new(), crate::session_env::Injected::default()));
    };
    let (repo, audit) = hub.settings(project)?;
    let env = audit.env.clone()?;
    let (values, notice) = hub.values();
    let open = notice.is_none() && hub.vault().is_some();
    let at = crate::session_env::At {
        branch,
        default: audit.default_branch.as_deref(),
        allow,
    };
    let (vars, foreign) = match hub.vault() {
        Some(vault) => crate::session_env::own_profile(&env.vars, who, |e| {
            vault.policy(e).ok().flatten().and_then(|p| p.profile)
        }),
        None => (env.vars.clone(), Vec::new()),
    };
    let mut injected = crate::session_env::resolve(&vars, at, &values, open)?;
    injected.skipped.extend(foreign);
    if let Some(vault) = hub.vault() {
        let given: Vec<String> = injected.vault.iter().map(|(n, _)| n.clone()).collect();
        if let Err(e) = vault.record_given(&given, id) {
            tracing::warn!("session variables given but not recorded: {e}");
        }
    }
    let mut notices: Vec<String> = notice.into_iter().collect();
    notices.extend(env.skipped);
    notices.extend(injected.skipped.iter().cloned());
    crate::session_env::require_proxy(&injected, audit.proxy)?;
    let live = gate.set_rules(id, audit.rules, values, audit.sensitive_files)?;
    for rule in &injected.rules {
        gate.add_session_rule(id, rule.clone())?;
    }
    if !audit.proxy {
        return Ok((None, notices, injected));
    }
    let setup = crate::proxy::Setup {
        session: id.to_owned(),
        repo,
        upstream: audit.upstream,
        rules: live,
    };
    hub.start(setup).map(|r| (Some(r), notices, injected))
}

#[derive(Default)]
struct Notes {
    first: Vec<String>,
    requests: Option<Arc<std::sync::atomic::AtomicU64>>,
    env: Vec<(OsString, OsString)>,
    mask: Option<mono_core::redact::Rules>,
    files: Option<Arc<mono_core::redact::Rules>>,
    protect: Option<Told>,
}

type Told = Box<dyn Fn(&str) + Send>;

impl Notes {
    fn after_turn(&mut self) -> Option<String> {
        let seen = self.requests.take()?.load(Ordering::SeqCst);
        (seen == 0).then(|| crate::proxy::BYPASSED.to_owned())
    }
}

fn launch(
    spec: SpawnSpec<'_>,
    binary: &Path,
    argv: &[OsString],
    path_env: &OsStr,
    guard: Option<Box<dyn Send>>,
    mut notes: Notes,
    config: Option<PathBuf>,
) -> Result<Session, SpawnError> {
    let mut env: Vec<(OsString, OsString)> = std::mem::take(&mut notes.env);
    env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    env.extend(config.map(|d| (CONFIG_ENV.into(), d.into_os_string())));
    if let Some(who) = spec.profile.as_ref().and_then(|p| p.git.as_ref()) {
        env.extend(who.env().map(|(k, v)| (k.into(), v.into())));
    }
    let (tx, rx) = mpsc::channel(CHANNEL);
    let shared: Shared = Arc::new(Mutex::new(Some(tx)));
    let killed = Arc::new(AtomicBool::new(false));
    let undelivered = {
        let (tx, killed) = (shared.clone(), killed.clone());
        Box::new(move |kind: std::io::ErrorKind| {
            if !killed.load(Ordering::SeqCst) {
                let message = format!("{UNDELIVERED}: {kind:?}");
                send_event(&tx, SessionEvent::Error { message });
            }
        })
    };
    let started =
        pty::start(binary, argv, spec.cwd, path_env, &env, undelivered).map_err(|reason| {
            SpawnError::Start {
                harness: BINARY,
                reason,
            }
        })?;
    let done_seen = Arc::new(AtomicBool::new(false));
    let (end_tx, end_rx) = std::sync::mpsc::channel::<bool>();
    let group = started.pty.group();
    let fail = |what: &str, e: std::io::Error| {
        group.kill();
        SpawnError::Start {
            harness: BINARY,
            reason: format!("cannot start the {what} thread: {:?}", e.kind()),
        }
    };

    let reader = BufReader::new(started.reader);
    let recorder = spec.recorder.clone();
    let asks = Arc::new(Asks::default());
    let stdin = started.pty.stdin();
    let (tx, seen, held) = (shared.clone(), done_seen.clone(), asks.clone());
    std::thread::Builder::new()
        .name("harness-reader".into())
        .spawn(mono_core::logging::inherit(move || {
            let mask = notes.mask.take();
            let files = notes.files.take();
            for message in std::mem::take(&mut notes.first) {
                send_event(&tx, SessionEvent::Warning { message });
            }
            let protect = notes.protect.take();
            let mut emit = |e: SessionEvent| {
                held.shown(&e);
                if let (Some(p), SessionEvent::Started { session, .. }) = (&protect, &e) {
                    p(session);
                }
                let done = e.kind() == EventKind::Done;
                if done {
                    seen.store(true, Ordering::SeqCst);
                }
                let sent = send_event(&tx, e);
                if done && let Some(message) = notes.after_turn() {
                    send_event(&tx, SessionEvent::Error { message });
                }
                sent
            };
            let mut turns = Turns::default();
            let pumped = pump_masked(
                reader,
                recorder.as_ref(),
                &mut |l: &str| turns.events(l),
                crate::harness::Masks {
                    vars: mask.as_ref(),
                    files: files.as_deref(),
                    raw: Some(&|l: &str| {
                        if let Some(id) = held.raw_line(l) {
                            deny_broken(&stdin, recorder.as_ref(), &id);
                        }
                    }),
                    overlong: Some(&|p: &str| answer_overlong(&stdin, recorder.as_ref(), p)),
                },
                &mut emit,
            );
            let _ = end_tx.send(pumped.ended == Ended::Dropped);
        }))
        .map_err(|e| fail("reader", e))?;

    let mut child = started.child;
    let (tx, flag, seen, group) = (shared, killed.clone(), done_seen, group.clone());
    std::thread::Builder::new()
        .name("harness-waiter".into())
        .spawn(mono_core::logging::inherit(move || {
            let _ = group.wait_exit();
            group.mark_gone();
            let status = child.wait();
            let dropped = end_rx.recv_timeout(READ_GRACE).unwrap_or(false);
            if !dropped && !flag.load(Ordering::SeqCst) && !seen.load(Ordering::SeqCst) {
                let failed = match status {
                    Ok(s) if s.success() => None,
                    Ok(s) => Some(format!("claude exited with code {}", s.exit_code())),
                    Err(e) => Some(format!("cannot wait for claude: {:?}", e.kind())),
                };
                if let Some(message) = failed {
                    send_event(&tx, SessionEvent::Error { message });
                }
            }
            tx.lock().unwrap_or_else(PoisonError::into_inner).take();
        }))
        .map_err(|e| fail("waiter", e))?;

    let input = ClaudeInput {
        pty: started.pty,
        killed,
        asked: 0,
        asks,
        _guard: guard,
    };
    Ok(Session::new(rx, Box::new(input), spec.recorder))
}

type Shared = Arc<Mutex<Option<mpsc::Sender<SessionEvent>>>>;

fn send_event(shared: &Shared, e: SessionEvent) -> bool {
    let tx = shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    tx.is_some_and(|tx| tx.blocking_send(e).is_ok())
}

struct ClaudeInput {
    pty: Pty,
    killed: Arc<AtomicBool>,
    asked: u64,
    asks: Arc<Asks>,
    _guard: Option<Box<dyn Send>>,
}

impl Input for ClaudeInput {
    fn send(&mut self, text: &str, images: &[Attachment]) -> std::io::Result<String> {
        self.pty.queue_line(&user_message(text, images))?;
        Ok(marked_message(text, images))
    }

    fn control(&mut self, change: &Change) -> std::io::Result<String> {
        self.asked += 1;
        let line = control_line(self.asked, change);
        self.pty.queue_line(&line)?;
        Ok(line)
    }

    fn interrupt(&mut self) -> std::io::Result<String> {
        self.asked += 1;
        let line = interrupt_line(self.asked);
        self.pty.queue_line(&line)?;
        Ok(line)
    }

    fn answer(&mut self, request_id: &str, answer: &Permission) -> std::io::Result<String> {
        let (wire, record) = self.asks.answer(request_id, answer)?;
        self.pty.queue_line(&wire)?;
        Ok(record)
    }

    fn kill(&mut self) -> bool {
        self.killed.store(true, Ordering::SeqCst);
        self.pty.kill_group()
    }

    fn pid(&self) -> Option<u32> {
        self.pty.group().pid()
    }
}

pub fn parse_line(line: &str) -> Option<SessionEvent> {
    events_of(line)?.into_iter().next()
}

pub(crate) fn events_of(line: &str) -> Option<Vec<SessionEvent>> {
    let v: Value = serde_json::from_str(line).ok()?;
    v.is_object().then(|| events_in(&v))
}

#[derive(Debug, Default)]
pub struct Turns {
    owed: HashSet<String>,
    between: bool,
    tasks: HashMap<String, String>,
    total: f64,
    base: f64,
    usage_seen: HashSet<String>,
    last_usage: Option<Usage>,
    message: String,
    open: HashMap<u64, (bool, String)>,
    streamed: HashSet<(String, bool)>,
}

impl Turns {
    pub fn events(&mut self, line: &str) -> Option<Vec<SessionEvent>> {
        let v: Value = serde_json::from_str(line).ok()?;
        if !v.is_object() {
            return None;
        }
        if v["type"] == "stream_event" {
            return Some(self.stream_of(&v));
        }
        let mut events = events_in(&v);
        if v["type"] == "assistant" {
            self.unstream(&v, &mut events);
            events.splice(0..0, self.usage_of(&v));
        }
        events.extend(stamps_of(&v));
        let started = v["subtype"] == "task_started" && v["is_backgrounded"] == true;
        if v["type"] == "system" {
            events.extend(self.task_line(&v));
        }
        match v["type"].as_str() {
            Some("system") if started => {
                self.owed.extend(v["run_id"].as_str().map(str::to_owned));
            }
            Some("system") if self.between => {
                events.retain(|e| e.kind() != EventKind::Started);
            }
            Some("system") if events.iter().any(|e| e.kind() == EventKind::Started) => {
                self.base = self.total;
            }
            Some("result") => {
                events.splice(0..0, self.output_of(&v));
                self.run_cost(&v, &mut events);
                if let Some(run) = v["origin"]["runId"].as_str() {
                    self.owed.remove(run);
                }
                self.between = !self.owed.is_empty();
                if self.between {
                    events.retain(|e| e.kind() != EventKind::Done);
                }
            }
            _ => {}
        }
        Some(events)
    }

    fn stream_of(&mut self, v: &Value) -> Vec<SessionEvent> {
        if parent_of(v).is_some() {
            return Vec::new();
        }
        let e = &v["event"];
        let index = e["index"].as_u64();
        match (e["type"].as_str(), index) {
            (Some("message_start"), _) => {
                self.message = text_of(&e["message"]["id"]);
                self.open.clear();
                Vec::new()
            }
            (Some("content_block_start"), Some(i)) => {
                let thinking = match e["content_block"]["type"].as_str() {
                    Some("thinking") => true,
                    Some("text") => false,
                    _ => return Vec::new(),
                };
                self.open.insert(i, (thinking, String::new()));
                Vec::new()
            }
            (Some("content_block_delta"), Some(i)) => {
                let Some((thinking, whole)) = self.open.get_mut(&i) else {
                    return Vec::new();
                };
                let d = &e["delta"];
                let key = if *thinking { "thinking" } else { "text" };
                let text = match d["type"].as_str() {
                    Some("thinking_delta" | "text_delta") => text_of(&d[key]),
                    _ => return Vec::new(),
                };
                if text.is_empty() {
                    return Vec::new();
                }
                whole.push_str(&text);
                let thinking = *thinking;
                self.streamed.insert((self.message.clone(), thinking));
                vec![SessionEvent::Delta { thinking, text }]
            }
            (Some("content_block_stop"), Some(i)) => match self.open.remove(&i) {
                Some((_, text)) if text.is_empty() => Vec::new(),
                Some((true, text)) => vec![SessionEvent::Thinking { text }],
                Some((false, text)) => vec![SessionEvent::Text { text }],
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn unstream(&self, v: &Value, events: &mut Vec<SessionEvent>) {
        if parent_of(v).is_some() {
            return;
        }
        let id = text_of(&v["message"]["id"]);
        let seen = |thinking| self.streamed.contains(&(id.clone(), thinking));
        events.retain(|e| match e {
            SessionEvent::Text { .. } => !seen(false),
            SessionEvent::Thinking { .. } => !seen(true),
            _ => true,
        });
    }

    fn usage_of(&mut self, v: &Value) -> Option<SessionEvent> {
        if parent_of(v).is_some() {
            return None;
        }
        let m = &v["message"];
        let id = m["id"].as_str().filter(|i| !i.is_empty())?;
        if !self.usage_seen.insert(id.to_owned()) {
            return None;
        }
        let u = &m["usage"];
        let n = |k: &str| u[k].as_u64().unwrap_or(0);
        let usage = Usage {
            message_id: id.to_owned(),
            request_id: v["request_id"].as_str().map(str::to_owned),
            model: m["model"].as_str().map(str::to_owned),
            input: n("input_tokens"),
            cache_read: n("cache_read_input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
            output: None,
            at: v["timestamp"].as_str().and_then(unix_ms),
        };
        self.last_usage = Some(usage.clone());
        Some(SessionEvent::Usage(Box::new(usage)))
    }

    fn output_of(&mut self, v: &Value) -> Option<SessionEvent> {
        let last = self.last_usage.take()?;
        let output = v["usage"]["iterations"].as_array()?.last()?["output_tokens"].as_u64()?;
        Some(SessionEvent::Usage(Box::new(Usage {
            output: Some(output),
            ..last
        })))
    }

    fn run_cost(&mut self, v: &Value, events: &mut [SessionEvent]) {
        let Some(total) = v["total_cost_usd"].as_f64() else {
            return;
        };
        if v["result_index"].as_u64() == Some(0) || total < self.base {
            self.base = 0.0;
        }
        self.total = total;
        for e in events {
            if let SessionEvent::Cost { usd } = e {
                *usd = total - self.base;
            }
        }
    }

    fn task_line(&mut self, v: &Value) -> Option<SessionEvent> {
        let task = v["task_id"].as_str()?;
        match v["subtype"].as_str()? {
            "task_started" => {
                let call = v["tool_use_id"].as_str()?;
                self.tasks.insert(task.to_owned(), call.to_owned());
                None
            }
            "task_updated" => {
                let status = v["patch"]["status"].as_str()?;
                Some(task_event(
                    self.tasks.get(task)?,
                    TaskChange::Status(task_status(status)),
                ))
            }
            _ => None,
        }
    }
}

fn stamps_of(v: &Value) -> Vec<SessionEvent> {
    let Some(at) = v["timestamp"].as_str().and_then(unix_ms) else {
        return Vec::new();
    };
    let (kind, key, result) = match v["type"].as_str() {
        Some("assistant") => ("tool_use", "id", false),
        Some("user") => ("tool_result", "tool_use_id", true),
        _ => return Vec::new(),
    };
    v["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == kind)
        .filter_map(|b| b[key].as_str())
        .map(|id| SessionEvent::At {
            id: id.to_owned(),
            at,
            result,
        })
        .collect()
}

fn unix_ms(text: &str) -> Option<i64> {
    let at =
        time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

fn events_in(v: &Value) -> Vec<SessionEvent> {
    match v["type"].as_str() {
        Some("system") => system(v),
        Some("assistant") => assistant(v),
        Some("user") if v["isReplay"] == true => vec![SessionEvent::Read],
        Some("user") => user(v),
        Some("result") => result(v),
        Some("control_request") => ask_of(v).into_iter().collect(),
        Some("control_response") => refused(v).or_else(|| answered(v)).into_iter().collect(),
        Some("rate_limit_event") => crate::limits::from_event(&v["rate_limit_info"])
            .map(SessionEvent::Limits)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

pub const BYPASS_MODE: &str = "bypassPermissions";

pub const BYPASS_NOT_LAUNCHED: &str = "Bypass permissions was refused: this \
     session was not launched able to switch to it. Turn on Allow Bypass \
     permissions for the project in Settings, Agents; sessions started \
     after that can switch. This session keeps its mode.";

fn refused(v: &Value) -> Option<SessionEvent> {
    let r = &v["response"];
    if r["subtype"].as_str() != Some("error") {
        return None;
    }
    let message = if r["error_code"].as_str() == Some("bypass_not_launched") {
        BYPASS_NOT_LAUNCHED.to_owned()
    } else {
        format!("the harness refused a change: {}", text_of(&r["error"]))
    };
    Some(SessionEvent::Error { message })
}

fn ask_parts(v: &Value) -> Option<(&str, &Value)> {
    let r = &v["request"];
    if r["subtype"].as_str() != Some("can_use_tool") {
        return None;
    }
    let input = r.get("input").filter(|i| i.is_object())?;
    Some((v["request_id"].as_str()?, input))
}

fn ask_of(v: &Value) -> Option<SessionEvent> {
    let r = &v["request"];
    if r["subtype"].as_str() != Some("can_use_tool") {
        return None;
    }
    let tool = r["tool_name"].as_str().filter(|t| !t.is_empty());
    let (Some((id, input)), Some(tool)) = (ask_parts(v), tool) else {
        let what = if v["request_id"].is_string() {
            "denied"
        } else {
            "dropped"
        };
        return Some(SessionEvent::Error {
            message: format!(
                "a control_request can_use_tool without request_id, \
                 tool_name or input was {what}"
            ),
        });
    };
    let display = r["display_name"].as_str().unwrap_or(tool);
    Some(SessionEvent::PermissionAsked(Box::new(PermissionAsk {
        request_id: id.to_owned(),
        tool_name: tool.to_owned(),
        display_name: display.to_owned(),
        input: input.clone(),
        description: text_of(&r["description"]),
        suggestions: r["permission_suggestions"].clone(),
        blocked_path: r["blocked_path"].as_str().map(str::to_owned),
        tool_use_id: text_of(&r["tool_use_id"]),
    })))
}

fn answered(v: &Value) -> Option<SessionEvent> {
    let r = &v["response"];
    let allowed = match r["response"]["behavior"].as_str()? {
        "allow" => true,
        "deny" => false,
        _ => return None,
    };
    Some(SessionEvent::PermissionAnswered {
        request_id: r["request_id"].as_str()?.to_owned(),
        allowed,
    })
}

fn names_of(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn text_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn system(v: &Value) -> Vec<SessionEvent> {
    match v["subtype"].as_str() {
        Some("init") => vec![SessionEvent::Started {
            model: text_of(&v["model"]),
            mode: text_of(&v["permissionMode"]),
            session: text_of(&v["session_id"]),
            commands: names_of(&v["slash_commands"]),
        }],
        Some(sub) => task_of(sub, v).into_iter().collect(),
        None => Vec::new(),
    }
}

fn task_of(subtype: &str, v: &Value) -> Option<SessionEvent> {
    let call = v["tool_use_id"].as_str()?;
    let change = match subtype {
        "task_started" => TaskChange::Started {
            description: text_of(&v["description"]),
            subagent_type: text_of(&v["subagent_type"]),
            background: v["is_backgrounded"].as_bool().unwrap_or(false),
        },
        "task_progress" => TaskChange::Progress {
            steps: v["usage"]["tool_uses"].as_u64().unwrap_or(0),
            last_tool: text_of(&v["last_tool_name"]),
        },
        "task_notification" => TaskChange::Status(task_status(v["status"].as_str()?)),
        _ => return None,
    };
    Some(task_event(call, change))
}

fn task_event(call: &str, change: TaskChange) -> SessionEvent {
    SessionEvent::Task(Box::new(Task {
        tool_use_id: call.to_owned(),
        change,
    }))
}

fn task_status(word: &str) -> TaskStatus {
    match word {
        "completed" => TaskStatus::Completed,
        "running" | "pending" => TaskStatus::Running,
        other => TaskStatus::Ended(other.to_owned()),
    }
}

fn parent_of(v: &Value) -> Option<&str> {
    v["parent_tool_use_id"].as_str().filter(|p| !p.is_empty())
}

fn prompt_tokens(usage: &Value, keys: [&str; 3]) -> Option<u64> {
    let counts: Vec<u64> = keys.iter().filter_map(|k| usage[*k].as_u64()).collect();
    (!counts.is_empty()).then(|| counts.iter().sum())
}

const WIRE_USAGE: [&str; 3] = [
    "input_tokens",
    "cache_creation_input_tokens",
    "cache_read_input_tokens",
];

fn context_of(v: &Value) -> Option<SessionEvent> {
    if !v["parent_tool_use_id"].is_null() {
        return None;
    }
    let used = prompt_tokens(&v["message"]["usage"], WIRE_USAGE)?;
    Some(SessionEvent::Context {
        used: Some(used),
        window: None,
    })
}

fn assistant(v: &Value) -> Vec<SessionEvent> {
    let blocks = v["message"]["content"]
        .as_array()
        .map_or(&[][..], |a| &a[..]);
    let parent = parent_of(v);
    let model = v["message"]["model"].as_str().filter(|m| !m.is_empty());
    let named = parent
        .zip(model)
        .map(|(p, m)| task_event(p, TaskChange::Model(m.to_owned())));
    let own = blocks
        .iter()
        .filter_map(|b| match b["type"].as_str()? {
            "text" => Some(SessionEvent::Text {
                text: text_of(&b["text"]),
            }),
            "thinking" => Some(SessionEvent::Thinking {
                text: text_of(&b["thinking"]),
            }),
            "tool_use" => Some(SessionEvent::ToolCall {
                id: text_of(&b["id"]),
                name: text_of(&b["name"]),
                input: b["input"].clone(),
            }),
            _ => None,
        })
        .map(|e| SessionEvent::under(parent, e));
    named.into_iter().chain(own).chain(context_of(v)).collect()
}

fn result_context(v: &Value) -> Option<SessionEvent> {
    let used = v["usage"]["iterations"]
        .as_array()
        .and_then(|i| i.last())
        .and_then(|last| prompt_tokens(last, WIRE_USAGE));
    let window = v["modelUsage"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(|m| {
            let read = prompt_tokens(
                m,
                [
                    "inputTokens",
                    "cacheReadInputTokens",
                    "cacheCreationInputTokens",
                ],
            )?;
            Some((read, m["contextWindow"].as_u64()?))
        })
        .max_by_key(|(read, _)| *read)
        .map(|(_, window)| window);
    (used.is_some() || window.is_some()).then_some(SessionEvent::Context { used, window })
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

fn user(v: &Value) -> Vec<SessionEvent> {
    let blocks = v["message"]["content"]
        .as_array()
        .map_or(&[][..], |a| &a[..]);
    let parent = parent_of(v);
    let meta = &v["tool_use_result"];
    let agent = meta["agentId"].is_string();
    let launched = agent && (meta["isAsync"] == true || meta["status"] == "async_launched");
    let mut events: Vec<SessionEvent> = Vec::new();
    for b in blocks
        .iter()
        .filter(|b| b["type"].as_str() == Some("tool_result"))
    {
        let id = text_of(&b["tool_use_id"]);
        let content = result_text(&b["content"]);
        if launched {
            let started = TaskChange::Started {
                description: text_of(&meta["description"]),
                subagent_type: text_of(&meta["agentType"]),
                background: true,
            };
            events.push(task_event(&id, started));
        }
        let report = agent.then(|| handback(&content)).flatten();
        events.push(SessionEvent::ToolResult {
            id: id.clone(),
            content,
            is_error: b["is_error"].as_bool().unwrap_or(false),
        });
        events.extend(report.map(|r| task_event(&id, TaskChange::Handback(r))));
    }
    if let Some(diff) = (!events.is_empty())
        .then(|| diff_of(&v["tool_use_result"]))
        .flatten()
    {
        events.push(diff);
    }
    events
        .into_iter()
        .map(|e| match e {
            SessionEvent::Task(_) => e,
            e => SessionEvent::under(parent, e),
        })
        .collect()
}

const HANDBACK: &str = "[Subagent hand-back]";

pub(crate) fn handback(content: &str) -> Option<String> {
    let mut lines = content.lines().skip_while(|l| !l.starts_with(HANDBACK));
    lines.next()?;
    let report: Vec<&str> = lines
        .map_while(|l| l.strip_prefix("  ").or_else(|| l.is_empty().then_some("")))
        .collect();
    let report = report.join("\n").trim_end().to_owned();
    (!report.trim().is_empty()).then_some(report)
}

fn diff_of(result: &Value) -> Option<SessionEvent> {
    let path = result["filePath"].as_str()?.to_owned();
    let hunks: Vec<Hunk> = result["structuredPatch"]
        .as_array()?
        .iter()
        .map(|h| Hunk {
            old_start: h["oldStart"].as_u64().unwrap_or(0),
            old_lines: h["oldLines"].as_u64().unwrap_or(0),
            new_start: h["newStart"].as_u64().unwrap_or(0),
            new_lines: h["newLines"].as_u64().unwrap_or(0),
            lines: h["lines"]
                .as_array()
                .map_or_else(Vec::new, |l| l.iter().map(text_of).collect()),
        })
        .collect();
    (!hunks.is_empty()).then_some(SessionEvent::Diff { path, hunks })
}

fn result(v: &Value) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    if let Some(usd) = v["total_cost_usd"].as_f64() {
        events.push(SessionEvent::Cost { usd });
    }
    events.extend(result_context(v));
    events.push(SessionEvent::Done {
        success: !v["is_error"].as_bool().unwrap_or(false),
        text: text_of(&v["result"]),
    });
    events
}

#[cfg(test)]
mod tests;
