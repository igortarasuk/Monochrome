use serde_json::{Map, Value, json};

pub const PROTOCOL: u32 = 4;

pub const MAX_LINE: usize = 1024 * 1024;

pub const SESSION: &str = "session";
pub const TOKEN: &str = "token";

pub const SOCKET_ENV: &str = "MONOCHROME_SOCKET";
pub const SESSION_ENV: &str = "MONOCHROME_SESSION";

pub mod code {
    pub const PARSE: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL: i64 = -32603;
    pub const REFUSED: i64 = -32000;
    pub const NOT_IMPLEMENTED: i64 = -32001;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn parse() -> Self {
        Self::new(code::PARSE, "parse error: the line is not JSON")
    }

    pub fn invalid_request(why: &str) -> Self {
        Self::new(code::INVALID_REQUEST, format!("invalid request: {why}"))
    }

    pub fn method_not_found() -> Self {
        Self::new(code::METHOD_NOT_FOUND, "method not found")
    }

    pub fn invalid_params(why: &str) -> Self {
        Self::new(code::INVALID_PARAMS, format!("invalid params: {why}"))
    }

    pub fn internal(why: &str) -> Self {
        Self::new(code::INTERNAL, format!("internal error: {why}"))
    }

    pub fn refused(why: &str) -> Self {
        Self::new(code::REFUSED, format!("refused: {why}"))
    }

