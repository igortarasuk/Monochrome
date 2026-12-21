use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Diagnostic, Error, Severity, Tool, parse_error, repo_path};

const VULN_URL: &str = "https://pkg.go.dev/vuln/";

#[derive(Deserialize)]
struct Message {
    config: Option<Config>,
    osv: Option<Osv>,
    finding: Option<Finding>,
}

#[derive(Deserialize)]
struct Config {
    go_version: Option<String>,
}

#[derive(Deserialize)]
struct Osv {
    id: String,
    #[serde(default)]
    summary: String,
}

#[derive(Deserialize)]
struct Finding {
    osv: String,
    fixed_version: Option<String>,
    #[serde(default)]
    trace: Vec<Frame>,
}

#[derive(Deserialize)]
struct Frame {
    version: Option<String>,
    function: Option<String>,
    position: Option<Position>,
}

#[derive(Deserialize)]
struct Position {
    #[serde(default)]
    filename: String,
    #[serde(default)]
    line: u32,
    #[serde(default)]
    column: u32,
}

fn called(f: &Finding) -> bool {
    f.trace.first().is_some_and(|t| t.function.is_some())
}

fn own_call(f: &Finding) -> Option<&Position> {
    f.trace
        .iter()
        .filter(|t| t.version.is_none())
        .filter_map(|t| t.position.as_ref())
        .find(|p| !p.filename.is_empty())
}

fn message(summary: Option<&String>, fixed: Option<&str>) -> String {
    let what = summary
        .filter(|s| !s.is_empty())
        .map_or("known vulnerability", String::as_str);
    match fixed {
        Some(v) => format!("{what}; fixed in {v}"),
        None => format!("{what}; no fixed version"),
    }
}

fn stated_go(module: &str) -> Option<(String, u32)> {
    let mut go = None;
    let mut toolchain = None;
    for (n, line) in (1u32..).zip(module.lines()) {
        match line.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["go", v] => go = Some((format!("go{v}"), n)),
            ["toolchain", v] => toolchain = Some(((*v).to_owned(), n)),
            _ => {}
        }
    }
    toolchain.or(go)
}

fn version_note(module: &str, checked: &str, gomod: PathBuf) -> Option<Diagnostic> {
    let (stated, line) = stated_go(module)?;
    if checked == stated || checked == format!("{stated}.0") {
        return None;
    }
    Some(Diagnostic {
        path: gomod,
        line,
        col: None,
        severity: Severity::Info,
        tool: Tool::Govulncheck,
        code: "go-version".to_owned(),
        message: format!(
            "the standard library was checked as {checked}, not {stated}; its findings for {stated} may differ"
        ),
        url: None,
    })
}

pub(super) fn parse(
    stdout: &[u8],
    repo_root: &Path,
    root_rel: &Path,
) -> Result<Vec<Diagnostic>, Error> {
    let mut summaries = HashMap::new();
    let mut findings = Vec::new();
    let mut checked = None;
    let mut any = false;
    for m in serde_json::Deserializer::from_slice(stdout).into_iter::<Message>() {
        let m = m.map_err(|e| parse_error(Tool::Govulncheck, e))?;
        any = true;
        if let Some(c) = m.config {
            checked = c.go_version;
        }
        if let Some(o) = m.osv {
            summaries.insert(o.id, o.summary);
        }
        if let Some(f) = m.finding {
            findings.push(f);
        }
    }
    if !any {
        return Err(parse_error(Tool::Govulncheck, "no output"));
    }
    let gomod = root_rel.join("go.mod");
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for f in findings.iter().filter(|f| called(f)) {
        let (path, line, col) = match own_call(f) {
            Some(p) => (
                repo_path(root_rel, &p.filename),
                p.line.max(1),
                Some(p.column).filter(|c| *c > 0),
            ),
            None => (gomod.clone(), 1, None),
        };
        if !seen.insert((f.osv.clone(), path.clone(), line)) {
            continue;
        }
        out.push(Diagnostic {
            path,
            line,
            col,
            severity: Severity::Error,
            tool: Tool::Govulncheck,
            code: f.osv.clone(),
            message: message(summaries.get(&f.osv), f.fixed_version.as_deref()),
            url: Some(format!("{VULN_URL}{}", f.osv)),
        });
    }
    let module = std::fs::read_to_string(repo_root.join(&gomod)).unwrap_or_default();
    out.extend(checked.and_then(|c| version_note(&module, &c, gomod)));
    Ok(out)
}

#[cfg(test)]
mod tests;
