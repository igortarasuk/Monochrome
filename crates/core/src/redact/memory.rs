use std::collections::HashMap;

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::known::{Form, Known};
use super::rules::{Ctx, Found};

pub(crate) const MEMORY_MIN: usize = 8;
pub(crate) const MEMORY_MAX: usize = 256;
const VALUES_MAX: usize = 4096;
pub(crate) const CACHE_MIN: usize = 256;
const CACHE_MAX: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Teach {
    Guess,
    Strong,
    Vault,
}

pub(crate) fn memorable(value: &str, teach: Teach) -> bool {
    if teach == Teach::Guess
        || !(MEMORY_MIN..=MEMORY_MAX).contains(&value.len())
        || value.bytes().all(|c| c == b'*')
    {
        return false;
    }
    let upper = value.chars().any(|c| c.is_ascii_uppercase());
    let lower = value.chars().any(|c| c.is_ascii_lowercase());
    let digit = value.chars().any(|c| c.is_ascii_digit());
    let other = value.chars().any(|c| !c.is_ascii_alphanumeric());
    let classes = [upper, lower, digit, other].iter().filter(|c| **c).count();
    classes >= 2
}

#[derive(Default)]
pub(crate) struct Memory {
    values: Vec<(Zeroizing<String>, Teach)>,
    known: Known,
    taught: Known,
    stale: bool,
    pub(crate) generation: u64,
}

impl Memory {
    pub(crate) fn learn(&mut self, value: &str, teach: Teach) -> bool {
        if !memorable(value, teach) {
            return false;
        }
        if let Some(had) = self.values.iter_mut().find(|v| v.0.as_str() == value) {
            if teach <= had.1 {
                return false;
            }
            had.1 = teach;
        } else if self.values.len() >= VALUES_MAX {
            return false;
        } else {
            self.values.push((Zeroizing::new(value.to_owned()), teach));
        }
        self.stale = true;
        self.generation += 1;
        true
    }

    pub(crate) fn absorb(&mut self, other: &Memory) {
        let before = self.generation;
        for (v, teach) in &other.values {
            match self.values.iter_mut().find(|q| q.0.as_str() == v.as_str()) {
                Some(had) if *teach > had.1 => {
                    had.1 = *teach;
                    self.generation = before + 1;
                }
                Some(_) => {}
                None => {
                    self.values.push((v.clone(), *teach));
                    self.generation = before + 1;
                }
            }
        }
        self.stale |= self.generation != before;
    }

    pub(crate) fn find(&mut self, text: &str, vault: bool) -> Vec<(usize, usize, Form)> {
        if self.stale {
            let of = |want: Teach| self.values.iter().filter(move |v| v.1 == want);
            self.known = Known::new(of(Teach::Strong).map(|v| v.0.as_str()));
            self.taught = Known::new(of(Teach::Vault).map(|v| v.0.as_str()));
            self.stale = false;
        }
        if vault {
            return self.taught.find(text);
        }
        self.known.find(text)
    }

    pub(crate) fn len(&self) -> usize {
        self.values.len()
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    generation: u64,
    map: HashMap<[u8; 32], Found>,
}

pub(crate) fn key(text: &str, ctx: &Ctx<'_>) -> [u8; 32] {
    let mut h = Sha256::new();
    let part = |h: &mut Sha256, s: Option<&str>| match s {
        Some(s) => {
            h.update([1]);
            h.update(s.len().to_le_bytes());
            h.update(s.as_bytes());
        }
        None => h.update([0]),
    };
    h.update([match ctx.surface {
        super::Surface::Archive => 0,
        super::Surface::Wire => 1,
        super::Surface::Precise => 2,
    }]);
    part(&mut h, ctx.tool);
    part(&mut h, ctx.path);
    part(&mut h, ctx.project);
    h.update(text.as_bytes());
    h.finalize().into()
}

impl Cache {
    pub(crate) fn get(&mut self, key: &[u8; 32], generation: u64) -> Option<Found> {
        if self.generation != generation {
            self.map.clear();
            self.generation = generation;
            return None;
        }
        self.map.get(key).cloned()
    }

    pub(crate) fn put(&mut self, key: [u8; 32], generation: u64, found: &Found) {
        if self.generation != generation || self.map.len() >= CACHE_MAX {
            self.map.clear();
            self.generation = generation;
        }
        self.map.insert(key, found.clone());
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests;
