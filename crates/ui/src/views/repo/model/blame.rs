use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mono_core::editor::EditorModel;
use mono_core::zone::LocalZone;
use mono_git::parse::blame::BlameLine;
use time::OffsetDateTime;

use super::Effect;
use super::RepoModel;
use super::editors::Doc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BlameKey {
    pub head: String,
    pub blob: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlameJob {
    pub rel: String,
    pub seq: u64,
    pub known: Option<BlameKey>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BlameOut {
    Same(BlameKey),
    Fresh(BlameKey, Arc<Vec<BlameLine>>),
    Failed(String),
}

#[derive(Debug)]
pub(crate) struct Blames {
    pub enabled: bool,
    seq: u64,
    applied: HashMap<String, u64>,
    held: HashMap<String, (BlameKey, Arc<Vec<BlameLine>>, i64)>,
    messages: HashMap<String, String>,
    asked: HashSet<String>,
}

const MESSAGES_CAP: usize = 512;

impl Default for Blames {
    fn default() -> Self {
        Self {
            enabled: true,
            seq: 0,
            applied: HashMap::new(),
            held: HashMap::new(),
            messages: HashMap::new(),
            asked: HashSet::new(),
        }
    }
}

impl Blames {
    pub(crate) fn ask(&mut self, rel: &str) -> Option<BlameJob> {
        if !self.enabled {
            return None;
        }
        self.seq += 1;
        Some(BlameJob {
            rel: rel.to_owned(),
            seq: self.seq,
            known: self.held.get(rel).map(|(k, ..)| k.clone()),
        })
    }

    pub(crate) fn done(&mut self, rel: &str, seq: u64, now_unix: i64, out: BlameOut) -> bool {
        if self.applied.get(rel).is_some_and(|s| *s > seq) {
            return false;
        }
        self.applied.insert(rel.to_owned(), seq);
        match out {
            BlameOut::Same(_) => {
                if let Some(held) = self.held.get_mut(rel) {
                    held.2 = now_unix;
                }
            }
            BlameOut::Fresh(key, lines) => {
                self.held.insert(rel.to_owned(), (key, lines, now_unix));
            }
            BlameOut::Failed(why) => {
                tracing::debug!(file = rel, "no inline blame: {why}");
                self.held.remove(rel);
            }
        }
        true
    }

    pub(crate) fn of(&self, rel: &str) -> Option<(&[BlameLine], i64)> {
        self.held.get(rel).map(|(_, l, at)| (l.as_slice(), *at))
    }

    #[cfg(test)]
    pub(crate) fn answered(&self, rel: &str) -> bool {
        self.applied.contains_key(rel)
    }

    pub(crate) fn ask_message(&mut self, oid: &str) -> Option<String> {
        let hex = matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit());
        if !hex || self.asked.contains(oid) {
            return None;
        }
        if self.asked.len() >= MESSAGES_CAP {
            self.asked.clear();
            self.messages.clear();
        }
        self.asked.insert(oid.to_owned());
        Some(oid.to_owned())
    }

    pub(crate) fn message_done(&mut self, oid: &str, text: Option<String>) {
        if !self.asked.contains(oid) {
            return;
        }
        if let Some(t) = text
            .map(|t| t.trim_end().to_owned())
            .filter(|t| !t.is_empty())
        {
            self.messages.insert(oid.to_owned(), t);
        }
    }

    pub(crate) fn message(&self, oid: &str) -> Option<&str> {
        self.messages.get(oid).map(String::as_str)
    }

    /// Follows files to their new paths after a move.
    pub(crate) fn rekey(&mut self, map: impl Fn(&str) -> Option<String>) {
        let key = |k: String| map(&k).unwrap_or(k);
        self.held = std::mem::take(&mut self.held)
            .into_iter()
            .map(|(k, v)| (key(k), v))
            .collect();
        self.applied = std::mem::take(&mut self.applied)
            .into_iter()
            .map(|(k, v)| (key(k), v))
            .collect();
    }

    pub(crate) fn forget(&mut self, rel: &str) {
        self.held.remove(rel);
        self.applied.remove(rel);
    }
}

pub(crate) fn blame_age(now_unix: i64, then_unix: i64) -> String {
    let days = (now_unix - then_unix).max(0) / 86_400;
    let (n, unit) = match days {
        0 => return "today".into(),
        1..30 => (days, "day"),
        30..365 => (days / 30, "month"),
        _ => (days / 365, "year"),
    };
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{s} ago")
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BlameCard {
    pub author: String,
    pub email: String,
    pub message: String,
    pub date: String,
    pub oid: String,
}

impl BlameCard {
    pub(crate) fn short(&self) -> &str {
        self.oid.get(..7).unwrap_or(&self.oid)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct InlineBlame {
    pub line: usize,
    pub text: String,
    pub card: Option<BlameCard>,
}

pub(crate) fn card_date(t: i64, zone: &LocalZone) -> String {
    let Ok(t) = OffsetDateTime::from_unix_timestamp(t) else {
        return String::new();
    };
    let t = zone.to_local(t);
    format!(
        "{:02}/{:02}/{:04} {:02}:{:02}",
        t.day(),
        u8::from(t.month()),
        t.year(),
        t.hour(),
        t.minute()
    )
}

pub(crate) fn card_of(b: &BlameLine, message: Option<&str>, zone: &LocalZone) -> Option<BlameCard> {
    let oid = b.oid.clone()?;
    Some(BlameCard {
        author: b.author.clone(),
        email: b.author_mail.clone(),
        message: message.map_or_else(|| b.summary.clone(), str::to_owned),
        date: card_date(b.author_time, zone),
        oid,
    })
}

pub(crate) fn blame_line(model: &EditorModel, line: usize, blamed: usize) -> Option<usize> {
    let saved = model.saved_lines()?;
    if saved != blamed && saved != blamed + 1 {
        return None;
    }
    model.saved_line(line).filter(|l| *l < blamed)
}

pub(crate) fn inline_blame(
    model: &EditorModel,
    blames: &Blames,
    blame: &[BlameLine],
    now_unix: i64,
    zone: &LocalZone,
) -> Option<InlineBlame> {
    let doc = model.doc();
    let line = doc.line_col(doc.selection().head).0;
    let saved = blame_line(model, line, blame.len())?;
    let entry = blame.get(saved).filter(|b| b.line as usize == saved + 1)?;
    let Some(oid) = entry.oid.as_deref() else {
        return Some(InlineBlame {
            line,
            text: "Not committed yet".into(),
            card: None,
        });
    };
    Some(InlineBlame {
        line,
        text: format!(
            "{}, {}",
            entry.author,
            blame_age(now_unix, entry.author_time)
        ),
        card: card_of(entry, blames.message(oid), zone),
    })
}

impl RepoModel {
    pub(super) fn blame_jobs<'a>(
        &mut self,
        rels: impl IntoIterator<Item = &'a str>,
    ) -> Vec<Effect> {
        rels.into_iter()
            .filter_map(|rel| self.editors.blames.ask(rel))
            .map(Effect::Blame)
            .collect()
    }

    pub(super) fn open_files(&self) -> Vec<String> {
        self.editors
            .docs
            .iter()
            .filter(|(_, d)| matches!(d, Doc::Open(_)))
            .map(|(r, _)| r.clone())
            .collect()
    }

    pub(super) fn blamed(
        &mut self,
        rel: &str,
        seq: u64,
        now: i64,
        out: Arc<BlameOut>,
    ) -> Vec<Effect> {
        let out = Arc::try_unwrap(out).unwrap_or_else(|a| (*a).clone());
        self.editors.blames.done(rel, seq, now, out);
        Vec::new()
    }

    pub(crate) fn inline_blame_of(
        &self,
        group: u32,
        rel: &str,
        zone: &LocalZone,
    ) -> Option<InlineBlame> {
        let blames = &self.editors.blames;
        if !blames.enabled || group != self.tabs.focus_group() {
            return None;
        }
        let (lines, now) = blames.of(rel)?;
        inline_blame(self.editors.model(rel)?, blames, lines, now, zone)
    }

    pub(super) fn card_opened(&mut self, oid: &str) -> Vec<Effect> {
        self.editors
            .blames
            .ask_message(oid)
            .map(Effect::CommitMessage)
            .into_iter()
            .collect()
    }

    pub(super) fn message_read(&mut self, oid: &str, text: Option<String>) -> Vec<Effect> {
        self.editors.blames.message_done(oid, text);
        Vec::new()
    }

    pub(super) fn set_inline_blame(&mut self, on: bool) -> Vec<Effect> {
        let was = std::mem::replace(&mut self.editors.blames.enabled, on);
        if !on || was {
            return Vec::new();
        }
        let rels = self.open_files();
        self.blame_jobs(rels.iter().map(String::as_str))
    }
}

#[cfg(test)]
mod tests;
