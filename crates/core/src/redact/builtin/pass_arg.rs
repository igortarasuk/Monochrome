use std::sync::OnceLock;

use regex::{Captures, Regex};

const VALUE: &str = r#"(?:'([^'\n]*)'|"([^"\\\n]*)"|([^\s'"\;|&()<>`]+))"#;

const ABOUT: [&str; 18] = [
    "file", "path", "dir", "env", "stdin", "cmd", "command", "id", "name", "ttl", "type", "mode",
    "url", "length", "len", "prompt", "var", "policy",
];

const MIN: usize = 4;

fn secret_word(part: &str) -> bool {
    matches!(
        part,
        "pass" | "password" | "passwd" | "passphrase" | "pw" | "pwd" | "secret" | "token"
    )
}

fn patterns() -> &'static [Option<Regex>; 5] {
    static ALL: OnceLock<[Option<Regex>; 5]> = OnceLock::new();
    ALL.get_or_init(|| {
        [
            format!(
                r#"(?i)--?[a-z0-9_-]*(?:pass|secret|token)[a-z0-9_-]*\s*[= ]\s*<\(\s*(?:printf\s+(?:'%s'|"%s"|%s)\s+|echo\s+(?:-n\s+)?){VALUE}"#
            ),
            format!(
                r#"(?i)(?:echo|printf)\s+(?:-n\s+|-e\s+|'%s(?:\\n)?'\s+|"%s(?:\\n)?"\s+)?{VALUE}\s*\|[^|\n]*?(?:/dev/stdin|--password-stdin|\bchpasswd\b|\bpasswd\b|\bsudo\s+-S\b)"#
            ),
            format!(r"\bsshpass\s+-p\s*{VALUE}"),
            r#"\b(?:mysql|mariadb|mysqldump|mysqladmin)\b[^\n|;&]*?\s-p(?:'([^'\n]*)'|"([^"\\\n]*)"|([^\s'"\\;|&]+))"#.to_owned(),
            format!(r"(?i)(?:^|[\s'\x22`])(--?[a-z][a-z0-9_-]*)(?:=|\s+){VALUE}"),
        ]
        .map(|s| Regex::new(&s).ok())
    })
}

fn value_span(c: &Captures<'_>, first: usize) -> Option<(usize, usize)> {
    (first..first + 3)
        .find_map(|g| c.get(g))
        .map(|m| (m.start(), m.end()))
}

fn keep(text: &str, s: usize, e: usize) -> bool {
    let v = &text[s..e];
    v.chars().count() >= MIN
        && !v.starts_with(['$', '-', '<', '/', '~', '.'])
        && !matches!(
            v.to_ascii_lowercase().as_str(),
            "true" | "false" | "none" | "null" | "stdin"
        )
        && !v.contains("****")
}

fn password_flag(flag: &str) -> bool {
    let name = flag.trim_start_matches('-').to_ascii_lowercase();
    let parts: Vec<&str> = name.split(['-', '_']).collect();
    parts.iter().any(|p| secret_word(p)) && parts.last().is_none_or(|last| !ABOUT.contains(last))
}

pub(crate) fn find(text: &str) -> Vec<(usize, usize)> {
    let [subst, piped, sshpass, mysql, flag] = patterns();
    let mut out = Vec::new();
    for re in [subst, piped, sshpass, mysql].into_iter().flatten() {
        for c in re.captures_iter(text) {
            if let Some((s, e)) = value_span(&c, 1)
                && keep(text, s, e)
            {
                out.push((s, e));
            }
        }
    }
    for c in flag.iter().flat_map(|re| re.captures_iter(text)) {
        let Some(name) = c.get(1) else { continue };
        if !password_flag(name.as_str()) {
            continue;
        }
        if let Some((s, e)) = value_span(&c, 2)
            && keep(text, s, e)
        {
            out.push((s, e));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests;
