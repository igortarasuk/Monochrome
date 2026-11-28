use time::macros::datetime;

use super::*;
use crate::domain::{Repo, RepoMeta};
use crate::redact::{Redacted, Rules};
use crate::store::{Store, repos};

fn store() -> (Store, RepoId) {
    let s = Store::open_in_memory().unwrap();
    let id = add_repo(&s, "acme");
    (s, id)
}

fn add_repo(s: &Store, name: &str) -> RepoId {
    let repo = Repo {
        id: RepoId::new(),
        path: format!("/src/{name}").into(),
        name: name.into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &repo).unwrap();
    repo.id
}

fn r(text: &str) -> Redacted {
    Redacted::archive(text)
}

fn remask(conn: &rusqlite::Connection, rules: &Rules) -> usize {
    crate::store::remask::all(conn, rules).unwrap().rows("note")
}

fn new(title: &str, body: &str, kind: &str) -> NewNote {
    NewNote {
        title: r(title),
        body: r(body),
        kind: r(kind),
        source: Source::Engineer,
        session: None,
        event: None,
    }
}

const T0: OffsetDateTime = datetime!(2026-11-02 10:00 UTC);
const T1: OffsetDateTime = datetime!(2026-11-02 11:00 UTC);

#[test]
fn a_note_round_trips_with_its_source_link() {
    let (s, repo) = store();
    let session = SessionId::new();
    let n = NewNote {
        source: Source::Session,
        session: Some(session),
        event: Some("msg-1".into()),
        ..new("Deploy check", "- [x] proxies up", "done")
    };
    let id = insert(s.conn(), repo, T0, &n).unwrap();
    let got = get(s.conn(), id).unwrap().unwrap();
    assert_eq!(got.title, "Deploy check");
    assert_eq!(got.body, "- [x] proxies up");
    assert_eq!(got.kind, "done");
    assert_eq!(got.source, Source::Session);
    assert_eq!(got.session, Some(session));
    assert_eq!(got.event.as_deref(), Some("msg-1"));
    assert_eq!((got.created_at, got.updated_at), (T0, T0));
    assert!(!got.pinned);
    assert!(get(s.conn(), id + 1).unwrap().is_none());
}

#[test]
fn bodies_and_titles_are_masked_before_they_are_stored() {
    let (s, repo) = store();
    let event = "01a19c67-862e-7177-b734-e70f42cd66a0#note.write";
    let n = NewNote {
        event: Some(event.into()),
        ..new("password: hunter2", "run with TOKEN=abc123 now", "data")
    };
    let id = insert(s.conn(), repo, T0, &n).unwrap();
    let got = get(s.conn(), id).unwrap().unwrap();
    assert_eq!(got.event.as_deref(), Some(event), "an id is not a secret");
    for text in [&got.title, &got.body] {
        assert!(
            !text.contains("hunter2") && !text.contains("abc123"),
            "{text}"
        );
    }
    assert!(edit(s.conn(), id, &r("t"), &r("TOKEN=abc123"), &r("data"), T1).unwrap());
    let got = get(s.conn(), id).unwrap().unwrap();
    assert!(!got.body.contains("abc123"), "{}", got.body);
}

#[test]
fn an_empty_title_comes_from_the_body_and_kinds_are_normalised() {
    let (s, repo) = store();
    let id = insert(
        s.conn(),
        repo,
        T0,
        &new(" ", "\n## Zabbix proxies\nall up", "  Audit "),
    )
    .unwrap();
    let got = get(s.conn(), id).unwrap().unwrap();
    assert_eq!(got.title, "Zabbix proxies");
    assert_eq!(got.kind, "audit");
    assert_eq!(kind_word(""), DEFAULT_KIND);
    assert_eq!(kind_word(&"x".repeat(60)).chars().count(), 40);
    assert_eq!(title_of(""), "Untitled");
    let long = "w".repeat(100);
    assert_eq!(title_of(&long).chars().count(), 81);
}

#[test]
fn the_list_puts_pinned_first_then_the_last_edited() {
    let (s, repo) = store();
    let other = add_repo(&s, "globex");
    let a = insert(s.conn(), repo, T0, &new("a", "alpha", "todo")).unwrap();
    let b = insert(s.conn(), repo, T1, &new("b", "beta", "done")).unwrap();
    let c = insert(s.conn(), repo, T0, &new("c", "gamma", "done")).unwrap();
    insert(s.conn(), other, T1, &new("x", "elsewhere", "done")).unwrap();
    let ids = |f: &Filter| -> Vec<i64> {
        list(s.conn(), repo, f)
            .unwrap()
            .iter()
            .map(|n| n.id)
            .collect()
    };
    assert_eq!(ids(&Filter::default()), vec![b, c, a]);
    assert!(set_pinned(s.conn(), a, true).unwrap());
    assert_eq!(ids(&Filter::default()), vec![a, b, c]);
    let done = Filter {
        kind: Some("Done".into()),
        ..Filter::default()
    };
    assert_eq!(ids(&done), vec![b, c]);
    assert!(
        edit(
            s.conn(),
            c,
            &r("c"),
            &r("gamma 2"),
            &r("done"),
            datetime!(2026-11-02 12:00 UTC)
        )
        .unwrap()
    );
    assert_eq!(ids(&done), vec![c, b]);
}

