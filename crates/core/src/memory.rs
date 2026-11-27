use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::domain::{RepoId, SessionId};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RecordId {
    pub actor: String,
    pub clock: u64,
}

impl fmt::Display for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.actor, self.clock)
    }
}

impl RecordId {
    pub fn parse(text: &str) -> Option<Self> {
        let (actor, clock) = text.rsplit_once(':')?;
        if actor.is_empty() || !actor.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        Some(Self {
            actor: actor.to_owned(),
            clock: clock.parse().ok()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clock {
    actor: String,
    next: u64,
}

impl Clock {
    pub fn seeded(actor: impl Into<String>, next: u64) -> Self {
        Self {
            actor: actor.into(),
            next,
        }
    }

    pub fn tick(&mut self) -> RecordId {
        let id = RecordId {
            actor: self.actor.clone(),
            clock: self.next,
        };
        self.next = self.next.saturating_add(1);
        id
    }

    pub fn peek(&self) -> u64 {
        self.next
    }

    pub fn actor(&self) -> &str {
        &self.actor
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hlc(u64);

impl Hlc {
    const COUNT_BITS: u32 = 16;
    const COUNT_MAX: u64 = (1 << Self::COUNT_BITS) - 1;

    pub fn new(wall_ms: u64, count: u16) -> Self {
        Self((wall_ms << Self::COUNT_BITS) | u64::from(count))
    }

    pub fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub fn raw(self) -> u64 {
        self.0
    }

    pub fn wall_ms(self) -> u64 {
        self.0 >> Self::COUNT_BITS
    }

    pub fn count(self) -> u16 {
        u16::try_from(self.0 & Self::COUNT_MAX).unwrap_or(u16::MAX)
    }

    pub fn tick(last: Option<Self>, now_ms: u64) -> Self {
        let now = Self::new(now_ms, 0);
        last.map_or(now, |l| now.max(Self(l.0.saturating_add(1))))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Decision,
    Gotcha,
    Convention,
    Note,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Decision, Self::Gotcha, Self::Convention, Self::Note];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Gotcha => "gotcha",
            Self::Convention => "convention",
            Self::Note => "note",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == word)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    Team,
    Personal,
}

impl Audience {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Team => "team",
            Self::Personal => "personal",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        [Self::Team, Self::Personal]
            .into_iter()
            .find(|a| a.as_str() == word)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Reducer,
    Agent,
    Engineer,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Link {
    pub path: String,
    pub blob: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub event: String,
    pub excerpt: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub id: RecordId,
    pub parent: Option<RecordId>,
    pub session: Option<SessionId>,
    pub kind: Kind,
    pub source: Source,
    pub text: String,
    pub links: Vec<Link>,
    pub evidence: Vec<Evidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: RecordId,
    pub parent: Option<RecordId>,
    pub repo: RepoId,
    pub session: Option<SessionId>,
    pub kind: Kind,
    pub source: Source,
    pub text: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: time::OffsetDateTime,
    pub pinned: bool,
    pub uses: u32,
    pub stale: bool,
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CoChange {
    pub a: String,
    pub b: String,
}

impl CoChange {
    pub fn of(x: &str, y: &str) -> Option<Self> {
        let (a, b) = match x.cmp(y) {
            std::cmp::Ordering::Less => (x, y),
            std::cmp::Ordering::Greater => (y, x),
            std::cmp::Ordering::Equal => return None,
        };
        Some(Self {
            a: a.to_owned(),
            b: b.to_owned(),
        })
    }
}

pub const RRF_K: f64 = 60.0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Signals {
    pub fts: Vec<i64>,
    pub vector: Vec<i64>,
    pub paths: Vec<i64>,
    pub cochange: Vec<i64>,
    pub pinned: Vec<i64>,
    pub recency: Vec<i64>,
    pub uses: Vec<i64>,
}

pub fn fuse(s: &Signals, limit: usize) -> Vec<i64> {
    let found: BTreeSet<i64> = [&s.fts, &s.vector, &s.paths, &s.cochange, &s.pinned]
        .into_iter()
        .flatten()
        .copied()
        .collect();
    let mut score: BTreeMap<i64, f64> = BTreeMap::new();
    for list in [
        &s.fts,
        &s.vector,
        &s.paths,
        &s.cochange,
        &s.pinned,
        &s.recency,
        &s.uses,
    ] {
        let mut seen = BTreeSet::new();
        let ranked = list
            .iter()
            .filter(|k| found.contains(k) && seen.insert(**k));
        for (rank, key) in ranked.enumerate() {
            *score.entry(*key).or_insert(0.0) += reciprocal(rank);
        }
    }
    let mut out: Vec<(i64, f64)> = score.into_iter().collect();
    out.sort_by(|x, y| y.1.total_cmp(&x.1).then(y.0.cmp(&x.0)));
    out.into_iter().take(limit).map(|(k, _)| k).collect()
}

fn reciprocal(rank: usize) -> f64 {
    let rank = u32::try_from(rank).unwrap_or(u32::MAX);
    1.0 / (RRF_K + f64::from(rank) + 1.0)
}

pub fn fts_query(text: &str) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for w in text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') {
        let w = stem(&w.to_lowercase());
        if w.chars().count() >= 3 && !words.contains(&w) {
            words.push(w);
        }
    }
    words.truncate(32);
    (!words.is_empty()).then(|| {
        words
            .iter()
            .map(|w| format!("\"{w}\""))
            .collect::<Vec<_>>()
            .join(" OR ")
    })
}

const SUFFIXES: [&str; 6] = ["ings", "ing", "ers", "ed", "es", "s"];

fn stem(word: &str) -> String {
    let n = word.chars().count();
    if word.is_ascii() {
        return SUFFIXES
            .iter()
            .find(|s| word.ends_with(*s) && n - s.len() >= 4)
            .map_or_else(
                || word.to_owned(),
                |s| word[..word.len() - s.len()].to_owned(),
            );
    }
    let keep = match n {
        0..=4 => n,
        5 => 4,
        _ => n - 2,
    };
    word.chars().take(keep).collect()
}

#[cfg(test)]
mod tests;
