use std::fs;
use std::time::Duration;

use mono_core::domain::{RepoId, RepoMeta, Session};
use mono_core::redact::Redacted;
use time::macros::datetime;

use super::*;

const T0: OffsetDateTime = datetime!(2026-11-01 09:00:00 UTC);
const X_BLOB: &str = "587be6b4c3f93f93c489c0111bba5596147a26cb";

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

struct Fx {
    dir: tempfile::TempDir,
    store: Store,
    repo: Repo,
    session: SessionId,
}

fn session_row(store: &Store) -> SessionId {
    let s = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: T0,
        ended_at: None,
        transcript_path: PathBuf::new(),
    };
    sessions::insert(store.conn(), &s).unwrap();
    s.id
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
    let session = session_row(&store);
    let origin = sessions::Origin {
        repo: repo.id,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), session, &origin).unwrap();
    Fx {
        dir,
        store,
        repo,
        session,
    }
}

fn note(kind: &str, text: &str, paths: &[&str]) -> Note {
    Note {
        kind: kind.into(),
        text: text.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        audience: None,
    }
}

#[test]
fn a_note_is_stored_as_the_agents_with_its_paths_blobs() {
    let f = fx();
    let abs = f.dir.path().join("src/a.rs").to_string_lossy().into_owned();
    let n = note(
        "gotcha",
        "  run gen first  ",
        &[&abs, "src/a.rs", "src/new.rs"],
    );
    let shown = write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    assert_eq!(shown.text, "run gen first");
    assert_eq!(shown.paths, ["src/a.rs", "src/new.rs"], "one path once");
    assert_eq!((shown.kind, shown.source), (Kind::Gotcha, Source::Agent));
    let id = mono_core::memory::RecordId::parse(&shown.id).unwrap();
    let rec = memory::get(f.store.conn(), &id).unwrap().unwrap();
    assert_eq!(rec.links[0].blob.as_deref(), Some(X_BLOB));
    assert_eq!(rec.links[1].blob, None, "not on disk yet");
    assert_eq!(rec.session, Some(f.session));
    let ev = memory::evidence(f.store.conn(), &id).unwrap();
    assert_eq!(ev[0].event, format!("{}#note.write", f.session.0));
}

#[test]
fn a_note_goes_to_the_team_unless_the_agent_calls_it_personal() {
    let f = fx();
    let said = |audience| {
        let mut n = note("convention", "tag releases from main", &[]);
        n.audience = audience;
        let shown =
            write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
        let id = mono_core::memory::RecordId::parse(&shown.id).unwrap();
        memory::audience(f.store.conn(), &id).unwrap()
    };
    assert_eq!(said(None), Some(Audience::Team));
    assert_eq!(said(Some(Audience::Personal)), Some(Audience::Personal));
}

#[test]
fn a_note_text_is_masked_before_it_is_kept() {
    let f = fx();
    let n = note("note", "key AKIAABCDEFGHIJKLMNOP leaked once", &[]);
    let shown = write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    assert!(!shown.text.contains("AKIA"), "{}", shown.text);
    assert!(shown.text.starts_with("key ***"));
}

#[test]
fn an_agent_note_is_filed_on_the_notes_page_with_its_session() {
    let f = fx();
    let n = note("decision", "## Use the proxy\nTOKEN=abc123 stays out", &[]);
    write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    let filed = notes::list(f.store.conn(), f.repo.id, &notes::Filter::default()).unwrap();
    assert_eq!(filed.len(), 1);
    let got = &filed[0];
    assert_eq!(got.title, "Use the proxy");
    assert_eq!(
        (got.kind.as_str(), got.source),
        ("decision", notes::Source::Agent)
    );
    assert_eq!(got.session, Some(f.session));
    assert_eq!(got.event, Some(format!("{}#note.write", f.session.0)));
    assert!(!got.body.contains("abc123"), "{}", got.body);
}

