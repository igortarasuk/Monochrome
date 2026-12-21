use super::*;

fn chunk(symbol: &str, calls: &[&str]) -> Chunk {
    Chunk {
        start: 1,
        end: 4,
        symbol: Some(symbol.to_owned()),
        text: format!("fn {symbol}() {{}}"),
        calls: calls.iter().map(|c| (*c).to_owned()).collect(),
    }
}

fn note(text: &str) -> NewNote<'_> {
    NewNote {
        repo: "acme",
        path: "src/retry.rs",
        symbol: Some("next_delay"),
        text,
        at: "2026-12-21T09:00:00Z",
        session: None,
    }
}

#[test]
fn an_index_of_an_older_version_is_rebuilt_and_keeps_the_notes() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("code.db");
    let mut ix = CodeIndex::open(&db).unwrap();
    ix.add("b1", "src/retry.rs", &[chunk("next_delay", &[])])
        .unwrap();
    ix.add_note(&note("doubles")).unwrap();
    drop(ix);
    Connection::open(&db)
        .unwrap()
        .pragma_update(None, "user_version", VERSION - 1)
        .unwrap();
    let ix = CodeIndex::open(&db).unwrap();
    assert!(!ix.known("b1").unwrap(), "fragments are built again");
    let kept = ix.notes("acme", None).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].text, "doubles");
    let v: i64 = ix
        .conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, VERSION);
}

#[test]
fn only_current_blobs_answer_and_names_match_their_last_part() {
    let dir = tempfile::tempdir().unwrap();
    let mut ix = CodeIndex::open(&dir.path().join("code.db")).unwrap();
    ix.add("old", "src/a.rs", &[chunk("Store::drain", &["flush"])])
        .unwrap();
    ix.add("new", "src/a.rs", &[chunk("Store::flush", &[])])
        .unwrap();
    let current = ["new".to_owned()];
    ix.set_current(current.iter()).unwrap();
    assert!(
        ix.by_symbol("drain").unwrap().is_empty(),
        "an old blob is gone"
    );
    let flush = ix.by_symbol("flush").unwrap();
    assert_eq!(flush.len(), 1);
    assert_eq!(ix.defined("flush", 5).unwrap(), flush);
    assert_eq!(ix.callers("flush", 5).unwrap(), (Vec::new(), 0));
    assert!(same_symbol("Store::flush", "flush"));
    assert_eq!(short("fmt::Display for Store::fmt"), Some("fmt"));
}

#[test]
fn the_code_index_lives_beside_the_main_database() {
    let dir = tempfile::tempdir().unwrap();
    let main = Connection::open(dir.path().join("monochrome.db")).unwrap();
    let got = beside(&main).unwrap();
    assert_eq!(got.file_name(), Some(std::ffi::OsStr::new("code.db")));
    let real = |p: &Path| p.canonicalize().unwrap();
    assert_eq!(
        real(got.parent().unwrap()),
        real(dir.path()),
        "macOS links /var"
    );
    assert_eq!(beside(&Connection::open_in_memory().unwrap()), None);
}
