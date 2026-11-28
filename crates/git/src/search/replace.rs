use std::io::Write;
use std::path::{Path, PathBuf};

use super::{Matcher, Query, Result, canonical_root, glob::PathFilter, load, ordered, split_line};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replaced {
    pub files: Vec<PathBuf>,
    pub count: usize,
    pub skipped: Vec<PathBuf>,
    pub failed: Option<(PathBuf, String)>,
}

pub fn replace(
    root: &Path,
    files: &[PathBuf],
    query: &Query,
    replacement: &str,
) -> Result<Replaced> {
    let mut done = Replaced::default();
    let Some(matcher) = Matcher::new(query)? else {
        return Ok(done);
    };
    let root = canonical_root(root)?;
    let filter = PathFilter::new(&query.include, &query.exclude);
    for rel in ordered(files, &filter) {
        let Some(bytes) = load(&root, rel) else {
            continue;
        };
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => {
                if matcher.has_match(&String::from_utf8_lossy(e.as_bytes())) {
                    done.skipped.push(rel.clone());
                }
                continue;
            }
        };
        let (out, n) = rewrite(&matcher, &text, replacement);
        if n == 0 {
            continue;
        }
        if let Err(e) = write_atomic(&root.join(rel), &out) {
            done.failed = Some((rel.clone(), e.to_string()));
            break;
        }
        done.files.push(rel.clone());
        done.count += n;
    }
    Ok(done)
}

fn rewrite(m: &Matcher, text: &str, replacement: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut total = 0;
    for piece in text.split_inclusive('\n') {
        let (body, eol) = split_line(piece);
        total += m.replace_line(body, replacement, &mut out);
        out.push_str(eol);
    }
    (out, total)
}