#[test]
fn bad_notes_are_refused_without_quoting_them() {
    let f = fx();
    let long = "x".repeat(TEXT_MAX + 1);
    let many: Vec<String> = (0..=PATHS_MAX).map(|i| format!("f{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let cases = [
        (
            note("idea", "t", &[]),
            "kind is decision, gotcha, convention or note",
        ),
        (
            note("note", "   ", &[]),
            "text must hold 1 to 2000 characters",
        ),
        (
            note("note", &long, &[]),
            "text must hold 1 to 2000 characters",
        ),
        (
            note("note", "t", &["/etc/hosts"]),
            "a path lies outside the project",
        ),
        (
            note("note", "t", &["../up"]),
            "a path lies outside the project",
        ),
        (note("note", "t", &many), "at most 20 paths"),
    ];
    for (n, want) in cases {
        let err =
            write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap_err();
        assert!(matches!(err, ToolError::Invalid(_)), "{want}");
        assert_eq!(err.to_string(), want);
    }
    assert!(memory::list(f.store.conn(), f.repo.id).unwrap().is_empty());
}

#[test]
fn memory_tools_need_a_session_with_a_project() {
    let f = fx();
    let n = note("note", "t", &[]);
    let none = write_note(&git(), &f.store, None, Rules::builtin(), &n, T0).unwrap_err();
    assert_eq!(none.to_string(), "memory tools need a session");
    let lone = session_row(&f.store);
    let homeless = write_note(&git(), &f.store, Some(lone), Rules::builtin(), &n, T0).unwrap_err();
    assert!(matches!(homeless, ToolError::Refused(_)));
    assert_eq!(homeless.to_string(), "the session has no project");
    let s = Search::default();
    assert!(matches!(
        search(&f.store, None, &s),
        Err(ToolError::Refused(_))
    ));
}

#[test]
fn a_search_recalls_by_text_and_path_and_counts_a_use() {
    let f = fx();
    let g = git();
    let w = |n: Note| write_note(&g, &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    let a = w(note("gotcha", "regenerate bindings", &["src/a.rs"]));
    w(note("decision", "one store per project", &[]));
    let s = |query: &str, paths: &[&str], limit| Search {
        query: query.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        limit,
    };
    let hits = search(&f.store, Some(f.session), &s("binding", &[], None)).unwrap();
    assert_eq!(hits, std::slice::from_ref(&a));
    let by_path = search(&f.store, Some(f.session), &s("", &["src/a.rs"], Some(3))).unwrap();
    assert_eq!(by_path.len(), 1);
    let all = search(&f.store, Some(f.session), &s("", &[], Some(1))).unwrap();
    assert_eq!(all.len(), 1, "the limit holds");
    let id = mono_core::memory::RecordId::parse(&a.id).unwrap();
    assert_eq!(memory::get(f.store.conn(), &id).unwrap().unwrap().uses, 2);
    for bad in [Some(0), Some(21)] {
        let err = search(&f.store, Some(f.session), &s("x", &[], bad)).unwrap_err();
        assert_eq!(err.to_string(), "limit is 1 to 20");
    }
}

#[test]
fn a_worktree_session_writes_paths_under_its_own_root() {
    let f = fx();
    let wt = f.dir.path().join(".monochrome-worktrees/0a0b0c0d");
    fs::create_dir_all(wt.join("src")).unwrap();
    fs::write(wt.join("src/b.rs"), "x\n").unwrap();
    sessions::set_worktree(f.store.conn(), f.session, &wt, None).unwrap();
    let abs = wt.join("src/b.rs").to_string_lossy().into_owned();
    let n = note("note", "worktree file", &[&abs]);
    let shown = write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    assert_eq!(shown.paths, ["src/b.rs"]);
    let id = mono_core::memory::RecordId::parse(&shown.id).unwrap();
    let rec = memory::get(f.store.conn(), &id).unwrap().unwrap();
    assert_eq!(rec.links[0].blob.as_deref(), Some(X_BLOB), "hashed there");
}

#[test]
fn a_failed_store_is_a_failure_not_a_refusal() {
    let e: ToolError = mono_core::store::Error::Cycle.into();
    assert!(matches!(e, ToolError::Failed(Error::Store(_))));
}

#[test]
fn a_shared_store_is_free_while_git_hashes_the_note() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{Arc, Mutex};
    let Fx {
        dir,
        store,
        session,
        ..
    } = fx();
    let bin = dir.path().join("slow-git");
    let script = "#!/bin/sh\n/usr/bin/touch \"$MEM_MARK\"\n/usr/bin/sleep 2\n\
                  while read -r l; do echo 0123456789abcdef0123456789abcdef01234567; done\n";
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let mark = dir.path().join("hashing");
    let slow = Git::new(bin).with_env("MEM_MARK", mark.as_os_str());
    let store = Arc::new(Mutex::new(store));
    let shared = Arc::clone(&store);
    let abs = dir.path().join("src/a.rs").to_string_lossy().into_owned();
    let n = note("gotcha", "slow hash", &[&abs]);
    let writer = std::thread::spawn(move || {
        write_note_shared(&slow, &shared, Some(session), Rules::builtin(), &n, T0)
    });
    let start = std::time::Instant::now();
    while !mark.exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "git never ran");
        std::thread::yield_now();
    }
    assert!(store.try_lock().is_ok(), "the store is free while git runs");
    let shown = writer.join().unwrap().unwrap();
    assert_eq!(shown.paths, ["src/a.rs"]);
    let id = mono_core::memory::RecordId::parse(&shown.id).unwrap();
    let rec = memory::get(store.lock().unwrap().conn(), &id)
        .unwrap()
        .unwrap();
    let fake = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(rec.links[0].blob.as_deref(), Some(fake));
}

