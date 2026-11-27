use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mono_agents::audit::sources;
use mono_agents::audit::{AuditStore, Entry};
use mono_core::domain::{Repo, RepoId, TaskSource};
use mono_core::editor::{EditorModel, Opened};
use mono_core::events::{Bus, Event};
use mono_core::layout::splits::Splits;
use mono_core::settings::{Scope, Settings};
use mono_core::store::{Store, repos, tasks, workstreams};
use mono_git::ops::{self, OpRequest, Policy};
use mono_git::read::{self, DirEntry, ReadError, RefScope};
use mono_git::repo::RepoHandle;
use mono_git::run::{Git, GitError};
use mono_git::settings::GitSettings;
use mono_git::state::{HeadState, Op, Snapshot};
use mono_git::watch::Watcher;

mod files;
mod forge;
mod lint;
mod review;
mod search;
mod stash;
pub use files::{TrashPlace, run as run_fs, trash_place};
use forge::{OrphanCtx, OrphanData, orphan_data};
pub use forge::{attach, open_url, push_mr, push_mr_in};
#[cfg(test)]
pub(crate) use lint::testing as lint_testing;
pub(crate) use lint::{LintJob, run as run_lint};
pub(crate) use review::uncommitted;
pub use review::{
    Watched, comment, hunk as review_hunk, refused as sync_refused, review, run as run_sync, watch,
};
pub use search::{
    context as search_context, list_files, list_files_in, replace as search_replace,
    run as run_search,
};
pub use stash::{run as run_stash, stashes, stat as stash_stat};

use super::diff::{self, DiffDoc, DiffKey, HunkOp};
use super::file;
use super::log::{self, LogDoc};
use super::model::{self, Binding, BranchDoc, CardCtx, ErrorCard, OpEnd, Section, Tab};

pub const LOG_LIMIT: usize = 5_000;

#[derive(Clone)]
pub struct Pool(pub tokio::runtime::Handle);

impl Pool {
    pub fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> impl Future<Output = Option<T>> + Send + 'static {
        #[cfg(test)]
        let busy = crate::testing::busy();
        let job = self.0.spawn_blocking(f);
        async move {
            let r = job.await.ok();
            #[cfg(test)]
            drop(busy);
            r
        }
    }
}

impl Pool {
    pub fn sleep(&self, d: std::time::Duration) -> impl Future<Output = ()> + Send + 'static {
        let timer = self.0.spawn(async move { tokio::time::sleep(d).await });
        async move {
            let _ = timer.await;
        }
    }

    pub fn task<T: Send + 'static, M: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(Option<T>) -> M + Send + 'static,
    ) -> iced::Task<M> {
        iced::Task::perform(self.run(f), done)
    }
}

impl fmt::Debug for Pool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pool")
    }
}

pub struct Session {
    pub git: Git,
    pub root: PathBuf,
    pub handle: Arc<RepoHandle>,
    bus: Bus,
    _watcher: Option<Watcher>,
    pub repo_row: Option<Repo>,
    pub policy: Policy,
    origin_head: Option<String>,
    pub watch_error: Option<String>,
    store: Option<Mutex<Store>>,
    claims: mono_agents::session_checkout::Claims,
    settings: Option<Settings>,
    audit: OnceLock<Arc<AuditStore>>,
    pdfs: Mutex<crate::pdf::Cache>,
    who: Mutex<Option<mono_core::settings::GitIdentity>>,
}

#[derive(Clone)]
pub struct Checkout {
    pub root: PathBuf,
    pub handle: Arc<RepoHandle>,
}

#[derive(Clone)]
pub struct SessionRef(pub Arc<Session>);

impl fmt::Debug for SessionRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Session({})", self.0.root.display())
    }
}

#[allow(clippy::disallowed_methods, reason = "boot-time read")]
pub fn store_path() -> Option<PathBuf> {
    store_path_in(
        std::env::var_os("MONOCHROME_DB"),
        std::env::var_os("XDG_DATA_HOME"),
        std::env::var_os("HOME"),
    )
}

fn store_path_in(
    db: Option<OsString>,
    xdg: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(db) = db.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(db));
    }
    let base = xdg
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("monochrome").join("monochrome.db"))
}

pub(crate) fn open_store_at(path: &Path) -> Option<Store> {
    match Store::open(path) {
        Ok(s) => {
            check_drift(path, &s);
            Some(s)
        }
        Err(e) => {
            tracing::info!(path = %path.display(), "no task store: {e:#}");
            None
        }
    }
}

fn check_drift(path: &Path, s: &Store) -> Option<Vec<String>> {
    static CHECKED: OnceLock<Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();
    let seen = CHECKED.get_or_init(Mutex::default);
    let first = seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_owned());
    if !first {
        return None;
    }
    let said = s
        .drift()
        .unwrap_or_else(|e| vec![format!("not compared: {e:#}")]);
    for line in &said {
        tracing::warn!(path = %path.display(), "store schema drift: {line}");
    }
    Some(said)
}

pub(crate) fn git_from(settings: Option<&Settings>) -> Result<Git, ErrorCard> {
    let title = "Cannot open the repository";
    let binary = match settings {
        Some(s) => GitSettings::load(s, &Scope::Global)
            .map_err(|e| ErrorCard::plain(title, format!("git settings: {e}")))?,
        None => return Git::locate().map_err(|e| ErrorCard::git(title, &e)),
    };
    binary.git().map_err(|e| ErrorCard::git(title, &e))
}

pub(crate) fn open_settings_at(path: &Path) -> Option<Settings> {
    match Settings::open_at(path) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::info!(path = %path.display(), "no settings: {e:#}");
            None
        }
    }
}

pub fn start(
    path: &Path,
    bus: Bus,
    store: Option<Store>,
    settings: Option<Settings>,
    git: Git,
    id: Option<RepoId>,
) -> Result<SessionRef, ErrorCard> {
    let title = "Cannot open the repository";
    let out = git.run(
        path,
        &["rev-parse", "--show-toplevel"],
        Duration::from_secs(10),
    );
    let root = match &out {
        Ok(o) => PathBuf::from(std::ffi::OsStr::from_bytes(o.stdout.trim_ascii_end())),
        Err(mono_git::run::GitError::Failed { .. })
            if path.is_dir() && !mono_git::read::repo_above(path) =>
        {
            path.to_owned()
        }
        Err(e) => return Err(ErrorCard::git(title, e)),
    };
    let tracked = out.is_ok();
    let repo_row = store
        .as_ref()
        .and_then(|s| repos::get_by_path(s.conn(), &root).ok().flatten());
    let default = repo_row.as_ref().map_or_else(
        || mono_git::base::guess_default(&git, &root),
        |r| r.default_branch.clone(),
    );
    let remote = mono_git::base::choose_remote(
        None,
        mono_git::base::remote_for(&git, &root, &default).as_deref(),
    );
    let head_ref = format!("refs/remotes/{remote}/HEAD");
    let origin_head = git
        .run(
            &root,
            &["symbolic-ref", "--short", &head_ref],
            Duration::from_secs(10),
        )
        .ok()
        .and_then(|o| parse_origin_head(&String::from_utf8_lossy(&o.stdout), &remote));
    let policy = policy_in(&git, &root, repo_row.as_ref(), origin_head.as_deref());
    let id = id
        .or_else(|| repo_row.as_ref().map(|r| r.id))
        .unwrap_or_default();
    let handle = if tracked {
        RepoHandle::open(id, root.clone(), &git).map_err(|e| ErrorCard::snapshot(title, &e))?
    } else {
        RepoHandle::plain(id, root.clone())
    };
    let (watcher, watch_error) = if tracked {
        match Watcher::start(handle.clone(), git.clone(), bus.clone()) {
            Ok(w) => (Some(w), None),
            Err(e) => (None, Some(e.to_string())),
        }
    } else {
        (None, None)
    };
    Ok(SessionRef(Arc::new(Session {
        git,
        root,
        handle,
        bus,
        _watcher: watcher,
        repo_row,
        policy,
        origin_head,
        watch_error,
        store: store.map(Mutex::new),
        claims: mono_agents::session_checkout::Claims::default(),
        settings,
        audit: OnceLock::new(),
        pdfs: Mutex::default(),
        who: Mutex::default(),
    })))
}

