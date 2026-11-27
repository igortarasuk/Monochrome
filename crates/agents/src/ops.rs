use std::path::Path;

use mono_core::domain::{Tool, ToolKind};
use serde_json::{Map, Value, json};

pub mod wrap;

pub const NAME_MAX: usize = 40;
const OWN: &str = "monochrome";
pub const NOTE_WRITE_CALL: &str = "mcp__monochrome__note_write";

pub fn problem(t: &Tool) -> Option<&'static str> {
    let name = t.name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX {
        return Some("a tool needs a name of 1 to 40 characters");
    }
    match t.kind {
        ToolKind::McpStdio if !Path::new(&t.target).is_absolute() => {
            return Some("an MCP command must be an absolute path");
        }
        ToolKind::McpHttp | ToolKind::HttpApi if !web_url(&t.target) => {
            return Some("a URL must be https, or http to localhost");
        }
        ToolKind::McpHttp | ToolKind::HttpApi if userinfo(&t.target) => {
            return Some("a URL may not hold a user or password; bind a secret instead");
        }
        _ => {}
    }
    if t.rpc_reads.is_some() && t.kind != ToolKind::HttpApi {
        return Some("only an HTTP API can be JSON-RPC");
    }
    for s in &t.secrets {
        if s.name.trim().is_empty() {
            return Some("a secret needs its vault name");
        }
        let ok = match t.kind {
            ToolKind::McpStdio => crate::broker::gate::check_env_var(&s.var, &[]).is_ok(),
            ToolKind::McpHttp | ToolKind::HttpApi => header_name(&s.var),
        };
        if !ok {
            return Some("a secret goes to an env variable (stdio) or a header (HTTP)");
        }
        if t.kind != ToolKind::McpStdio && !crate::proxy::record::credential(&s.var) {
            return Some(
                "a secret header needs a name the audit masks: Authorization, X-Api-Key, \
                 or one with token, secret, key or auth",
            );
        }
    }
    None
}

fn web_url(url: &str) -> bool {
    let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"];
    url.starts_with("https://") && url.len() > "https://".len()
        || local.iter().any(|l| {
            url.strip_prefix(l)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        })
}

fn userinfo(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#'])
        .next()
        .is_some_and(|a| a.contains('@'))
}

fn header_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn server_key(name: &str) -> String {
    let key: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    if key == OWN {
        format!("{OWN}-tool")
    } else {
        key
    }
}

pub fn mcp_config(monochrome: Option<&Path>, session: Option<&str>, tools: &[Tool]) -> String {
    let mut servers = Map::new();
    if let Some(bin) = monochrome {
        let mut args = vec![json!("mcp")];
        if let Some(id) = session {
            args.extend([json!("--session"), json!(id)]);
        }
        let own = json!({"command": bin.to_string_lossy(), "args": args});
        servers.insert(OWN.into(), own);
    }
    for t in tools.iter().filter(|t| t.enabled && problem(t).is_none()) {
        let key = server_key(&t.name);
        if servers.contains_key(&key) {
            continue;
        }
        if let Some(entry) = server(t, monochrome, session) {
            servers.insert(key, entry);
        }
    }
    json!({ "mcpServers": servers }).to_string()
}

fn server(t: &Tool, monochrome: Option<&Path>, session: Option<&str>) -> Option<Value> {
    let broker = monochrome.zip(session);
    match t.kind {
        ToolKind::HttpApi => None,
        ToolKind::McpStdio if t.secrets.is_empty() => {
            Some(json!({"command": t.target, "args": t.args}))
        }
        ToolKind::McpStdio => {
            let (bin, id) = broker?;
            let mut args = vec!["tool-exec".to_owned(), "--session".into(), id.into()];
            for s in &t.secrets {
                if s.env {
                    args.extend(["--env".to_owned(), format!("{}={}", s.var, s.name)]);
                } else {
                    args.extend(["--deny".to_owned(), s.name.clone()]);
                }
            }
            args.push("--".into());
            args.push(t.target.clone());
            args.extend(t.args.iter().cloned());
            Some(json!({"command": bin.to_string_lossy(), "args": args}))
        }
        ToolKind::McpHttp if t.secrets.is_empty() => Some(json!({"type": "http", "url": t.target})),
        ToolKind::McpHttp => {
            let (bin, id) = broker?;
            let mut helper = format!(
                "{} tool-headers --session {}",
                quote(&bin.to_string_lossy()),
                quote(id)
            );
            for s in &t.secrets {
                helper.push_str(" --header ");
                helper.push_str(&quote(&format!("{}={}", s.var, s.name)));
            }
            Some(json!({"type": "http", "url": t.target, "headersHelper": helper}))
        }
    }
}