#[test]
fn a_task_note_is_a_note_linked_to_the_task() {
    use mono_core::domain::{Stage, Task, TaskId, TaskSource, Workstream, WorkstreamId};
    let f = fx();
    let c = f.store.conn();
    let task = Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "t".into(),
        purpose: "p".into(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    mono_core::store::tasks::insert(c, &task).unwrap();
    let mine = task_note(&f.store, Some(f.session), task.id, " found the cause ", T0).unwrap();
    assert_eq!((mine.kind, mine.source), (Kind::Note, Source::Agent));
    assert_eq!(mine.text, "found the cause");
    let homeless = task_note(&f.store, None, task.id, "t", T0).unwrap_err();
    assert_eq!(homeless.to_string(), "the task has no project");
    let ws = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: f.repo.id,
        branch: "eng-1".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    mono_core::store::workstreams::insert(c, &ws).unwrap();
    task_note(&f.store, None, task.id, "by the task alone", T0).unwrap();
    let linked = memory::for_task(c, task.id).unwrap();
    let texts: Vec<&str> = linked.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["found the cause", "by the task alone"]);
    let other = Repo {
        id: mono_core::domain::RepoId::new(),
        path: f.dir.path().join("other"),
        name: "other".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(c, &other).unwrap();
    let elsewhere = Task {
        id: TaskId::new(),
        ..task.clone()
    };
    mono_core::store::tasks::insert(c, &elsewhere).unwrap();
    let ws2 = Workstream {
        id: WorkstreamId::new(),
        task: elsewhere.id,
        repo: other.id,
        ..ws
    };
    mono_core::store::workstreams::insert(c, &ws2).unwrap();
    let crossed = task_note(&f.store, Some(f.session), elsewhere.id, "t", T0).unwrap_err();
    assert_eq!(crossed.to_string(), "the task belongs to another project");
    let unknown = task_note(&f.store, None, TaskId::new(), "t", T0).unwrap_err();
    assert_eq!(unknown.to_string(), "no such task");
    let empty = task_note(&f.store, None, task.id, "  ", T0).unwrap_err();
    assert!(matches!(empty, ToolError::Invalid(_)));
}

#[test]
fn a_note_is_masked_by_the_sessions_own_rules() {
    let f = fx();
    let values = [(
        "acme".to_owned(),
        zeroize::Zeroizing::new("hunter2-acme".to_owned()),
    )];
    let own = Rules::compile(&mono_core::redact::builtin_rules(), &values).unwrap();
    let n = note("note", "the pass is hunter2-acme", &[]);
    let shown = write_note(&git(), &f.store, Some(f.session), &own, &n, T0).unwrap();
    assert!(!shown.text.contains("hunter2"), "{}", shown.text);
    let filed = notes::list(f.store.conn(), f.repo.id, &notes::Filter::default()).unwrap();
    assert!(!filed[0].body.contains("hunter2"), "{}", filed[0].body);
}

#[test]
fn a_failed_note_keeps_no_memory_record_either() {
    let f = fx();
    f.store
        .conn()
        .execute_batch("DROP TRIGGER note_fts_insert; DROP TABLE note;")
        .unwrap();
    let n = note("note", "kept together", &[]);
    assert!(write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).is_err());
    let kept = memory::list(f.store.conn(), f.repo.id).unwrap();
    assert!(kept.is_empty(), "{kept:?}");
}

