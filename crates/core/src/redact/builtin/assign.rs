use super::{Surface, entropy, mixed};

const SECRET_NAMES: [&str; 20] = [
    "pass",
    "passwd",
    "password",
    "pwd",
    "passphrase",
    "secret",
    "token",
    "api_key",
    "apikey",
    "access_key",
    "private_key",
    "client_secret",
    "auth",
    "credential",
    "credentials",
    "cert",
    "pem",
    "dsn",
    "connection_string",
    "connstr",
];

const ABOUT: [&str; 32] = [
    "path", "file", "filename", "dir", "url", "uri", "endpoint", "host", "port", "type", "mode",
    "id", "name", "ttl", "timeout", "expiry", "expires", "length", "len", "size", "count",
    "enabled", "required", "header", "env", "format", "kind", "version", "user", "username",
    "method", "scope",
];

const ENDINGS: [&str; 10] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "authorization",
    "private_key",
    "bearer",
];

const PLAIN: [&str; 12] = [
    "true",
    "false",
    "yes",
    "no",
    "on",
    "off",
    "null",
    "none",
    "nil",
    "undefined",
    "~",
    "empty",
];

const TYPES: [&str; 18] = [
    "str",
    "string",
    "bool",
    "boolean",
    "int",
    "integer",
    "float",
    "number",
    "bytes",
    "any",
    "object",
    "option",
    "optional",
    "vec",
    "secret",
    "secretstr",
    "self",
    "this",
];

const KEY_MAX: usize = 128;
const VALUE_MAX: usize = 4096;
pub(crate) const ENTROPY_MIN: usize = 16;
pub(crate) const ENTROPY_BITS: f64 = 3.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    Name,
    Ending,
    Other,
}

