use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use mono_core::domain::{Repo, RepoId, RepoMeta, Session as Row};
use mono_core::memory::{Draft, Kind};
use mono_core::redact::Redacted;
use mono_core::store::repos;
use time::macros::datetime;

use super::*;
use crate::harness::fake::FakeHarness;
use crate::harness::{Harness, SpawnSpec};

const T0: OffsetDateTime = datetime!(2026-11-05 09:00:00 UTC);
const ASK_FIXTURE: &str = include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

struct Fx {
    _dir: tempfile::TempDir,
    store: Store,
    repo: RepoId,
    session: SessionId,
}

fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    git()
        .raw(
            dir.path(),
            &["init", "-q", "-b", "main"],
            Duration::from_secs(20),
        )
        .unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/a.rs"), "x\n").unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: dir.path().to_path_buf(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    let store = Store::open_in_memory().unwrap();
    repos::insert(store.conn(), &repo).unwrap();
    let row = Row {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: T0,
        ended_at: None,
        transcript_path: PathBuf::new(),
    };
    sessions::insert(store.conn(), &row).unwrap();
    let origin = sessions::Origin {
        repo: repo.id,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), row.id, &origin).unwrap();
    Fx {
        _dir: dir,
        store,
        repo: repo.id,
        session: row.id,
    }
}

fn seed(f: &Fx, kind: Kind, source: Source, text: &str) -> RecordId {
    let mut clock = memory::clock(f.store.conn()).unwrap();
    let d = Draft {
        id: clock.tick(),
        parent: None,
        session: None,
        kind,
        source,
        text: text.into(),
        links: vec![],
        evidence: vec![],
    };
    memory::insert(f.store.conn(), f.repo, T0, &[d]).unwrap()[0].clone()
}

fn lesson(kind: &str, text: &str, files: &[&str], replaces: Option<usize>) -> Lesson {
    Lesson {
        kind: kind.into(),
        text: text.into(),
        files: files.iter().map(|p| (*p).to_owned()).collect(),
        replaces,
        audience: None,
    }
}