#[test]
fn a_note_keeps_the_home_folder_as_a_tilde_even_inside_the_project() {
    let record = include_str!("../../../../../tests/fixtures/redact/home-path-record.txt");
    let f = fx();
    let home = f
        .dir
        .path()
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let repo = f.dir.path().to_string_lossy().into_owned();
    let gate = crate::policy::Gatekeeper::new(None).with_home(mono_core::redact::Home::new(&home));
    gate.set_rules("s-1", mono_core::redact::builtin_rules(), vec![], vec![])
        .unwrap();
    gate.keep_whole("s-1", std::slice::from_ref(&repo)).unwrap();
    let text = format!(
        "{} See {repo}/src/a.rs.",
        record.trim().replace("/Users/acme", &home)
    );
    let n = note("gotcha", &text, &[]);
    let rules = gate.rules_for(Some("s-1"));
    let shown = write_note(&git(), &f.store, Some(f.session), &rules, &n, T0).unwrap();
    assert!(!shown.text.contains(&format!("{home}/")), "{}", shown.text);
    assert!(
        shown.text.contains("under ~/.claude-work/projects/"),
        "{}",
        shown.text
    );
    let tail = repo.strip_prefix(&home).unwrap();
    assert!(
        shown.text.contains(&format!("See ~{tail}/src/a.rs.")),
        "{}",
        shown.text
    );
    let filed = notes::list(f.store.conn(), f.repo.id, &notes::Filter::default()).unwrap();
    assert!(
        !filed[0].body.contains(&format!("{home}/")),
        "{}",
        filed[0].body
    );
}

