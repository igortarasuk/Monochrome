use std::path::Path;

use serde::Deserialize;

use super::{Diagnostic, Error, Severity, Tool, parse_error, repo_path, reported};

#[derive(Deserialize)]
struct Doc {
    issues: Option<Vec<Issue>>,
    errors: Option<Vec<Problem>>,
}

#[derive(Deserialize)]
struct Problem {
    message: String,
}

#[derive(Deserialize)]
struct Issue {
    rule: Rule,
    message: String,
    range: Range,
}

#[derive(Deserialize)]
struct Rule {
    name: String,
    severity: String,
    link: Option<String>,
}

#[derive(Deserialize)]
struct Range {
    filename: String,
    start: Start,
}

#[derive(Deserialize)]
struct Start {
    line: u32,
    column: u32,
}

fn severity(word: &str) -> Severity {
    match word {
        "error" => Severity::Error,
        "notice" => Severity::Info,
        _ => Severity::Warning,
    }
}

pub(super) fn parse(stdout: &[u8], root_rel: &Path) -> Result<Vec<Diagnostic>, Error> {
    let doc: Doc = serde_json::from_slice(stdout).map_err(|e| parse_error(Tool::Tflint, e))?;
    if let Some(first) = doc.errors.as_deref().and_then(<[Problem]>::first) {
        return Err(reported(Tool::Tflint, &first.message));
    }
    Ok(doc
        .issues
        .unwrap_or_default()
        .into_iter()
        .map(|i| Diagnostic {
            path: repo_path(root_rel, &i.range.filename),
            line: i.range.start.line.max(1),
            col: Some(i.range.start.column).filter(|c| *c > 0),
            severity: severity(&i.rule.severity),
            tool: Tool::Tflint,
            code: i.rule.name,
            message: i.message,
            url: i.rule.link.filter(|l| !l.is_empty()),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{TFLINT_CLEAN, TFLINT_ERRORS, TFLINT_FINDINGS};
    use super::*;

    #[test]
    fn every_record_of_the_findings_capture_is_read() {
        let found = parse(TFLINT_FINDINGS, Path::new("")).unwrap();
        assert_eq!(found.len(), 3);
        let first = &found[0];
        assert_eq!(
            first.path,
            Path::new("environments/reference/04-secrets/variables.tf")
        );
        assert_eq!((first.line, first.col), (11, Some(1)));
        assert_eq!(first.code, "terraform_unused_declarations");
        assert_eq!(first.severity, Severity::Warning);
        assert_eq!(first.tool, Tool::Tflint);
        assert!(first.message.contains("cluster_prefix"));
        assert!(
            first
                .url
                .as_deref()
                .is_some_and(|u| u.starts_with("https://"))
        );
        let last = &found[2];
        assert_eq!(last.path, Path::new("modules/network/variables.tf"));
        assert_eq!((last.line, last.col), (77, Some(1)));
        assert!(last.message.contains("common_labels"));
    }

    #[test]
    fn a_reported_error_is_not_a_clean_run() {
        let e = parse(TFLINT_ERRORS, Path::new("")).unwrap_err();
        let text = e.to_string();
        assert!(text.starts_with("tflint reported: Failed to run in ."));
        assert!(text.contains("Plugin \"nosuch\" not found"));
        assert!(!text.contains('\n'));
    }

    #[test]
    fn a_clean_capture_has_no_findings() {
        assert!(parse(TFLINT_CLEAN, Path::new("")).unwrap().is_empty());
    }

    #[test]
    fn the_module_prefix_is_put_in_front_of_paths() {
        let found = parse(TFLINT_FINDINGS, Path::new("infra")).unwrap();
        assert_eq!(
            found[1].path,
            Path::new("infra/modules/network/variables.tf")
        );
    }

    #[test]
    fn severity_words_map_and_unknown_is_a_warning() {
        assert_eq!(severity("error"), Severity::Error);
        assert_eq!(severity("warning"), Severity::Warning);
        assert_eq!(severity("notice"), Severity::Info);
        assert_eq!(severity("other"), Severity::Warning);
    }

    #[test]
    fn output_that_is_not_json_is_an_error_naming_the_tool() {
        let cut = &TFLINT_FINDINGS[..40];
        for bad in [cut, b"".as_slice()] {
            let e = parse(bad, Path::new("")).unwrap_err();
            assert!(e.to_string().starts_with("cannot read tflint output"));
        }
    }
}