fn write_atomic(path: &Path, data: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(data.as_bytes())?;
    tmp.as_file()
        .set_permissions(std::fs::metadata(path)?.permissions())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{Error, Limits, search};
    use std::sync::atomic::AtomicBool;

    fn tree(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            let p = dir.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        let rels = files.iter().map(|(n, _)| PathBuf::from(n)).collect();
        (dir, rels)
    }

    fn q(text: &str) -> Query {
        Query {
            text: text.into(),
            ..Query::default()
        }
    }

    fn read(dir: &tempfile::TempDir, name: &str) -> Vec<u8> {
        std::fs::read(dir.path().join(name)).unwrap()
    }

    #[test]
    fn literal_replace_rewrites_files_and_counts() {
        let (dir, rels) = tree(&[
            ("a.txt", b"foo foo\nbar\n"),
            ("b.txt", b"none\n"),
            ("c.txt", b"foo\n"),
        ]);
        let r = replace(dir.path(), &rels, &q("foo"), "baz").unwrap();
        assert_eq!(r.files, ["a.txt", "c.txt"].map(PathBuf::from));
        assert_eq!(r.count, 3);
        assert!(r.skipped.is_empty());
        assert_eq!(read(&dir, "a.txt"), b"baz baz\nbar\n");
        assert_eq!(read(&dir, "b.txt"), b"none\n");
    }

    #[test]
    fn line_endings_and_a_missing_final_newline_are_kept() {
        let (dir, rels) = tree(&[("a", b"x\r\nx\nx"), ("b", b"x\r\n")]);
        replace(dir.path(), &rels, &q("x"), "yy").unwrap();
        assert_eq!(read(&dir, "a"), b"yy\r\nyy\nyy");
        assert_eq!(read(&dir, "b"), b"yy\r\n");
    }

    #[test]
    fn pattern_mode_expands_groups_and_literal_mode_does_not() {
        let (dir, rels) = tree(&[("a", b"k=v\n")]);
        let pat = Query {
            pattern: true,
            ..q(r"(\w+)=(\w+)")
        };
        replace(dir.path(), &rels, &pat, "$2=$1").unwrap();
        assert_eq!(read(&dir, "a"), b"v=k\n");
        let (dir, rels) = tree(&[("a", b"k=v\n")]);
        replace(dir.path(), &rels, &q("k"), "$1").unwrap();
        assert_eq!(read(&dir, "a"), b"$1=v\n");
    }

    #[test]
    fn whole_word_and_case_apply_to_replace() {
        let (dir, rels) = tree(&[("a", b"foo foobar Foo\n")]);
        let query = Query {
            whole_word: true,
            case_sensitive: true,
            ..q("foo")
        };
        let r = replace(dir.path(), &rels, &query, "X").unwrap();
        assert_eq!(r.count, 1);
        assert_eq!(read(&dir, "a"), b"X foobar Foo\n");
    }

    #[test]
    fn replace_finds_what_search_found() {
        let body: &[u8] = b"a1 a22\nb a3\n\xc3\xa1 a4\n";
        let (dir, rels) = tree(&[("a", body)]);
        let query = Query {
            pattern: true,
            ..q(r"a\d+")
        };
        let none = AtomicBool::new(false);
        let hits = search(dir.path(), &rels, &query, &Limits::default(), &none).unwrap();
        let r = replace(dir.path(), &rels, &query, "z").unwrap();
        assert_eq!(r.count, hits.len());
    }

    #[test]
    fn files_that_are_not_utf8_are_skipped_and_reported() {
        let (dir, rels) = tree(&[("latin", b"caf\xe9 foo\n"), ("ok", b"foo\n")]);
        let r = replace(dir.path(), &rels, &q("foo"), "bar").unwrap();
        assert_eq!(r.skipped, [PathBuf::from("latin")]);
        assert_eq!(r.files, [PathBuf::from("ok")]);
        assert_eq!(read(&dir, "latin"), b"caf\xe9 foo\n");
    }

    #[test]
    fn binary_files_symlinks_and_filtered_paths_are_untouched() {
        let (dir, mut rels) = tree(&[
            ("bin", b"foo\0foo"),
            ("keep/a", b"foo\n"),
            ("go/a", b"foo\n"),
        ]);
        std::os::unix::fs::symlink(dir.path().join("go/a"), dir.path().join("link")).unwrap();
        rels.push("link".into());
        let query = Query {
            exclude: vec!["keep/**".into()],
            ..q("foo")
        };
        let r = replace(dir.path(), &rels, &query, "bar").unwrap();
        assert_eq!(r.files, [PathBuf::from("go/a")]);
        assert_eq!(read(&dir, "bin"), b"foo\0foo");
        assert_eq!(read(&dir, "keep/a"), b"foo\n");
        assert!(dir.path().join("link").is_symlink());
    }

    #[test]
    fn permissions_survive_and_no_temp_file_is_left() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, rels) = tree(&[("run.sh", b"foo\n")]);
        let path = dir.path().join("run.sh");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
        replace(dir.path(), &rels, &q("foo"), "bar").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn an_empty_query_or_a_bad_pattern_changes_nothing() {
        let (dir, rels) = tree(&[("a", b"foo\n")]);
        assert_eq!(
            replace(dir.path(), &rels, &q(""), "x").unwrap(),
            Replaced::default()
        );
        let bad = Query {
            pattern: true,
            ..q("(")
        };
        assert!(matches!(
            replace(dir.path(), &rels, &bad, "x"),
            Err(Error::Pattern(_))
        ));
        assert_eq!(read(&dir, "a"), b"foo\n");
    }

    #[test]
    fn a_write_failure_stops_the_run_and_keeps_the_record() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, rels) = tree(&[("a/f", b"foo\n"), ("ro/f", b"foo\n"), ("z/f", b"foo\n")]);
        let sub = dir.path().join("ro");
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = replace(dir.path(), &rels, &q("foo"), "bar").unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o700)).unwrap();
        if owned_by_root(dir.path()) {
            return;
        }
        assert_eq!(r.files, [PathBuf::from("a/f")]);
        assert_eq!(r.count, 1);
        let (path, why) = r.failed.expect("the write failed");
        assert_eq!(path, PathBuf::from("ro/f"));
        assert!(!why.is_empty());
        assert_eq!(read(&dir, "a/f"), b"bar\n");
        assert_eq!(read(&dir, "z/f"), b"foo\n");
    }

    #[test]
    fn a_successful_run_has_no_failure() {
        let (dir, rels) = tree(&[("a", b"foo\n")]);
        assert!(
            replace(dir.path(), &rels, &q("foo"), "x")
                .unwrap()
                .failed
                .is_none()
        );
    }

    #[test]
    fn a_non_utf8_file_without_a_match_is_not_reported() {
        let (dir, rels) = tree(&[("latin", b"caf\xe9 only\n")]);
        let r = replace(dir.path(), &rels, &q("foo"), "bar").unwrap();
        assert_eq!(r, Replaced::default());
        assert_eq!(read(&dir, "latin"), b"caf\xe9 only\n");
    }

    #[test]
    fn a_symlinked_directory_cannot_lead_outside_the_root() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("b.txt"), "foo\n").unwrap();
        let (dir, mut rels) = tree(&[("real/a.txt", b"foo\n")]);
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        rels.push("link/b.txt".into());
        let r = replace(dir.path(), &rels, &q("foo"), "bar").unwrap();
        assert_eq!(r.files, [PathBuf::from("real/a.txt")]);
        let kept = std::fs::read(outside.path().join("b.txt")).unwrap();
        assert_eq!(kept, b"foo\n");
        let none = std::sync::atomic::AtomicBool::new(false);
        let hits = search(dir.path(), &rels, &q("bar"), &Limits::default(), &none).unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn a_lone_trailing_cr_stays_in_the_line_for_search_and_replace() {
        let (dir, rels) = tree(&[("a", b"x\r")]);
        let none = std::sync::atomic::AtomicBool::new(false);
        let hits = search(dir.path(), &rels, &q("x"), &Limits::default(), &none).unwrap();
        assert_eq!(hits[0].text, "x\r");
        replace(dir.path(), &rels, &q("x"), "y").unwrap();
        assert_eq!(read(&dir, "a"), b"y\r");
    }

    #[test]
    fn whole_word_replace_retries_after_a_rejected_match() {
        let (dir, rels) = tree(&[("a", b"ba.a.a\n")]);
        let query = Query {
            whole_word: true,
            ..q("a.a")
        };
        let r = replace(dir.path(), &rels, &query, "X").unwrap();
        assert_eq!(r.count, 1);
        assert_eq!(read(&dir, "a"), b"ba.X\n");
    }

    fn owned_by_root(own_dir: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(own_dir).is_ok_and(|m| m.uid() == 0)
    }

    #[test]
    fn rewrite_counts_and_keeps_terminators() {
        let m = Matcher::new(&q("a")).unwrap().unwrap();
        assert_eq!(rewrite(&m, "a\r\nb\na", "-"), ("-\r\nb\n-".to_owned(), 2));
        assert_eq!(rewrite(&m, "", "-"), (String::new(), 0));
    }
}
