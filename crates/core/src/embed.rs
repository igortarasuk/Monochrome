use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Query,
    Document,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EmbedError {
    #[error("the embedding service is not reachable: {0}")]
    Unreachable(String),
    #[error("the embedding model {model} cannot be used: {why}")]
    NoModel { model: String, why: String },
    #[error("the embedding service refused: {0}")]
    Refused(String),
    #[error("the embedding answer is malformed: {0}")]
    Malformed(String),
}

pub trait Embedder: Send + Sync {
    fn tag(&self) -> &str;
    fn embed(&self, role: Role, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError>;
}

pub fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fake {
    tag: String,
    dims: usize,
}

impl Fake {
    pub fn new(tag: &str, dims: usize) -> Self {
        Self {
            tag: tag.to_owned(),
            dims: dims.max(1),
        }
    }

    fn one(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0.0f32; self.dims];
        for word in text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
        {
            let mut h = DefaultHasher::new();
            word.to_lowercase().hash(&mut h);
            let slot = usize::try_from(h.finish() % self.dims as u64).unwrap_or(0);
            if let Some(x) = v.get_mut(slot) {
                *x += 1.0;
            }
        }
        normalize(&mut v);
        v
    }
}

impl Embedder for Fake {
    fn tag(&self) -> &str {
        &self.tag
    }

    fn embed(&self, _role: Role, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|t| self.one(t)).collect())
    }
}

#[cfg(test)]
mod tests;