impl Session {
    pub fn checkout(&self) -> Checkout {
        Checkout {
            root: self.root.clone(),
            handle: self.handle.clone(),
        }
    }

    pub(crate) fn attach_audit(&self, store: Arc<AuditStore>) {
        let _ = self.audit.set(store);
    }

    pub(crate) fn archive(&self, entry: Entry) {
        if let Some(store) = self.audit.get()
            && let Err(e) = store.append(entry)
        {
            tracing::warn!("engineer operation not archived: {e}");
        }
    }

    pub fn set_who(&self, who: Option<mono_core::settings::GitIdentity>) {
        *self
            .who
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = who;
    }

    pub(crate) fn signed_git(&self) -> Git {
        let who = self
            .who
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        who.map_or_else(
            || self.git.clone(),
            |w| {
                w.env()
                    .iter()
                    .fold(self.git.clone(), |g, (k, v)| g.with_env(*k, *v))
            },
        )
    }

    pub(crate) fn apply_audited(
        &self,
        cwd: &Path,
        snapshot: &Snapshot,
        policy: &Policy,
        req: OpRequest,
    ) -> ops::Result<ops::OpOutcome> {
        let kept = (self.audit.get().is_some() && sources::runs_git(&req)).then(|| req.clone());
        let pushing = matches!(req, OpRequest::Push { .. });
        let out = ops::apply(&self.signed_git(), cwd, snapshot, policy, req);
        if pushing {
            self.learn_from_push(snapshot, policy, &out);
        }
        if let Some(req) = kept {
            let repo = self.handle.id().0.to_string();
            self.archive(sources::engineer_op(Some(&repo), cwd, &req, &out));
        }
        out
    }

    fn learn_from_push(
        &self,
        snapshot: &Snapshot,
        policy: &Policy,
        out: &ops::Result<ops::OpOutcome>,
    ) {
        let (HeadState::OnBranch { name }, Err(ops::Error::Git(GitError::Failed { stderr, .. }))) =
            (&snapshot.head, out)
        else {
            return;
        };
        if *name == policy.default_branch && ops::push_refused_by_server(stderr, name) {
            mono_agents::forge::mode::shared().push_refused(self.handle.id());
        }
    }

    pub(crate) fn settings(&self) -> Option<&Settings> {
        self.settings.as_ref()
    }
}

pub(crate) fn with_store<T>(s: &Session, f: impl FnOnce(&Store) -> T) -> Option<T> {
    let guard = s
        .store
        .as_ref()?
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Some(f(&guard))
}

impl mono_agents::session_checkout::Access for Session {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> Option<T> {
        with_store(self, f)
    }

    fn claim(&self, path: &Path) -> bool {
        self.claims.claim(path)
    }

    fn release(&self, path: &Path) {
        self.claims.release(path);
    }

    fn claims(&self) -> Vec<PathBuf> {
        self.claims.all()
    }
}

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

pub fn commit_detail(s: &Session, id: &str) -> Result<model::DetailDoc, ErrorCard> {
    read::commit_detail(&s.git, &s.root, id)
        .map(model::detail_doc)
        .map_err(|e| ErrorCard::read("Cannot read the commit", &e))
}

pub fn diff(s: &Session, key: &DiffKey) -> Result<DiffDoc, ErrorCard> {
    let fail = |e: ReadError| ErrorCard::read("Cannot read the diff", &e);
    match key {
        DiffKey::Path { section, path } => {
            let files = match section {
                Section::Staged | Section::Unstaged => {
                    let staged = *section == Section::Staged;
                    read::diff_path(&s.git, &s.root, path, staged).map_err(fail)?
                }
                Section::Untracked => vec![read::untracked_file(&s.root, path).map_err(fail)?],
                Section::Conflicted => {
                    let mut f = read::untracked_file(&s.root, path).map_err(fail)?;
                    for h in &mut f.hunks {
                        h.old_start = h.new_start;
                        h.old_lines = h.new_lines;
                        for l in &mut h.lines {
                            l.kind = mono_git::parse::diff::LineKind::Context;
                        }
                    }
                    f.status = mono_git::parse::diff::FileStatus::Modified;
                    f.old_path.clone_from(&f.new_path);
                    vec![f]
                }
            };
            let op = HunkOp::for_section(*section);
            Ok(diff::build(key.clone(), None, files, op, long_line(s)))
        }
        DiffKey::Commit(oid) | DiffKey::CommitFile { id: oid, .. } => {
            commit_diff(&s.git, &s.root, (key, oid), long_line(s))
        }
        DiffKey::Session(_) => Err(ErrorCard::plain(
            "Cannot read the diff",
            "a review is read with its worktree",
        )),
        DiffKey::Changes => {
            let snap = s.handle.latest();
            let files = review::own_changes(&s.git, &s.root, &snap).map_err(fail)?;
            Ok(diff::build_review(key.clone(), files, long_line(s)))
        }
    }
}

fn long_line(s: &Session) -> usize {
    s.settings
        .as_ref()
        .and_then(|st| {
            mono_git::settings::diff_long_line_chars(st)
                .inspect_err(|e| tracing::debug!("diff.long_line_chars: {e}"))
                .ok()
        })
        .map_or(diff::LONG_LINE, usize::from)
}

pub(crate) fn commit_diff(
    git: &Git,
    root: &Path,
    (key, oid): (&DiffKey, &str),
    cap: usize,
) -> Result<DiffDoc, ErrorCard> {
    let fail = |e: ReadError| ErrorCard::read("Cannot read the diff", &e);
    let mut shown = read::show_commit(git, root, oid).map_err(fail)?;
    if let DiffKey::CommitFile { path, .. } = key {
        shown.files.retain(|f| touches(f, path));
    }
    let header = read::commit_header(git, root, oid)
        .inspect_err(|e| tracing::debug!("commit header of {oid}: {e}"))
        .ok();
    Ok(diff::build(
        key.clone(),
        Some(diff::CommitCard::new(&shown.commit, header)),
        shown.files,
        HunkOp::None,
        cap,
    ))
}

fn touches(f: &mono_git::parse::diff::FileDiff, path: &str) -> bool {
    f.new_path.as_deref() == Some(path) || f.old_path.as_deref() == Some(path)
}

fn new_side(s: &Session, doc: &DiffDoc, file: usize) -> Result<Vec<u8>, ErrorCard> {
    let title = "Cannot read more lines";
    let rel = doc
        .files
        .get(file)
        .and_then(|f| f.new_path.clone())
        .ok_or_else(|| ErrorCard::plain(title, "the file has no new side"))?;
    if !file::inside(&rel) {
        return Err(ErrorCard::plain(
            title,
            format!("{rel}: not inside the work tree"),
        ));
    }
    let work_tree = matches!(
        (&doc.key, doc.op_of(file)),
        (
            DiffKey::Path {
                section: Section::Unstaged,
                ..
            },
            _
        ) | (DiffKey::Changes, HunkOp::Stage | HunkOp::None)
    );
    let spec = match &doc.key {
        _ if work_tree => {
            let f = read::untracked_file(&s.root, &rel).map_err(|e| ErrorCard::read(title, &e))?;
            if f.binary {
                return Err(ErrorCard::plain(
                    title,
                    format!("{rel}: binary or over 8 MiB"),
                ));
            }
            return Ok(lines_of(&f));
        }
        DiffKey::Path {
            section: Section::Staged,
            ..
        }
        | DiffKey::Changes => format!(":{rel}"),
        DiffKey::Commit(oid) | DiffKey::CommitFile { id: oid, .. } => format!("{oid}:{rel}"),
        DiffKey::Path { .. } => {
            return Err(ErrorCard::plain(title, "this diff shows the whole file"));
        }
        DiffKey::Session(_) => {
            return Err(ErrorCard::plain(
                title,
                "the file lives in another work tree",
            ));
        }
    };
    blob(s, &spec)
        .ok_or_else(|| ErrorCard::plain(title, format!("{spec}: unreadable or too large")))
}

