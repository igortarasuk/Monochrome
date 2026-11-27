use std::path::Path;
use std::sync::Arc;

use mono_core::diagnostics::{Diagnostic, Severity};
use mono_core::domain::SessionId;
use mono_core::store::sessions;
use serde_json::{Map, Value, json};

use super::{State, field, with_store};
use crate::rpc::proto::RpcError;

pub(super) const SHOWN_MAX: usize = 200;
pub(super) const NOT_LINTED: &str = "Monochrome has not linted this project yet in this run; \
     linters run from the project page (tflint, ansible-lint, golangci-lint, govulncheck)";

pub(super) async fn report(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let session: Option<SessionId> = field(p, "session")?;
    let paths: Vec<String> = field::<Option<Vec<String>>>(p, "paths")?.unwrap_or_default();
    let session = session.ok_or_else(|| RpcError::refused("lint_report needs a session"))?;
    let cache = state
        .diagnostics
        .clone()
        .ok_or_else(|| RpcError::internal("the diagnostics cache is not wired"))?;
    with_store(state, move |s| {
        let repo = sessions::repo_of(s.conn(), session)?
            .ok_or_else(|| RpcError::refused("the session has no project"))?;
        let Some((_, found)) = cache.latest(repo) else {
            return Ok(json!({ "diagnostics": [], "total": 0, "note": NOT_LINTED }));
        };
        Ok(shown(&found, &paths))
    })
    .await
}

pub(super) fn shown(found: &[Diagnostic], paths: &[String]) -> Value {
    let picked: Vec<&Diagnostic> = found
        .iter()
        .filter(|d| paths.is_empty() || paths.iter().any(|p| about(&d.path, p)))
        .collect();
    let total = picked.len();
    let rows: Vec<Value> = picked.iter().take(SHOWN_MAX).map(|d| row(d)).collect();
    let mut out = json!({ "diagnostics": rows, "total": total });
    if total > SHOWN_MAX {
        out["note"] = json!(format!(
            "showing {SHOWN_MAX} of {total}; pass paths to narrow"
        ));
    }
    out
}

fn row(d: &Diagnostic) -> Value {
    json!({
        "tool": d.tool.binary(),
        "rule": d.code,
        "severity": match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        },
        "path": d.path.to_string_lossy(),
        "line": d.line,
        "col": d.col,
        "message": d.message,
        "url": d.url,
    })
}

fn about(diag: &Path, asked: &str) -> bool {
    let asked = asked.trim_end_matches('/');
    let asked = Path::new(asked.strip_prefix("./").unwrap_or(asked));
    if asked.as_os_str().is_empty() {
        return true;
    }
    diag.starts_with(asked) || (asked.is_absolute() && asked.ends_with(diag))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use mono_core::diagnostics::Tool;

    use super::*;

    fn diag(path: &str, tool: Tool) -> Diagnostic {
        Diagnostic {
            path: PathBuf::from(path),
            line: 3,
            col: Some(1),
            severity: Severity::Warning,
            tool,
            code: "terraform_unused_declarations".into(),
            message: "variable \"x\" is declared but not used".into(),
            url: None,
        }
    }

    #[test]
    fn each_diagnostic_names_the_tool_and_rule_that_raised_it() {
        let v = shown(&[diag("infra/main.tf", Tool::Tflint)], &[]);
        assert_eq!(v["total"], 1);
        assert_eq!(v["diagnostics"][0]["tool"], "tflint");
        assert_eq!(v["diagnostics"][0]["rule"], "terraform_unused_declarations");
        assert_eq!(v["diagnostics"][0]["severity"], "warning");
    }

    #[test]
    fn paths_narrow_by_directory_file_or_absolute_path() {
        let all = [
            diag("infra/main.tf", Tool::Tflint),
            diag("cmd/app/main.go", Tool::GolangciLint),
        ];
        let n = |paths: &[&str]| {
            let owned: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
            shown(&all, &owned)["total"].as_u64().unwrap()
        };
        assert_eq!(n(&["infra/"]), 1);
        assert_eq!(n(&["./cmd/app/main.go"]), 1);
        assert_eq!(n(&["/home/me/repo/cmd/app/main.go"]), 1);
        assert_eq!(n(&["docs"]), 0);
        assert_eq!(n(&[]), 2);
    }
}