fn passes(f: &Fx) -> Vec<(String, String)> {
    let mut stmt = f
        .store
        .conn()
        .prepare("SELECT added, removed FROM memory_gc ORDER BY id")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn the_prompt_numbers_what_memory_holds_and_names_the_answer_shape() {
    let f = fx();
    assert!(prompt(&[]).contains("The project's memory is empty."));
    seed(
        &f,
        Kind::Convention,
        Source::Agent,
        "amounts are   integer cents",
    );
    seed(&f, Kind::Decision, Source::Engineer, "sqlite, not postgres");
    let known = known(&f.store, f.session).unwrap();
    let text = prompt(&known);
    assert!(
        text.contains("[1] decision: sqlite, not postgres"),
        "{text}"
    );
    assert!(
        text.contains("[2] convention: amounts are integer cents"),
        "{text}"
    );
    assert!(text.contains("\"learned\"") && text.contains("Call no tool"));
}

#[test]
fn an_answer_is_read_out_of_fences_and_prose() {
    let text = "Here it is:\n```json\n{\"learned\":[{\"kind\":\"note\",\"text\":\"t\"}]}\n```";
    let a = parse(text).unwrap();
    assert_eq!(a.learned, vec![lesson("note", "t", &[], None)]);
    assert!(a.drop.is_empty());
    assert_eq!(parse("{}"), Some(Answer::default()));
    assert_eq!(parse("nothing learned"), None);
}

#[test]
fn lessons_are_stored_with_their_files_and_journaled() {
    let f = fx();
    let answer = Answer {
        learned: vec![
            lesson(
                "convention",
                "run checks with scripts/check.sh quick",
                &["src/a.rs"],
                None,
            ),
            lesson("bogus", "an unknown kind is skipped", &[], None),
        ],
        drop: vec![],
    };
    let rules = Rules::builtin();
    let pass = apply(&git(), &f.store, f.session, rules, (&[], &answer), T0).unwrap();
    assert_eq!((pass.added.len(), pass.removed, pass.skipped), (1, 0, 1));
    let r = memory::get(f.store.conn(), &pass.added[0])
        .unwrap()
        .unwrap();
    assert_eq!(r.source, Source::Reducer);
    assert_eq!(r.kind, Kind::Convention);
    assert_eq!(r.session, Some(f.session));
    assert_eq!(r.links[0].path, "src/a.rs");
    assert_eq!(
        r.links[0].blob.as_deref(),
        Some("587be6b4c3f93f93c489c0111bba5596147a26cb")
    );
    let log = passes(&f);
    assert_eq!(log.len(), 1);
    assert!(log[0].0.contains(&pass.added[0].to_string()));
    assert_eq!(log[0].1, "[]");
}

#[test]
fn a_replacement_keeps_the_pin_and_a_drop_spares_pinned_and_engineer_records() {
    let f = fx();
    let old = seed(&f, Kind::Decision, Source::Agent, "ship on fridays");
    memory::set_pinned(f.store.conn(), &old, true).unwrap();
    let stale = seed(&f, Kind::Note, Source::Agent, "the cache is cold");
    let mine = seed(&f, Kind::Note, Source::Engineer, "ask before deploys");
    let known = known(&f.store, f.session).unwrap();
    let at = |id: &RecordId| known.iter().position(|r| &r.id == id).unwrap() + 1;
    let answer = Answer {
        learned: vec![lesson("decision", "ship on mondays", &[], Some(at(&old)))],
        drop: vec![at(&stale), at(&mine), 99],
    };
    let pass = apply(
        &git(),
        &f.store,
        f.session,
        Rules::builtin(),
        (&known, &answer),
        T0,
    )
    .unwrap();
    assert_eq!((pass.added.len(), pass.removed), (1, 2));
    let left = memory::list(f.store.conn(), f.repo).unwrap();
    let texts: Vec<&str> = left.iter().map(|r| r.text.as_str()).collect();
    assert!(texts.contains(&"ship on mondays") && texts.contains(&"ask before deploys"));
    assert!(!texts.contains(&"ship on fridays") && !texts.contains(&"the cache is cold"));
    let new = left.iter().find(|r| r.text == "ship on mondays").unwrap();
    assert!(new.pinned, "the pin carries over");
    assert_eq!(new.parent.as_ref(), Some(&old));
    let log = passes(&f);
    assert!(log[0].1.contains("ship on fridays") && log[0].1.contains("the cache is cold"));
}

#[test]
fn a_lesson_never_replaces_a_record_the_engineer_wrote_and_is_stored_beside_it() {
    let f = fx();
    let mine = seed(&f, Kind::Decision, Source::Engineer, "ship on fridays");
    let known = known(&f.store, f.session).unwrap();
    let at = known.iter().position(|r| r.id == mine).unwrap() + 1;
    let answer = Answer {
        learned: vec![lesson("decision", "ship on mondays", &[], Some(at))],
        drop: vec![],
    };
    let pass = apply(
        &git(),
        &f.store,
        f.session,
        Rules::builtin(),
        (&known, &answer),
        T0,
    )
    .unwrap();
    assert_eq!((pass.added.len(), pass.removed), (1, 0));
    let left = memory::list(f.store.conn(), f.repo).unwrap();
    let old = left.iter().find(|r| r.id == mine).unwrap();
    assert_eq!(old.text, "ship on fridays");
    let new = left.iter().find(|r| r.text == "ship on mondays").unwrap();
    assert_eq!(new.parent, None);
}

#[test]
fn nothing_learned_writes_no_journal_entry() {
    let f = fx();
    let pass = apply(
        &git(),
        &f.store,
        f.session,
        Rules::builtin(),
        (&[], &Answer::default()),
        T0,
    )
    .unwrap();
    assert_eq!(pass, Pass::default());
    assert!(passes(&f).is_empty());
}

#[test]
fn the_fork_is_asked_once_its_tool_asks_are_denied_and_its_answer_returned() {
    let h = FakeHarness::replay(ASK_FIXTURE.lines().map(str::to_owned).collect());
    let dir = tempfile::tempdir().unwrap();
    let mut s = h
        .spawn(SpawnSpec {
            cwd: dir.path(),
            project: dir.path(),
            model: None,
            resume: Some("sess_0001".into()),
            fork: true,
            throwaway: true,
            mode: None,
            effort: None,
            profile: None,
            mcp_config: PathBuf::new(),
            path_env: std::ffi::OsStr::new(""),
            recorder: None,
            branch: None,
            allow: vec![],
            system: None,
            plugins: Vec::new(),
        })
        .unwrap();
    let got = run(&mut s, "what did we learn", Duration::from_secs(5)).unwrap();
    assert!(got.starts_with("done"), "{got}");
    assert_eq!(h.sent.lock().unwrap().len(), 1);
    let answers = h.answers.lock().unwrap().clone();
    assert!(
        matches!(answers.as_slice(), [(_, Permission::Deny { .. })]),
        "{answers:?}"
    );
}

#[test]
fn a_pass_keeps_the_ids_of_what_it_removed() {
    let f = fx();
    let old = seed(&f, Kind::Decision, Source::Agent, "ship on fridays");
    let known = known(&f.store, f.session).unwrap();
    let at = known.iter().position(|r| r.id == old).unwrap() + 1;
    let answer = Answer {
        learned: vec![lesson("decision", "ship on mondays", &[], Some(at))],
        drop: vec![],
    };
    apply(
        &git(),
        &f.store,
        f.session,
        Rules::builtin(),
        (&known, &answer),
        T0,
    )
    .unwrap();
    let pass = memory::passes(f.store.conn(), f.repo, 10)
        .unwrap()
        .remove(0);
    let gone = pass.gone();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].id, old.to_string());
    let new = memory::get(f.store.conn(), &pass.added[0])
        .unwrap()
        .unwrap();
    assert_eq!(
        new.parent,
        Some(old),
        "the replacement names what it replaced"
    );
}

