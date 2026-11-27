use aho_corasick::{AhoCorasick, AhoCorasickBuilder, AhoCorasickKind, Input, MatchKind};
use zeroize::Zeroizing;

use super::encode;

pub(crate) const WINDOW: usize = 8;
pub(crate) const WINDOW_FROM: usize = 12;
pub(crate) const WINDOW_TO: usize = 256;
pub(crate) const FORMS_MIN: usize = 8;
const ONE_CLASS_MIN: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Exact,
    Case,
    Reversed,
    Spaced,
    Window,
}

impl Form {
    pub(crate) fn name(self) -> Option<&'static str> {
        match self {
            Form::Exact => None,
            Form::Case => Some("case"),
            Form::Reversed => Some("reversed"),
            Form::Spaced => Some("spaced"),
            Form::Window => Some("window"),
        }
    }
}

struct Pattern {
    form: Form,
    exact: Vec<Zeroizing<String>>,
    at: Option<(usize, usize)>,
}

#[derive(Default)]
pub(crate) struct Known {
    values: Vec<Zeroizing<String>>,
    strict: Option<AhoCorasick>,
    folded: Option<AhoCorasick>,
    patterns: Vec<Pattern>,
    stripped: Option<AhoCorasick>,
    forms: usize,
}

fn classes(text: &str) -> usize {
    let letter = text.chars().any(char::is_alphabetic);
    let digit = text.chars().any(|c| c.is_ascii_digit());
    let other = text.chars().any(|c| !c.is_alphanumeric());
    [letter, digit, other].iter().filter(|c| **c).count()
}

fn window_like(window: &str) -> bool {
    window.chars().any(char::is_alphabetic) && window.chars().any(|c| c.is_ascii_digit())
}

pub(crate) fn transformable(value: &str) -> bool {
    value.len() >= FORMS_MIN && (classes(value) >= 2 || value.len() >= ONE_CLASS_MIN)
}

pub(crate) fn separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '-' | '.'
                | '_'
                | '\u{00ad}'
                | '\u{200b}'
                | '\u{200c}'
                | '\u{200d}'
                | '\u{2060}'
                | '\u{feff}'
        )
}

fn finder(needles: &[Zeroizing<String>], fold: bool) -> Option<AhoCorasick> {
    if needles.is_empty() {
        return None;
    }
    AhoCorasickBuilder::new()
        .kind(Some(AhoCorasickKind::ContiguousNFA))
        .match_kind(MatchKind::LeftmostLongest)
        .ascii_case_insensitive(fold)
        .build(needles.iter().map(|n| n.as_bytes()))
        .ok()
}

fn trimmed(value: &str) -> &str {
    value
        .strip_suffix("\r\n")
        .or_else(|| value.strip_suffix('\n'))
        .unwrap_or(value)
}

type Later = (Zeroizing<String>, Form, Option<(usize, usize)>);

fn folded_key(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for b in text.bytes() {
        b.to_ascii_lowercase().hash(&mut h);
    }
    h.finish()
}

#[derive(Default)]
struct Folded {
    needles: Vec<Zeroizing<String>>,
    patterns: Vec<Pattern>,
    index: std::collections::HashMap<u64, Vec<usize>>,
}

impl Folded {
    fn add(&mut self, n: Zeroizing<String>, form: Form, at: Option<(usize, usize)>) {
        let key = folded_key(&n);
        let same = self.index.get(&key).and_then(|ix| {
            ix.iter()
                .copied()
                .find(|i| self.needles[*i].eq_ignore_ascii_case(&n))
        });
        if let Some(i) = same {
            let p = &mut self.patterns[i];
            if form == Form::Exact && !p.exact.iter().any(|q| q.as_str() == n.as_str()) {
                p.exact.push(n);
            }
            return;
        }
        let exact = if form == Form::Exact {
            vec![n.clone()]
        } else {
            Vec::new()
        };
        self.index.entry(key).or_default().push(self.needles.len());
        self.needles.push(n);
        self.patterns.push(Pattern { form, exact, at });
    }
}

