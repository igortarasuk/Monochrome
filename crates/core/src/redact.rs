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

pub fn prepare() -> usize {
    Rules::builtin().len()
}

pub fn redact_text(text: &str) -> String {
    Rules::builtin().apply(text, &Ctx::archive()).text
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