#[test]
fn undoing_a_pass_drops_what_it_added_and_brings_back_what_it_removed() {
    let f = fx();
    let old = seed(&f, Kind::Decision, Source::Agent, "ship on fridays");
    memory::set_pinned(f.store.conn(), &old, true).unwrap();
    let keep = seed(&f, Kind::Note, Source::Agent, "untouched");
    let known = known(&f.store, f.session).unwrap();
    let at = |id: &RecordId| known.iter().position(|r| &r.id == id).unwrap() + 1;
    let answer = Answer {
        learned: vec![
            lesson("decision", "ship on mondays", &[], Some(at(&old))),
            lesson("convention", "tabs, not spaces", &["src/a.rs"], None),
        ],
        drop: vec![],
    };
    apply(
        &git(),
        &f.store,
        f.session,
        Rules::builtin(),
        (&known, &answer),
        T0,
    )
    .unwrap();
    let pass = memory::passes(f.store.conn(), f.repo, 10)
        .unwrap()
        .remove(0);
    assert_eq!(pass.session, Some(f.session));
    assert_eq!(pass.gone().len(), 1);
    assert!(undo(&f.store, f.repo, &pass, T0).unwrap());
    let left = memory::list(f.store.conn(), f.repo).unwrap();
    let mut texts: Vec<&str> = left.iter().map(|r| r.text.as_str()).collect();
    texts.sort_unstable();
    assert_eq!(texts, ["ship on fridays", "untouched"]);
    assert!(
        left.iter()
            .find(|r| r.text == "ship on fridays")
            .unwrap()
            .pinned
    );
    assert!(left.iter().any(|r| r.id == keep));
    assert!(
        memory::passes(f.store.conn(), f.repo, 10)
            .unwrap()
            .is_empty()
    );
    assert!(!undo(&f.store, f.repo, &pass, T0).unwrap(), "once");
}

#[test]
fn a_real_haiku_answer_parses_into_one_convention_with_no_drops() {
    let text = include_str!("../../../../../tests/fixtures/memory/gc-pass-haiku.txt");
    let a = parse(text).expect("the real answer parses");
    assert_eq!(a.learned.len(), 1);
    let l = &a.learned[0];
    assert_eq!(l.kind, "convention");
    assert!(
        l.text.contains("ripgrep") && l.text.contains("grep"),
        "{}",
        l.text
    );
    assert!(l.files.is_empty() && l.replaces.is_none());
    assert!(a.drop.is_empty());
}

