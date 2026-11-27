use std::fmt;

use globset::GlobBuilder;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Key, Result, Scope, Setting, Settings};

pub(super) const ENV: Key<String> = Key::new(Setting::SessionEnv, empty_list);

fn empty_list() -> String {
    "[]".into()
}

pub const MASK_MIN: usize = 8;
const NAME_MAX: usize = 128;
const PLAIN_MAX: usize = 4096;
const RESERVED: [&str; 15] = [
    "PATH",
    "HOME",
    "SHELL",
    "TERM",
    "ENV",
    "BASH_ENV",
    "IFS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "XDG_RUNTIME_DIR",
    "TMPDIR",
];
const RESERVED_PREFIXES: [&str; 7] = [
    "LD_",
    "DYLD_",
    "ANTHROPIC_",
    "CLAUDE_",
    "MONOCHROME_",
    "NODE_",
    "GIT_",
];
const UNREADABLE: &str = "agents.env does not read: clear the list to start again";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvValue {
    Vault(String),
    Plain(String),
}

impl fmt::Debug for EnvValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvValue::Vault(name) => write!(f, "Vault({name:?})"),
            EnvValue::Plain(v) => write!(f, "Plain({} chars)", v.chars().count()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvKind {
    Public,
    Masked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Branches {
    Any,
    Only {
        #[serde(default)]
        default: bool,
        #[serde(default)]
        globs: Vec<String>,
    },
}

impl Branches {
    pub fn default_only() -> Self {
        Branches::Only {
            default: true,
            globs: Vec::new(),
        }
    }

    pub fn allows(&self, branch: Option<&str>, default: Option<&str>) -> bool {
        match self {
            Branches::Any => true,
            Branches::Only { default: d, globs } => branch.is_some_and(|b| {
                (*d && default == Some(b))
                    || globs
                        .iter()
                        .filter_map(|g| glob(g).ok())
                        .any(|m| m.is_match(b))
            }),
        }
    }

    #[must_use]
    pub fn with_branch(&self, branch: &str) -> Self {
        match self {
            Branches::Any => Branches::Any,
            Branches::Only { default, globs } => {
                let literal = escape_glob(branch);
                let mut globs = globs.clone();
                if !globs.contains(&literal) {
                    globs.push(literal);
                }
                Branches::Only {
                    default: *default,
                    globs,
                }
            }
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Branches::Any => "any branch".into(),
            Branches::Only { default, globs } => {
                let mut parts: Vec<&str> = Vec::new();
                if *default {
                    parts.push("default branch");
                }
                parts.extend(globs.iter().map(String::as_str));
                parts.join(", ")
            }
        }
    }

    fn check(&self) -> std::result::Result<(), String> {
        let Branches::Only { default, globs } = self else {
            return Ok(());
        };
        if !default && globs.is_empty() {
            return Err("names no branch: choose any branch, the default branch or globs".into());
        }
        for g in globs {
            if g.trim().is_empty() || glob(g).is_err() {
                return Err(format!("not a branch glob: {g}"));
            }
        }
        Ok(())
    }
}

fn escape_glob(branch: &str) -> String {
    let mut out = String::with_capacity(branch.len());
    for c in branch.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '{' | '}' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvVar {
    pub name: String,
    pub value: EnvValue,
    pub kind: EnvKind,
    pub branches: Branches,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    name: String,
    value: EnvValue,
    #[serde(default)]
    masked: bool,
    #[serde(default)]
    protected: bool,
}

impl From<Legacy> for EnvVar {
    fn from(l: Legacy) -> Self {
        Self {
            name: l.name,
            value: l.value,
            kind: if l.masked {
                EnvKind::Masked
            } else {
                EnvKind::Public
            },
            branches: if l.protected {
                Branches::default_only()
            } else {
                Branches::Any
            },
        }
    }
}

fn read_var(raw: &Value) -> Option<EnvVar> {
    serde_json::from_value::<EnvVar>(raw.clone())
        .ok()
        .or_else(|| {
            serde_json::from_value::<Legacy>(raw.clone())
                .ok()
                .map(EnvVar::from)
        })
}

pub fn maskable(value: &str) -> bool {
    let trimmed = value
        .strip_suffix("\r\n")
        .or_else(|| value.strip_suffix('\n'))
        .unwrap_or(value);
    trimmed.chars().count() >= MASK_MIN
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvRow {
    pub name: String,
    pub vault: Option<String>,
    pub value: Option<String>,
    pub kind: EnvKind,
    pub branches: Branches,
    pub short: bool,
    pub invalid: Option<String>,
}

impl From<&EnvVar> for EnvRow {
    fn from(v: &EnvVar) -> Self {
        let (vault, value) = match &v.value {
            EnvValue::Vault(n) => (Some(n.clone()), None),
            EnvValue::Plain(p) => (None, Some(p.clone())),
        };
        Self {
            name: v.name.clone(),
            short: value.as_deref().is_some_and(|p| !maskable(p)),
            vault,
            value,
            kind: v.kind,
            branches: v.branches.clone(),
            invalid: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Invalid {
    name: String,
    why: String,
    guarded: bool,
    raw: Value,
}

impl fmt::Debug for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invalid")
            .field("name", &self.name)
            .field("why", &self.why)
            .field("guarded", &self.guarded)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Valid(EnvVar),
    Invalid(Invalid),
}

impl Entry {
    fn name(&self) -> &str {
        match self {
            Entry::Valid(v) => &v.name,
            Entry::Invalid(i) => &i.name,
        }
    }

    fn raw(&self) -> Value {
        match self {
            Entry::Valid(v) => serde_json::to_value(v).unwrap_or(Value::Null),
            Entry::Invalid(i) => i.raw.clone(),
        }
    }
}

impl Entry {
    fn row(&self) -> EnvRow {
        match self {
            Entry::Valid(v) => EnvRow::from(v),
            Entry::Invalid(i) => EnvRow {
                name: i.name.clone(),
                vault: None,
                value: None,
                kind: if i.guarded {
                    EnvKind::Masked
                } else {
                    EnvKind::Public
                },
                branches: Branches::Any,
                short: false,
                invalid: Some(i.why.clone()),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvOp {
    Put(EnvVar),
    Remove(String),
    SetKind { name: String, kind: EnvKind },
    AllowBranch { name: String, branch: String },
    SetBranches { name: String, branches: Branches },
    Retarget { from: String, to: String },
    Clear,
}

pub fn check_name(name: &str) -> std::result::Result<(), String> {
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if !first_ok || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("a name has letters, digits and _, and does not start with a digit".into());
    }
    if name.len() > NAME_MAX {
        return Err(format!("a name has at most {NAME_MAX} characters"));
    }
    let upper = name.to_ascii_uppercase();
    if RESERVED.contains(&upper.as_str()) || RESERVED_PREFIXES.iter().any(|p| upper.starts_with(p))
    {
        return Err(format!("{name} is set by the session itself"));
    }
    Ok(())
}

pub fn check_var(v: &EnvVar) -> std::result::Result<(), String> {
    check_name(&v.name)?;
    let why = match &v.value {
        EnvValue::Vault(n) if n.trim().is_empty() => Some("names no vault entry"),
        EnvValue::Plain(_) if v.kind == EnvKind::Masked => {
            Some("a masked value is a secret: put it in the vault and name it")
        }
        EnvValue::Plain(p) if p.len() > PLAIN_MAX => Some("a plain value has at most 4 KiB"),
        EnvValue::Plain(p) if p.contains('\0') => Some("a value cannot hold a NUL"),
        _ => None,
    };
    if let Some(w) = why {
        return Err(format!("{}: {w}", v.name));
    }
    v.branches.check().map_err(|w| format!("{}: {w}", v.name))
}

pub fn check_list(vars: &[EnvVar]) -> std::result::Result<(), String> {
    for (i, v) in vars.iter().enumerate() {
        check_var(v)?;
        if vars[..i].iter().any(|w| w.name == v.name) {
            return Err(format!("{} is named twice", v.name));
        }
    }
    Ok(())
}

pub fn parse_env(text: &str) -> std::result::Result<Vec<EnvVar>, String> {
    let vars: Vec<EnvVar> = serde_json::from_str(text)
        .map_err(|e| format!("agents.env does not parse: line {}", e.line()))?;
    check_list(&vars).map_err(|e| format!("agents.env: {e}"))?;
    Ok(vars)
}

pub(super) fn parse_entries(text: &str) -> std::result::Result<Vec<Entry>, String> {
    let items: Vec<Value> = serde_json::from_str(text).map_err(|_| UNREADABLE.to_owned())?;
    let mut out: Vec<Entry> = Vec::with_capacity(items.len());
    for (i, raw) in items.into_iter().enumerate() {
        let name = raw.get("name").and_then(Value::as_str).map_or_else(
            || format!("entry {}", i + 1),
            |n| n.chars().take(NAME_MAX).collect(),
        );
        let guarded = guards(&raw);
        let why = match read_var(&raw) {
            None => format!("{name}: not a variable"),
            Some(v) => match check_var(&v) {
                Err(e) => e,
                Ok(())
                    if out
                        .iter()
                        .any(|e| matches!(e, Entry::Valid(w) if w.name == v.name)) =>
                {
                    format!("{} is named twice", v.name)
                }
                Ok(()) => {
                    out.push(Entry::Valid(v));
                    continue;
                }
            },
        };
        out.push(Entry::Invalid(Invalid {
            name,
            why,
            guarded,
            raw,
        }));
    }
    Ok(out)
}

pub(super) fn env_text(t: &str) -> std::result::Result<Value, String> {
    let vars = parse_env(t)?;
    serde_json::to_string(&vars)
        .map(Value::String)
        .map_err(crate::err::text)
}

fn guards(raw: &Value) -> bool {
    let set = |k: &str| !matches!(raw.get(k), None | Some(Value::Bool(false)));
    let public = match raw.get("kind") {
        None => true,
        Some(k) => k.as_str() == Some("public"),
    };
    let any = match raw.get("branches") {
        None => true,
        Some(b) => b.as_str() == Some("any"),
    };
    !raw.is_object() || set("masked") || set("protected") || !public || !any
}

fn glob(text: &str) -> std::result::Result<globset::GlobMatcher, ()> {
    GlobBuilder::new(text)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|_| ())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvLoad {
    pub vars: Vec<EnvVar>,
    pub own: Vec<String>,
    pub skipped: Vec<String>,
}

impl EnvLoad {
    pub fn scope_of(&self, name: &str, repo: Option<crate::domain::RepoId>) -> Scope {
        match repo {
            Some(id) if self.own.iter().any(|n| n == name) => Scope::Repo(id),
            _ => Scope::Global,
        }
    }
}

fn usable(
    entries: Vec<Entry>,
    skipped: &mut Vec<String>,
) -> std::result::Result<Vec<EnvVar>, String> {
    let mut out = Vec::new();
    for e in entries {
        match e {
            Entry::Valid(v) => out.push(v),
            Entry::Invalid(i) if i.guarded => {
                return Err(format!(
                    "session variable {}: it is masked or limited to some branches and does not pass, fix or remove it",
                    i.why
                ));
            }
            Entry::Invalid(i) => skipped.push(format!("session variable skipped: {}", i.why)),
        }
    }
    Ok(out)
}

fn apply_entries(
    mut entries: Vec<Entry>,
    op: EnvOp,
) -> std::result::Result<(Vec<Entry>, Option<EnvVar>), String> {
    match op {
        EnvOp::Clear => return Ok((Vec::new(), None)),
        EnvOp::Remove(name) => {
            let i = entries
                .iter()
                .position(|e| e.name() == name)
                .ok_or_else(|| format!("{name} is not set here"))?;
            entries.remove(i);
            return Ok((entries, None));
        }
        _ => {}
    }
    let mut list = Vec::with_capacity(entries.len());
    for e in entries {
        match e {
            Entry::Valid(v) => list.push(v),
            Entry::Invalid(i) => {
                return Err(format!(
                    "{}: remove the invalid entry before any other change",
                    i.why
                ));
            }
        }
    }
    let touched = match &op {
        EnvOp::Put(v) => Some(v.name.clone()),
        EnvOp::SetKind {
            name,
            kind: EnvKind::Masked,
        } => Some(name.clone()),
        _ => None,
    };
    apply_op(&mut list, op)?;
    let check = list
        .iter()
        .find(|v| touched.as_deref() == Some(v.name.as_str()) && v.kind == EnvKind::Masked)
        .cloned();
    Ok((list.into_iter().map(Entry::Valid).collect(), check))
}

fn stored(conn: &rusqlite::Connection, scope: &Scope) -> Result<Vec<Entry>> {
    let Some(text) = crate::store::settings::get_text(conn, &scope.text(), ENV.name)? else {
        return Ok(Vec::new());
    };
    let list: String =
        serde_json::from_str(&text).map_err(|_| super::Error::Invalid(UNREADABLE.into()))?;
    parse_entries(&list).map_err(super::Error::Invalid)
}

fn base(conn: &rusqlite::Connection, scope: &Scope, op: &EnvOp) -> Result<Vec<Entry>> {
    match op {
        EnvOp::Clear => Ok(Vec::new()),
        _ => stored(conn, scope),
    }
}

pub(super) fn apply_op(list: &mut Vec<EnvVar>, op: EnvOp) -> std::result::Result<(), String> {
    let at = |list: &[EnvVar], name: &str| list.iter().position(|v| v.name == name);
    match op {
        EnvOp::Put(v) => match at(list, &v.name) {
            Some(i) => list[i] = v,
            None => list.push(v),
        },
        EnvOp::Remove(name) => {
            let i = at(list, &name).ok_or_else(|| format!("{name} is not set here"))?;
            list.remove(i);
        }
        EnvOp::SetKind { name, kind } => {
            let i = at(list, &name).ok_or_else(|| format!("{name} is not set here"))?;
            list[i].kind = kind;
        }
        EnvOp::AllowBranch { name, branch } => {
            let i = at(list, &name).ok_or_else(|| format!("{name} is not set here"))?;
            list[i].branches = list[i].branches.with_branch(&branch);
        }
        EnvOp::SetBranches { name, branches } => {
            let i = at(list, &name).ok_or_else(|| format!("{name} is not set here"))?;
            list[i].branches = branches;
        }
        EnvOp::Retarget { from, to } => {
            for v in list.iter_mut() {
                if matches!(&v.value, EnvValue::Vault(e) if *e == from) {
                    v.value = EnvValue::Vault(to.clone());
                }
            }
        }
        EnvOp::Clear => list.clear(),
    }
    check_list(list)
}

pub type ScopeRows = std::result::Result<Vec<EnvRow>, String>;

pub struct EnvSettings;

impl EnvSettings {
    pub fn rows(s: &Settings, scope: &Scope) -> Result<Vec<EnvRow>> {
        Ok(stored(s.store().conn(), scope)?
            .iter()
            .map(Entry::row)
            .collect())
    }

    pub fn rows_in(conn: &rusqlite::Connection, scope: &Scope) -> Result<Vec<EnvRow>> {
        Ok(stored(conn, scope)?.iter().map(Entry::row).collect())
    }

    pub fn everywhere(s: &Settings) -> Result<Vec<(Scope, ScopeRows)>> {
        let store = s.store();
        let conn = store.conn();
        let mut scopes: Vec<Scope> = crate::store::settings::list_key(conn, ENV.name)?
            .into_iter()
            .filter_map(|(scope, _)| Scope::parse(&scope))
            .collect();
        scopes.sort_by_key(|sc| !matches!(sc, Scope::Global));
        Ok(scopes
            .into_iter()
            .map(|sc| {
                let rows = stored(conn, &sc)
                    .map(|e| e.iter().map(Entry::row).collect())
                    .map_err(crate::err::text);
                (sc, rows)
            })
            .collect())
    }

    pub fn plain_value(s: &Settings, scope: &Scope, name: &str) -> Result<Option<String>> {
        Ok(stored(s.store().conn(), scope)?
            .into_iter()
            .find_map(|e| match e {
                Entry::Valid(EnvVar {
                    name: n,
                    value: EnvValue::Plain(p),
                    ..
                }) if n == name => Some(p),
                _ => None,
            }))
    }

    pub fn var(s: &Settings, scope: &Scope, name: &str) -> Result<Option<EnvVar>> {
        Ok(stored(s.store().conn(), scope)?
            .into_iter()
            .find_map(|e| match e {
                Entry::Valid(v) if v.name == name => Some(v),
                _ => None,
            }))
    }

    pub fn edit(
        s: &Settings,
        scope: &Scope,
        op: EnvOp,
        check: &dyn Fn(&EnvVar) -> std::result::Result<(), String>,
    ) -> Result<Vec<EnvRow>> {
        ENV.setting.check_scope(scope)?;
        let first = base(s.store().conn(), scope, &op)?;
        let (_, checked) = apply_entries(first, op.clone()).map_err(super::Error::Invalid)?;
        if let Some(v) = &checked {
            check(v).map_err(super::Error::Invalid)?;
        }
        let entries = super::immediate(s, |conn| {
            let now = base(conn, scope, &op)?;
            let (entries, again) = apply_entries(now, op).map_err(super::Error::Invalid)?;
            if again != checked {
                return Err(super::Error::Invalid(
                    "the variables changed meanwhile: try again".into(),
                ));
            }
            if entries.is_empty() {
                crate::store::settings::delete(conn, &scope.text(), ENV.name)?;
            } else {
                let list: Vec<Value> = entries.iter().map(Entry::raw).collect();
                let text = Value::String(serde_json::to_string(&list)?).to_string();
                crate::store::settings::set_text(conn, &scope.text(), ENV.name, &text)?;
            }
            Ok(entries)
        })?;
        s.notify(ENV.name, scope);
        Ok(entries.iter().map(Entry::row).collect())
    }

    pub fn session(s: &Settings, scope: &Scope) -> std::result::Result<EnvLoad, String> {
        let read = |sc: &Scope| stored(s.store().conn(), sc).map_err(crate::err::text);
        let mut skipped = Vec::new();
        let global = read(&Scope::Global)?;
        let (vars, own) = match scope {
            Scope::Global => (usable(global, &mut skipped)?, Vec::new()),
            Scope::Repo(_) => {
                let own = read(scope)?;
                let global: Vec<Entry> = global
                    .into_iter()
                    .filter(|g| !own.iter().any(|r| r.name() == g.name()))
                    .collect();
                let mut vars = usable(global, &mut skipped)?;
                let mine = usable(own, &mut skipped)?;
                let names = mine.iter().map(|v| v.name.clone()).collect();
                vars.extend(mine);
                (vars, names)
            }
        };
        Ok(EnvLoad { vars, own, skipped })
    }
}

#[cfg(test)]
mod tests;
