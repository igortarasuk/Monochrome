use std::sync::OnceLock;

use regex::{Captures, Regex};

use super::named::{Tier, holds_words, key_material, rank};
use super::{Surface, mnemonic};

const VALUE: &str = r#"(?:'([^'\n]*)'|"([^"\\\n]*)"|([^\s'"\;|&()<>`]+))"#;

const MIN: usize = 4;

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
    value_of(c, first).map(|(s, e, _)| (s, e))
}

fn value_of(c: &Captures<'_>, first: usize) -> Option<(usize, usize, bool)> {
    (first..first + 3).find_map(|g| c.get(g).map(|m| (m.start(), m.end(), g < first + 2)))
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

/// The secret a flag carries. The flag's name decides, read as `assign` reads a key; the wire
/// keeps its own narrower reading.
fn flagged(text: &str, c: &Captures<'_>, rank: Tier) -> Option<(usize, usize)> {
    let (s, e, quoted) = value_of(c, 2)?;
    let secret = match rank {
        Tier::Name => true,
        Tier::Key => key_material(&text[s..e], quoted),
        Tier::Ending | Tier::Other => false,
    };
    (secret && keep(text, s, e)).then_some((s, e))
}

pub(crate) fn find(text: &str, surface: Surface) -> Vec<(usize, usize)> {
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
    let wire = surface == Surface::Wire;
    let mut at = 0;
    while let Some(c) = flag.as_ref().and_then(|re| re.captures_at(text, at)) {
        let (Some(whole), Some(name)) = (c.get(0), c.get(1)) else {
            break;
        };
        let rank = rank(name.as_str(), surface, true);
        if holds_words(name.as_str(), rank, surface)
            && let Some((s, e)) = mnemonic::after(text, name.end())
        {
            out.push((s, e));
            at = e;
            continue;
        }
        match flagged(text, &c, rank) {
            Some(span) => {
                out.push(span);
                at = whole.end();
            }
            None if wire => at = whole.end(),
            None => at = name.end(),
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests;
