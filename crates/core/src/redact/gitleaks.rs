use std::collections::HashMap;
use std::sync::OnceLock;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use regex::bytes::{Regex, RegexBuilder};
use serde::Deserialize;

use super::Surface;

pub(crate) const PREFIX: &str = "gitleaks:";

const SOURCE: &str = include_str!("gitleaks/gitleaks.toml");

const REGEX_SIZE: usize = 4 << 20;

#[derive(Deserialize)]
struct FileSrc {
    allowlist: Option<AllowSrc>,
    #[serde(default)]
    allowlists: Vec<AllowSrc>,
    #[serde(default)]
    rules: Vec<RuleSrc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleSrc {
    id: String,
    regex: Option<String>,
    #[serde(default)]
    secret_group: usize,
    #[serde(default)]
    entropy: f64,
    #[serde(default)]
    keywords: Vec<String>,
    path: Option<String>,
    #[serde(default)]
    allowlists: Vec<AllowSrc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AllowSrc {
    condition: Option<String>,
    regex_target: Option<String>,
    #[serde(default)]
    regexes: Vec<String>,
    #[serde(default)]
    stopwords: Vec<String>,
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Secret,
    Match,
    Line,
}

struct Allow {
    and: bool,
    target: Target,
    regexes: Vec<Regex>,
    stopwords: Option<AhoCorasick>,
    paths: Vec<Regex>,
}

impl Allow {
    fn path_allowed(&self, path: Option<&str>) -> bool {
        path.is_some_and(|p| self.paths.iter().any(|r| r.is_match(p.as_bytes())))
    }

    fn skips_file(&self, path: Option<&str>) -> bool {
        !self.and && self.path_allowed(path)
    }

    fn allows(&self, f: &Finding<'_>, path: Option<&str>) -> bool {
        let target = match self.target {
            Target::Secret => f.secret,
            Target::Match => f.whole,
            Target::Line => f.line,
        };
        let regex = !target.is_empty() && self.regexes.iter().any(|r| r.is_match(target));
        let stop = !f.secret.is_empty()
            && self
                .stopwords
                .as_ref()
                .is_some_and(|a| a.is_match(f.secret));
        if !self.and {
            return regex || stop;
        }
        let mut checks = Vec::with_capacity(3);
        if !self.paths.is_empty() {
            checks.push(self.path_allowed(path));
        }
        if !self.regexes.is_empty() {
            checks.push(regex);
        }
        if self.stopwords.is_some() {
            checks.push(stop);
        }
        !checks.is_empty() && checks.iter().all(|c| *c)
    }
}

struct Finding<'a> {
    secret: &'a [u8],
    whole: &'a [u8],
    line: &'a [u8],
}

struct Compiled {
    regex: Regex,
    path: Option<Regex>,
    secret_group: usize,
    entropy: f64,
    allow: Vec<Allow>,
    anchored: bool,
}

/// The catalogue's shared lead-in: a keyword, then an assignment operator, then the value.
const KEYWORD_LEAD: &str = r"(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)";

/// Whether the secret the pattern finds has a shape of its own. A rule without the keyword
/// lead-in matches a credential format; one with it is anchored only when the captured value
/// starts with literal text (`key-`, `NRAK-`), not with a bare character class that a hash, a
/// uuid or a name after the keyword also fills.
fn anchored(pattern: &str) -> bool {
    let Some(at) = pattern.find(KEYWORD_LEAD) else {
        return true;
    };
    let value = &pattern[at + KEYWORD_LEAD.len()..];
    value
        .find('(')
        .and_then(|open| value[open + 1..].chars().next())
        .is_some_and(|c| !matches!(c, '[' | '(' | '"'))
}

/// A git sha or a 32-byte hash. `sourcegraph-access-token` also accepts a bare 40-hex value, so a
/// sha after the word "sourcegraph" would be taken for a token.
fn digest(secret: &str) -> bool {
    matches!(secret.len(), 40 | 64) && secret.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(crate) struct Catalogue {
    ids: Vec<String>,
    by_id: HashMap<String, usize>,
    rules: Vec<Compiled>,
    global: Vec<Allow>,
    keywords: Option<AhoCorasick>,
    keyword_rules: Vec<Vec<usize>>,
    always: Vec<usize>,
    skipped: Vec<(String, String)>,
    total: usize,
}

fn go_syntax(pattern: &str) -> String {
    let b = pattern.as_bytes();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut class = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'\\' {
            let n = pattern[i + 1..].chars().next().map_or(0, char::len_utf8);
            out.push_str(&pattern[i..i + 1 + n]);
            i += 1 + n;
            continue;
        }
        if class {
            class = c != b']';
        } else if c == b'[' {
            class = true;
            let skip = usize::from(b.get(i + 1) == Some(&b'^'));
            if b.get(i + 1 + skip) == Some(&b']') {
                out.push_str(&pattern[i..i + 2 + skip]);
                i += 2 + skip;
                continue;
            }
        } else if c == b'{' && !repetition(&b[i + 1..]) {
            out.push_str("\\{");
            i += 1;
            continue;
        }
        let n = pattern[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&pattern[i..i + n]);
        i += n;
    }
    out
}

fn repetition(rest: &[u8]) -> bool {
    let digits = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
    let n = digits(rest);
    if n == 0 {
        return false;
    }
    match rest.get(n) {
        Some(b'}') => true,
        Some(b',') => {
            let m = digits(&rest[n + 1..]);
            rest.get(n + 1 + m) == Some(&b'}')
        }
        _ => false,
    }
}

fn compile(pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(&go_syntax(pattern))
        .unicode(false)
        .size_limit(REGEX_SIZE)
        .dfa_size_limit(REGEX_SIZE)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => "too big".to_owned(),
            _ => "unsupported syntax".to_owned(),
        })
}

