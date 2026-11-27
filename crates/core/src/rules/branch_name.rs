use crate::domain::{Task, TaskSource};

pub(crate) const MAX_LEN: usize = 60;

const LOCAL_PREFIX: &str = "local/";

const FALLBACK: &str = "task";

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
    let mut name = prefix;
    let budget = MAX_LEN.saturating_sub(name.len());
    name.push_str(&fit(&title, budget));
    name.truncate(MAX_LEN);
    name.trim_end_matches(['-', '/']).to_owned()
}

fn fit(words: &[String], budget: usize) -> String {
    let mut out = String::new();
    for w in words {
        let extra = usize::from(!out.is_empty());
        if out.len() + extra + w.len() > budget {
            break;
        }
        if extra == 1 {
            out.push('-');
        }
        out.push_str(w);
    }
    if out.is_empty() {
        out = words[0].chars().take(budget).collect();
    }
    out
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
