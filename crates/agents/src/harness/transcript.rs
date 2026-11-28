use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use mono_core::domain::{Session, SessionId, WorkstreamId};
use mono_core::redact::{Ctx, Named, Rules, builtin_rules};
use mono_core::store::{Store, sessions};
use time::OffsetDateTime;

const DIR: &str = "sessions";

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("transcript: {0}")]
    Io(#[from] std::io::Error),
    #[error("session row: {0}")]
    Store(#[from] mono_core::store::Error),
}

#[derive(Clone)]
pub struct Recorder {
    id: SessionId,
    path: PathBuf,
    file: Arc<Mutex<File>>,
    lines: Arc<std::sync::atomic::AtomicU64>,
    events: Option<Arc<super::delta::EventLog>>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

type Handle = Arc<Mutex<File>>;

static OPEN: Mutex<Vec<(PathBuf, Weak<Mutex<File>>)>> = Mutex::new(Vec::new());

fn open_recorded(path: &Path) -> std::io::Result<Handle> {
    let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let file = Arc::new(Mutex::new(open_private(path)?));
    open.retain(|(_, w)| w.strong_count() > 0);
    open.push((path.to_owned(), Arc::downgrade(&file)));
    Ok(file)
}

pub fn transcripts(store_dir: &Path) -> std::io::Result<Vec<(Option<i64>, PathBuf)>> {
    let entries = match std::fs::read_dir(store_dir.join(DIR)) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|x| x != "jsonl") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            let at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_secs()).ok());
            files.push((at, path));
        }
    }
    Ok(files)
}

pub fn transcript_path(store_dir: &Path, id: SessionId) -> PathBuf {
    store_dir.join(DIR).join(format!("{}.jsonl", id.0))
}

fn open_private(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

const CONVERSATION: &str = "mono_conversation";

const CHOICE: &str = "mono_choice";
const CONTEXT: &str = "mono_context";

fn choice_word(w: &str) -> bool {
    (1..=64).contains(&w.len())
        && w.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    pub model: Option<String>,
    pub mode: Option<String>,
    pub effort: Option<String>,
}

fn picks_of(line: &str) -> Option<Picks> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v["type"].as_str() != Some(CHOICE) {
        return None;
    }
    let word = |k: &str| v[k].as_str().filter(|w| choice_word(w)).map(str::to_owned);
    Some(Picks {
        model: word("model"),
        mode: word("mode"),
        effort: word("effort"),
    })
}

fn conversation_of(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v["type"].as_str() != Some(CONVERSATION) {
        return None;
    }
    let id = v["id"].as_str()?;
    super::is_conversation_id(id).then(|| id.to_owned())
}

fn clean_line(line: &str) -> String {
    clean_with(Rules::builtin(), line)
}