fn lines_of(f: &mono_git::parse::diff::FileDiff) -> Vec<u8> {
    let mut out = Vec::new();
    for l in f.hunks.iter().flat_map(|h| &h.lines) {
        out.extend_from_slice(&l.raw);
        if !l.no_newline {
            out.push(b'\n');
        }
    }
    out
}

fn blob(s: &Session, spec: &str) -> Option<Vec<u8>> {
    let lock = "--no-optional-locks";
    let size = git_line(s, &[lock, "cat-file", "-s", spec]).ok()?;
    if size.parse::<u64>().ok()? > read::UNTRACKED_CAP {
        return None;
    }
    let out = s.git.run(
        &s.root,
        &[lock, "cat-file", "blob", spec],
        Duration::from_secs(30),
    );
    out.ok().map(|o| o.stdout)
}

pub fn expand(
    s: &Session,
    doc: &DiffDoc,
    file: usize,
    hunk: usize,
    side: diff::Side,
) -> Result<DiffDoc, ErrorCard> {
    let text = diff::Text::of(&new_side(s, doc, file)?);
    doc.expanded(file, hunk, side, &text)
        .ok_or_else(|| ErrorCard::plain("Cannot read more lines", "no such excerpt"))
}

pub fn list_dir(s: &Session, rel: &str) -> Result<Option<Vec<DirEntry>>, ErrorCard> {
    match read::list_dir(&s.git, &s.root, rel) {
        Ok(v) => Ok(Some(v)),
        Err(ReadError::Io { source, .. })
            if matches!(
                source.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(ErrorCard::read("Cannot list the directory", &e)),
    }
}

pub fn ignore_rules(
    s: &Session,
    rel: &str,
    names: &[(String, bool)],
) -> Vec<(String, mono_git::parse::ignore::IgnoreRule)> {
    read::ignore_rules(&s.git, &s.root, rel, names).unwrap_or_else(|e| {
        tracing::info!(dir = rel, "ignore rules unavailable: {e}");
        Vec::new()
    })
}

pub fn open_doc(s: &Session, rel: &str) -> Result<Opened, ErrorCard> {
    let title = "Cannot open the file";
    if !file::inside(rel) {
        return Err(ErrorCard::plain(
            title,
            format!("{rel}: not inside the work tree"),
        ));
    }
    EditorModel::open(&s.root.join(rel), rel)
        .map_err(|e| ErrorCard::plain(title, format!("{rel}: {e}")))
}

fn pdf_doc(s: &Session, rel: &str) -> Result<Arc<crate::pdf::Doc>, String> {
    if !file::inside(rel) {
        return Err(format!("{rel}: not inside the work tree"));
    }
    let mut cache = s
        .pdfs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.doc(&s.root.join(rel))
}

pub fn open_pdf(s: &Session, rel: &str) -> Result<Vec<crate::pdf::Size>, String> {
    pdf_doc(s, rel).map(|d| d.sizes().to_vec())
}

pub fn draw_pdf(
    s: &Session,
    rel: &str,
    page: usize,
    scale: f32,
) -> Result<Arc<crate::pdf::Page>, String> {
    let doc = pdf_doc(s, rel)?;
    doc.render(page, scale).map(Arc::new)
}

pub fn keep_pdfs<S: std::hash::BuildHasher>(
    s: &Session,
    keep: &std::collections::HashSet<String, S>,
) -> usize {
    let keep: std::collections::HashSet<std::path::PathBuf> =
        keep.iter().map(|rel| s.root.join(rel)).collect();
    let mut cache = s
        .pdfs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(&keep);
    cache.len()
}

pub fn head_text(s: &Session, rel: &str) -> Option<String> {
    if !file::inside(rel) {
        return None;
    }
    blob_text(&s.git, &s.root, &format!("HEAD:{rel}"))
}

pub fn committed_text(s: &Session, spec: &str) -> Option<String> {
    let (_, rel) = spec.split_once(':')?;
    if !file::inside(rel) {
        return None;
    }
    blob_text(&s.git, &s.root, spec)
}

pub fn worktree_head_text(s: &Session, wt: &Path, inner: &str) -> Option<String> {
    if !file::inside(inner) {
        return None;
    }
    blob_text(&s.git, wt, &format!("HEAD:{inner}"))
}

pub fn session_base(s: &Session, wt: &Path) -> Option<String> {
    let main = mono_git::sync::resolve(&s.git, &s.root, "HEAD").ok()??;
    mono_git::sync::merge_base(&s.git, wt, "HEAD", &main).ok()?
}

pub fn session_text(s: &Session, wt: &Path, inner: &str) -> Option<String> {
    if !file::inside(inner) {
        return None;
    }
    let base = session_base(s, wt)?;
    blob_text(&s.git, wt, &format!("{base}:{inner}"))
}

pub fn session_numstat(s: &Session, wt: &Path) -> Option<(u64, u64)> {
    let base = session_base(s, wt)?;
    let argv = [
        "--no-optional-locks",
        "diff",
        "--numstat",
        "-z",
        &base,
        "--",
    ];
    let out = s
        .git
        .run(wt, &argv, Duration::from_secs(30))
        .map_err(|e| tracing::debug!("session numstat: {e}"))
        .ok()?;
    let stats = mono_git::parse::numstat::parse_numstat(&out.stdout).ok()?;
    let (added, removed) = model::sum_numstat(&stats);
    Some((added + untracked_lines(&s.git, wt)?, removed))
}

const UNTRACKED_CAP: u64 = 4 << 20;

fn untracked_lines(git: &Git, wt: &Path) -> Option<u64> {
    let argv = [
        "--no-optional-locks",
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
    ];
    let out = git.run(wt, &argv, Duration::from_secs(30)).ok()?;
    let names = out.stdout.split(|b| *b == 0).filter(|n| !n.is_empty());
    let lines = names.filter_map(|n| {
        let rel = Path::new(std::ffi::OsStr::from_bytes(n));
        if mono_git::worktree::is_worktree_path(rel) {
            return None;
        }
        let path = wt.join(rel);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > UNTRACKED_CAP {
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        if bytes.contains(&0) {
            return None;
        }
        let ends = bytes.split(|b| *b == b'\n').count() - 1;
        let tail = usize::from(bytes.last().is_some_and(|b| *b != b'\n'));
        u64::try_from(ends + tail).ok()
    });
    Some(lines.sum())
}

fn blob_text(git: &Git, root: &Path, spec: &str) -> Option<String> {
    let exists = git.run(
        root,
        &["--no-optional-locks", "cat-file", "-s", spec],
        Duration::from_secs(10),
    );
    match exists {
        Ok(_) => {}
        Err(mono_git::run::GitError::Failed { .. }) => return Some(String::new()),
        Err(e) => {
            tracing::debug!("base blob size: {e}");
            return None;
        }
    }
    let out = git.run(
        root,
        &["--no-optional-locks", "cat-file", "blob", spec],
        Duration::from_secs(30),
    );
    mono_core::editor::text::base_text(&out.ok()?.stdout)
}

pub const BLAME_LIMIT: usize = 16 << 20;

fn git_line(s: &Session, argv: &[&str]) -> Result<String, String> {
    let out = s
        .git
        .run(&s.root, argv, Duration::from_secs(10))
        .map_err(mono_core::err::text)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn commit_message(s: &Session, oid: &str) -> Option<String> {
    let hex = matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex {
        return None;
    }
    let argv = ["--no-optional-locks", "show", "-s", "--format=%B", oid];
    match s.git.run(&s.root, &argv, Duration::from_secs(10)) {
        Ok(out) => Some(String::from_utf8_lossy(&out.stdout).into_owned()),
        Err(e) => {
            tracing::debug!("commit message of {oid}: {e}");
            None
        }
    }
}

pub fn blame(s: &Session, rel: &str, known: Option<&model::BlameKey>) -> model::BlameOut {
    use model::{BlameKey, BlameOut};
    if !file::inside(rel) {
        return BlameOut::Failed(format!("{rel}: not inside the work tree"));
    }
    let lock = "--no-optional-locks";
    let head = git_line(s, &[lock, "rev-parse", "--verify", "-q", "HEAD"]).unwrap_or_default();
    let blob = match git_line(s, &[lock, "hash-object", "--", rel]) {
        Ok(b) => b,
        Err(e) => return BlameOut::Failed(e),
    };
    let key = BlameKey { head, blob };
    if known == Some(&key) {
        return BlameOut::Same(key);
    }
    let argv = [lock, "blame", "--line-porcelain", "--", rel];
    let run = s
        .git
        .run_any(&s.root, &argv, Duration::from_secs(30), Some(BLAME_LIMIT));
    let out = match run {
        Ok(out) if out.status.success() => out,
        Ok(out) => return BlameOut::Failed(String::from_utf8_lossy(&out.stderr).trim().into()),
        Err(e) => return BlameOut::Failed(e.to_string()),
    };
    match mono_git::parse::blame::parse_blame(&out.stdout) {
        Ok(lines) => BlameOut::Fresh(key, Arc::new(lines)),
        Err(e) => BlameOut::Failed(e.to_string()),
    }
}

pub fn read_layout(db: &Path, repo: RepoId) -> Option<Splits<Tab>> {
    let store = Store::open(db).ok()?;
    mono_core::layout::splits::load(store.conn(), &Scope::Repo(repo).text())
}

pub fn write_layout(
    db: &Path,
    repo: RepoId,
    splits: &Splits<Tab>,
    seq: u64,
    gate: &Mutex<u64>,
) -> Result<(), String> {
    let mut newest = gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if seq < *newest {
        return Ok(());
    }
    *newest = seq;
    let write = || -> anyhow::Result<()> {
        let store = Store::open(db)?;
        mono_core::layout::splits::save(store.conn(), &Scope::Repo(repo).text(), splits)
    };
    write().map_err(|e| format!("{e:#}"))
}

pub fn committed(s: &Session, snap: &Snapshot) -> Option<mono_git::committed::Committed> {
    mono_git::committed::committed(&s.git, &s.root, snap)
        .map_err(|e| tracing::debug!("committed: {e}"))
        .ok()
        .flatten()
}

pub fn numstat(s: &Session) -> Option<(u64, u64)> {
    let out = s
        .git
        .run(
            &s.root,
            &[
                "--no-optional-locks",
                "diff",
                "--numstat",
                "-z",
                "HEAD",
                "--",
            ],
            Duration::from_secs(30),
        )
        .map_err(|e| tracing::debug!("numstat: {e}"))
        .ok()?;
    let stats = mono_git::parse::numstat::parse_numstat(&out.stdout).ok()?;
    Some(model::sum_numstat(&stats))
}

pub fn log(s: &Session, scope: RefScope) -> Result<LogDoc, ErrorCard> {
    let fail = |e: ReadError| ErrorCard::read("Cannot read the log", &e);
    let m = read::log_marked(&s.git, &s.root, LOG_LIMIT, scope).map_err(fail)?;
    let remotes = read::remotes(&s.git, &s.root).map_err(fail)?;
    let default = read_policy(s).default_branch;
    let mut doc = log::build(m.commits, &default, &remotes);
    doc.mark(m.upstream.as_deref(), &m.upstream_only);
    doc.scope = scope;
    Ok(doc)
}

fn parse_origin_head(out: &str, remote: &str) -> Option<String> {
    let name = out.trim().strip_prefix(remote)?.strip_prefix('/')?;
    (!name.is_empty()).then(|| name.to_owned())
}

fn policy_for(repo_row: Option<&Repo>, guessed: Option<&str>, remote: Option<String>) -> Policy {
    match repo_row {
        Some(r) => Policy {
            default_branch: r.default_branch.clone(),
            direct_commits_allowed: mono_agents::forge::mode::shared()
                .direct_allowed(r.id, r.allow_direct_commits),
            remote,
        },
        None => Policy {
            default_branch: guessed.unwrap_or("main").to_owned(),
            direct_commits_allowed: false,
            remote,
        },
    }
}

fn policy_in(git: &Git, root: &Path, repo_row: Option<&Repo>, guessed: Option<&str>) -> Policy {
    let found = match (repo_row, guessed) {
        (Some(r), _) => r.default_branch.clone(),
        (None, Some(g)) => g.to_owned(),
        (None, None) => mono_git::base::guess_default(git, root),
    };
    let default = found.as_str();
    let remote = mono_git::base::remote_for(git, root, default);
    policy_for(repo_row, guessed, remote)
}

pub fn read_policy(s: &Session) -> Policy {
    let row = s.store.as_ref().and_then(|m| {
        let guard = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        repos::get_by_path(guard.conn(), &s.root).ok().flatten()
    });
    match row {
        Some(r) => policy_in(&s.git, &s.root, Some(&r), None),
        None => policy_in(&s.git, &s.root, None, s.origin_head.as_deref()),
    }
}

fn remote_branches(s: &Session, now: i64) -> Result<Vec<model::RemoteBranch>, ErrorCard> {
    use mono_git::parse::branch::{FORMAT, parse_branches};
    let title = "Cannot read the remote branches";
    let fmt = format!("--format={FORMAT}");
    let argv = [
        "--no-optional-locks",
        "for-each-ref",
        &fmt,
        "--sort=refname",
        "refs/remotes",
    ];
    let out = s
        .git
        .run(&s.root, &argv, Duration::from_secs(10))
        .map_err(|e| ErrorCard::git(title, &e))?;
    let list = parse_branches(&out.stdout).map_err(|e| ErrorCard::plain(title, e.to_string()))?;
    Ok(list
        .iter()
        .filter_map(|b| model::remote_branch(b, now))
        .collect())
}

fn session_branches(store: Option<&Store>, repo: Option<&Repo>) -> Vec<String> {
    let (Some(store), Some(repo)) = (store, repo) else {
        return Vec::new();
    };
    let rows = mono_core::store::sessions::open_worktrees(store.conn(), repo.id);
    rows.unwrap_or_default()
        .into_iter()
        .filter_map(|w| w.branch)
        .collect()
}

fn checked_out(s: &Session) -> Option<HashMap<String, PathBuf>> {
    let listed = mono_git::worktree::list(&s.git, &s.root).ok()?;
    Some(
        listed
            .into_iter()
            .filter(|w| w.prunable.is_none())
            .filter_map(|w| Some((w.branch?, w.path)))
            .collect(),
    )
}

pub fn branches(s: &Session, snapshot: &Snapshot) -> Result<BranchDoc, ErrorCard> {
    let policy = read_policy(s);
    let guard = s
        .store
        .as_ref()
        .map(|m| m.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    let store = guard.as_deref();
    let list = read::branches(&s.git, &s.root, Some(&policy.default_branch))
        .map_err(|e| ErrorCard::read("Cannot read the branches", &e))?;
    let worktrees = checked_out(s);
    let delete_allowed =
        worktrees.is_some() && policy.allowed(snapshot).contains(&Op::DeleteBranch);
    let worktrees = worktrees.unwrap_or_default();
    let now = now_unix();
    let (remotes, remote_error) =
        model::remotes_or_error(remote_branches(s, now).map_err(|e| e.detail));
    let held = session_branches(store, s.repo_row.as_ref());
    let binding = |name: &str| -> Binding {
        let (Some(store), Some(repo)) = (store, &s.repo_row) else {
            return if store.is_none() {
                Binding::NoStore
            } else {
                Binding::Orphan
            };
        };
        match workstreams::by_repo_branch(store.conn(), repo.id, name) {
            Ok(Some(w)) => match tasks::get(store.conn(), w.task) {
                Ok(Some(t)) => Binding::Task {
                    task: t.id,
                    identifier: match &t.source {
                        TaskSource::Linear { identifier, .. } => Some(identifier.clone()),
                        TaskSource::Local => None,
                    },
                    title: t.title,
                    stage: format!("{:?}", w.stage).to_lowercase(),
                    mr: w.merge_request,
                },
                _ => Binding::Orphan,
            },
            Ok(None) if held.iter().any(|b| b == name) => Binding::Session,
            Ok(None) => Binding::Orphan,
            Err(_) => Binding::NoStore,
        }
    };
    let cards = list
        .list
        .iter()
        .map(|b| {
            model::card(
                b,
                CardCtx {
                    default: list.default.as_deref(),
                    merged: list.is_merged(&b.name),
                    binding: binding(&b.name),
                    delete_allowed: delete_allowed && !worktrees.contains_key(&b.name),
                    now_unix: now,
                },
            )
        })
        .collect();
    let names = list
        .list
        .iter()
        .map(|b| (b.oid.clone(), b.name.clone()))
        .collect();
    let found = match (store, &s.repo_row) {
        (Some(store), Some(repo)) => {
            let ctx = OrphanCtx {
                repo: repo.id,
                default: &policy.default_branch,
                delete_allowed,
                held: &held,
            };
            let mut found = orphan_data(store, &list, &ctx);
            for row in &mut found.rows {
                if let Some(at) = worktrees.get(&row.branch) {
                    let rel = at
                        .strip_prefix(&s.root)
                        .ok()
                        .filter(|r| !r.as_os_str().is_empty());
                    let shown = rel.unwrap_or(at).display().to_string();
                    row.delete_blocked = Some(format!("it is checked out at {}", at.display()));
                    row.checked_out = Some(shown);
                }
            }
            found
        }
        _ => OrphanData::default(),
    };
    Ok(BranchDoc {
        cards,
        remotes,
        remote_error,
        policy,
        names,
        no_store: store.is_none(),
        read: 0,
        registered: s.repo_row.is_some(),
        orphans: found.rows,
        orphan_error: found.error,
        roots: found.roots,
        roots_more: found.more,
    })
}

pub fn op(
    s: &Session,
    snapshot: &Snapshot,
    policy: &Policy,
    req: OpRequest,
) -> Result<(), ErrorCard> {
    let title = format!("{:?} failed", req.op());
    s.apply_audited(&s.root, snapshot, policy, req)
        .map(|_| ())
        .map_err(|e| ErrorCard::op(&title, &e))
}

pub fn panel_op(s: &Session, snapshot: &Snapshot, policy: &Policy, req: OpRequest) -> OpEnd {
    panel_op_in(s, &s.checkout(), snapshot, policy, req)
}

pub fn panel_op_in(
    s: &Session,
    at: &Checkout,
    snapshot: &Snapshot,
    policy: &Policy,
    req: OpRequest,
) -> OpEnd {
    let title = format!("{:?} failed", req.op());
    let end = model::op_end(
        &title,
        &snapshot.head,
        s.apply_audited(&at.root, snapshot, policy, req),
    );
    refreshed_in(s, &at.handle, &title, end).0
}

fn refreshed_at(s: &Session, title: &str, end: OpEnd) -> (OpEnd, Option<u64>) {
    refreshed_in(s, &s.handle, title, end)
}

fn refreshed_in(s: &Session, handle: &RepoHandle, title: &str, end: OpEnd) -> (OpEnd, Option<u64>) {
    match handle.refresh(&s.git) {
        Ok(Some(generation)) => {
            s.bus.publish(Event::RepoChanged {
                repo: handle.id(),
                generation,
            });
            (end, Some(generation))
        }
        Ok(None) => (end, None),
        Err(e) if matches!(end, OpEnd::Failed(_)) => {
            tracing::warn!("snapshot after {title}: {e}");
            (end, None)
        }
        Err(e) => (
            OpEnd::Failed(ErrorCard::snapshot(
                "The operation ran, but the repository state could not be re-read",
                &e,
            )),
            None,
        ),
    }
}

pub fn hunk(
    s: &Session,
    snapshot: &Snapshot,
    policy: &Policy,
    doc: &DiffDoc,
    file: usize,
    hunk: usize,
) -> Result<(), ErrorCard> {
    let patch = doc
        .files
        .get(file)
        .and_then(|f| f.hunk_patch(hunk))
        .ok_or_else(|| ErrorCard::plain("Nothing to apply", "no such hunk"))?;
    let req = match doc.op_of(file) {
        HunkOp::Stage => OpRequest::StagePatch { patch },
        HunkOp::Unstage => OpRequest::UnstagePatch { patch },
        HunkOp::None => {
            return Err(ErrorCard::plain(
                "Nothing to apply",
                "this diff has no hunk operation",
            ));
        }
    };
    op(s, snapshot, policy, req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_core::domain::RepoId;

    #[test]
    fn a_stores_drift_is_checked_once_per_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mono.db");
        let s = open_store_at(&path).expect("a fresh store");
        assert_eq!(check_drift(&path, &s), None, "checked at its open");
        s.conn().execute_batch("CREATE TABLE stray (x)").unwrap();
        drop(s);
        let other = dir.path().join("other.db");
        std::fs::copy(&path, &other).unwrap();
        let o = Store::open(&other).unwrap();
        let said = check_drift(&other, &o).unwrap();
        assert_eq!(said, ["stray: not in the migrations"]);
        assert_eq!(check_drift(&other, &o), None, "once");
    }

    #[test]
    fn a_pool_sleep_resolves_when_polled_outside_tokio() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let wait = Pool(rt.handle().clone()).sleep(std::time::Duration::from_millis(5));
        let done = std::thread::spawn(move || iced::futures::executor::block_on(wait));
        assert!(
            done.join().is_ok(),
            "the wait resolved without a reactor here"
        );
    }

    fn settings() -> Settings {
        Settings::new(Store::open_in_memory().unwrap())
    }

    #[test]
    fn a_pdf_of_the_work_tree_is_parsed_once_and_drawn_from_the_cache() {
        let dir = crate::testing::temp_repo();
        let root = dir.path().join("repo").canonicalize().unwrap();
        let pdf = include_bytes!("../../../../../tests/fixtures/pdf/shapes.pdf");
        crate::testing::put(root.join("report.pdf"), pdf);
        let s = start(&root, Bus::new(), None, None, Git::locate().unwrap(), None).unwrap();
        let sizes = open_pdf(&s.0, "report.pdf").unwrap();
        assert_eq!(sizes.len(), 2);
        let one = draw_pdf(&s.0, "report.pdf", 0, 0.5).unwrap();
        assert!(one.w > 0 && one.h > 0, "{one:?}");
        let two = draw_pdf(&s.0, "report.pdf", 1, 0.5).unwrap();
        assert_eq!((two.w, two.h), (one.w, one.h));
        assert_eq!(keep_pdfs(&s.0, &std::collections::HashSet::new()), 0);
        let out = draw_pdf(&s.0, "../report.pdf", 0, 0.5)
            .map(|_| ())
            .unwrap_err();
        assert!(out.contains("not inside the work tree"), "{out}");
        let gone = open_pdf(&s.0, "none.pdf").map(|_| ()).unwrap_err();
        assert!(gone.contains("none.pdf"), "{gone}");
    }

    #[test]
    fn git_comes_from_the_settings_binary_or_path_and_a_bad_one_is_a_card() {
        let on_path = Git::locate().unwrap().binary;
        assert_eq!(git_from(None).unwrap().binary, on_path);
        let s = settings();
        assert_eq!(git_from(Some(&s)).unwrap().binary, on_path);
        let mut g = GitSettings::load(&s, &Scope::Global).unwrap();
        g.binary = on_path.display().to_string();
        g.save(&s, &Scope::Global).unwrap();
        assert_eq!(git_from(Some(&s)).unwrap().binary, on_path);
        g.binary = "/nonexistent/git".into();
        g.save(&s, &Scope::Global).unwrap();
        let card = git_from(Some(&s)).unwrap_err();
        assert_eq!(card.title, "Cannot open the repository");
        assert!(card.detail.contains("/nonexistent/git"), "{}", card.detail);
        assert_eq!(card.argv, None);
    }

    #[test]
    fn unreadable_settings_fall_back_or_explain() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("bad.db");
        crate::testing::corrupt_settings(&db);
        let s = open_settings_at(&db).unwrap();
        let card = git_from(Some(&s)).unwrap_err();
        assert!(card.detail.starts_with("git settings:"), "{}", card.detail);
        crate::testing::put(d.path().join("file"), "x");
        assert!(open_settings_at(&d.path().join("file/x.db")).is_none());
    }

    #[test]
    #[cfg_attr(target_os = "macos", ignore = "APFS refuses non-UTF-8 file names")]
    fn a_work_tree_whose_path_is_not_utf8_opens_as_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join(std::ffi::OsStr::from_bytes(b"acme-\xff"));
        std::fs::create_dir(&work).unwrap();
        let git = Git::locate().unwrap();
        git.run(
            &work,
            &["init", "-q", "-b", "main"],
            Duration::from_secs(10),
        )
        .unwrap();
        let s = start(&work, Bus::new(), None, None, git, None).unwrap().0;
        assert_eq!(s.root, work.canonicalize().unwrap());
    }

    #[test]
    fn a_repository_whose_status_cannot_be_read_does_not_open() {
        let dir = crate::testing::temp_repo();
        let repo = dir.path().join("repo");
        crate::testing::put(repo.join(".git/index"), b"not an index");
        let card = start(&repo, Bus::new(), None, None, Git::locate().unwrap(), None)
            .err()
            .unwrap();
        assert_eq!(card.title, "Cannot open the repository");
    }

    #[test]
    fn a_review_is_never_read_or_grown_through_the_main_checkout() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let key = DiffKey::Session(mono_core::domain::SessionId::new());
        assert!(diff(&s, &key).is_err(), "it has its own job");
        let raw = b"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n";
        let files = mono_git::parse::diff::parse_diff(raw).unwrap();
        let files = files.into_iter().map(|f| (f, HunkOp::Stage)).collect();
        let doc = diff::build_review(key, files, diff::LONG_LINE);
        let e = expand(&s, &doc, 0, 0, diff::Side::Top).unwrap_err();
        assert!(e.detail.contains("another work tree"), "{e:?}");
    }

    #[test]
    fn untracked_lines_skip_session_folders_even_when_git_lists_them() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let repo = dir.path().join("repo");
        let before = untracked_lines(&s.git, &repo).unwrap();
        crate::testing::put(repo.join("fresh.txt"), "one\ntwo");
        let nested = repo.join(mono_git::worktree::DIR).join("0a0b0c0d");
        std::fs::create_dir_all(&nested).unwrap();
        crate::testing::put(nested.join("x.txt"), "a\nb\nc\nd\ne\n");
        assert_eq!(untracked_lines(&s.git, &repo), Some(before + 2));
    }

    #[test]
    fn reads_of_a_vanished_or_empty_repository_fail_softly() {
        let dir = crate::testing::temp_repo();
        let s = start(
            &dir.path().join("repo"),
            Bus::new(),
            None,
            None,
            Git::locate().unwrap(),
            None,
        )
        .unwrap()
        .0;
        let snap = s.handle.latest();
        assert!(open_doc(&s, "src").is_err());
        assert_eq!(head_text(&s, "README.md").as_deref(), Some("# acme\n"));
        let _ = ignore_rules(&s, "", &[("target".into(), true)]);
        std::fs::remove_dir_all(dir.path().join("repo")).unwrap();
        assert_eq!(head_text(&s, "README.md"), None, "git cannot run there");
        assert!(
            ignore_rules(&s, "", &[("x".into(), false)]).is_empty(),
            "a failure answers nothing"
        );
        assert_eq!(numstat(&s), None);
        assert!(log(&s, RefScope::Standard).is_err());
        assert!(branches(&s, &snap).is_err());
    }

    fn fake_git(dir: &Path, body: &str) -> Git {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-git");
        crate::testing::put(&path, format!("#!/bin/sh\n{body}\n"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Git::new(path)
    }

    fn open_repo(dir: &tempfile::TempDir) -> Arc<Session> {
        let git = crate::testing::isolated_git(&dir.path().join("home"));
        start(&dir.path().join("repo"), Bus::new(), None, None, git, None)
            .unwrap()
            .0
    }

    fn archived(dir: &tempfile::TempDir) -> Arc<AuditStore> {
        Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap())
    }

    fn engineer_rows(store: &AuditStore) -> Vec<mono_agents::audit::Hit> {
        store.flush().unwrap();
        let q = mono_agents::audit::Filters {
            actor: Some("engineer".into()),
            ..Default::default()
        };
        store.search("", &q).unwrap()
    }

    #[test]
    fn a_refused_op_is_archived_as_denied_and_an_archive_that_failed_costs_nothing() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let store = archived(&dir);
        let snap = s.handle.latest();
        let req = || OpRequest::Fetch;
        let _ = op(&s, &snap, &s.policy, req());
        assert!(engineer_rows(&store).is_empty());
        s.attach_audit(store.clone());
        let r = op(
            &s,
            &snap,
            &s.policy,
            OpRequest::Commit {
                message: "No".into(),
            },
        );
        assert!(r.is_err());
        let rows = engineer_rows(&store);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].outcome.as_str(), rows[0].subject.as_str()),
            ("denied", "[\"git\",\"commit\",\"No\"]")
        );
        assert_eq!(
            rows[0].repo.as_deref(),
            Some(s.handle.id().0.to_string().as_str())
        );
        store.close();
        let again = op(
            &s,
            &snap,
            &s.policy,
            OpRequest::Commit {
                message: "No".into(),
            },
        );
        assert!(
            again.is_err(),
            "still the policy's refusal, not the archive's"
        );
    }

    #[test]
    fn the_log_job_reads_foreign_refs_only_in_the_all_refs_scope() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let g = |argv: &[&str]| s.git.run(&s.root, argv, Duration::from_secs(30)).unwrap();
        g(&["commit", "-q", "-a", "-m", "tool checkpoint"]);
        g(&["update-ref", "refs/tool/checkpoints/u1/after", "HEAD"]);
        g(&["reset", "-q", "--hard", "HEAD~1"]);
        let subjects = |scope| -> Vec<String> {
            let doc = log(&s, scope).unwrap();
            assert_eq!(doc.scope, scope);
            doc.commits.into_iter().map(|c| c.subject).collect()
        };
        assert_eq!(subjects(RefScope::Head), ["base"]);
        assert_eq!(subjects(RefScope::Standard), ["base"]);
        assert_eq!(subjects(RefScope::All), ["tool checkpoint", "base"]);
    }

    #[test]
    fn the_long_line_setting_cuts_the_lines_of_a_diff() {
        use mono_core::settings::Setting;
        let dir = crate::testing::temp_repo();
        let repo = dir.path().join("repo");
        crate::testing::put(repo.join("a.txt"), format!("{}\n", "y".repeat(300)));
        let settings = settings();
        let cap = Setting::DiffLongLineChars.parse("100").unwrap();
        settings
            .write(&Scope::Global, Setting::DiffLongLineChars, &cap)
            .unwrap();
        let git = crate::testing::isolated_git(&dir.path().join("home"));
        let s = start(&repo, Bus::new(), None, Some(settings), git, None)
            .unwrap()
            .0;
        let key = DiffKey::Path {
            section: Section::Unstaged,
            path: "a.txt".into(),
        };
        let d = diff(&s, &key).unwrap();
        let line = d.lines.iter().find(|l| l.text.starts_with('y')).unwrap();
        assert_eq!((line.text.len(), line.cut), (100, 200));
    }

    #[test]
    fn a_commit_card_goes_without_email_and_body_when_its_header_cannot_be_read() {
        let dir = crate::testing::temp_repo();
        let mut s = open_repo(&dir);
        let head = git_line(&s, &["rev-parse", "HEAD"]).unwrap();
        let failing = crate::testing::failing_git(&dir.path().join("home"), "--format=%ae%x00%B");
        Arc::get_mut(&mut s).expect("the one reference").git = failing;
        let shown = diff(&s, &DiffKey::Commit(head)).unwrap();
        assert!(!shown.files.is_empty());
    }

    #[test]
    fn remote_branches_say_when_git_fails_or_prints_nonsense() {
        let dir = crate::testing::temp_repo();
        let mut s = open_repo(&dir);
        assert!(remote_branches(&s, 0).unwrap().is_empty());
        let garbled = fake_git(dir.path(), "printf 'garbage without fields\\n'");
        Arc::get_mut(&mut s).expect("the one reference").git = garbled;
        assert!(remote_branches(&s, 0).is_err());
        std::fs::remove_dir_all(dir.path().join("repo")).unwrap();
        Arc::get_mut(&mut s).expect("the one reference").git =
            crate::testing::isolated_git(&dir.path().join("home"));
        assert!(remote_branches(&s, 0).is_err());
        assert!(search::list_files(&s).is_err());
    }

    #[test]
    fn a_replace_with_a_broken_pattern_is_an_error_and_the_snapshot_still_comes() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let job = model::ReplaceJob {
            files: Arc::new(vec![PathBuf::from("a.txt")]),
            fields: model::Fields {
                text: "(".into(),
                pattern: true,
                ..model::Fields::default()
            },
            replacement: "x".into(),
        };
        let (done, wait_for) = search::replace(&s, &job);
        assert!(done.is_err());
        assert!(wait_for >= 1);
    }

    #[test]
    fn more_lines_of_a_file_are_refused_when_it_has_no_new_side_or_cannot_be_read() {
        use crate::views::repo::model::fixtures::{GAPS, doc};
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let key = |section| DiffKey::Path {
            section,
            path: "ghost.txt".into(),
        };
        let unstaged = doc(key(Section::Unstaged), GAPS, HunkOp::Stage);
        let card = new_side(&s, &unstaged, 0).unwrap_err();
        assert_eq!(card.title, "Cannot read more lines");
        let staged = doc(key(Section::Staged), GAPS, HunkOp::Unstage);
        let card = new_side(&s, &staged, 0).unwrap_err();
        assert!(
            card.detail.contains("unreadable or too large"),
            "{}",
            card.detail
        );
        let card = new_side(&s, &staged, 9).unwrap_err();
        assert!(card.detail.contains("no new side"), "{}", card.detail);
    }

    fn blame_oid(s: &Session) -> String {
        let model::BlameOut::Fresh(_, lines) = blame(s, "src/lib.rs", None) else {
            panic!("src/lib.rs is committed");
        };
        lines[0].oid.clone().unwrap()
    }

    #[test]
    fn blame_reads_once_per_key_and_fails_softly() {
        use model::BlameOut;
        let dir = crate::testing::temp_repo();
        let repo = dir.path().join("repo");
        let git = Git::locate().unwrap();
        let s = start(&repo, Bus::new(), None, None, git, None).unwrap().0;
        let BlameOut::Fresh(key, lines) = blame(&s, "README.md", None) else {
            panic!("README.md is committed");
        };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].summary, "base");
        assert!(lines[0].oid.is_some());
        assert_eq!(
            blame(&s, "README.md", Some(&key)),
            BlameOut::Same(key.clone())
        );
        crate::testing::put(repo.join("README.md"), "# acme\nmore\n");
        let BlameOut::Fresh(edited, lines) = blame(&s, "README.md", Some(&key)) else {
            panic!("the blob changed");
        };
        assert_ne!(edited.blob, key.blob);
        assert_eq!(edited.head, key.head);
        assert_eq!(lines[1].oid, None);
        assert!(
            matches!(blame(&s, "new.txt", None), BlameOut::Failed(_)),
            "untracked"
        );
        assert!(
            matches!(blame(&s, "../x", None), BlameOut::Failed(_)),
            "outside"
        );
        assert!(matches!(blame(&s, "gone.txt", None), BlameOut::Failed(_)));
        assert_eq!(BLAME_LIMIT, 16 * 1024 * 1024, "16 MiB");
        let oid = blame_oid(&s);
        assert_eq!(
            commit_message(&s, &oid).as_deref().map(str::trim),
            Some("base")
        );
        assert_eq!(commit_message(&s, "--help"), None, "never an option");
        let missing = "0123456789012345678901234567890123456789";
        assert_eq!(commit_message(&s, missing), None);
    }

    #[test]
    fn a_commit_detail_and_a_file_scoped_commit_diff_read_the_repository() {
        let dir = crate::testing::temp_repo();
        let git = Git::locate().unwrap();
        let s = start(&dir.path().join("repo"), Bus::new(), None, None, git, None)
            .unwrap()
            .0;
        let oid = blame_oid(&s);
        let d = commit_detail(&s, &oid).unwrap();
        assert_eq!(d.detail.subject, "base");
        assert_eq!(d.detail.files.len(), 3);
        assert_eq!((d.added, d.removed), (5, 0));
        let card = commit_detail(&s, "--help").unwrap_err();
        assert_eq!(card.title, "Cannot read the commit");
        let whole = diff(&s, &DiffKey::Commit(oid.clone())).unwrap();
        assert_eq!(whole.files.len(), 3);
        let key = DiffKey::CommitFile {
            id: oid,
            path: "src/lib.rs".into(),
        };
        let one = diff(&s, &key).unwrap();
        assert_eq!(one.files.len(), 1, "one card");
        assert!(one.card.is_some(), "the commit card stays");
    }

    #[test]
    fn a_file_is_touched_by_its_old_or_new_path() {
        let f = |old: Option<&str>, new: Option<&str>| mono_git::parse::diff::FileDiff {
            old_path: old.map(str::to_owned),
            new_path: new.map(str::to_owned),
            status: mono_git::parse::diff::FileStatus::Modified,
            binary: false,
            header: Vec::new(),
            hunks: Vec::new(),
        };
        assert!(touches(&f(Some("a"), Some("b")), "a"));
        assert!(touches(&f(Some("a"), Some("b")), "b"));
        assert!(touches(&f(Some("gone"), None), "gone"));
        assert!(!touches(&f(Some("a"), Some("b")), "c"));
    }

    #[test]
    fn tab_groups_are_stored_per_project_and_an_older_write_loses() {
        use crate::tabs::{SplitAct, Tabs};
        use mono_core::layout::splits::Axis;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("m.db");
        let (a, b) = (RepoId::new(), RepoId::new());
        let mut t = Tabs::default();
        t.open(Tab::File("src/lib.rs".into()));
        t.open(Tab::Search);
        t.act(SplitAct::Split(Axis::Row));
        let gate = Mutex::new(0);
        write_layout(&db, a, t.layout(), 2, &gate).unwrap();
        assert_eq!(read_layout(&db, a).as_ref(), Some(t.layout()));
        assert_eq!(read_layout(&db, b), None, "another project has its own");
        write_layout(&db, a, Tabs::default().layout(), 1, &gate).unwrap();
        assert_eq!(read_layout(&db, a).as_ref(), Some(t.layout()));
        assert!(
            write_layout(
                &dir.path().join("no/such/dir/x.db"),
                a,
                t.layout(),
                3,
                &gate
            )
            .is_err()
        );
        assert_eq!(read_layout(&dir.path().join("missing/x.db"), a), None);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "boot-time read")]
    fn store_paths_and_opening() {
        let p = store_path_in(None, Some("/x".into()), Some("/h".into())).unwrap();
        assert_eq!(p, Path::new("/x/monochrome/monochrome.db"));
        let p = store_path_in(None, Some("relative".into()), Some("/h".into())).unwrap();
        assert_eq!(p, Path::new("/h/.local/share/monochrome/monochrome.db"));
        assert!(store_path_in(None, None, None).is_none());
        let p = store_path_in(Some("/tmp/own.db".into()), Some("/x".into()), None).unwrap();
        assert_eq!(p, Path::new("/tmp/own.db"), "MONOCHROME_DB wins");
        let p = store_path_in(Some("".into()), Some("/x".into()), None).unwrap();
        assert_eq!(
            p,
            Path::new("/x/monochrome/monochrome.db"),
            "empty is unset"
        );
        assert!(store_path().is_some() || std::env::var_os("HOME").is_none());
        let d = tempfile::tempdir().unwrap();
        assert!(open_store_at(&d.path().join("t.db")).is_some());
        assert!(open_store_at(&d.path().join("missing/dir/t.db")).is_none());
    }

    #[test]
    fn policy_prefers_the_store_row() {
        let row = Repo {
            id: RepoId::new(),
            path: "/r".into(),
            name: "r".into(),
            default_branch: "trunk".into(),
            allow_direct_commits: true,
            meta: mono_core::domain::RepoMeta::default(),
        };
        let p = policy_for(Some(&row), Some("main"), Some("up".into()));
        assert_eq!(
            (p.default_branch.as_str(), p.direct_commits_allowed),
            ("trunk", true)
        );
        assert_eq!(p.remote.as_deref(), Some("up"));
        assert_eq!(policy_for(None, None, None).default_branch, "main");
        assert_eq!(
            policy_for(None, Some("master"), None).default_branch,
            "master"
        );
    }

    #[test]
    fn the_policy_names_the_remote_the_default_branch_follows() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::locate().unwrap();
        let wait = Duration::from_secs(10);
        git.run(dir.path(), &["init", "-q", "-b", "main"], wait)
            .unwrap();
        let root = dir.path();
        assert_eq!(policy_in(&git, root, None, None).remote, None, "no remote");
        git.run(root, &["remote", "add", "up", "/srv/acme/widget"], wait)
            .unwrap();
        assert_eq!(
            policy_in(&git, root, None, None).remote.as_deref(),
            Some("up")
        );
    }

    #[test]
    fn origin_head_names_the_default_branch() {
        assert_eq!(
            parse_origin_head("origin/main\n", "origin"),
            Some("main".into())
        );
        assert_eq!(
            parse_origin_head("origin/release/1.x", "origin"),
            Some("release/1.x".into())
        );
        assert_eq!(parse_origin_head("upstream/main", "origin"), None);
        assert_eq!(parse_origin_head("origin/", "origin"), None);
        assert_eq!(parse_origin_head("up/dev\n", "up"), Some("dev".into()));
        assert_eq!(parse_origin_head("upstream/dev", "up"), None, "whole name");
        assert_eq!(parse_origin_head("", "origin"), None);
    }

    #[test]
    fn pool_runs_jobs_off_the_caller() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let pool = Pool(rt.handle().clone());
        assert_eq!(format!("{pool:?}"), "Pool");
        let job = pool.run(|| 41 + 1);
        let (tx, rx) = std::sync::mpsc::channel();
        rt.spawn(async move { tx.send(job.await).unwrap() });
        let got = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(got, Some(42));
        assert!(now_unix() > 1_700_000_000);
    }

    #[test]
    fn git_settings_that_do_not_parse_are_a_card() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("m.db");
        crate::testing::corrupt_settings(&db);
        let settings = open_settings_at(&db).unwrap();
        let card = git_from(Some(&settings)).unwrap_err();
        assert!(card.detail.starts_with("git settings: "), "{}", card.detail);
    }

    #[test]
    fn a_long_line_cap_that_does_not_parse_falls_back_to_the_default() {
        let store = Store::open_in_memory().unwrap();
        let key = "diff.long_line_chars";
        mono_core::store::settings::set_text(store.conn(), "global", key, "\"wide\"").unwrap();
        let dir = crate::testing::temp_repo();
        let git = crate::testing::isolated_git(&dir.path().join("home"));
        let root = dir.path().join("repo");
        let s = Settings::new(store);
        let session = start(&root, Bus::new(), None, Some(s), git, None)
            .unwrap()
            .0;
        assert_eq!(long_line(&session), diff::LONG_LINE);
    }

    #[test]
    fn the_changes_diff_reads_the_engineers_own_changes() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let doc = diff(&s, &DiffKey::Changes).unwrap();
        let paths: Vec<_> = doc
            .files
            .iter()
            .filter_map(|f| f.new_path.clone())
            .collect();
        assert!(paths.iter().any(|p| p == "a.txt"), "{paths:?}");
    }

    #[test]
    fn more_lines_of_a_path_outside_the_work_tree_are_refused() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let raw = b"diff --git a/../x b/../x\n--- a/../x\n+++ b/../x\n@@ -1 +1 @@\n-a\n+b\n";
        let files = mono_git::parse::diff::parse_diff(raw).unwrap();
        let files = files.into_iter().map(|f| (f, HunkOp::Stage)).collect();
        let doc = diff::build_review(DiffKey::Changes, files, diff::LONG_LINE);
        let card = new_side(&s, &doc, 0).unwrap_err();
        assert_eq!(card.title, "Cannot read more lines");
        assert!(card.detail.contains("not inside the work tree"), "{card:?}");
    }

    #[test]
    fn a_blob_is_read_unless_it_is_missing_or_over_the_cap() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        assert_eq!(blob(&s, "HEAD:README.md"), Some(b"# acme\n".to_vec()));
        assert_eq!(blob(&s, "HEAD:none.txt"), None);
        let big = vec![b'x'; usize::try_from(read::UNTRACKED_CAP).unwrap() + 1];
        crate::testing::put(dir.path().join("repo/big.bin"), &big);
        s.git
            .run(&s.root, &["add", "big.bin"], Duration::from_secs(30))
            .unwrap();
        assert_eq!(blob(&s, ":big.bin"), None, "over the work-tree read's cap");
    }

    #[test]
    fn a_directory_that_is_gone_or_is_a_file_lists_as_nothing_and_a_refusal_is_a_card() {
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        assert!(matches!(list_dir(&s, "no-such-dir"), Ok(None)));
        assert!(matches!(list_dir(&s, "README.md"), Ok(None)));
        let card = list_dir(&s, "../outside").unwrap_err();
        assert_eq!(card.title, "Cannot list the directory");
    }

    #[test]
    fn a_check_ignore_that_fails_answers_no_rules() {
        let dir = crate::testing::temp_repo();
        let mut s = open_repo(&dir);
        let broken = fake_git(dir.path(), "echo refused >&2\nexit 2");
        Arc::get_mut(&mut s).expect("the one reference").git = broken;
        let rules = ignore_rules(&s, "", &[("target".into(), true)]);
        assert!(rules.is_empty(), "{rules:?}");
    }

    #[test]
    fn a_blame_too_large_or_unreadable_fails_with_a_reason() {
        let dir = crate::testing::temp_repo();
        let mut s = open_repo(&dir);
        let real = s.git.binary.display().to_string();
        let flood = fake_git(
            dir.path(),
            &format!(
                "case \"$*\" in\n*blame*) head -c 17000000 /dev/zero;;\n*) exec '{real}' \"$@\";;\nesac"
            ),
        );
        Arc::get_mut(&mut s).expect("the one reference").git = flood;
        let out = blame(&s, "README.md", None);
        assert!(matches!(out, model::BlameOut::Failed(_)), "{out:?}");
        let garbled = fake_git(
            dir.path(),
            &format!(
                "case \"$*\" in\n*blame*) printf 'not porcelain\\n';;\n*) exec '{real}' \"$@\";;\nesac"
            ),
        );
        Arc::get_mut(&mut s).expect("the one reference").git = garbled;
        let out = blame(&s, "README.md", None);
        assert!(matches!(out, model::BlameOut::Failed(_)), "{out:?}");
    }

    #[test]
    fn an_unstage_of_a_hunk_that_is_not_staged_is_refused_and_leaves_the_index() {
        use crate::views::repo::model::fixtures::{GAPS, doc};
        let dir = crate::testing::temp_repo();
        let s = open_repo(&dir);
        let before = s.handle.latest();
        let key = DiffKey::Path {
            section: Section::Staged,
            path: "letters.txt".into(),
        };
        let staged = doc(key, GAPS, HunkOp::Unstage);
        let policy = s.policy.clone();
        let out = hunk(&s, &before, &policy, &staged, 0, 0);
        assert!(out.is_err(), "nothing staged to take back");
        let after = s.handle.latest();
        assert_eq!(after.staged, before.staged, "the index is as it was");
    }
}
