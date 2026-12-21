use std::fs;

use mono_core::embed::Fake;

use super::*;

const RETRY: &str = "pub fn retry_with_backoff(attempts: u32) -> u32 {
    let mut wait = 1;
    for _ in 0..attempts {
        wait = next_delay(wait);
    }
    wait
}

fn next_delay(wait: u32) -> u32 {
    let doubled = wait.saturating_mul(2);
    doubled.min(60)
}
";

const MAIN: &str = "mod retry;

fn main() {
    let waited = retry::retry_with_backoff(3);
    let shown = format!(\"{waited}\");
    print!(\"{shown}\");
}
";

const HANDLER: &str = "package svc

// RetryWithBackoff waits longer after each failed attempt.
func RetryWithBackoff(attempts int) int {
\ttotal := 0
\tfor i := 0; i < attempts; i++ {
\t\ttotal += i * 2
\t}
\treturn total
}
";

const VENDORED: &str = "package lib

func VendoredHelper(n int) int {
\treturn n + 1
}
";

const TEST_COPY: &str = "fn retry_with_backoff() {
    let first = 1;
    assert_eq!(first, 1);
}
";

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

struct Fx {
    dir: tempfile::TempDir,
    db: tempfile::TempDir,
    git: Git,
}

impl Fx {
    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn db(&self) -> PathBuf {
        self.db.path().join("code.db")
    }

    fn put(&self, rel: &str, text: &str) {
        let at = self.root().join(rel);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    fn search(&self, query: &str, path: Option<&str>) -> Answer {
        let ask = Ask {
            query: query.into(),
            path: path.map(Into::into),
            limit: None,
            repo: None,
        };
        search(&self.db(), &self.git, self.root(), None, &ask).unwrap()
    }

    fn calls(&self, name: &str, path: Option<&str>) -> CallsAnswer {
        let ask = CallsAsk {
            name: name.into(),
            path: path.map(Into::into),
        };
        calls(&self.db(), &self.git, self.root(), &ask).unwrap()
    }

    fn note(
        &self,
        path: &str,
        symbol: Option<&str>,
        text: &str,
        e: Option<&Arc<dyn Embedder>>,
    ) -> Result<Noted, String> {
        let ask = NoteAsk {
            repo: "acme".into(),
            session: None,
            path: path.into(),
            symbol: symbol.map(Into::into),
            text: text.into(),
        };
        note(&self.db(), &self.git, self.root(), e, &ask)
    }
}

fn fx() -> Fx {
    let fx = Fx {
        dir: tempfile::tempdir().unwrap(),
        db: tempfile::tempdir().unwrap(),
        git: git(),
    };
    fx.git
        .raw(
            fx.root(),
            &["init", "-q", "-b", "main"],
            Duration::from_secs(20),
        )
        .unwrap();
    fx.put("src/retry.rs", RETRY);
    fx.put("src/main.rs", MAIN);
    fx.put("svc/handler.go", HANDLER);
    fx.put("__tests__/backoff.rs", TEST_COPY);
    fx.put("vendor/example.com/lib/lib.go", VENDORED);
    fx.put(".gitignore", "target/\n");
    fx.git
        .raw(fx.root(), &["add", "-A"], Duration::from_secs(20))
        .unwrap();
    fx
}

fn places(hits: &[Hit]) -> Vec<(&str, Option<&str>)> {
    hits.iter()
        .map(|h| (h.path.as_str(), h.symbol.as_deref()))
        .collect()
}

fn spots(p: &[Place]) -> Vec<(&str, &str)> {
    p.iter()
        .map(|p| (p.path.as_str(), p.lines.as_str()))
        .collect()
}

#[test]
fn a_name_finds_its_function_first_with_its_calls_and_callers() {
    let fx = fx();
    let got = fx.search("retry_with_backoff", None);
    let first = &got.results[0];
    assert_eq!(
        (first.path.as_str(), first.lines.as_str()),
        ("src/retry.rs", "1-7")
    );
    assert_eq!(first.symbol.as_deref(), Some("retry_with_backoff"));
    assert_eq!(first.calls, ["next_delay"]);
    assert_eq!(first.called_by, ["main (src/main.rs:3)"]);
    assert!(first.text.starts_with("pub fn retry_with_backoff"));
    let copy = got
        .results
        .iter()
        .position(|h| h.path == "__tests__/backoff.rs")
        .expect("the test copy is found too");
    assert!(copy > 0, "a test file ranks below the code it tests");
    assert_eq!(
        got.note.as_deref(),
        Some("no embedding model is set in Settings, so this matched words only")
    );
}

#[test]
fn words_match_across_snake_and_camel_case() {
    let fx = fx();
    let got = fx.search("backoff retry", None);
    let seen = places(&got.results);
    assert!(
        seen.contains(&("src/retry.rs", Some("retry_with_backoff"))),
        "{seen:?}"
    );
    assert!(
        seen.contains(&("svc/handler.go", Some("RetryWithBackoff"))),
        "{seen:?}"
    );
}

#[test]
fn a_path_keeps_the_search_inside_its_folder() {
    let fx = fx();
    for path in ["svc", "svc/", "./svc"] {
        let got = fx.search("backoff retry", Some(path));
        assert_eq!(
            places(&got.results),
            [("svc/handler.go", Some("RetryWithBackoff"))],
            "{path}"
        );
    }
}

#[test]
fn the_working_tree_is_searched_new_edited_and_deleted_files_included() {
    let fx = fx();
    let drain = "pub fn drain_queue(items: &mut Vec<u32>) -> usize {
    let n = items.len();
    items.clear();
    n
}
";
    fx.put("src/extra.rs", drain);
    fx.put(
        "target/gen.rs",
        &drain.replace("drain_queue", "generated_marker"),
    );
    let found = fx.search("drain_queue", None);
    assert_eq!(
        places(&found.results)[0],
        ("src/extra.rs", Some("drain_queue"))
    );
    let ignored = fx.search("generated_marker", None);
    assert!(
        ignored
            .results
            .iter()
            .all(|h| !h.path.starts_with("target/")),
        "ignored"
    );
    let vendored = fx.search("VendoredHelper", None);
    assert!(
        vendored
            .results
            .iter()
            .all(|h| !h.path.starts_with("vendor/")),
        "vendored code is not the project's"
    );
    fx.put("src/extra.rs", &drain.replace("drain_queue", "flush_queue"));
    let old = fx.search("drain_queue", None);
    let symbols: Vec<_> = places(&old.results);
    assert!(
        !symbols.iter().any(|(_, s)| *s == Some("drain_queue")),
        "edited away: {symbols:?}"
    );
    let edited = fx.search("flush_queue", None);
    assert_eq!(
        places(&edited.results)[0],
        ("src/extra.rs", Some("flush_queue"))
    );
    fs::remove_file(fx.root().join("src/extra.rs")).unwrap();
    let gone = fx.search("flush_queue", None);
    assert!(
        gone.results.iter().all(|h| h.path != "src/extra.rs"),
        "deleted"
    );
}

#[test]
fn calls_names_the_definition_its_callers_and_what_it_calls() {
    let fx = fx();
    let got = fx.calls("retry::retry_with_backoff", None);
    assert_eq!(got.name, "retry_with_backoff");
    assert_eq!(
        spots(&got.defined),
        [("__tests__/backoff.rs", "1-4"), ("src/retry.rs", "1-7")]
    );
    assert_eq!(spots(&got.callers), [("src/main.rs", "3-7")]);
    assert_eq!(got.callers_total, 1);
    assert_eq!(got.calls.len(), 1);
    assert_eq!(got.calls[0].name, "next_delay");
    assert_eq!(spots(&got.calls[0].defined), [("src/retry.rs", "9-12")]);
    assert!(got.external.is_empty());
    let inner = fx.calls("next_delay", None);
    assert_eq!(inner.external, ["saturating_mul", "min"]);
    assert_eq!(spots(&inner.callers), [("src/retry.rs", "1-7")]);
    let src = fx.calls("retry_with_backoff", Some("src"));
    assert_eq!(spots(&src.defined), [("src/retry.rs", "1-7")]);
}

#[test]
fn calls_of_an_unknown_name_says_it_may_live_elsewhere() {
    let fx = fx();
    let got = fx.calls("parse_config", None);
    assert!(got.defined.is_empty() && got.callers.is_empty());
    assert!(
        got.note
            .starts_with("no definition named parse_config in this project's files"),
        "{}",
        got.note
    );
}

#[test]
fn a_note_is_refused_when_it_cannot_be_placed() {
    let fx = fx();
    assert_eq!(
        fx.note("src/retry.rs", None, "  ", None).unwrap_err(),
        "the note is empty"
    );
    assert_eq!(
        fx.note("src/retry.rs", None, &"x".repeat(2001), None)
            .unwrap_err(),
        "the note is longer than 2000 characters"
    );
    let stray = fx.note("src/gone.rs", None, "t", None).unwrap_err();
    assert!(
        stray.starts_with("src/gone.rs is not a code file"),
        "{stray}"
    );
    assert_eq!(
        fx.note("src/retry.rs", Some("backoff"), "t", None)
            .unwrap_err(),
        "src/retry.rs has no block named backoff; its blocks: retry_with_backoff, next_delay"
    );
}

#[test]
fn a_note_is_kept_on_its_block_and_shown_with_it() {
    let fx = fx();
    let abs = fx.root().join("src/retry.rs");
    let saved = fx
        .note(
            abs.to_str().unwrap(),
            Some("next_delay"),
            "doubles the wait, capped at a minute",
            None,
        )
        .unwrap();
    assert_eq!(saved.path, "src/retry.rs");
    assert_eq!(saved.lines.as_deref(), Some("9-12"));
    assert!(!saved.embedded);
    let ask = Ask {
        query: "next_delay".into(),
        path: None,
        limit: None,
        repo: Some("acme".into()),
    };
    let got = search(&fx.db(), &fx.git, fx.root(), None, &ask).unwrap();
    let hit = got
        .results
        .iter()
        .find(|h| h.symbol.as_deref() == Some("next_delay"))
        .unwrap();
    assert_eq!(hit.notes.len(), 1);
    assert!(
        hit.notes[0].ends_with(": doubles the wait, capped at a minute"),
        "{:?}",
        hit.notes
    );
    let other = got
        .results
        .iter()
        .find(|h| h.symbol.as_deref() == Some("retry_with_backoff"))
        .unwrap();
    assert!(other.notes.is_empty(), "another block of the file");
}

#[test]
fn with_vectors_a_note_lifts_its_block_to_the_top() {
    let fx = fx();
    let e: Arc<dyn Embedder> = Arc::new(Fake::new("fake", 64));
    let (mut ix, files) = prepare(&fx.db(), &fx.git, fx.root()).unwrap();
    ix.set_current(files.values()).unwrap();
    ix.embed_missing(e.as_ref()).unwrap();
    let saved = fx
        .note(
            "src/retry.rs",
            Some("next_delay"),
            "doubles the wait, capped at a minute",
            Some(&e),
        )
        .unwrap();
    assert!(saved.embedded);
    let ask = Ask {
        query: "capped at a minute".into(),
        path: None,
        limit: None,
        repo: Some("acme".into()),
    };
    let got = search(&fx.db(), &fx.git, fx.root(), Some(&e), &ask).unwrap();
    assert_eq!(got.note, None, "every fragment has its vector");
    assert_eq!(
        places(&got.results)[0],
        ("src/retry.rs", Some("next_delay"))
    );
}

#[test]
fn an_index_of_an_older_version_is_rebuilt_and_keeps_the_notes() {
    let fx = fx();
    fx.note("src/retry.rs", Some("next_delay"), "doubles", None)
        .unwrap();
    {
        let old = Connection::open(fx.db()).unwrap();
        old.pragma_update(None, "user_version", VERSION - 1)
            .unwrap();
    }
    let ix = CodeIndex::open(&fx.db()).unwrap();
    let count = |table: &str| -> i64 {
        ix.conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!((count("code_chunk"), count("code_note")), (0, 1));
    let version: i64 = ix
        .conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, VERSION);
}
