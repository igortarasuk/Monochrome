use mono_core::memory::Kind;

use super::model::PassRow;

pub(crate) const PASS: &str = "◇ memory pass";
pub(crate) const UNDO: &str = "Undo";
pub(crate) const UNDONE: &str = "undone";

pub(crate) fn group(sign: char) -> &'static str {
    match sign {
        '+' => "Added",
        '~' => "Replaced",
        _ => "Removed",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    Same(String),
    Del(String),
    Ins(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) sign: char,
    pub(crate) kind: Kind,
    pub(crate) words: Vec<Word>,
}

pub(crate) fn word_diff(old: &str, new: &str) -> Vec<Word> {
    let a: Vec<&str> = old.split_whitespace().collect();
    let b: Vec<&str> = new.split_whitespace().collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(Word::Same(a[i].to_owned()));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(Word::Del(a[i].to_owned()));
            i += 1;
        } else {
            out.push(Word::Ins(b[j].to_owned()));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(|w| Word::Del((*w).to_owned())));
    out.extend(b[j..].iter().map(|w| Word::Ins((*w).to_owned())));
    out
}

pub(crate) fn head_bits(label: &str) -> Vec<(String, u32)> {
    let Some((before, counts)) = label.rsplit_once(" · +") else {
        return vec![(label.to_owned(), crate::theme::TEXT_MUTED)];
    };
    let mut bits = vec![(before.to_owned(), crate::theme::TEXT_FAINT)];
    let counts = format!("+{counts}");
    let mut words = counts.split(' ');
    let tones = [
        crate::theme::ADDED,
        crate::theme::MODIFIED,
        crate::theme::REMOVED,
    ];
    for (w, ink) in words.by_ref().zip(tones) {
        bits.push((format!("{w} "), ink));
    }
    let rest = words.collect::<Vec<_>>().join(" ");
    if !rest.is_empty() {
        bits.push((rest, crate::theme::TEXT_MUTED));
    }
    bits
}

pub(crate) fn summary(p: &PassRow) -> String {
    let when = if p.when.is_empty() {
        String::new()
    } else {
        format!(" {}", p.when)
    };
    format!(
        "{PASS}{when} · +{} ~{} −{}",
        p.added.len(),
        p.replaced.len(),
        p.removed.len()
    )
}

pub(crate) fn lines(p: &PassRow) -> Vec<Line> {
    let words = |t: &str, f: fn(String) -> Word| -> Vec<Word> {
        t.split_whitespace().map(|w| f(w.to_owned())).collect()
    };
    let mut out: Vec<Line> = p
        .added
        .iter()
        .map(|(kind, t)| Line {
            sign: '+',
            kind: *kind,
            words: words(t, Word::Same),
        })
        .collect();
    out.extend(p.replaced.iter().map(|(kind, old, new)| Line {
        sign: '~',
        kind: *kind,
        words: word_diff(old, new),
    }));
    out.extend(p.removed.iter().map(|(kind, t)| Line {
        sign: '−',
        kind: *kind,
        words: words(t, Word::Del),
    }));
    out
}

#[cfg(test)]
mod tests;