fn allow(src: &AllowSrc) -> Result<Allow, String> {
    let words: Vec<String> = src.stopwords.iter().map(|w| w.to_lowercase()).collect();
    let stopwords = if words.is_empty() {
        None
    } else {
        Some(
            AhoCorasickBuilder::new()
                .ascii_case_insensitive(true)
                .build(&words)
                .map_err(|_| "stopwords".to_owned())?,
        )
    };
    Ok(Allow {
        and: src
            .condition
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("and")),
        target: match src.regex_target.as_deref() {
            Some("match") => Target::Match,
            Some("line") => Target::Line,
            _ => Target::Secret,
        },
        regexes: src
            .regexes
            .iter()
            .map(|r| compile(r))
            .collect::<Result<_, _>>()?,
        stopwords,
        paths: src
            .paths
            .iter()
            .map(|r| compile(r))
            .collect::<Result<_, _>>()?,
    })
}

impl Catalogue {
    fn parse(source: &str) -> Self {
        let mut out = Self {
            ids: Vec::new(),
            by_id: HashMap::new(),
            rules: Vec::new(),
            global: Vec::new(),
            keywords: None,
            keyword_rules: Vec::new(),
            always: Vec::new(),
            skipped: Vec::new(),
            total: 0,
        };
        let Ok(file) = toml::from_str::<FileSrc>(source) else {
            out.skipped
                .push(("*".into(), "the file does not parse".into()));
            return out;
        };
        out.total = file.rules.len();
        for a in file.allowlist.iter().chain(&file.allowlists) {
            match allow(a) {
                Ok(a) => out.global.push(a),
                Err(why) => out.skipped.push(("allowlist".into(), why)),
            }
        }
        let mut words: Vec<String> = Vec::new();
        let mut word_ix: HashMap<String, usize> = HashMap::new();
        for r in file.rules {
            let Some(pattern) = r.regex.as_deref() else {
                out.skipped.push((r.id, "path only".into()));
                continue;
            };
            let built = compile(pattern).and_then(|regex| {
                let path = r.path.as_deref().map(compile).transpose()?;
                let allow = r.allowlists.iter().map(allow).collect::<Result<_, _>>()?;
                Ok(Compiled {
                    regex,
                    path,
                    secret_group: r.secret_group,
                    entropy: r.entropy,
                    allow,
                    anchored: anchored(pattern),
                })
            });
            let c = match built {
                Ok(c) => c,
                Err(why) => {
                    out.skipped.push((r.id, why));
                    continue;
                }
            };
            let ix = out.rules.len();
            let id = format!("{PREFIX}{}", r.id);
            if out.by_id.contains_key(&id) {
                out.skipped.push((r.id, "duplicate id".into()));
                continue;
            }
            out.by_id.insert(id.clone(), ix);
            out.ids.push(id);
            out.rules.push(c);
            if r.keywords.is_empty() {
                out.always.push(ix);
            }
            for k in r.keywords {
                let k = k.to_lowercase();
                let at = *word_ix.entry(k.clone()).or_insert_with(|| {
                    words.push(k);
                    out.keyword_rules.push(Vec::new());
                    words.len() - 1
                });
                out.keyword_rules[at].push(ix);
            }
        }
        out.keywords = AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .match_kind(MatchKind::Standard)
            .build(&words)
            .ok();
        out
    }