    pub fn not_implemented(method: &'static str) -> Self {
        Self::new(
            code::NOT_IMPLEMENTED,
            format!("{method} is not implemented yet"),
        )
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (code {})", self.message, self.code)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Str,
    Id,
    Object,
    Objects,
    Strings,
    Int,
    Bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Method {
    pub name: &'static str,
    pub params: &'static [Param],
    pub ready: bool,
}

impl Method {
    pub fn takes_session(&self) -> bool {
        self.params.iter().any(|p| p.name == SESSION)
    }

    fn accepted(&self) -> impl Iterator<Item = &Param> {
        let proof = self.takes_session().then_some(&PROOF);
        self.params.iter().chain(proof)
    }
}

const PROOF: Param = opt(TOKEN, Kind::Str);

const fn req(name: &'static str, kind: Kind) -> Param {
    Param {
        name,
        kind,
        required: true,
    }
}

const fn opt(name: &'static str, kind: Kind) -> Param {
    Param {
        name,
        kind,
        required: false,
    }
}

const fn ready(name: &'static str, params: &'static [Param]) -> Method {
    Method {
        name,
        params,
        ready: true,
    }
}

const fn later(name: &'static str, params: &'static [Param]) -> Method {
    Method {
        name,
        params,
        ready: false,
    }
}

pub const METHODS: &[Method] = &[
    ready("version", &[]),
    ready("task.get", &[req("id", Kind::Id)]),
    ready("task.list", &[]),
    ready("task.children", &[req("id", Kind::Id)]),
    ready(
        "task.note",
        &[
            req("task", Kind::Id),
            req("text", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "task.stage",
        &[
            req("workstream", Kind::Id),
            req("stage", Kind::Str),
            opt("note", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "task.create_child",
        &[
            req("parent", Kind::Id),
            req("title", Kind::Str),
            req("purpose", Kind::Str),
        ],
    ),
    ready("git.state", &[req("repo", Kind::Str)]),
    ready(
        "git.branch_for_task",
        &[
            req("task", Kind::Id),
            req("repo", Kind::Str),
            opt("name", Kind::Str),
            opt("from", Kind::Str),
        ],
    ),
    ready("skill.list", &[opt("session", Kind::Id)]),
    ready(
        "skill.get",
        &[
            req("name", Kind::Str),
            opt("repo", Kind::Id),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "skill.propose",
        &[
            req("name", Kind::Str),
            req("body", Kind::Str),
            req("sources", Kind::Objects),
            opt("repo", Kind::Id),
            opt("audience", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready("infra.find", &[req("query", Kind::Str)]),
    ready("infra.get", &[req("id", Kind::Id)]),
    ready(
        "infra.upsert",
        &[req("node", Kind::Object), opt("session", Kind::Id)],
    ),
    later("infra.check", &[req("id", Kind::Id)]),
    ready("infra.tools", &[opt("session", Kind::Id)]),
    ready(
        "infra.call",
        &[
            req("tool", Kind::Str),
            req("method", Kind::Str),
            req("path", Kind::Str),
            opt("body", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "session.start",
        &[
            req("repo", Kind::Str),
            req("prompt", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "session.wait",
        &[
            req("id", Kind::Int),
            opt("timeout", Kind::Int),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "session.result",
        &[req("id", Kind::Int), opt("session", Kind::Id)],
    ),
    ready(
        "report.append",
        &[
            req("repo", Kind::Str),
            req("text", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready("secret.list", &[opt("session", Kind::Id)]),
    ready(
        "secret.run",
        &[
            req("name", Kind::Str),
            req("env_var", Kind::Str),
            req("argv", Kind::Strings),
            opt("as_file", Kind::Bool),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "secret.reveal",
        &[
            req("name", Kind::Str),
            opt("session", Kind::Id),
            opt("into", Kind::Str),
        ],
    ),
    ready(
        "audit.search",
        &[req("query", Kind::Str), opt("filters", Kind::Object)],
    ),
    ready(
        "audit.explain",
        &[req("path", Kind::Str), opt("filters", Kind::Object)],
    ),
    ready(
        "note.write",
        &[
            req("kind", Kind::Str),
            req("text", Kind::Str),
            opt("paths", Kind::Strings),
            opt("audience", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "memory.search",
        &[
            req("query", Kind::Str),
            opt("paths", Kind::Strings),
            opt("limit", Kind::Int),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "code.search",
        &[
            req("query", Kind::Str),
            opt("path", Kind::Str),
            opt("limit", Kind::Int),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "code.note",
        &[
            req("path", Kind::Str),
            opt("symbol", Kind::Str),
            req("text", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "code.calls",
        &[
            req("name", Kind::Str),
            opt("path", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "lint.report",
        &[opt("paths", Kind::Strings), opt("session", Kind::Id)],
    ),
    ready("linear.catalog", &[]),
    ready("linear.sprint", &[opt("cycle", Kind::Str)]),
    ready("linear.issue", &[req("id", Kind::Str)]),
    ready("linear.create", LINEAR_CREATE),
    ready("linear.update", LINEAR_UPDATE),
    ready(
        "linear.start",
        &[
            req("id", Kind::Str),
            opt("comment", Kind::Str),
            opt("due", Kind::Str),
        ],
    ),
    ready(
        "linear.close",
        &[
            req("id", Kind::Str),
            req("comment", Kind::Str),
            opt("keep_unchecked", Kind::Bool),
            opt("estimate", Kind::Int),
            opt("override_estimate", Kind::Bool),
        ],
    ),
    ready("slack.read", &[req("link", Kind::Str)]),
    ready(
        "slack.post",
        &[
            req("link", Kind::Str),
            req("text", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "linear.comment",
        &[req("id", Kind::Str), req("body", Kind::Str)],
    ),
    ready(
        "linear.tag",
        &[req("id", Kind::Str), opt("session", Kind::Id)],
    ),
    ready(
        "linear.plan",
        &[
            req("items", Kind::Objects),
            opt("cycle", Kind::Str),
            opt("session", Kind::Id),
        ],
    ),
    ready(
        "linear.hygiene",
        &[
            opt("assignee", Kind::Str),
            opt("days", Kind::Int),
            opt("cycle", Kind::Str),
            opt("threshold", Kind::Int),
            opt("session", Kind::Id),
        ],
    ),
];

const LINEAR_CREATE: &[Param] = &[
    req("title", Kind::Str),
    opt("description", Kind::Str),
    opt("parent", Kind::Str),
    opt("state", Kind::Str),
    opt("project", Kind::Str),
    opt("labels", Kind::Strings),
    opt("assignee", Kind::Str),
    opt("estimate", Kind::Int),
    opt("priority", Kind::Str),
    opt("due", Kind::Str),
    opt("cycle", Kind::Str),
    opt("session", Kind::Id),
];

const LINEAR_UPDATE: &[Param] = &[
    req("id", Kind::Str),
    opt("title", Kind::Str),
    opt("description", Kind::Str),
    opt("parent", Kind::Str),
    opt("state", Kind::Str),
    opt("project", Kind::Str),
    opt("labels", Kind::Strings),
    opt("assignee", Kind::Str),
    opt("estimate", Kind::Int),
    opt("override_estimate", Kind::Bool),
    opt("priority", Kind::Str),
    opt("due", Kind::Str),
    opt("cycle", Kind::Str),
];

pub const INTERNAL: &[Method] = &[
    ready("app.quick", &[opt("text", Kind::Str)]),
    ready("app.show", &[]),
];

pub fn method(name: &str) -> Option<&'static Method> {
    METHODS.iter().chain(INTERNAL).find(|m| m.name == name)
}

fn fits(kind: Kind, value: &Value) -> bool {
    match kind {
        Kind::Str => value.is_string(),
        Kind::Id => {
            value.is_string()
                && serde_json::from_value::<mono_core::domain::TaskId>(value.clone()).is_ok()
        }
        Kind::Object => value.is_object(),
        Kind::Objects => value
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_object)),
        Kind::Strings => value
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string)),
        Kind::Int => value.is_i64(),
        Kind::Bool => value.is_boolean(),
    }
}

pub(crate) fn check_params(spec: &Method, params: &Map<String, Value>) -> Result<(), RpcError> {
    if let Some(key) = params
        .keys()
        .find(|k| !spec.accepted().any(|p| p.name == k.as_str()))
    {
        return Err(RpcError::invalid_params(&format!(
            "unknown parameter `{}`",
            clip(key)
        )));
    }
    for p in spec.accepted() {
        match params.get(p.name) {
            None | Some(Value::Null) if p.required => {
                return Err(RpcError::invalid_params(&format!(
                    "missing parameter `{}`",
                    p.name
                )));
            }
            Some(v) if !v.is_null() && !fits(p.kind, v) => {
                return Err(RpcError::invalid_params(&format!(
                    "parameter `{}` must be {}",
                    p.name,
                    describe(p.kind)
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

fn describe(kind: Kind) -> &'static str {
    match kind {
        Kind::Str => "a string",
        Kind::Id => "a UUID string",
        Kind::Object => "an object",
        Kind::Objects => "an array of objects",
        Kind::Strings => "an array of strings",
        Kind::Int => "an integer",
        Kind::Bool => "true or false",
    }
}

fn clip(text: &str) -> String {
    text.chars().take(64).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Request {
    pub(crate) id: Value,
    pub(crate) method: String,
    pub(crate) params: Map<String, Value>,
}

pub(crate) fn parse_request(line: &[u8]) -> Result<Request, (Value, RpcError)> {
    let value: Value =
        serde_json::from_slice(line).map_err(|_| (Value::Null, RpcError::parse()))?;
    let Value::Object(mut obj) = value else {
        return Err((Value::Null, RpcError::invalid_request("not an object")));
    };
    let Some(id @ (Value::Number(_) | Value::String(_))) = obj.remove("id") else {
        return Err((
            Value::Null,
            RpcError::invalid_request("`id` must be a number or a string"),
        ));
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err((id, RpcError::invalid_request("`jsonrpc` must be \"2.0\"")));
    }
    let Some(Value::String(method)) = obj.remove("method") else {
        return Err((id, RpcError::invalid_request("`method` must be a string")));
    };
    let params = match obj.remove("params") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(p)) => p,
        Some(_) => {
            return Err((id, RpcError::invalid_params("`params` must be an object")));
        }
    };
    Ok(Request { id, method, params })
}

pub(crate) fn encode_response(id: &Value, outcome: &Result<Value, RpcError>) -> Vec<u8> {
    let body = match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": e.code, "message": e.message},
        }),
    };
    line(&body)
}

pub fn encode_request(id: u64, method: &str, params: &Value) -> Vec<u8> {
    line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
}

fn line(body: &Value) -> Vec<u8> {
    let mut out = body.to_string().into_bytes();
    out.push(b'\n');
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub id: Value,
    pub outcome: Result<Value, RpcError>,
}

pub fn parse_response(line: &[u8]) -> Result<Response, String> {
    let value: Value = serde_json::from_slice(line).map_err(|e| format!("not JSON: {e}"))?;
    let Value::Object(mut obj) = value else {
        return Err("not an object".into());
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err("`jsonrpc` is not \"2.0\"".into());
    }
    let id = obj.remove("id").unwrap_or(Value::Null);
    let outcome = match (obj.remove("result"), obj.remove("error")) {
        (Some(result), None) => Ok(result),
        (None, Some(error)) => {
            let code = error.get("code").and_then(Value::as_i64);
            let message = error.get("message").and_then(Value::as_str);
            match (code, message) {
                (Some(code), Some(message)) => Err(RpcError::new(code, message)),
                _ => return Err("malformed error object".into()),
            }
        }
        _ => return Err("needs exactly one of `result` and `error`".into()),
    };
    Ok(Response { id, outcome })
}

#[cfg(test)]
mod tests;
