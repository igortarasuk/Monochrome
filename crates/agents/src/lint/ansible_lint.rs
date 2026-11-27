use std::path::Path;

use serde::Deserialize;

use super::{Diagnostic, Error, Severity, Tool, parse_error, repo_path};

#[derive(Deserialize)]
struct Item {
    check_name: String,
    description: String,
    severity: Option<String>,
    url: Option<String>,
    location: Location,
}

#[derive(Deserialize)]
struct Location {
    path: String,
    lines: Option<Lines>,
    positions: Option<Positions>,
}

#[derive(Deserialize)]
struct Lines {
    begin: Begin,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Begin {
    Line(u32),
    At { line: u32 },
}

#[derive(Deserialize)]
struct Positions {
    begin: Position,
}

#[derive(Deserialize)]
struct Position {
    line: u32,
    column: Option<u32>,
}

fn severity(word: Option<&str>) -> Severity {
    match word {
        Some("minor") => Severity::Info,
        _ => Severity::Warning,
    }
}

fn place(loc: &Location) -> (u32, Option<u32>) {
    if let Some(p) = &loc.positions {
        return (p.begin.line.max(1), p.begin.column.filter(|c| *c > 0));
    }
    match loc.lines.as_ref().map(|l| &l.begin) {
        Some(Begin::Line(n) | Begin::At { line: n }) => ((*n).max(1), None),
        None => (1, None),
    }
}

pub(super) fn parse(stdout: &[u8], root_rel: &Path) -> Result<Vec<Diagnostic>, Error> {
    let items: Vec<Item> =
        serde_json::from_slice(stdout).map_err(|e| parse_error(Tool::AnsibleLint, e))?;
    Ok(items
        .into_iter()
        .map(|i| {
            let (line, col) = place(&i.location);
            Diagnostic {
                path: repo_path(root_rel, &i.location.path),
                line,
                col,
                severity: severity(i.severity.as_deref()),
                tool: Tool::AnsibleLint,
                code: i.check_name,
                message: i.description,
                url: i.url.filter(|u| !u.is_empty()),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{ANSIBLE_CLEAN, ANSIBLE_FINDINGS};
    use super::*;

    #[test]
    fn every_record_of_the_findings_capture_is_read() {
        let found = parse(ANSIBLE_FINDINGS, Path::new("")).unwrap();
        assert_eq!(found.len(), 37);
        let infos = found
            .iter()
            .filter(|d| d.severity == Severity::Info)
            .count();
        assert_eq!(infos, 2);
        assert!(
            found
                .iter()
                .all(|d| d.tool == Tool::AnsibleLint && d.line >= 1)
        );
        assert!(
            found
                .iter()
                .all(|d| !d.code.is_empty() && !d.message.is_empty())
        );
    }

    #[test]
    fn the_lines_shape_gives_a_line_and_no_column() {
        let found = parse(ANSIBLE_FINDINGS, Path::new("")).unwrap();
        let first = &found[0];
        assert_eq!(first.path, Path::new("global_vars/vars.yml"));
        assert_eq!((first.line, first.col), (8, None));
        assert_eq!(first.code, "yaml[comments]");
        assert_eq!(first.message, "Missing starting space in comment");
        assert_eq!(first.severity, Severity::Warning);
        assert!(first.url.as_deref().is_some_and(|u| u.contains("yaml")));
        let last = found.last().unwrap();
        assert_eq!(
            last.path,
            Path::new("roles/metrics_agent_install/tasks/main.yml")
        );
        assert_eq!((last.line, last.code.as_str()), (90, "risky-octal"));
    }

    #[test]
    fn the_positions_shape_gives_a_line_and_a_column() {
        let found = parse(ANSIBLE_FINDINGS, Path::new("")).unwrap();
        let hit = found
            .iter()
            .find(|d| d.path == Path::new("roles/shell_tuning/tasks/main.yml") && d.line == 7)
            .unwrap();
        assert_eq!((hit.col, hit.code.as_str()), (Some(3), "fqcn[action-core]"));
        assert_eq!(found.iter().filter(|d| d.col.is_some()).count(), 9);
    }

    #[test]
    fn minor_findings_are_information() {
        let found = parse(ANSIBLE_FINDINGS, Path::new("")).unwrap();
        let minor: Vec<&str> = found
            .iter()
            .filter(|d| d.severity == Severity::Info)
            .map(|d| d.code.as_str())
            .collect();
        assert_eq!(minor, ["jinja[spacing]", "complexity[tasks]"]);
    }

    #[test]
    fn a_clean_capture_has_no_findings() {
        assert!(parse(ANSIBLE_CLEAN, Path::new("")).unwrap().is_empty());
    }

    #[test]
    fn severity_words_map() {
        assert_eq!(severity(Some("major")), Severity::Warning);
        assert_eq!(severity(Some("minor")), Severity::Info);
        assert_eq!(severity(Some("blocker")), Severity::Warning);
        assert_eq!(severity(None), Severity::Warning);
    }

    #[test]
    fn a_location_without_lines_falls_back_to_line_one() {
        let loc = Location {
            path: "a.yml".into(),
            lines: None,
            positions: None,
        };
        assert_eq!(place(&loc), (1, None));
        let at = Location {
            path: "a.yml".into(),
            lines: Some(Lines {
                begin: Begin::At { line: 4 },
            }),
            positions: None,
        };
        assert_eq!(place(&at), (4, None));
    }

    #[test]
    fn output_that_is_not_json_is_an_error_naming_the_tool() {
        for bad in [&ANSIBLE_FINDINGS[..60], b"".as_slice()] {
            let e = parse(bad, Path::new("")).unwrap_err();
            assert!(e.to_string().starts_with("cannot read ansible-lint output"));
        }
    }
}