    pub(crate) fn get() -> &'static Catalogue {
        static ONE: OnceLock<Catalogue> = OnceLock::new();
        ONE.get_or_init(|| Catalogue::parse(SOURCE))
    }

    pub(crate) fn ids(&self) -> &[String] {
        &self.ids
    }

    pub(crate) fn index(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    #[cfg(test)]
    pub(crate) fn skipped(&self) -> &[(String, String)] {
        &self.skipped
    }

    pub(crate) fn active(&self, text: &str) -> Vec<bool> {
        let mut on = vec![false; self.rules.len()];
        for ix in &self.always {
            on[*ix] = true;
        }
        if let Some(ac) = &self.keywords {
            for m in ac.find_overlapping_iter(text) {
                for ix in &self.keyword_rules[m.pattern().as_usize()] {
                    on[*ix] = true;
                }
            }
        }
        on
    }

    #[cfg(test)]
    pub(crate) fn anchored(&self, id: &str) -> Option<bool> {
        self.index(id)
            .and_then(|ix| self.rules.get(ix))
            .map(|r| r.anchored)
    }

    pub(crate) fn find(
        &self,
        ix: usize,
        text: &str,
        path: Option<&str>,
        surface: Surface,
    ) -> Vec<(usize, usize)> {
        let Some(rule) = self.rules.get(ix) else {
            return Vec::new();
        };
        let precise = surface == Surface::Precise;
        if precise && !rule.anchored {
            return Vec::new();
        }
        if let Some(p) = &rule.path
            && !path.is_some_and(|f| p.is_match(f.as_bytes()))
        {
            return Vec::new();
        }
        if self
            .global
            .iter()
            .chain(&rule.allow)
            .any(|a| a.skips_file(path))
        {
            return Vec::new();
        }
        let b = text.as_bytes();
        let mut out = Vec::new();
        for caps in rule.regex.captures_iter(b) {
            let Some(m) = caps.get(0) else { continue };
            let (ms, me) = trim_newlines(b, m.start(), m.end());
            if me <= ms {
                continue;
            }
            let (s, e) = if caps.len() >= 2 {
                let group = if rule.secret_group > 0 {
                    caps.get(rule.secret_group)
                } else {
                    (1..caps.len()).find_map(|g| caps.get(g).filter(|m| !m.is_empty()))
                };
                match group {
                    Some(g) => (g.start(), g.end()),
                    None if rule.secret_group > 0 => continue,
                    None => (ms, me),
                }
            } else {
                (ms, me)
            };
            if e <= s {
                continue;
            }
            if rule.entropy != 0.0 && entropy(&b[s..e]) <= rule.entropy {
                continue;
            }
            let line_from = b[..ms]
                .iter()
                .rposition(|c| *c == b'\n')
                .map_or(0, |i| i + 1);
            let line_to = b[me..]
                .iter()
                .position(|c| *c == b'\n')
                .map_or(b.len(), |i| me + i);
            let f = Finding {
                secret: &b[s..e],
                whole: &b[ms..me],
                line: &b[line_from..line_to],
            };
            if self
                .global
                .iter()
                .chain(&rule.allow)
                .any(|a| a.allows(&f, path))
            {
                continue;
            }
            let (s, e) = snap(text, s, e);
            if !(precise && digest(&text[s..e])) {
                out.push((s, e));
            }
        }
        out
    }
}

fn trim_newlines(b: &[u8], mut s: usize, mut e: usize) -> (usize, usize) {
    while s < e && b[s] == b'\n' {
        s += 1;
    }
    while e > s && b[e - 1] == b'\n' {
        e -= 1;
    }
    (s, e)
}

fn snap(text: &str, mut s: usize, mut e: usize) -> (usize, usize) {
    while s > 0 && !text.is_char_boundary(s) {
        s -= 1;
    }
    while e < text.len() && !text.is_char_boundary(e) {
        e += 1;
    }
    (s, e)
}

fn entropy(secret: &[u8]) -> f64 {
    let text = String::from_utf8_lossy(secret);
    if secret.is_empty() {
        return 0.0;
    }
    let mut counts: HashMap<char, u32> = HashMap::new();
    for c in text.chars() {
        *counts.entry(c).or_insert(0) += 1;
    }
    let inv = 1.0 / f64::from(u32::try_from(secret.len()).unwrap_or(u32::MAX));
    counts
        .values()
        .map(|n| {
            let p = f64::from(*n) * inv;
            -p * p.log2()
        })
        .sum()
}

#[cfg(test)]
mod tests;