fn parts(key: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut prev_lower = false;
    for c in key.chars() {
        if matches!(c, '_' | '-' | '.') {
            out.push(String::new());
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            out.push(String::new());
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        if let Some(last) = out.last_mut() {
            last.push(c.to_ascii_lowercase());
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

pub(crate) fn tier(key: &str) -> Tier {
    if matches!(key, "PWD" | "OLDPWD") {
        return Tier::Other;
    }
    let ps = parts(key);
    let joined = format!("_{}_", ps.join("_"));
    let named = SECRET_NAMES
        .iter()
        .any(|n| joined.contains(&format!("_{n}_")));
    let about = ps.last().is_some_and(|l| ABOUT.contains(&l.as_str()));
    if named && !about {
        return Tier::Name;
    }
    let lower = key.to_ascii_lowercase();
    if ENDINGS.iter().any(|e| lower.ends_with(e)) {
        Tier::Ending
    } else {
        Tier::Other
    }
}

pub(crate) fn random(w: &str) -> bool {
    if ["/", "~/", "./", "../"].iter().any(|p| w.starts_with(p)) {
        return super::segments(w).into_iter().any(random_word);
    }
    random_word(w)
}

fn random_word(w: &str) -> bool {
    if super::tagged_id(w) {
        return false;
    }
    let token = w
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"+/=_.-".contains(&c));
    let hex = w.bytes().all(|c| c.is_ascii_hexdigit());
    let uuid = w.len() == 36
        && w.bytes()
            .enumerate()
            .all(|(i, c)| matches!(i, 8 | 13 | 18 | 23) == (c == b'-'));
    w.len() >= ENTROPY_MIN
        && token
        && !(hex && matches!(w.len(), 32 | 40 | 64))
        && !uuid
        && w.split(['-', '_', '.']).any(mixed)
        && entropy(w) >= ENTROPY_BITS
}

fn code(value: &str, next: Option<u8>, key: &str) -> bool {
    ["(", "[", "{", "<", "&", "::", "->"]
        .iter()
        .any(|s| value.contains(s))
        || next.is_some_and(|c| b",;)}".contains(&c))
        || named_code(value, key)
}

fn named_code(value: &str, key: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let dotted = value.contains('.')
        && value.split('.').all(|p| {
            p.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
    let b = value.as_bytes();
    let call = b.windows(2).any(|w| {
        (w[0].is_ascii_alphanumeric() || w[0] == b'_') && matches!(w[1], b'(' | b'[' | b'<')
    });
    value.starts_with(['&', '{', '['])
        || call
        || value.contains("::")
        || value.contains("->")
        || TYPES.contains(&lower.as_str())
        || dotted
        || parts(key).last().is_some_and(|l| *l == lower)
        || key.eq_ignore_ascii_case(value)
}

/// An account or contract address: public by construction, so `token: 0x…` names a token.
fn address(value: &str) -> bool {
    value
        .strip_prefix("0x")
        .is_some_and(|hex| hex.len() == 40 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn plain(value: &str) -> bool {
    value.starts_with('$')
        || value.starts_with("{{")
        || value.starts_with("-----BEGIN")
        || !value.chars().any(char::is_alphanumeric)
        || PLAIN.contains(&value.to_ascii_lowercase().as_str())
}

fn is_key_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')
}

fn at_line_start(text: &str, at: usize) -> bool {
    let from = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut head = text[from..at].trim_start_matches([' ', '\t']);
    let digits = head.len() - head.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 {
        let rest = &head[digits..];
        if let Some(r) = rest.strip_prefix('\t').or_else(|| rest.strip_prefix('→')) {
            head = r.trim_start_matches([' ', '\t']);
        }
    }
    head = head.strip_prefix("export ").unwrap_or(head);
    head.bytes().all(|c| b" \t-><#".contains(&c))
}

struct Key {
    start: usize,
    name: String,
    quoted: bool,
    in_quote: bool,
    spaced: bool,
    before: Option<u8>,
}

fn key_before(b: &[u8], op: usize) -> Option<Key> {
    let mut j = op;
    while j > 0 && op - j < 16 && matches!(b[j - 1], b' ' | b'\t') {
        j -= 1;
    }
    let spaced = j < op;
    let close = (j > 0 && matches!(b[j - 1], b'"' | b'\'')).then(|| b[j - 1]);
    if close.is_some() {
        j -= 1;
    }
    let end = j;
    while j > 0 && end - j < KEY_MAX && is_key_byte(b[j - 1]) {
        j -= 1;
    }
    if j == end || (j > 0 && is_key_byte(b[j - 1])) {
        return None;
    }
    let raw = std::str::from_utf8(&b[j..end]).ok()?;
    let name = raw.trim_start_matches('-');
    if !name
        .bytes()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
    {
        return None;
    }
    let mut start = j;
    let quoted = match close {
        Some(q) if j > 0 && b[j - 1] == q => {
            start -= 1;
            true
        }
        Some(_) => return None,
        None => false,
    };
    let before = (start > 0).then(|| b[start - 1]);
    let in_quote = !quoted && matches!(before, Some(b'"' | b'\'' | b'`'));
    let ok = before.is_none_or(|c| c.is_ascii_whitespace() || b";,{([?&|\"'`".contains(&c));
    ok.then(|| Key {
        start,
        name: name.to_owned(),
        quoted,
        in_quote,
        spaced,
        before,
    })
}

fn operator(b: &[u8], i: usize) -> Option<(u8, usize)> {
    let prev = (i > 0).then(|| b[i - 1]);
    let next = b.get(i + 1).copied();
    match b[i] {
        b'=' => {
            let comparison = prev.is_some_and(|c| b"=!<>+*/%^|&~:".contains(&c))
                || next.is_some_and(|c| b"=>~".contains(&c));
            (!comparison).then_some((b'=', i + 1))
        }
        b':' => {
            if next == Some(b'=') {
                return Some((b'=', i + 2));
            }
            let path = prev == Some(b':') || next == Some(b':') || b[i + 1..].starts_with(b"//");
            (!path).then_some((b':', i + 1))
        }
        _ => None,
    }
}

fn value_at(text: &str, from: usize, tight: bool, query: bool) -> Option<(usize, usize, bool)> {
    let b = text.as_bytes();
    let mut v = from;
    while v < b.len() && matches!(b[v], b' ' | b'\t') {
        v += 1;
    }
    if let Some(&q) = b.get(v).filter(|c| matches!(c, b'"' | b'\'')) {
        let mut i = v + 1;
        while i < b.len() && i - v <= VALUE_MAX && b[i] != b'\n' {
            if b[i] == b'\\' {
                i += 2;
                continue;
            }
            if b[i] == q {
                return (i > v + 1).then_some((v + 1, i, true));
            }
            i += 1;
        }
        v += 1;
    }
    let stop = |c: u8| {
        c.is_ascii_whitespace() || (!tight && (b"\"'`,;)]}<>".contains(&c) || (query && c == b'&')))
    };
    let mut e = v;
    while e < b.len() && e - v < VALUE_MAX && !stop(b[e]) {
        e += 1;
    }
    while !text.is_char_boundary(e) {
        e -= 1;
    }
    (e > v).then_some((v, e, false))
}

fn word_end(text: &str, from: usize) -> usize {
    let b = text.as_bytes();
    let mut e = from;
    while e < b.len()
        && e - from < VALUE_MAX
        && !(b[e].is_ascii_whitespace() || b"\"'`".contains(&b[e]))
    {
        e += 1;
    }
    while !text.is_char_boundary(e) {
        e -= 1;
    }
    while let Some(&last) = b[from..e].last() {
        let open = match last {
            b')' => Some(b'('),
            b']' => Some(b'['),
            b'}' => Some(b'{'),
            _ => None,
        };
        let unmatched = open.is_some_and(|o| {
            let w = &text[from..e];
            w.matches(char::from(o)).count() < w.matches(char::from(last)).count()
        });
        if b",.;:".contains(&last) || unmatched {
            e -= 1;
        } else {
            break;
        }
    }
    e
}

fn after_scheme(text: &str, from: usize) -> Option<(usize, usize)> {
    let (s, e, _) = value_at(text, from, false, false)?;
    Some((s, e))
}

pub(crate) fn assigned(text: &str, surface: Surface) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let wire = surface != Surface::Archive;
    let precise = surface == Surface::Precise;
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let Some((op, op_end)) = operator(b, i) else {
            i += 1;
            continue;
        };
        let Some(key) = key_before(b, i) else {
            i = op_end;
            continue;
        };
        let line = at_line_start(text, key.start);
        let after = b.get(op_end).copied();
        let yaml = op == b':' && !key.quoted;
        if wire
            && yaml
            && (!(line || key.in_quote)
                || after.is_some_and(|c| !matches!(c, b' ' | b'\t' | b'\n')))
        {
            i = op_end;
            continue;
        }
        let tight =
            line && op == b'=' && !key.spaced && after.is_some_and(|c| !c.is_ascii_whitespace());
        let query = matches!(key.before, Some(b'?' | b'&'));
        let Some((mut s, mut e, quoted)) = value_at(text, op_end, tight, query) else {
            i = op_end;
            continue;
        };
        if ["bearer", "basic", "token"]
            .iter()
            .any(|w| text[s..e].eq_ignore_ascii_case(w))
        {
            let Some(token) = after_scheme(text, e) else {
                i = e;
                continue;
            };
            (s, e) = token;
        }
        let rank = tier(&key.name);
        let short = (s, e);
        if rank == Tier::Name && !quoted && !query && !tight {
            e = word_end(text, s).max(e);
        }
        let value = &text[s..e];
        let checked = wire && !tight && !quoted;
        let codeish = checked
            && if e == short.1 || text[short.1..e].bytes().all(|c| b",;)}]".contains(&c)) {
                code(&text[short.0..short.1], b.get(short.1).copied(), &key.name)
            } else {
                named_code(value, &key.name)
            };
        let secret = !plain(value)
            && (!precise || !address(value))
            && match rank {
                Tier::Name => !codeish,
                Tier::Ending => {
                    !wire
                        || (!codeish
                            && (quoted
                                || (value.len() >= 6 && value.bytes().any(|c| c.is_ascii_digit()))))
                }
                Tier::Other => !precise && !codeish && random(value),
            };
        if secret {
            out.push((s, e));
            i = e;
        } else {
            i = op_end;
        }
    }
    out
}
