use super::markdown::{Piece, pieces};
use super::trail::{Item, Role};

struct Rule {
    leads: &'static [&'static [&'static str]],
    follow: &'static [&'static str],
    adjacent: bool,
}

const DECIDE_RULES: [Rule; 2] = [
    Rule {
        leads: &[&["let", "me", "know"], &["tell", "me"], &["say"]],
        follow: &["if", "whether"],
        adjacent: true,
    },
    Rule {
        leads: &[&["confirm"], &["decide"], &["choose"]],
        follow: &["whether"],
        adjacent: false,
    },
];

pub fn offers_yes_no(text: &str) -> bool {
    let last = closing_paragraph(&visible(text));
    last.contains(['?', '？']) || asks_to_decide(&last)
}

pub fn turn_offers_yes_no(items: &[Item]) -> bool {
    items
        .iter()
        .rev()
        .find(|i| i.role == Role::Assistant && !i.text.trim().is_empty())
        .is_some_and(|i| offers_yes_no(&i.text))
}

fn visible(text: &str) -> String {
    let mut out = String::new();
    for piece in pieces(text) {
        match piece {
            Piece::Prose(t) => out.push_str(t),
            Piece::Inline { .. } => {}
            Piece::Fence { .. } => out.push_str("\n\n"),
        }
    }
    out
}

fn closing_paragraph(text: &str) -> String {
    let mut last = String::new();
    let mut cur = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                last = std::mem::take(&mut cur);
            }
        } else {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    if cur.is_empty() { last } else { cur }
}

fn words(text: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut sentence = 0;
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || c == '\'' || c == '’' {
            cur.extend(c.to_lowercase());
            continue;
        }
        if !cur.is_empty() {
            out.push((std::mem::take(&mut cur), sentence));
        }
        if matches!(c, '.' | '!' | '…') {
            sentence += 1;
        }
    }
    if !cur.is_empty() {
        out.push((cur, sentence));
    }
    out
}

fn asks_to_decide(paragraph: &str) -> bool {
    let w = words(paragraph);
    DECIDE_RULES.iter().any(|rule| {
        rule.leads
            .iter()
            .any(|lead| (0..w.len()).any(|i| rule_matches_at(rule, lead, &w, i)))
    })
}

fn rule_matches_at(rule: &Rule, lead: &[&str], w: &[(String, usize)], i: usize) -> bool {
    let Some(head) = w.get(i..i + lead.len()) else {
        return false;
    };
    let sentence = w[i].1;
    let lead_ok = head
        .iter()
        .zip(lead)
        .all(|((word, s), want)| word == want && *s == sentence);
    if !lead_ok {
        return false;
    }
    let mut rest = w[i + lead.len()..]
        .iter()
        .take_while(|(_, s)| *s == sentence)
        .map(|(word, _)| word.as_str());
    if rule.adjacent {
        rest.next().is_some_and(|x| rule.follow.contains(&x))
    } else {
        rest.any(|x| rule.follow.contains(&x))
    }
}

#[cfg(test)]
mod tests;
