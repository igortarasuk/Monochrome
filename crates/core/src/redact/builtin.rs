mod assign;
mod mnemonic;
mod named;
mod pass_arg;
mod password;
#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use regex::Regex;

use super::Surface;

pub(crate) const IDS: [&str; 25] = [
    "vault",
    "pk-block",
    "aws-key",
    "github",
    "gitlab",
    "slack",
    "telegram",
    "api-key",
    "jwt",
    "teleport-id",
    "url-userinfo",
    "auth-header",
    "netrc",
    "allow-host-key",
    "allow-email",
    "allow-url",
    "allow-domain",
    "allow-ip",
    "allow-path",
    "allow-version",
    "file-values",
    "pass-arg",
    "assign",
    "long-word",
    "password-like",
];

pub(crate) const OFF: [&str; 1] = ["gitleaks:private-key"];

pub(crate) fn is_allow(id: &str) -> bool {
    id.starts_with("allow-") && IDS.contains(&id)
}

pub(crate) fn is_id(id: &str) -> bool {
    IDS.contains(&id) || id.starts_with(super::gitleaks::PREFIX)
}

const STRONG: [&str; 12] = [
    "pk-block",
    "aws-key",
    "github",
    "gitlab",
    "slack",
    "telegram",
    "api-key",
    "jwt",
    "teleport-id",
    "url-userinfo",
    "auth-header",
    "netrc",
];

const GENERIC: &str = "gitleaks:generic-api-key";

pub(crate) fn is_strong(id: &str) -> bool {
    STRONG.contains(&id) || (id.starts_with(super::gitleaks::PREFIX) && id != GENERIC)
}

pub(crate) fn all_ids() -> Vec<String> {
    let family = super::gitleaks::Catalogue::get().ids();
    let mut out = Vec::with_capacity(IDS.len() + family.len());
    for id in IDS {
        out.push(id.to_owned());
        if id == "assign" {
            out.extend(family.iter().cloned());
        }
    }
    out
}

fn source(id: &str) -> Option<&'static str> {
    Some(match id {
        "pk-block" => concat!(
            r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----[ \t]*\r?\n?",
            r"((?s:.*?))\r?\n?(?:-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|\z)"
        ),
        "aws-key" => r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b",
        "github" => r"\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{22,})",
        "gitlab" => r"\bgl[a-z]{2,6}-[A-Za-z0-9_-]{20,}",
        "slack" => r"\bx(?:ox[abposr]|app)-[A-Za-z0-9-]{10,}",
        "telegram" => r"\b[0-9]{8,10}:[A-Za-z0-9_-]{35}\b",
        "api-key" => r"\bsk-[A-Za-z0-9_-]{16,}",
        "jwt" => r"\beyJ[A-Za-z0-9_-]{13,}(?:\.[A-Za-z0-9_-]+){0,2}",
        "teleport-id" => r"\b[a-z0-9-]+-cert-v01@openssh\.com\s+[A-Za-z0-9+/=]{40,}",
        "allow-host-key" => concat!(
            r"(?im)^\s*[\w.-]*(?:host|hostname|fqdn|domain|server|endpoint|address|_ip)",
            r#"\s*[:=]\s*["']?[a-z0-9][a-z0-9.:-]*["']?\s*$"#
        ),
        "allow-email" => r"(?i)\b[a-z0-9._%+-]+@(?:[a-z0-9-]+\.)+[a-z]{2,24}\b",
        "allow-url" => r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s/@'"?#]+(?:/[^\s'"?#]*)?"#,
        "allow-domain" => {
            r"(?i)\b(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,24}(?::\d{1,5})?\b"
        }
        "allow-ip" => r"\b(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5})?\b",
        "allow-path" => r"(?:~|\.{1,2})?/[\w.@-]+(?:/[\w.@-]+)+",
        "allow-version" => r"(?i)\bv?\d+\.\d+\.\d+(?:[-+][0-9a-z.-]+)?\b",
        _ => return None,
    })
}

