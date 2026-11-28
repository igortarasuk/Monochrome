use std::fmt::Write;

use sha2::{Digest, Sha256};

use crate::domain::{Task, TaskSource};

pub(crate) const MAX_LEN: usize = 60;

const LOCAL_PREFIX: &str = "local/";

const FALLBACK: &str = "task";

const DIGEST_LEN: usize = 6;

const SUFFIX_LEN: usize = 1 + DIGEST_LEN;

const LONG_WORD: usize = 16;

const MIN_HEAD: usize = 8;

pub fn for_task(task: &Task) -> String {
    let title = words(&task.title);
    let prefix = match &task.source {
        TaskSource::Linear { identifier, .. } => {
            let id = words(identifier).join("-");
            if id.is_empty() {
                LOCAL_PREFIX.to_owned()
            } else {
                format!("{id}-")
            }
        }
        TaskSource::Local => LOCAL_PREFIX.to_owned(),
    };
    let title = if title.is_empty() {
        vec![FALLBACK.to_owned()]
    } else {
        title
    };
    let whole = fit(&title, MAX_LEN.saturating_sub(prefix.len()));
    if !whole.cut && prefix.len() + whole.text.len() <= MAX_LEN {
        return tidy(&format!("{prefix}{}", whole.text));
    }
    let room = MAX_LEN - SUFFIX_LEN;
    let mut head = prefix.clone();
    head.truncate(room);
    let cut = fit(&title, room.saturating_sub(head.len()));
    let mut name = tidy(&format!("{head}{}", cut.text));
    name.push('-');
    name.push_str(&digest(&prefix, &title));
    name
}

fn tidy(name: &str) -> String {
    name.trim_end_matches(['-', '/']).to_owned()
}

fn digest(prefix: &str, title: &[String]) -> String {
    let hash = Sha256::digest(format!("{prefix}{}", title.join("-")).as_bytes());
    hash[..DIGEST_LEN / 2]
        .iter()
        .fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

struct Fitted {
    text: String,
    cut: bool,
}

fn fit(words: &[String], budget: usize) -> Fitted {
    let mut text = String::new();
    for w in words {
        let extra = usize::from(!text.is_empty());
        let left = budget.saturating_sub(text.len() + extra);
        if w.len() > left {
            if text.is_empty() || (w.len() > LONG_WORD && left >= MIN_HEAD) {
                text.push_str(&"-".repeat(extra));
                text.push_str(&w[..left]);
            }
            return Fitted { text, cut: true };
        }
        text.push_str(&"-".repeat(extra));
        text.push_str(w);
    }
    Fitted { text, cut: false }
}

fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if is_apostrophe(c) {
            continue;
        }
        if c.is_ascii_alphanumeric() {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’' | 'ʼ' | '`' | '´')
}

#[cfg(test)]
mod tests;