#[test]
fn a_pass_after_the_session_ended_keeps_the_home_folder_as_a_tilde() {
    let record = include_str!("../../../../../tests/fixtures/redact/home-path-record.txt");
    let f = fx();
    let gate =
        crate::policy::Gatekeeper::new(None).with_home(mono_core::redact::Home::new("/Users/acme"));
    gate.set_rules("s-1", mono_core::redact::builtin_rules(), vec![], vec![])
        .unwrap();
    gate.unregister("s-1");
    let said = format!(
        "{{\"learned\":[{{\"kind\":\"gotcha\",\"text\":{},\"files\":[]}}],\"drop\":[]}}",
        serde_json::to_string(record.trim()).unwrap()
    );
    let answer = parse(&said).unwrap();
    let rules = gate.rules_for(Some("s-1"));
    let pass = apply(&git(), &f.store, f.session, &rules, (&[], &answer), T0).unwrap();
    let r = memory::get(f.store.conn(), &pass.added[0])
        .unwrap()
        .unwrap();
    assert!(!r.text.contains("/Users/acme"), "{}", r.text);
    assert!(
        r.text.contains("under ~/.claude-work/projects/"),
        "{}",
        r.text
    );
}

const MEMORY_FIX: &str = include_str!("../../../../../tests/fixtures/claude/memory-fix.jsonl");
const TWO_TURNS: &str = include_str!("../../../../../tests/fixtures/claude/two-turns.jsonl");
const HAIKU: &str = include_str!("../../../../../tests/fixtures/memory/gc-pass-haiku.txt");

struct Mine<'a>(&'a Store);

impl StoreAccess for Mine<'_> {
    fn with(&self, f: &mut dyn FnMut(&Store)) -> bool {
        f(self.0);
        true
    }
}

struct Shared(std::sync::Arc<std::sync::Mutex<Store>>);

impl StoreAccess for Shared {
    fn with(&self, f: &mut dyn FnMut(&Store)) -> bool {
        f(&self.0.lock().unwrap());
        true
    }
}

fn haiku_fork() -> FakeHarness {
    let end = TWO_TURNS.lines().last().unwrap();
    let mut v: serde_json::Value = serde_json::from_str(end).unwrap();
    v["result"] = serde_json::Value::String(HAIKU.to_owned());
    FakeHarness::replay(vec![v.to_string()])
}

fn spec<'a>(
    h: &'a FakeHarness,
    g: &'a Git,
    dir: &'a std::path::Path,
    s: SessionId,
) -> PassSpec<'a> {
    PassSpec {
        harness: h,
        git: g,
        cwd: dir,
        project: dir,
        session: s,
        conversation: "id_0003".into(),
        model: None,
        profile: None,
        mcp_config: PathBuf::new(),
        path_env: std::ffi::OsStr::new(""),
        rules: Rules::builtin(),
    }
}

fn log_turn(log: &crate::harness::delta::EventLog, s: SessionId, message: &str, out: &str) {
    static LINE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = || LINE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let at = OffsetDateTime::now_utc();
    let said = crate::harness::claude::marked_message(message, &[]);
    log.write(s, next(), &Redacted::archive(&said), at);
    for line in out.lines() {
        log.write(s, next(), &Redacted::archive(line), at);
    }
    log.flush();
}