fn compiled() -> &'static Vec<(&'static str, Regex)> {
    static ALL: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    ALL.get_or_init(|| {
        IDS.iter()
            .filter_map(|id| Some((*id, Regex::new(source(id)?).ok()?)))
            .collect()
    })
}

/// Rules whose pattern also fits ordinary words: `gitlab` reads any `gl…-` name
/// (`global-config-…`), `password-like` any long word of three character classes (a checksummed
/// address). The gitleaks entries cover the GitLab token prefixes on the precise surface.
const HEURISTIC: [&str; 2] = ["gitlab", "password-like"];

pub(crate) fn find(id: &str, text: &str, surface: Surface) -> Vec<(usize, usize)> {
    let precise = surface == Surface::Precise;
    if precise && HEURISTIC.contains(&id) {
        return Vec::new();
    }
    match id {
        "assign" => assign::assigned(text, surface),
        "pass-arg" => pass_arg::find(text, surface),
        "url-userinfo" => userinfo(text, precise),
        "auth-header" => auth_header(text, surface),
        "netrc" => netrc(text),
        "long-word" => match surface {
            Surface::Archive => long_words(text, secret_word),
            Surface::Precise => long_words(text, prefixed),
            Surface::Wire => Vec::new(),
        },
        "password-like" => password::find(text),
        _ => compiled()
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, re)| group_or_whole(re, text))
            .unwrap_or_default(),
    }
}

fn group_or_whole(re: &Regex, text: &str) -> Vec<(usize, usize)> {
    if re.captures_len() < 2 {
        return re.find_iter(text).map(|m| (m.start(), m.end())).collect();
    }
    re.captures_iter(text)
        .filter_map(|c| c.get(1))
        .map(|m| (m.start(), m.end()))
        .collect()
}

const SCHEMES: [&str; 4] = ["bearer", "basic", "token", "negotiate"];

fn auth_header(text: &str, surface: Surface) -> Vec<(usize, usize)> {
    static HEADER: OnceLock<Option<Regex>> = OnceLock::new();
    static BEARER: OnceLock<Option<Regex>> = OnceLock::new();
    let header = HEADER.get_or_init(|| {
        Regex::new(concat!(
            r#"(?i)\b(?:proxy-)?authorization["']?[ \t]*[:=][ \t]*["']?"#,
            r#"(?:(?:bearer|basic|token|negotiate)[ \t]+)?([^\s"',;]+)"#
        ))
        .ok()
    });
    let bearer = BEARER.get_or_init(|| Regex::new(r"(?i)\bbearer[ \t]+([A-Za-z0-9._~+/=-]+)").ok());
    let wire = surface != Surface::Archive;
    let mut out = Vec::new();
    for (re, strict) in [(header, false), (bearer, true)] {
        let Some(re) = re else { continue };
        for (s, e) in group_or_whole(re, text) {
            let v = &text[s..e];
            let scheme = SCHEMES.iter().any(|w| v.eq_ignore_ascii_case(w));
            let code = wire && (v.starts_with(['$', '{']) || v.contains('('));
            let digit = !strict || v.bytes().any(|c| c.is_ascii_digit());
            let shaped = !wire || (v.len() >= 6 && digit);
            if !scheme && !code && shaped && !out.contains(&(s, e)) {
                out.push((s, e));
            }
        }
    }
    out.sort_unstable();
    out
}