pub(crate) fn verb(method: &str) -> Option<(String, bool)> {
    let m = method.trim().to_ascii_uppercase();
    let read = match m.as_str() {
        "GET" | "HEAD" | "OPTIONS" => true,
        "POST" | "PUT" | "PATCH" | "DELETE" => false,
        _ => return None,
    };
    Some((m, read))
}

pub(crate) fn join_url(base: &str, path: &str) -> Result<String, &'static str> {
    if !path.starts_with('/') || path.starts_with("//") {
        return Err("`path` must start with one /");
    }
    let route = path.split(['?', '#']).next().unwrap_or_default();
    if route.split('/').any(|seg| seg == ".." || seg == ".") || path.contains('\\') {
        return Err("`path` may not hold . or .. segments");
    }
    let low = route.to_ascii_lowercase();
    if ["%2e", "%2f", "%5c"].iter().any(|e| low.contains(e)) {
        return Err("`path` may not encode dots or slashes");
    }
    if path.chars().any(char::is_control) || path.contains(' ') {
        return Err("`path` may not hold spaces or control characters");
    }
    Ok(format!("{}{path}", base.trim_end_matches('/')))
}

pub(crate) fn rpc_read(patterns: &[String], body: Option<&str>) -> bool {
    let Some(v) = body.and_then(|b| serde_json::from_str::<Value>(b).ok()) else {
        return false;
    };
    let calls: Vec<&Value> = match &v {
        Value::Array(all) if !all.is_empty() => all.iter().collect(),
        Value::Object(_) => vec![&v],
        _ => return false,
    };
    calls.iter().all(|c| {
        c.get("method")
            .and_then(Value::as_str)
            .is_some_and(|m| patterns.iter().any(|p| glob(p, m)))
    })
}

pub(crate) fn rpc_methods(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let calls: Vec<&Value> = match &v {
        Value::Array(all) => all.iter().collect(),
        other => vec![other],
    };
    let mut seen: Vec<(String, usize)> = Vec::new();
    for m in calls.iter().filter_map(|c| c.get("method")?.as_str()) {
        let m = mono_core::redact::redact_text(&m.chars().take(80).collect::<String>());
        match seen.iter_mut().find(|(n, _)| *n == m) {
            Some((_, n)) => *n += 1,
            None => seen.push((m, 1)),
        }
    }
    let parts: Vec<String> = seen.iter().map(|(m, n)| format!("{m} ×{n}")).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if parts.len() == 1 {
        return pattern == text;
    }
    if text.len() < first.len() + last.len() {
        return false;
    }
    let Some(mut rest) = text.strip_prefix(first).and_then(|t| t.strip_suffix(last)) else {
        return false;
    };
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(at) => rest = &rest[at + mid.len()..],
            None => return false,
        }
    }
    true
}

pub const RPC_READS: [&str; 2] = ["*.get", "apiinfo.version"];

pub fn last_result(transcript: &str) -> Option<String> {
    transcript.lines().rev().find_map(|line| {
        let v: Value = serde_json::from_str(line).ok()?;
        if v.get("type")?.as_str()? != "result" {
            return None;
        }
        v.get("result")?.as_str().map(str::to_owned)
    })
}

pub fn parse_offset(text: &str) -> Option<time::UtcOffset> {
    let t = text.trim();
    let (sign, digits) = match t.as_bytes().first()? {
        b'+' => (1, &t[1..]),
        b'-' => (-1, &t[1..]),
        _ => return None,
    };
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: i8 = digits[..2].parse().ok()?;
    let m: i8 = digits[2..].parse().ok()?;
    time::UtcOffset::from_hms(sign * h, sign * m, 0).ok()
}

pub fn local_offset(path_env: &str, tz: Option<&str>) -> Option<time::UtcOffset> {
    let binary = crate::broker::child::resolve("date", path_env).ok()?;
    let args = ["+%z".to_owned()];
    let mut env = vec![("LC_ALL", "C")];
    if let Some(tz) = tz {
        env.push(("TZ", tz));
    }
    let spec = crate::broker::child::Spec {
        binary: &binary,
        args: &args,
        cwd: Path::new("/"),
        env,
        deadline: Some(std::time::Duration::from_secs(5)),
        stop: None,
        keep: 64,
    };
    let raw = crate::broker::child::run(&spec).ok()?;
    parse_offset(&String::from_utf8_lossy(&raw.stdout))
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests;