#[test]
fn search_matches_title_and_body_substrings_in_the_project_only() {
    let (s, repo) = store();
    let other = add_repo(&s, "globex");
    let a = insert(s.conn(), repo, T0, &new("Proxy audit", "all good", "audit")).unwrap();
    let b = insert(
        s.conn(),
        repo,
        T0,
        &new("Notes", "the haproxy config", "data"),
    )
    .unwrap();
    insert(s.conn(), other, T0, &new("Proxy", "proxy", "audit")).unwrap();
    let find = |text: &str, kind: Option<&str>| -> Vec<i64> {
        let f = Filter {
            text: text.into(),
            kind: kind.map(str::to_owned),
        };
        let mut v: Vec<i64> = list(s.conn(), repo, &f)
            .unwrap()
            .iter()
            .map(|n| n.id)
            .collect();
        v.sort_unstable();
        v
    };
    assert_eq!(find("proxy", None), vec![a, b]);
    assert_eq!(find("proxy", Some("audit")), vec![a]);
    assert_eq!(find("nothing-like-it", None), Vec::<i64>::new());
    assert_eq!(find("ab", None), Vec::<i64>::new());
}

#[test]
fn edits_pins_and_deletes_report_a_missing_note() {
    let (s, repo) = store();
    let id = insert(s.conn(), repo, T0, &new("t", "b", "list")).unwrap();
    assert!(edit(s.conn(), id, &r("New"), &r("body"), &r("todo"), T1).unwrap());
    let got = get(s.conn(), id).unwrap().unwrap();
    assert_eq!((got.title.as_str(), got.kind.as_str()), ("New", "todo"));
    assert_eq!((got.created_at, got.updated_at), (T0, T1));
    assert!(delete(s.conn(), id).unwrap());
    assert!(!delete(s.conn(), id).unwrap());
    assert!(!edit(s.conn(), id, &r("x"), &r("y"), &r("z"), T1).unwrap());
    assert!(!set_pinned(s.conn(), id, true).unwrap());
    assert!(
        list(
            s.conn(),
            repo,
            &Filter {
                text: "body".into(),
                kind: None
            }
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn kinds_lists_the_offered_ones_then_free_tags() {
    let (s, repo) = store();
    insert(s.conn(), repo, T0, &new("t", "b", "zabbix")).unwrap();
    insert(s.conn(), repo, T0, &new("t", "b", "done")).unwrap();
    let got = kinds(s.conn(), repo).unwrap();
    assert_eq!(&got[..KINDS.len()], &KINDS.map(str::to_owned));
    assert_eq!(&got[KINDS.len()..], ["zabbix".to_owned()]);
}

#[test]
fn source_words_name_each_source() {
    assert_eq!(Source::Engineer.word(), "engineer");
    assert_eq!(Source::Session.word(), "session");
    assert_eq!(Source::Agent.word(), "agent");
}

#[test]
fn a_deleted_project_takes_its_notes() {
    let (s, repo) = store();
    let id = insert(s.conn(), repo, T0, &new("t", "b", "data")).unwrap();
    assert!(repos::delete(s.conn(), repo).unwrap());
    assert!(get(s.conn(), id).unwrap().is_none());
}

#[test]
fn append_files_an_agent_report_titled_by_its_first_line() {
    let (s, repo) = store();
    let id = append(
        s.conn(),
        repo,
        None,
        "report",
        &r("Proxies up\nTOKEN=abc123"),
        T0,
    )
    .unwrap();
    let got = get(s.conn(), id).unwrap().unwrap();
    assert_eq!(
        (got.title.as_str(), got.kind.as_str()),
        ("Proxies up", "report")
    );
    assert_eq!(got.source, Source::Agent);
    assert!(!got.body.contains("abc123"));
}

pub(crate) fn rules_with(value: &str) -> Rules {
    let values = [("acme".to_owned(), zeroize::Zeroizing::new(value.to_owned()))];
    Rules::compile(&crate::redact::builtin_rules(), &values).unwrap()
}

#[test]
fn remask_rewrites_notes_and_leaves_no_old_token_in_the_index() {
    let (s, repo) = store();
    let id = insert(
        s.conn(),
        repo,
        T0,
        &new("t", "deploy pass hunter2-acme", "data"),
    )
    .unwrap();
    insert(s.conn(), repo, T0, &new("other", "plain", "data")).unwrap();
    let hits = |text: &str| {
        let f = Filter {
            text: text.into(),
            kind: None,
        };
        list(s.conn(), repo, &f).unwrap().len()
    };
    assert_eq!(hits("hunter2"), 1);
    let rules = rules_with("hunter2-acme");
    assert_eq!(remask(s.conn(), &rules), 1);
    assert!(!get(s.conn(), id).unwrap().unwrap().body.contains("hunter2"));
    assert_eq!(hits("hunter2"), 0, "the index forgot the value");
    assert_eq!(hits("deploy"), 1, "and kept the rest");
    assert_eq!(remask(s.conn(), &rules), 0);
}

#[test]
fn remask_all_leaves_the_value_nowhere_in_the_file_or_the_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mono.db");
    let s = Store::open(&path).unwrap();
    let repo = add_repo(&s, "acme");
    let value = "hunter2-acme-fake";
    let long = format!("{}\n{value}", "padding line\n".repeat(400));
    insert(s.conn(), repo, T0, &new("t", &long, "data")).unwrap();
    append(
        s.conn(),
        repo,
        None,
        "report",
        &r(&format!("pass {value}")),
        T0,
    )
    .unwrap();
    let rules = rules_with(value);
    let done = crate::store::remask::all(s.conn(), &rules).unwrap();
    assert_eq!((done.rows("note"), done.total()), (2, 2));
    let wal = dir.path().join("mono.db-wal");
    for file in [path.as_path(), wal.as_path()] {
        let bytes = std::fs::read(file).unwrap_or_default();
        let found = bytes.windows(value.len()).any(|w| w == value.as_bytes());
        assert!(!found, "{} still holds the value", file.display());
    }
}
