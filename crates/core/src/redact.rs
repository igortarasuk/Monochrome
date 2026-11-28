mod builtin;
mod encode;
mod files;
mod gitleaks;
mod known;
mod memory;
mod rules;

pub use encode::needles;
pub use files::{SENSITIVE_FILES, Sensitive, read_paths};

pub use rules::{
    Action, Ctx, Found, HOME_RULE, Hit, Home, KNOWN_RULE, MEMORY_RULE, Match, Named, Outcome,
    PATTERN_MAX, Rule, RuleError, Rules, Scope, Span, Surface, TILDE, builtin_rules, check_one,
    class, validate, with_builtins,
};
pub(crate) use rules::{faults, shrinks};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Masked(String);

impl Masked {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Masked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Masked(..)")
    }
}

/// Text that went through the redaction rules. The store binds every column it declares as
/// masked text through this type, so unmasked text cannot reach those columns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Redacted(String);

impl Redacted {
    pub fn new(text: &str) -> Self {
        Rules::builtin().mask(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A JSON document whose string values under `keys` (all of them when `keys` is empty) are
    /// masked.
    pub fn json(text: &str, keys: &[&str]) -> Self {
        Rules::builtin().mask_json(text, keys)
    }

    /// Text read back from an archive that only ever receives masked text (the recorded
    /// transcript). The one way in that does not mask; use it for nothing else.
    pub fn from_archive(text: &str) -> Self {
        Self(text.to_owned())
    }

    /// One line: line breaks become spaces.
    #[must_use]
    pub fn flatten(&self) -> Self {
        Self(self.0.replace(['\n', '\r'], " "))
    }

    /// The home directory shown as `~`.
    #[must_use]
    pub fn under(&self, home: &Home) -> Self {
        Self(home.mask(&self.0))
    }

    /// A command line kept as a JSON list of words.
    pub fn argv(text: &str) -> Self {
        Rules::builtin().mask_argv(text)
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl Rules {
    pub fn mask(&self, text: &str) -> Redacted {
        Redacted(self.apply(text, &Ctx::archive()).text)
    }

    /// Masks the string values inside a JSON document, so a match cannot cut the structure and
    /// ids and hashes beside the text stay whole. Only values under `keys` are masked (every
    /// string when `keys` is empty). Text that is not JSON is masked as plain text; a document
    /// that changes nothing comes back byte for byte.
    pub fn mask_json(&self, text: &str, keys: &[&str]) -> Redacted {
        let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(text) else {
            return self.mask(text);
        };
        if !self.mask_leaves(&mut doc, (keys, keys.is_empty())) {
            return Redacted(text.to_owned());
        }
        Redacted(doc.to_string())
    }

    /// A command line kept as a JSON list of words. The rules read the words as one line, so a
    /// secret that follows its flag (`--token abc`) is found; each word is masked on its own too.
    /// Text that is not a list of strings is masked as plain text.
    pub fn mask_argv(&self, text: &str) -> Redacted {
        let Ok(words) = serde_json::from_str::<Vec<String>>(text) else {
            return self.mask(text);
        };
        let line = words.join(" ");
        let spans = self.find(&line, &Ctx::archive()).spans;
        let mut done = vec![false; spans.len()];
        let mut at = 0;
        let clean: Vec<String> = words
            .iter()
            .map(|w| {
                let (start, end) = (at, at + w.len());
                at = end + 1;
                let mut out = String::new();
                let mut cur = start;
                for (i, s) in spans.iter().enumerate() {
                    if s.start >= end || s.end <= start {
                        continue;
                    }
                    out.push_str(&line[cur..s.start.max(cur)]);
                    if !std::mem::replace(&mut done[i], true) {
                        out.push_str(&s.output(&line[s.start..s.end]));
                    }
                    cur = s.end.min(end).max(cur);
                }
                out.push_str(&line[cur..end]);
                self.mask(&out).into_string()
            })
            .collect();
        if clean == words {
            return Redacted(text.to_owned());
        }
        Redacted(serde_json::to_string(&clean).unwrap_or_else(|_| self.mask(text).into_string()))
    }

    fn mask_leaves(&self, v: &mut serde_json::Value, (keys, inside): (&[&str], bool)) -> bool {
        use serde_json::Value;
        match v {
            Value::String(s) if inside => {
                let clean = self.mask(s).into_string();
                let changed = clean != *s;
                *s = clean;
                changed
            }
            Value::Array(items) => items
                .iter_mut()
                .fold(false, |c, i| self.mask_leaves(i, (keys, inside)) | c),
            Value::Object(map) => map.iter_mut().fold(false, |c, (k, i)| {
                self.mask_leaves(i, (keys, inside || keys.contains(&k.as_str()))) | c
            }),
            _ => false,
        }
    }
}

impl std::ops::Deref for Redacted {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Redacted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn prepare() -> usize {
    Rules::builtin().len()
}

pub fn redact_text(text: &str) -> String {
    Redacted::new(text).into_string()
}

pub fn mask_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| matches!(c, '/' | '?' | '#' | '\'' | '"') || c.is_whitespace())
            .unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(at) => {
                out.push_str("***");
                rest = &tail[at..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