fn netrc(text: &str) -> Vec<(usize, usize)> {
    static ENTRY: OnceLock<Option<Regex>> = OnceLock::new();
    static HEAD: OnceLock<Option<Regex>> = OnceLock::new();
    const LINE: &str = r"(?im)^[ \t]*(?:[0-9]+(?:\t|→)[ \t]*)?";
    let entry = ENTRY.get_or_init(|| {
        Regex::new(&format!(
            "{LINE}{}{}",
            r"(?:(?:machine[ \t]+\S+|default)[ \t]+)?(?:login[ \t]+\S+[ \t]+)?",
            r"(?:account[ \t]+\S+[ \t]+)?password[ \t]+(\S+)"
        ))
        .ok()
    });
    let head = HEAD.get_or_init(|| Regex::new(&format!(r"{LINE}(?:machine|default)\b")).ok());
    let (Some(entry), Some(head)) = (entry, head) else {
        return Vec::new();
    };
    entry
        .captures_iter(text)
        .filter_map(|c| {
            let whole = c.get(0)?;
            let pass = c.get(1)?;
            let from = text[..whole.start()]
                .rmatch_indices('\n')
                .nth(3)
                .map_or(0, |(i, _)| i + 1);
            head.is_match(&text[from..pass.start()])
                .then_some((pass.start(), pass.end()))
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn all_compile() -> bool {
    IDS.iter().filter(|id| source(id).is_some()).count() == compiled().len()
}

const PREFIXES: [&str; 12] = [
    "sk-",
    "ghp_",
    "gho_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xapp-",
    "AKIA",
    "ASIA",
    "eyJ",
];

/// The password of `user:pass@host`; on the archive surface a bare `user@` too.
fn userinfo(text: &str, password_only: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("://") {
        let start = from + i + 3;
        let tail = &text[start..];
        let end = tail
            .find(|c: char| matches!(c, '/' | '?' | '#' | '\'' | '"') || c.is_whitespace())
            .unwrap_or(tail.len());
        if let Some(at) = tail[..end].rfind('@')
            && at > 0
        {
            let colon = tail[..at].find(':');
            let from = colon.map_or(0, |c| c + 1);
            if from < at && (colon.is_some() || !password_only) {
                out.push((start + from, start + at));
            }
        }
        from = start;
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=')
}

fn prefixed(w: &str) -> bool {
    w.len() >= 16 && PREFIXES.iter().any(|p| w.starts_with(p))
}

fn shaped(w: &str) -> bool {
    if prefixed(w) {
        return true;
    }
    w.len() >= 24 && w.split(['-', '_', '.', '/']).any(mixed)
}

fn mixed(part: &str) -> bool {
    part.len() >= 8
        && part.chars().any(|c| c.is_ascii_digit())
        && part.chars().any(|c| c.is_ascii_alphabetic())
}

pub(crate) fn segments(w: &str) -> Vec<&str> {
    let all: Vec<&str> = w.split('/').collect();
    let mut out = Vec::with_capacity(all.len());
    let mut i = 0;
    while i < all.len() {
        out.push(all[i]);
        let temp = i > 0 && all[i - 1] == "var" && all[i] == "folders";
        i += if temp { 3 } else { 1 };
    }
    out
}

const API_TAGS: [&str; 4] = ["toolu", "srvtoolu", "msg", "req"];

pub(crate) fn tagged_id(w: &str) -> bool {
    w.split_once('_').is_some_and(|(tag, rest)| {
        API_TAGS.contains(&tag)
            && rest.len() >= 16
            && rest.bytes().all(|c| c.is_ascii_alphanumeric())
    })
}

fn secret_word(w: &str) -> bool {
    if w.contains('=') {
        return w.split('=').any(secret_word);
    }
    if tagged_id(w) {
        return false;
    }
    if w.matches('/').count() >= 2 {
        segments(w).into_iter().any(shaped)
    } else {
        shaped(w)
    }
}

fn long_words(text: &str, secret: fn(&str) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (is_word_char(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if secret(&text[s..i]) {
                    out.push((s, i));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

pub(crate) fn words(text: &str, min: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (is_word_char(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= min {
                    out.push((s, i));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

pub(crate) fn entropy(w: &str) -> f64 {
    let mut counts = [0u32; 256];
    for b in w.bytes() {
        counts[usize::from(b)] += 1;
    }
    let n = f64::from(u32::try_from(w.len()).unwrap_or(u32::MAX));
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = f64::from(*c) / n;
            -p * p.log2()
        })
        .sum()
}