impl Known {
    pub(crate) fn new<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        Self::with(values, true)
    }

    pub(crate) fn exact<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        Self::with(values, false)
    }

    fn with<'a>(values: impl IntoIterator<Item = &'a str>, forms: bool) -> Self {
        let mut k = Known::default();
        for v in values {
            if !k.values.iter().any(|q| q.as_str() == v) {
                k.values.push(Zeroizing::new(v.to_owned()));
            }
        }
        k.build(forms);
        k
    }

    pub(crate) fn len(&self) -> usize {
        self.forms
    }

    fn build(&mut self, forms: bool) {
        let mut strict: Vec<Zeroizing<String>> = Vec::new();
        let mut folded = Folded::default();
        let mut stripped = Folded::default();
        let mut later: Vec<Later> = Vec::new();
        for (vi, v) in self.values.iter().enumerate() {
            let t = trimmed(v);
            if !forms || !transformable(t) {
                for n in encode::needles(v) {
                    if !strict.iter().any(|q| q.as_str() == n.as_str()) {
                        strict.push(n);
                    }
                }
                continue;
            }
            for n in encode::needles(v) {
                folded.add(n, Form::Exact, None);
            }
            later.push((
                Zeroizing::new(t.chars().rev().collect()),
                Form::Reversed,
                None,
            ));
            let bare: Zeroizing<String> =
                Zeroizing::new(t.chars().filter(|c| !separator(*c)).collect());
            if bare.len() >= FORMS_MIN {
                let back = Zeroizing::new(bare.chars().rev().collect());
                for n in [bare, back] {
                    stripped.add(n, Form::Spaced, None);
                }
            }
            if (WINDOW_FROM..=WINDOW_TO).contains(&t.len()) {
                for s in 0..=t.len() - WINDOW {
                    let Some(w) = t.get(s..s + WINDOW) else {
                        continue;
                    };
                    if window_like(w) {
                        later.push((Zeroizing::new(w.to_owned()), Form::Window, Some((vi, s))));
                    }
                }
            }
        }
        for (n, form, at) in later {
            folded.add(n, form, at);
        }
        self.forms = strict.len() + folded.needles.len() + stripped.needles.len();
        self.strict = finder(&strict, false);
        self.folded = finder(&folded.needles, true);
        self.patterns = folded.patterns;
        self.stripped = finder(&stripped.needles, true);
    }

    pub(crate) fn find(&self, text: &str) -> Vec<(usize, usize, Form)> {
        let mut out: Vec<(usize, usize, Form)> = Vec::new();
        if let Some(f) = &self.strict {
            out.extend(f.find_iter(text).map(|m| (m.start(), m.end(), Form::Exact)));
        }
        if let Some(f) = &self.folded {
            self.find_folded(f, text, &mut out);
        }
        out.retain(|(s, e, _)| text.is_char_boundary(*s) && text.is_char_boundary(*e));
        out.sort_unstable_by_key(|(s, e, _)| (*s, *e));
        if let Some(f) = &self.stripped {
            let spaced = find_stripped(f, text, &out);
            if !spaced.is_empty() {
                out.extend(spaced);
                out.sort_unstable_by_key(|(s, e, _)| (*s, *e));
            }
        }
        out
    }

    fn find_folded(&self, f: &AhoCorasick, text: &str, out: &mut Vec<(usize, usize, Form)>) {
        let bytes = text.as_bytes();
        let mut pos = 0;
        while pos < bytes.len() {
            let Some(m) = f.find(Input::new(text).range(pos..)) else {
                break;
            };
            let Some(p) = self.patterns.get(m.pattern().as_usize()) else {
                break;
            };
            let (s, mut e) = (m.start(), m.end());
            let form = match p.form {
                Form::Exact if p.exact.iter().any(|n| n.as_bytes() == &bytes[s..e]) => Form::Exact,
                Form::Exact => Form::Case,
                other => other,
            };
            if let Some((vi, at)) = p.at {
                let v = self.values[vi].as_bytes();
                let mut k = at + (e - s);
                while e < bytes.len() && k < v.len() && bytes[e].eq_ignore_ascii_case(&v[k]) {
                    e += 1;
                    k += 1;
                }
                while !text.is_char_boundary(e) {
                    e -= 1;
                }
            }
            out.push((s, e, form));
            pos = e.max(s + 1);
        }
    }
}

fn find_stripped(
    f: &AhoCorasick,
    text: &str,
    direct: &[(usize, usize, Form)],
) -> Vec<(usize, usize, Form)> {
    if u32::try_from(text.len()).is_err() {
        return Vec::new();
    }
    let mut bare = String::with_capacity(text.len());
    let mut shifts: Vec<(u32, u32)> = Vec::new();
    let mut removed = 0usize;
    let mut pending = false;
    for c in text.chars() {
        if separator(c) {
            removed += c.len_utf8();
            pending = true;
            continue;
        }
        if pending {
            shifts.push((
                u32::try_from(bare.len()).unwrap_or(u32::MAX),
                u32::try_from(removed).unwrap_or(u32::MAX),
            ));
            pending = false;
        }
        bare.push(c);
    }
    let shift = |at: usize| -> usize {
        let at = u32::try_from(at).unwrap_or(u32::MAX);
        let k = shifts.partition_point(|(p, _)| *p <= at);
        k.checked_sub(1).map_or(0, |k| shifts[k].1 as usize)
    };
    f.find_iter(&bare)
        .filter_map(|m| {
            let s = m.start() + shift(m.start());
            let e = m.end() + shift(m.end() - 1);
            let inside = direct.iter().any(|(ds, de, _)| *ds <= s && e <= *de);
            (!inside).then_some((s, e, Form::Spaced))
        })
        .collect()
}

#[cfg(test)]
mod tests;