fn clean_with(rules: &Rules, line: &str) -> String {
    let mut out = rules
        .apply(line.trim_end_matches(['\n', '\r']), &Ctx::archive())
        .text;
    out = out.replace(['\n', '\r'], " ");
    out.push('\n');
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemaskedFiles {
    pub files: usize,
    pub changed: usize,
    pub skipped: usize,
    pub failed: usize,
}

pub fn remask_transcripts(
    store_dir: &Path,
    running: &[SessionId],
    values: &[Named],
) -> std::io::Result<RemaskedFiles> {
    let own = (!values.is_empty())
        .then(|| Rules::compile(&builtin_rules(), values))
        .and_then(|r| {
            r.inspect_err(|e| tracing::error!("re-mask rules with values: {e}"))
                .ok()
        });
    let rules = own.as_ref().unwrap_or_else(|| Rules::builtin());
    let mut out = RemaskedFiles::default();
    let dir = store_dir.join(DIR);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    let skip: Vec<String> = running.iter().map(|id| format!("{}.jsonl", id.0)).collect();
    for entry in entries {
        let Ok(entry) = entry else {
            out.failed += 1;
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let jsonl = Path::new(&name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"));
        if !jsonl || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if skip.contains(&name) {
            out.skipped += 1;
            continue;
        }
        out.files += 1;
        match remask_file(&dir, &name, rules) {
            Ok(true) => out.changed += 1,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!("transcript not re-masked: {name}: {:?}", e.kind());
                out.failed += 1;
            }
        }
    }
    Ok(out)
}

fn remask_file(dir: &Path, name: &str, rules: &Rules) -> std::io::Result<bool> {
    let path = dir.join(name);
    let open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let live: Vec<Handle> = open
        .iter()
        .filter(|(p, _)| *p == path)
        .filter_map(|(_, w)| w.upgrade())
        .collect();
    let mut guards: Vec<_> = live
        .iter()
        .map(|h| h.lock().unwrap_or_else(PoisonError::into_inner))
        .collect();
    let text = std::fs::read_to_string(&path)?;
    let mut clean = String::with_capacity(text.len());
    for line in text.lines() {
        if picks_of(line).is_some() || conversation_of(line).is_some() {
            clean.push_str(line);
            clean.push('\n');
        } else {
            clean.push_str(&clean_with(rules, line));
        }
    }
    if clean == text {
        return Ok(false);
    }
    let tmp = dir.join(format!(".{name}.remask"));
    let written = (|| {
        let mut f = open_private(&tmp)?;
        f.set_len(0)?;
        f.write_all(clean.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &path)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    for g in &mut guards {
        **g = open_private(&path)?;
    }
    Ok(true)
}

impl Recorder {
    pub fn begin(
        store: &Store,
        store_dir: &Path,
        workstream: Option<WorkstreamId>,
        harness: &str,
        model: &str,
        now: OffsetDateTime,
    ) -> Result<Self, RecordError> {
        let id = SessionId::new();
        let path = transcript_path(store_dir, id);
        let file = open_recorded(&path)?;
        let row = Session {
            id,
            workstream,
            harness: harness.to_owned(),
            model: model.to_owned(),
            started_at: now,
            ended_at: None,
            transcript_path: path.clone(),
        };
        if let Err(e) = sessions::insert(store.conn(), &row) {
            let _ = std::fs::remove_file(&path);
            return Err(e.into());
        }
        Ok(Self {
            id,
            path,
            file,
            lines: Arc::default(),
            events: None,
        })
    }

    #[must_use]
    pub fn with_events(mut self, log: Arc<super::delta::EventLog>) -> Self {
        self.events = Some(log);
        self
    }

    pub fn reopen(store: &Store, store_dir: &Path, id: SessionId) -> Result<Self, RecordError> {
        let conn = store.conn();
        let gone = || std::io::Error::new(std::io::ErrorKind::NotFound, "the session row is gone");
        let mut row = sessions::get(conn, id)?.ok_or_else(gone)?;
        let path = transcript_path(store_dir, id);
        if row.transcript_path != path {
            return Err(std::io::Error::other("the transcript lies outside sessions").into());
        }
        let file = open_recorded(&path)?;
        row.ended_at = None;
        sessions::update(conn, &row)?;
        let lines =
            std::fs::read(&path).map_or(0, |b| String::from_utf8_lossy(&b).matches('\n').count());
        Ok(Self {
            id,
            path,
            file,
            lines: Arc::new(u64::try_from(lines).unwrap_or(u64::MAX).into()),
            events: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn redirect(&self, file: File) -> Self {
        Self {
            file: Arc::new(Mutex::new(file)),
            ..self.clone()
        }
    }

    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, line: &str) -> std::io::Result<()> {
        let text = clean_line(line);
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let n = self.next_line();
        if let Some(log) = &self.events {
            log.write(self.id, n, &text, OffsetDateTime::now_utc());
        }
        file.write_all(text.as_bytes())?;
        file.flush()
    }

    fn next_line(&self) -> u64 {
        self.lines
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    pub fn flush_events(&self) {
        if let Some(log) = &self.events {
            log.flush();
        }
    }

    pub fn append_conversation(&self, id: &str) -> std::io::Result<bool> {
        if !super::is_conversation_id(id) {
            return Ok(false);
        }
        let line = format!("{{\"type\":\"{CONVERSATION}\",\"id\":\"{id}\"}}\n");
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        self.next_line();
        file.write_all(line.as_bytes())?;
        file.flush()?;
        Ok(true)
    }

    pub fn append_context(&self, text: &str) -> std::io::Result<()> {
        let line = serde_json::json!({ "type": CONTEXT, "text": text });
        self.append(&line.to_string())
    }

    pub fn append_picks(&self, p: &Picks) -> std::io::Result<()> {
        fn keep(w: Option<&str>) -> Option<&str> {
            w.filter(|w| choice_word(w))
        }
        let line = serde_json::json!({
            "type": CHOICE,
            "model": keep(p.model.as_deref()),
            "mode": keep(p.mode.as_deref()),
            "effort": keep(p.effort.as_deref()),
        });
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        self.next_line();
        writeln!(file, "{line}")?;
        file.flush()
    }

    pub fn finish(
        &self,
        store: &Store,
        model: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<bool, RecordError> {
        let conn = store.conn();
        if let Some(model) = model
            && let Some(mut row) = sessions::get(conn, self.id)?
        {
            model.clone_into(&mut row.model);
            sessions::update(conn, &row)?;
        }
        Ok(sessions::end(conn, self.id, now)?)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Replayed {
    Sent(String),
    Event(super::SessionEvent),
    Picks(Picks),
}

fn sent_text(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v["type"].as_str() != Some("user") || v.get("session_id").is_some() {
        return None;
    }
    let text: Vec<String> = v["message"]["content"]
        .as_array()?
        .iter()
        .filter_map(|b| match b["type"].as_str()? {
            "text" => Some(b["text"].as_str()?.to_owned()),
            "image" => Some(image_mark(b)),
            _ => None,
        })
        .collect();
    (!text.is_empty()).then(|| text.join("\n"))
}

fn image_mark(block: &serde_json::Value) -> String {
    let data = block["source"]["data"].as_str().unwrap_or_default();
    if data.starts_with('[') {
        return data.to_owned();
    }
    let media = block["source"]["media_type"].as_str().unwrap_or("image");
    format!("[{media}]")
}

const MONO_LINE_MAX: usize = 4096;

pub const SKIPPED_HEAD: &str = "The start of this long transcript is not shown";

pub fn replay(store_dir: &Path, path: &Path, cap: u64) -> std::io::Result<Vec<Replayed>> {
    use std::io::{BufRead, Read, Seek, SeekFrom};
    let root = store_dir.join(DIR).canonicalize()?;
    let real = path.canonicalize()?;
    if !real.starts_with(&root) {
        return Err(std::io::Error::other(
            "the transcript lies outside sessions",
        ));
    }
    let mut file = File::open(&real)?;
    let len = file.metadata()?.len();
    if len <= cap {
        return replay_lines(std::io::BufReader::new(file), Vec::new());
    }
    let head = Head::scan(std::io::BufReader::new(&file))?;
    file.seek(SeekFrom::Start(len - cap))?;
    let mut tail = std::io::BufReader::new(file);
    let mut partial = Vec::new();
    tail.read_until(b'\n', &mut partial)?;
    let mut out = vec![Replayed::Event(super::SessionEvent::Warning {
        message: format!("{SKIPPED_HEAD} ({} MB skipped)", (len - cap) >> 20),
    })];
    out.extend(head.picks.map(Replayed::Picks));
    if let Some(conversation) = head.conversation {
        out.push(Replayed::Event(super::SessionEvent::Started {
            model: head.model,
            mode: head.mode,
            session: conversation,
            commands: Vec::new(),
        }));
    }
    replay_lines(tail.take(cap), out)
}

#[derive(Default)]
struct Head {
    conversation: Option<String>,
    picks: Option<Picks>,
    model: String,
    mode: String,
}

impl Head {
    fn scan(reader: impl std::io::BufRead) -> std::io::Result<Self> {
        let mut h = Self::default();
        for line in reader.split(b'\n') {
            let line = line?;
            let has = |p: &str| line.windows(p.len()).any(|w| w == p.as_bytes());
            let short = line.len() < MONO_LINE_MAX;
            let text = || String::from_utf8_lossy(&line).into_owned();
            if line.starts_with(b"{\"type\":\"system\"") && has("\"subtype\":\"init\"") {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line) {
                    v["model"]
                        .as_str()
                        .unwrap_or_default()
                        .clone_into(&mut h.model);
                    v["permissionMode"]
                        .as_str()
                        .unwrap_or_default()
                        .clone_into(&mut h.mode);
                }
            } else if short && has("\"type\":\"mono_conversation\"") {
                h.conversation = conversation_of(&text()).or(h.conversation.take());
            } else if short && has("\"type\":\"mono_choice\"") {
                h.picks = picks_of(&text()).or(h.picks.take());
            }
        }
        Ok(h)
    }
}

fn replay_lines(
    reader: impl std::io::BufRead,
    mut out: Vec<Replayed>,
) -> std::io::Result<Vec<Replayed>> {
    let mut conversation = None;
    let mut turns = super::claude::Turns::default();
    for line in reader.split(b'\n') {
        let line = String::from_utf8_lossy(&line?)
            .trim_end_matches('\r')
            .to_owned();
        if let Some(p) = picks_of(&line) {
            out.push(Replayed::Picks(p));
            continue;
        }
        if let Some(id) = conversation_of(&line) {
            conversation = Some(id);
            continue;
        }
        if context_text(&line).is_some() {
            continue;
        }
        if let Some(text) = sent_text(&line) {
            out.push(Replayed::Sent(text));
        }
        let events = turns.events(&line).unwrap_or_default();
        out.extend(events.into_iter().map(|mut e| {
            if let super::SessionEvent::Started { session, .. } = &mut e {
                *session = conversation.take().unwrap_or_default();
            }
            Replayed::Event(e)
        }));
    }
    Ok(out)
}

fn context_text(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v["type"].as_str() != Some(CONTEXT) {
        return None;
    }
    v["text"].as_str().map(str::to_owned)
}

pub fn launch_context(store_dir: &Path, path: &Path, cap: u64) -> std::io::Result<Option<String>> {
    use std::io::{BufRead, Read};
    let root = store_dir.join(DIR).canonicalize()?;
    let real = path.canonicalize()?;
    if !real.starts_with(&root) {
        return Err(std::io::Error::other(
            "the transcript lies outside sessions",
        ));
    }
    let reader = std::io::BufReader::new(File::open(&real)?.take(cap));
    let mut found = None;
    for line in reader.lines() {
        found = context_text(&line?).or(found);
    }
    Ok(found)
}

pub fn first_sent(
    store_dir: &Path,
    path: &Path,
    cap: u64,
    n: usize,
) -> std::io::Result<Vec<String>> {
    use std::io::{BufRead, Read};
    let root = store_dir.join(DIR).canonicalize()?;
    let real = path.canonicalize()?;
    if !real.starts_with(&root) {
        return Err(std::io::Error::other(
            "the transcript lies outside sessions",
        ));
    }
    let reader = std::io::BufReader::new(File::open(&real)?.take(cap));
    let mut out = Vec::new();
    for line in reader.lines() {
        if out.len() >= n {
            break;
        }
        out.extend(sent_text(&line?));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn remask_rewrites_old_transcripts_once_and_leaves_running_ones() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let old = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let live = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        old.append_conversation("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f")
            .unwrap();
        let leaked = "{\"type\":\"raw\",\"text\":\"- `TOKEN=qmzr&*Kxtwplo4ve;u31%*`\"}\n";
        for p in [old.path(), live.path()] {
            let mut f = OpenOptions::new().append(true).open(p).unwrap();
            f.write_all(leaked.as_bytes()).unwrap();
        }
        let done = remask_transcripts(dir.path(), &[live.id()], &[]).unwrap();
        assert_eq!(
            done,
            RemaskedFiles {
                files: 1,
                changed: 1,
                skipped: 1,
                failed: 0
            }
        );
        old.append("{\"type\":\"raw\",\"text\":\"after the swap\"}")
            .unwrap();
        assert!(
            std::fs::read_to_string(old.path())
                .unwrap()
                .contains("after the swap"),
            "an open recorder keeps writing to the swapped-in file"
        );
        let text = std::fs::read_to_string(old.path()).unwrap();
        assert!(!text.contains("Kxtw"), "{text}");
        assert!(
            text.contains("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f"),
            "{text}"
        );
        assert!(
            std::fs::read_to_string(live.path())
                .unwrap()
                .contains("Kxtw")
        );
        let again = remask_transcripts(dir.path(), &[live.id()], &[]).unwrap();
        assert_eq!(again.changed, 0, "idempotent");
        let none = remask_transcripts(&dir.path().join("nowhere"), &[], &[]).unwrap();
        assert_eq!(none, RemaskedFiles::default());
    }

    #[test]
    fn one_unreadable_transcript_does_not_stop_the_others_from_being_masked() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join(DIR);
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join("a-bad.jsonl"), [0xff, 0xfe, b'\n']).unwrap();
        let leaked = "{\"type\":\"raw\",\"text\":\"- `TOKEN=qmzr&*Kxtwplo4ve;u31%*`\"}\n";
        for n in 0..5 {
            std::fs::write(sessions.join(format!("{n}.jsonl")), leaked).unwrap();
        }
        let done = remask_transcripts(dir.path(), &[], &[]).unwrap();
        assert_eq!((done.files, done.changed, done.failed), (6, 5, 1));
        for n in 0..5 {
            let t = std::fs::read_to_string(sessions.join(format!("{n}.jsonl"))).unwrap();
            assert!(!t.contains("Kxtw"), "{t}");
        }
    }

    #[test]
    fn a_launch_context_is_kept_masked_read_back_and_never_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let none = launch_context(dir.path(), rec.path(), 1 << 20).unwrap();
        assert_eq!(none, None);
        let secret = "ghp_0123456789abcdefghijABCDEFGHIJ012345";
        let text = format!("## Checkout\n- worktree: /srv/acme\n- token {secret}");
        rec.append_context(&text).unwrap();
        rec.append(&super::super::claude::user_message("hello there", &[]))
            .unwrap();
        let back = launch_context(dir.path(), rec.path(), 1 << 20)
            .unwrap()
            .unwrap();
        assert!(
            back.starts_with("## Checkout\n- worktree: /srv/acme"),
            "{back}"
        );
        assert!(!back.contains(secret), "masked: {back}");
        let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
        assert_eq!(got, [Replayed::Sent("hello there".into())], "not a message");
        let sent = first_sent(dir.path(), rec.path(), 1 << 20, 3).unwrap();
        assert_eq!(sent, ["hello there"]);
        let outside = dir.path().join("elsewhere.jsonl");
        std::fs::write(&outside, "{}").unwrap();
        assert!(launch_context(dir.path(), &outside, 1 << 20).is_err());
    }

    #[test]
    fn the_first_sent_texts_are_read_and_nothing_past_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let fixture = include_str!("../../../../tests/fixtures/claude/session.jsonl");
        for line in fixture.lines() {
            rec.append(line).unwrap();
        }
        for text in [
            "## Checkout\n- worktree: x\n\nFix the widget",
            "again",
            "third",
        ] {
            rec.append(&super::super::claude::user_message(text, &[]))
                .unwrap();
        }
        let two = first_sent(dir.path(), rec.path(), 1 << 20, 2).unwrap();
        assert_eq!(
            two,
            ["## Checkout\n- worktree: x\n\nFix the widget", "again"]
        );
        assert!(
            first_sent(dir.path(), rec.path(), 10, 2)
                .unwrap()
                .is_empty()
        );
        let outside = dir.path().join("elsewhere.jsonl");
        std::fs::write(&outside, "{}").unwrap();
        assert!(first_sent(dir.path(), &outside, 1 << 20, 1).is_err());
    }

    #[test]
    fn a_stored_transcript_replays_sent_text_and_events() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        rec.append(&super::super::claude::user_message("hello there", &[]))
            .unwrap();
        let fixture = include_str!("../../../../tests/fixtures/claude/session.jsonl");
        for line in fixture.lines() {
            rec.append(line).unwrap();
        }
        rec.append(r#"{"type":"raw","text":"not json"}"#).unwrap();
        let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
        assert_eq!(got[0], Replayed::Sent("hello there".into()));
        let done = got
            .iter()
            .any(|r| matches!(r, Replayed::Event(e) if e.kind() == super::super::EventKind::Done));
        assert!(done, "{got:?}");
        let cut = replay(dir.path(), rec.path(), 10).unwrap();
        assert!(
            matches!(
                &cut[..],
                [Replayed::Event(super::super::SessionEvent::Warning { .. })]
            ),
            "only the skipped-head warning: a cut first line is no event, {cut:?}"
        );
        let outside = dir.path().join("elsewhere.jsonl");
        std::fs::write(&outside, "{}").unwrap();
        assert!(replay(dir.path(), &outside, 1 << 20).is_err());
        assert!(replay(dir.path(), &dir.path().join("sessions/none"), 9).is_err());
    }

    #[test]
    fn a_sent_image_replays_as_a_mark_and_never_as_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let image = super::super::Attachment {
            media_type: "image/png".into(),
            bytes: vec![1, 2, 3, 4, 5],
        };
        let marked = super::super::claude::marked_message("look", std::slice::from_ref(&image));
        rec.append(&marked).unwrap();
        let stored = std::fs::read_to_string(rec.path()).unwrap();
        assert!(stored.contains(&image.mark()), "{stored}");
        let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
        assert_eq!(got[0], Replayed::Sent(format!("{}\nlook", image.mark())));
        let raw = r#"{"type":"user","message":{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AQIDBAU="}}]}}"#;
        rec.append(raw).unwrap();
        let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
        assert_eq!(got[1], Replayed::Sent("[image/png]".into()), "no data");
    }

    #[test]
    fn the_conversation_id_survives_redaction_and_replay() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let fixture = include_str!("../../../../tests/fixtures/claude/session.jsonl");
        let init = fixture.lines().find(|l| l.contains("\"init\"")).unwrap();
        let id = "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f";
        assert!(init.contains(id), "the fixture carries a UUID");
        assert!(rec.append_conversation(id).unwrap());
        rec.append(init).unwrap();
        assert!(!read(&rec).lines().nth(1).unwrap().contains(id), "masked");
        assert!(
            !rec.append_conversation("sk-abcdef0123456789abcdef")
                .unwrap()
        );
        assert!(!read(&rec).contains("sk-abcdef"));
        let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
        let started = got.iter().find_map(|r| match r {
            Replayed::Event(super::super::SessionEvent::Started { session, .. }) => Some(session),
            _ => None,
        });
        assert_eq!(started.map(String::as_str), Some(id));
    }

    #[test]
    fn a_long_transcript_replays_its_tail_and_keeps_the_conversation_to_resume() {
        use super::super::SessionEvent;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let fixture = include_str!("../../../../tests/fixtures/claude/session.jsonl");
        let init = fixture.lines().find(|l| l.contains("\"init\"")).unwrap();
        let id = "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f";
        assert!(rec.append_conversation(id).unwrap());
        rec.append(init).unwrap();
        rec.append_picks(&Picks {
            model: Some("opus".into()),
            mode: None,
            effort: None,
        })
        .unwrap();
        let filler = "x".repeat(1000);
        for n in 0..300 {
            let line = format!(
                r#"{{"type":"assistant","message":{{"id":"m{n}","content":[{{"type":"text","text":"old {n} {filler}"}}]}}}}"#
            );
            rec.append(&line).unwrap();
        }
        rec.append(r#"{"type":"assistant","message":{"id":"last","content":[{"type":"text","text":"the newest answer"}]}}"#)
            .unwrap();
        let got = replay(dir.path(), rec.path(), 64 * 1024).unwrap();
        assert!(
            matches!(&got[0], Replayed::Event(SessionEvent::Warning { message }) if message.starts_with(SKIPPED_HEAD)),
            "{:?}",
            got.first()
        );
        let texts: Vec<&str> = got
            .iter()
            .filter_map(|r| match r {
                Replayed::Event(SessionEvent::Text { text }) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts.last(), Some(&"the newest answer"));
        assert!(
            !texts.iter().any(|t| t.starts_with("old 0 ")),
            "the head is skipped"
        );
        let started = got.iter().find_map(|r| match r {
            Replayed::Event(SessionEvent::Started { session, .. }) => Some(session.as_str()),
            _ => None,
        });
        assert_eq!(started, Some(id), "resume still knows the conversation");
        assert!(
            got.iter()
                .any(|r| matches!(r, Replayed::Picks(p) if p.model.as_deref() == Some("opus")))
        );
    }

    #[test]
    fn a_sessions_picks_replay_and_only_plain_words_are_stored() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let first = Picks {
            model: Some("opus".into()),
            ..Picks::default()
        };
        rec.append_picks(&first).unwrap();
        let later = Picks {
            model: Some("sonnet[1m]".into()),
            mode: Some("plan".into()),
            effort: Some("sk-abc def".into()),
        };
        rec.append_picks(&later).unwrap();
        assert!(!read(&rec).contains("sk-abc"));
        let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
        let want = Picks {
            effort: None,
            ..later
        };
        assert_eq!(
            got,
            [Replayed::Picks(first), Replayed::Picks(want)],
            "the last one wins in the reader"
        );
    }

    #[test]
    fn conversation_ids_are_uuids_only() {
        use super::super::is_conversation_id as ok;
        assert!(ok("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f"));
        assert!(!ok(
            "****************************************************************"
        ));
        assert!(!ok("sess_0003") && !ok("") && !ok("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5g"));
    }

    const T0: OffsetDateTime = datetime!(2026-03-04 05:06:07 UTC);
    const T1: OffsetDateTime = datetime!(2026-03-04 06:00:00 UTC);

    fn read(rec: &Recorder) -> String {
        std::fs::read_to_string(rec.path()).unwrap()
    }

    #[test]
    fn path_is_under_sessions_by_id() {
        let id = SessionId::new();
        let p = transcript_path(Path::new("/data"), id);
        assert_eq!(
            p,
            Path::new("/data/sessions").join(format!("{}.jsonl", id.0))
        );
    }

    #[test]
    fn begin_writes_row_and_private_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "harness-a", "m", T0).unwrap();
        let row = sessions::get(store.conn(), rec.id()).unwrap().unwrap();
        assert_eq!(row.transcript_path, rec.path());
        assert_eq!(
            (row.harness.as_str(), row.model.as_str()),
            ("harness-a", "m")
        );
        assert_eq!((row.started_at, row.ended_at), (T0, None));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(rec.path()), 0o600);
        assert_eq!(mode(&dir.path().join("sessions")), 0o700);
        assert_eq!(sessions::running(store.conn()).unwrap().len(), 1);
    }

    #[test]
    fn begin_with_missing_workstream_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let err = Recorder::begin(&store, dir.path(), Some(WorkstreamId::new()), "h", "m", T0);
        assert!(matches!(err, Err(RecordError::Store(_))));
        let left = std::fs::read_dir(dir.path().join("sessions"))
            .unwrap()
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn begin_fails_when_the_folder_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("sessions"), "x").unwrap();
        let store = Store::open_in_memory().unwrap();
        let err = Recorder::begin(&store, dir.path(), None, "h", "m", T0);
        assert!(matches!(err, Err(RecordError::Io(_))));
    }

    #[test]
    fn append_redacts_and_keeps_lines_apart() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        rec.append("{\"a\":\"token=abc123def456\"}\n").unwrap();
        rec.append("two\nlines").unwrap();
        let other = rec.clone();
        other.append("clone shares the file").unwrap();
        let text = read(&rec);
        assert!(!text.contains("abc123def456"), "{text}");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert_eq!(lines[1], "two lines");
        assert!(serde_json::from_str::<serde_json::Value>(lines[0]).is_ok());
    }

    #[test]
    fn redaction_keeps_every_fixture_line_valid_json() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        let fixture = include_str!("../../../../tests/fixtures/claude/session.jsonl");
        for line in fixture.lines() {
            rec.append(line).unwrap();
        }
        let text = read(&rec);
        assert_eq!(text.lines().count(), fixture.lines().count());
        for line in text.lines() {
            serde_json::from_str::<serde_json::Value>(line).unwrap();
        }
    }

    #[test]
    fn finish_ends_the_row_and_sets_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "", T0).unwrap();
        assert!(rec.finish(&store, Some("model-x"), T1).unwrap());
        let row = sessions::get(store.conn(), rec.id()).unwrap().unwrap();
        assert_eq!((row.model.as_str(), row.ended_at), ("model-x", Some(T1)));
        assert!(sessions::running(store.conn()).unwrap().is_empty());
    }

    #[test]
    fn finish_without_model_keeps_it_and_reports_a_gone_row() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "kept", T0).unwrap();
        assert!(rec.finish(&store, None, T1).unwrap());
        let row = sessions::get(store.conn(), rec.id()).unwrap().unwrap();
        assert_eq!(row.model, "kept");
        sessions::delete(store.conn(), rec.id()).unwrap();
        assert!(!rec.finish(&store, Some("x"), T1).unwrap());
    }

    #[test]
    fn reopen_appends_to_the_same_transcript_and_runs_the_row_again() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        rec.append("{\"n\":1}").unwrap();
        assert!(rec.finish(&store, None, T1).unwrap());
        let again = Recorder::reopen(&store, dir.path(), rec.id()).unwrap();
        assert_eq!((again.id(), again.path()), (rec.id(), rec.path()));
        again.append("{\"n\":2}").unwrap();
        assert_eq!(read(&rec).lines().count(), 2);
        let row = sessions::get(store.conn(), rec.id()).unwrap().unwrap();
        assert_eq!((row.started_at, row.ended_at), (T0, None));
        assert!(Recorder::reopen(&store, dir.path(), SessionId::new()).is_err());
        let elsewhere = tempfile::tempdir().unwrap();
        let err = Recorder::reopen(&store, elsewhere.path(), rec.id());
        assert!(matches!(err, Err(RecordError::Io(_))), "{err:?}");
    }

    #[test]
    fn debug_shows_only_the_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let rec = Recorder::begin(&store, dir.path(), None, "h", "m", T0).unwrap();
        assert!(format!("{rec:?}").starts_with("Recorder"));
    }
}