#[test]
fn a_note_names_the_last_event_of_its_session_as_its_cause() {
    let f = fx();
    let n = note("convention", "use rg", &[]);
    let quiet = write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    let id = mono_core::memory::RecordId::parse(&quiet.id).unwrap();
    assert_eq!(memory::evidence(f.store.conn(), &id).unwrap().len(), 1);
    let call = mono_core::store::events::NewEvent {
        session: f.session,
        line: None,
        parent: None,
        kind: "assistant".into(),
        at: T0,
        body: Redacted::archive("{\"type\":\"assistant\"}"),
        request_id: Some("req_0001".into()),
    };
    let cause = mono_core::store::events::append(f.store.conn(), &call)
        .unwrap()
        .unwrap();
    let n = note("convention", "use fd", &[]);
    let shown = write_note(&git(), &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    let id = mono_core::memory::RecordId::parse(&shown.id).unwrap();
    let ev = memory::evidence(f.store.conn(), &id).unwrap();
    assert_eq!(ev[0].event, format!("{}#note.write", f.session.0));
    assert_eq!(ev[1].event, cause.to_string());
    assert_eq!(memory::evidenced_by(f.store.conn(), &cause).unwrap(), [id]);
}

#[test]
fn two_profiles_on_one_project_keep_records_notes_journal_recall_and_delivery_apart() {
    use mono_core::store::profiles::{Profiled, set_session};
    const WORK: &str = "/home/acme/.claude-work";
    const HOME: &str = "/home/acme/.claude";
    let f = fx();
    let home = session_row(&f.store);
    let origin = sessions::Origin {
        repo: f.repo.id,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(f.store.conn(), home, &origin).unwrap();
    let conn = f.store.conn();
    set_session(conn, f.session, Some(WORK)).unwrap();
    set_session(conn, home, Some(HOME)).unwrap();
    let rules = Rules::builtin();
    let n = note("convention", "deploys go through glab", &[]);
    write_note(&git(), &f.store, Some(f.session), rules, &n, T0).unwrap();
    let n = note("convention", "deploys go through gh", &[]);
    write_note(&git(), &f.store, Some(home), rules, &n, T0).unwrap();
    let answer = crate::memory::gc::parse(
        "{\"learned\":[{\"kind\":\"gotcha\",\"text\":\"deploys need a tag at home\"}]}",
    )
    .unwrap();
    crate::memory::gc::apply(&git(), &f.store, home, rules, (&[], &answer), T0).unwrap();
    let search = |s| {
        let q = Search {
            query: "deploys".into(),
            paths: vec![],
            limit: Some(10),
        };
        let mut t: Vec<String> = search(&f.store, Some(s), &q)
            .unwrap()
            .into_iter()
            .map(|r| r.text)
            .collect();
        t.sort();
        t
    };
    assert_eq!(search(f.session), ["deploys go through glab"]);
    assert_eq!(
        search(home),
        ["deploys go through gh", "deploys need a tag at home"]
    );
    let work = Profiled::Only(Some(WORK.into()));
    let mine = crate::memory::gc::known(&f.store, f.session).unwrap();
    assert_eq!(mine.len(), 1);
    let delivered = crate::context::project_blocks_as(
        &f.store,
        f.repo.id,
        (&work, crate::context::Skills::Listed),
    )
    .unwrap();
    assert!(delivered.contains("glab"), "{delivered}");
    assert!(
        !delivered.contains("through gh") && !delivered.contains("tag"),
        "{delivered}"
    );
    let opening =
        crate::memory::deliver::opening_as(&f.store, f.repo.id, &work, "deploys").unwrap();
    assert!(
        opening.contains("glab") && !opening.contains("tag"),
        "{opening}"
    );
    let filed = notes::list_as(conn, f.repo.id, &work, &notes::Filter::default()).unwrap();
    assert_eq!(filed.len(), 1);
    assert!(filed[0].body.contains("glab"));
    assert!(
        memory::passes_as(conn, f.repo.id, &work, 10)
            .unwrap()
            .is_empty()
    );
    let theirs = Profiled::Only(Some(HOME.into()));
    assert_eq!(
        memory::passes_as(conn, f.repo.id, &theirs, 10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_search_with_an_embedder_finds_by_meaning_and_without_one_stays_words_only() {
    use mono_core::embed::{EmbedError, Fake};
    struct Down;
    impl Embedder for Down {
        fn tag(&self) -> &'static str {
            "fake:words@1"
        }
        fn embed(&self, _: Role, _: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
            Err(EmbedError::Unreachable("connection refused".into()))
        }
    }
    let f = fx();
    let g = git();
    let w = |n: Note| write_note(&g, &f.store, Some(f.session), Rules::builtin(), &n, T0).unwrap();
    let rg = w(note("convention", "always use rg for search", &[]));
    w(note("decision", "the theme has two palettes", &[]));
    let fake = Fake::new("fake:words@1", 64);
    crate::embed::index::all(&f.store, &fake, T0).unwrap();
    let q = Search {
        query: "rg".into(),
        paths: vec![],
        limit: Some(5),
    };
    assert!(
        search(&f.store, Some(f.session), &q).unwrap().is_empty(),
        "too short for words"
    );
    let found = search_near(&f.store, Some(f.session), &q, Some(&fake)).unwrap();
    assert_eq!(found.first().map(|r| r.id.as_str()), Some(rg.id.as_str()));
    assert!(
        found.iter().all(|r| r.text != "the theme has two palettes"),
        "no shared word, no hit: {found:?}"
    );
    let down = search_near(&f.store, Some(f.session), &q, Some(&Down)).unwrap();
    assert!(
        down.is_empty(),
        "an embedder that is down leaves words only"
    );
    let other = Fake::new("fake:other@1", 64);
    assert!(
        search_near(&f.store, Some(f.session), &q, Some(&other))
            .unwrap()
            .is_empty(),
        "a model with no vectors here adds nothing"
    );
}
