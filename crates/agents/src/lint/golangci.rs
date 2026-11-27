use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Diagnostic, Error, Severity, Tool, parse_error, repo_path};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Doc {
    issues: Option<Vec<Issue>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Issue {
    from_linter: String,
    text: String,
    #[serde(default)]
    severity: String,
    pos: Pos,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Pos {
    filename: String,
    line: u32,
    column: u32,
}

fn severity(word: &str) -> Severity {
    match word {
        "error" => Severity::Error,
        "info" => Severity::Info,
        _ => Severity::Warning,
    }
}

fn under(root: &Path, canonical: Option<&Path>, file: &str) -> Option<PathBuf> {
    let file = Path::new(file);
    if !file.is_absolute() {
        return None;
    }
    let inside = |r: &Path| file.strip_prefix(r).ok().map(Path::to_path_buf);
    inside(root).or_else(|| canonical.and_then(inside))
}

pub(super) fn parse(
    stdout: &[u8],
    repo_root: &Path,
    root_rel: &Path,
) -> Result<Vec<Diagnostic>, Error> {
    let mut values = serde_json::Deserializer::from_slice(stdout).into_iter::<Doc>();
    let doc = match values.next() {
        Some(Ok(doc)) => doc,
        Some(Err(e)) => return Err(parse_error(Tool::GolangciLint, e)),
        None => return Err(parse_error(Tool::GolangciLint, "no output")),
    };
    let canonical = repo_root.canonicalize().ok();
    Ok(doc
        .issues
        .unwrap_or_default()
        .into_iter()
        .map(|i| Diagnostic {
            path: under(repo_root, canonical.as_deref(), &i.pos.filename)
                .unwrap_or_else(|| repo_path(root_rel, &i.pos.filename)),
            line: i.pos.line.max(1),
            col: Some(i.pos.column).filter(|c| *c > 0),
            severity: severity(&i.severity),
            tool: Tool::GolangciLint,
            code: i.from_linter,
            message: i.text,
            url: None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{GOLANGCI_CLEAN, GOLANGCI_FINDINGS, GOLANGCI_NESTED};
    use super::*;

    #[test]
    fn every_record_of_the_findings_capture_is_read() {
        let found = parse(GOLANGCI_FINDINGS, Path::new("/repo"), Path::new("")).unwrap();
        assert_eq!(found.len(), 12);
        let count = |code: &str| found.iter().filter(|d| d.code == code).count();
        assert_eq!(
            (count("errcheck"), count("staticcheck"), count("unused")),
            (8, 1, 3)
        );
        assert!(found.iter().all(|d| d.severity == Severity::Warning));
        assert!(
            found
                .iter()
                .all(|d| d.tool == Tool::GolangciLint && d.url.is_none())
        );
    }

    #[test]
    fn first_and_last_records_carry_their_positions() {
        let found = parse(GOLANGCI_FINDINGS, Path::new("/repo"), Path::new("")).unwrap();
        let first = &found[0];
        assert_eq!(first.path, Path::new("sandbox/docker.go"));
        assert_eq!((first.line, first.col), (65, Some(23)));
        assert!(first.message.contains("resp.Body.Close"));
        let last = found.last().unwrap();
        assert_eq!(last.path, Path::new("sandbox/zabbix.go"));
        assert_eq!(
            (last.line, last.col, last.code.as_str()),
            (155, Some(15), "unused")
        );
    }

    #[test]
    fn the_summary_after_the_report_is_ignored() {
        let tail = String::from_utf8_lossy(GOLANGCI_FINDINGS);
        assert!(tail.contains("12 issues:"));
        assert_eq!(
            parse(GOLANGCI_FINDINGS, Path::new("/repo"), Path::new(""))
                .unwrap()
                .len(),
            12
        );
    }

    #[test]
    fn a_clean_capture_has_no_findings() {
        assert!(
            parse(GOLANGCI_CLEAN, Path::new("/repo"), Path::new(""))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn the_module_path_is_put_in_front_of_file_names() {
        let found = parse(
            GOLANGCI_FINDINGS,
            Path::new("/repo"),
            Path::new("services/api"),
        )
        .unwrap();
        assert_eq!(found[0].path, Path::new("services/api/sandbox/docker.go"));
    }

    #[test]
    fn absolute_paths_in_a_nested_module_are_not_prefixed_twice() {
        let root = Path::new("/home/ada/repo");
        let found = parse(GOLANGCI_NESTED, root, Path::new("svc")).unwrap();
        let places: Vec<_> = found
            .iter()
            .map(|d| (d.path.to_str().unwrap(), d.line, d.col))
            .collect();
        assert_eq!(
            places,
            [("svc/main.go", 9, Some(15)), ("svc/main.go", 5, Some(6))]
        );
        assert_eq!(found[0].code, "errcheck");
        assert_eq!(found[1].code, "unused");
    }

    #[test]
    fn an_absolute_path_outside_the_root_keeps_the_old_join() {
        let found = parse(GOLANGCI_NESTED, Path::new("/elsewhere"), Path::new("svc")).unwrap();
        assert_eq!(found[0].path, Path::new("/home/ada/repo/svc/main.go"));
    }

    #[test]
    fn a_linked_root_matches_the_canonical_paths_the_tool_prints() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let file = real.canonicalize().unwrap().join("svc/a.go");
        let file = file.to_str().unwrap();
        let canonical = link.canonicalize().ok();
        assert_eq!(
            under(&link, canonical.as_deref(), file),
            Some(PathBuf::from("svc/a.go"))
        );
        assert_eq!(under(&link, None, file), None);
        assert_eq!(under(&link, canonical.as_deref(), "svc/a.go"), None);
    }

    #[test]
    fn severity_words_map() {
        assert_eq!(severity(""), Severity::Warning);
        assert_eq!(severity("error"), Severity::Error);
        assert_eq!(severity("info"), Severity::Info);
        assert_eq!(severity("warning"), Severity::Warning);
    }

    #[test]
    fn output_that_is_not_json_is_an_error_naming_the_tool() {
        for bad in [
            &GOLANGCI_FINDINGS[..50],
            b"".as_slice(),
            b"12 issues:\n".as_slice(),
        ] {
            let e = parse(bad, Path::new("/repo"), Path::new("")).unwrap_err();
            assert!(
                e.to_string()
                    .starts_with("cannot read golangci-lint output")
            );
        }
    }
}
