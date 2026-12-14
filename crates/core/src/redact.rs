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

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Redacted(String);

impl Redacted {
    pub fn archive(text: &str) -> Self {
        Rules::builtin().mask(text, Surface::Archive)
    }

    pub fn precise(text: &str) -> Self {
        Rules::builtin().mask(text, Surface::Precise)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn json(text: &str, keys: &[&str], surface: Surface) -> Self {
        Rules::builtin().mask_json(text, keys, surface)
    }

    pub fn from_archive(text: &str) -> Self {
        Self(text.to_owned())
    }

    #[must_use]
    pub fn flatten(&self) -> Self {
        Self(self.0.replace(['\n', '\r'], " "))
    }

    #[must_use]
    pub fn under(&self, home: &Home) -> Self {
        Self(home.mask(&self.0))
    }

    pub fn argv(text: &str) -> Self {
        Rules::builtin().mask_argv(text)
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl Rules {
    pub fn mask(&self, text: &str, surface: Surface) -> Redacted {
        let ctx = Ctx {
            surface,
            ..Ctx::default()
        };
        Redacted(self.apply(text, &ctx).text)
    }

    pub fn mask_json(&self, text: &str, keys: &[&str], surface: Surface) -> Redacted {
        let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(text) else {
            return self.mask(text, surface);
        };
        if !self.mask_leaves(&mut doc, (keys, keys.is_empty()), surface) {
            return Redacted(text.to_owned());
        }
        Redacted(doc.to_string())
    }

    pub fn mask_argv(&self, text: &str) -> Redacted {
        let archive = |t: &str| self.mask(t, Surface::Archive);
        let Ok(words) = serde_json::from_str::<Vec<String>>(text) else {
            return archive(text);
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
                archive(&out).into_string()
            })
            .collect();
        if clean == words {
            return Redacted(text.to_owned());
        }
        Redacted(serde_json::to_string(&clean).unwrap_or_else(|_| archive(text).into_string()))
    }

    fn mask_leaves(
        &self,
        v: &mut serde_json::Value,
        (keys, inside): (&[&str], bool),
        surface: Surface,
    ) -> bool {
        use serde_json::Value;
        match v {
            Value::String(s) if inside => {
                let clean = self.mask(s, surface).into_string();
                let changed = clean != *s;
                *s = clean;
                changed
            }
            Value::Array(items) => items.iter_mut().fold(false, |c, i| {
                self.mask_leaves(i, (keys, inside), surface) | c
            }),
            Value::Object(map) => map.iter_mut().fold(false, |c, (k, i)| {
                let inside = inside || keys.contains(&k.as_str());
                self.mask_leaves(i, (keys, inside), surface) | c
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
    Redacted::archive(text).into_string()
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
