use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::views::repo::model::{Fields, MAX_HITS};

fn job(files: &[&str], text: &str) -> SearchJob {
    SearchJob {
        seq: 1,
        generation: 1,
        files: Arc::new(files.iter().map(PathBuf::from).collect()),
        fields: Fields {
            text: text.into(),
            ..Fields::default()
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("docs")).unwrap();
    fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    fs::write(dir.path().join("docs/n.md"), "# Top\n## Sub\nneedle\n").unwrap();
    dir
}

#[test]
fn text_is_read_only_from_a_plain_file_inside_the_tree() {
    let dir = tree();
    let root = dir.path();
    assert_eq!(
        read_text(root, "a.txt").as_deref(),
        Some("one\ntwo\nthree\nfour\nfive\n")
    );
    assert_eq!(read_text(root, "missing"), None);
    assert_eq!(read_text(root, "docs"), None, "a directory");
    assert_eq!(read_text(root, "../x"), None, "outside by name");
    assert_eq!(read_text(root, ""), None);
    fs::write(root.join("bin"), [0xff, 0x61, 0xfe]).unwrap();
    assert_eq!(
        read_text(root, "bin").as_deref(),
        Some("\u{fffd}a\u{fffd}"),
        "lossy"
    );
    fs::write(
        root.join("huge"),
        vec![b'x'; usize::try_from(MAX_BYTES + 1).unwrap()],
    )
    .unwrap();
    assert_eq!(read_text(root, "huge"), None, "over 4 MiB");
}

#[test]
fn a_symlink_out_of_the_tree_is_not_read() {
    let dir = tree();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret"), "needle\n").unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret"), dir.path().join("link")).unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("dirlink")).unwrap();
    assert_eq!(read_text(dir.path(), "link"), None);
    assert_eq!(read_text(dir.path(), "dirlink/secret"), None);
    std::os::unix::fs::symlink("a.txt", dir.path().join("inside")).unwrap();
    assert!(
        read_text(dir.path(), "inside").is_some(),
        "within the tree is fine"
    );
}

#[test]
fn a_search_returns_matches_with_context_rows_and_the_markdown_crumb() {
    let dir = tree();
    let out = run(dir.path(), &job(&["a.txt", "docs/n.md"], "e")).unwrap();
    let r = &out.results;
    assert!(!r.stopped);
    assert_eq!(r.fields.text, "e");
    let a = &r.files[0];
    assert_eq!((a.path.as_str(), a.total), ("a.txt", 5));
    assert_eq!(a.spans.len(), 4, "one, three, five x2 (case folds)");
    assert_eq!(a.lines.len(), 5);
    let md = &r.files[1];
    assert_eq!(md.crumb.as_deref(), Some("Top › Sub"));
    assert!(!out.rows.is_empty());
}

#[test]
fn a_bad_pattern_is_the_error_text_and_a_miss_is_an_empty_result() {
    let dir = tree();
    let mut bad = job(&["a.txt"], "(");
    bad.fields.pattern = true;
    let e = run(dir.path(), &bad).err().unwrap();
    assert!(e.starts_with("invalid pattern"), "{e}");
    let none = run(dir.path(), &job(&["a.txt"], "zzz")).unwrap();
    assert!(none.results.files.is_empty() && none.rows.is_empty());
}

#[test]
fn a_cancelled_search_stops_before_reading() {
    let dir = tree();
    let j = job(&["a.txt", "docs/n.md"], "e");
    j.cancel.store(true, Ordering::Relaxed);
    let out = run(dir.path(), &j).unwrap();
    assert!(out.results.files.is_empty());
}

#[test]
fn the_cap_stops_the_search_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let text: String = (0..MAX_HITS + 50).map(|_| "x\n").collect();
    fs::write(dir.path().join("many.txt"), text).unwrap();
    let out = run(dir.path(), &job(&["many.txt"], "x")).unwrap();
    assert_eq!(out.results.hits(), MAX_HITS);
    assert!(out.results.stopped);
}

#[test]
fn more_context_is_a_range_of_a_file_and_a_gone_file_is_nothing() {
    let dir = tree();
    let ask = |path: &str, from, to| ContextJob {
        seq: 1,
        generation: 1,
        path: path.into(),
        from,
        to,
    };
    let (lines, total) = context(dir.path(), &ask("a.txt", 2, 3)).unwrap();
    assert_eq!(lines, [(2, "two".to_owned()), (3, "three".to_owned())]);
    assert_eq!(total, 5);
    let (lines, _) = context(dir.path(), &ask("a.txt", 4, 99)).unwrap();
    assert_eq!(lines.len(), 2, "clamped to the file");
    assert_eq!(context(dir.path(), &ask("gone.txt", 1, 2)), None);
    assert_eq!(context(dir.path(), &ask("../a.txt", 1, 2)), None);
}