#[test]
fn a_pass_learns_from_events_after_its_mark_and_a_repeat_changes_nothing() {
    let f = fx();
    let Fx {
        _dir: dir,
        store,
        repo,
        session,
    } = f;
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    let log = crate::harness::delta::EventLog::new(
        std::sync::Arc::new(Shared(store.clone())),
        mono_core::redact::Home::default(),
    );
    log_turn(&log, session, "we always use ripgrep here", MEMORY_FIX);
    let (h, g) = (haiku_fork(), git());
    let access = Shared(store.clone());
    let first = pass(&spec(&h, &g, dir.path(), session), &access).unwrap();
    assert_eq!(first.added.len(), 1);
    assert_eq!(h.spawned.lock().unwrap().len(), 1);
    let conn_store = store.lock().unwrap();
    let conn = conn_store.conn();
    let events = mono_core::store::events::after(conn, session, None).unwrap();
    let said = events
        .iter()
        .find(|e| e.kind == mono_core::store::events::lines::MESSAGE)
        .unwrap();
    assert_eq!(memory::evidenced_by(conn, &said.id).unwrap(), first.added);
    let ev = memory::evidence(conn, &first.added[0]).unwrap();
    assert_eq!(ev[0].event, format!("{}#memory.gc", session.0));
    assert_eq!(ev[1].event, said.id.to_string());
    let last = events.last().map(|e| e.id.clone());
    assert_eq!(mono_core::store::events::upto(conn, session).unwrap(), last);
    let before = memory::list(conn, repo).unwrap();
    drop(conn_store);
    let again = pass(&spec(&h, &g, dir.path(), session), &access).unwrap();
    assert_eq!(again, Pass::default());
    assert_eq!(
        h.spawned.lock().unwrap().len(),
        1,
        "the fork is not asked again"
    );
    let conn_store = store.lock().unwrap();
    assert_eq!(memory::list(conn_store.conn(), repo).unwrap(), before);
    assert_eq!(
        memory::passes(conn_store.conn(), repo, 10).unwrap().len(),
        1
    );
    drop(conn_store);
    log_turn(&log, session, "and keep it", MEMORY_FIX);
    pass(&spec(&h, &g, dir.path(), session), &access).unwrap();
    assert_eq!(h.spawned.lock().unwrap().len(), 2, "new events, a new pass");
    let conn_store = store.lock().unwrap();
    let conn = conn_store.conn();
    let mark = mono_core::store::events::upto(conn, session).unwrap();
    assert_eq!(
        mark,
        mono_core::store::events::latest(conn, session).unwrap()
    );
}

#[test]
fn a_pass_that_learns_nothing_still_moves_its_mark() {
    let Fx {
        _dir: _keep,
        store,
        session,
        ..
    } = fx();
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    let log = crate::harness::delta::EventLog::new(
        std::sync::Arc::new(Shared(store.clone())),
        mono_core::redact::Home::default(),
    );
    log_turn(&log, session, "hi", MEMORY_FIX);
    let answer = parse("{\"learned\":[],\"drop\":[]}").unwrap();
    let store = store.lock().unwrap();
    let pass = apply(
        &git(),
        &store,
        session,
        Rules::builtin(),
        (&[], &answer),
        T0,
    )
    .unwrap();
    assert_eq!(pass, Pass::default());
    let journal: i64 = store
        .conn()
        .query_row("SELECT count(*) FROM memory_gc", [], |r| r.get(0))
        .unwrap();
    assert_eq!(journal, 0, "no journal entry");
    let latest = mono_core::store::events::latest(store.conn(), session).unwrap();
    assert!(latest.is_some());
    assert_eq!(
        mono_core::store::events::upto(store.conn(), session).unwrap(),
        latest
    );
}

#[test]
fn a_session_without_logged_events_is_passed_as_before() {
    let f = fx();
    let (h, g) = (haiku_fork(), git());
    let dir = tempfile::tempdir().unwrap();
    for n in 1..=2 {
        pass(&spec(&h, &g, dir.path(), f.session), &Mine(&f.store)).unwrap();
        assert_eq!(h.spawned.lock().unwrap().len(), n);
    }
}

#[test]
fn a_lesson_replacing_a_personal_record_stays_personal_and_a_new_one_goes_to_the_team() {
    let f = fx();
    let own = seed(&f, Kind::Convention, Source::Agent, "my editor is helix");
    memory::set_audience(f.store.conn(), &own, Audience::Personal).unwrap();
    let known = known(&f.store, f.session).unwrap();
    let at = known.iter().position(|r| r.id == own).unwrap() + 1;
    let mut said = lesson("convention", "a release tag is signed", &[], None);
    said.audience = Some("personal".into());
    let answer = Answer {
        learned: vec![
            lesson("convention", "my editor is helix 25", &[], Some(at)),
            lesson("decision", "ship on mondays", &[], None),
            said,
        ],
        drop: vec![],
    };
    let pass = apply(
        &git(),
        &f.store,
        f.session,
        Rules::builtin(),
        (&known, &answer),
        T0,
    )
    .unwrap();
    let got: Vec<Option<Audience>> = pass
        .added
        .iter()
        .map(|id| memory::audience(f.store.conn(), id).unwrap())
        .collect();
    assert_eq!(
        got,
        [
            Some(Audience::Personal),
            Some(Audience::Team),
            Some(Audience::Personal)
        ]
    );
}
