use std::time::Duration;

use mono_core::embed::{EmbedError, Embedder, Role, normalize};
use serde::Deserialize;
use serde_json::json;

pub const HOST_DEFAULT: &str = "http://127.0.0.1:11434";
pub const PREFIX: &str = "ollama:";
const CONNECT: Duration = Duration::from_secs(2);
const ANSWER: Duration = Duration::from_secs(120);
const BATCH: usize = 32;
pub const KEEP_ALIVE: &str = "10s";

#[derive(Debug, Deserialize)]
struct Tags {
    models: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
struct Entry {
    name: String,
    digest: String,
    #[serde(default)]
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    remote_host: Option<String>,
}

impl Entry {
    fn local(&self) -> bool {
        self.remote_host.is_none()
    }

    fn embeds(&self) -> bool {
        self.capabilities
            .as_ref()
            .is_some_and(|c| c.iter().any(|x| x == "embedding"))
    }
}

#[derive(Debug, Deserialize)]
struct Embedded {
    embeddings: Vec<Vec<f32>>,
}

#[derive(Debug, Deserialize)]
struct Failed {
    error: String,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT))
        .timeout_recv_response(Some(ANSWER))
        .timeout_recv_body(Some(ANSWER))
        .build()
        .into()
}

fn base(host: &str) -> String {
    host.trim_end_matches('/').to_owned()
}

fn get(agent: &ureq::Agent, url: &str) -> Result<(u16, String), EmbedError> {
    let mut reply = agent
        .get(url)
        .call()
        .map_err(|e| EmbedError::Unreachable(e.to_string()))?;
    let status = reply.status().as_u16();
    let text = reply
        .body_mut()
        .read_to_string()
        .map_err(|e| EmbedError::Unreachable(e.to_string()))?;
    Ok((status, text))
}

fn tags(agent: &ureq::Agent, host: &str) -> Result<Vec<Entry>, EmbedError> {
    let (status, text) = get(agent, &format!("{}/api/tags", base(host)))?;
    if status != 200 {
        return Err(EmbedError::Refused(format!("/api/tags answered {status}")));
    }
    let t: Tags = serde_json::from_str(&text).map_err(|e| EmbedError::Malformed(e.to_string()))?;
    Ok(t.models)
}

pub fn version(host: &str) -> Result<String, EmbedError> {
    let (status, text) = get(&agent(), &format!("{}/api/version", base(host)))?;
    if status != 200 {
        return Err(EmbedError::Refused(format!(
            "/api/version answered {status}"
        )));
    }
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| EmbedError::Malformed(e.to_string()))?;
    Ok(v["version"].as_str().unwrap_or("unknown").to_owned())
}

pub fn models(host: &str) -> Result<Vec<String>, EmbedError> {
    Ok(tags(&agent(), host)?
        .into_iter()
        .filter(|e| e.local() && e.embeds())
        .map(|e| e.name)
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offered {
    pub name: &'static str,
    pub size_mb: u32,
    pub note: &'static str,
}

pub const OFFERED: &[Offered] = &[
    Offered {
        name: "nomic-embed-text",
        size_mb: 274,
        note: "English, small and fast; the default",
    },
    Offered {
        name: "embeddinggemma",
        size_mb: 622,
        note: "multilingual, 100+ languages; for memory written in other languages",
    },
    Offered {
        name: "qwen3-embedding:0.6b",
        size_mb: 639,
        note: "multilingual, strong on code",
    },
    Offered {
        name: "all-minilm",
        size_mb: 46,
        note: "English, tiny; the weakest recall",
    },
];

fn family(name: &str) -> &str {
    name.split(':').next().unwrap_or(name)
}

pub fn pick_auto(installed: &[String]) -> Option<String> {
    OFFERED
        .iter()
        .find_map(|o| {
            installed.iter().find(|i| {
                *i == o.name || family(i) == o.name || *i == &format!("{}:latest", o.name)
            })
        })
        .or_else(|| installed.first())
        .cloned()
}

pub fn pull(host: &str, name: &str, seen: &dyn Fn(u64, u64)) -> Result<(), EmbedError> {
    use std::io::BufRead as _;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT))
        .build()
        .into();
    let body = json!({ "model": name, "stream": true }).to_string();
    let mut reply = agent
        .post(&format!("{}/api/pull", base(host)))
        .header("content-type", "application/json")
        .send(body)
        .map_err(|e| EmbedError::Unreachable(e.to_string()))?;
    let status = reply.status().as_u16();
    let reader = std::io::BufReader::new(reply.body_mut().as_reader());
    let mut done = false;
    for line in reader.lines() {
        let line = line.map_err(|e| EmbedError::Unreachable(e.to_string()))?;
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if let Some(e) = v["error"].as_str() {
            return Err(EmbedError::Refused(e.to_owned()));
        }
        if let (Some(c), Some(t)) = (v["completed"].as_u64(), v["total"].as_u64()) {
            seen(c, t);
        }
        done |= v["status"] == "success";
    }
    match (status, done) {
        (200, true) => Ok(()),
        (200, false) => Err(EmbedError::Malformed("the download ended early".into())),
        _ => Err(EmbedError::Refused(format!("/api/pull answered {status}"))),
    }
}

pub fn prefix(name: &str, role: Role) -> &'static str {
    let family = name.split(':').next().unwrap_or_default();
    match (family, role) {
        ("nomic-embed-text", Role::Query) => "search_query: ",
        ("nomic-embed-text", Role::Document) => "search_document: ",
        ("embeddinggemma", Role::Query) => "task: search result | query: ",
        ("embeddinggemma", Role::Document) => "title: none | text: ",
        ("qwen3-embedding", Role::Query) => {
            "Instruct: Given a question, retrieve the project memory records that answer it\nQuery: "
        }
        _ => "",
    }
}

#[derive(Debug)]
pub struct Ollama {
    agent: ureq::Agent,
    host: String,
    name: String,
    tag: String,
}

impl Ollama {
    pub fn connect(host: &str, name: &str) -> Result<Self, EmbedError> {
        let agent = agent();
        let all = tags(&agent, host)?;
        let latest = format!("{name}:latest");
        let no = |why: &str| EmbedError::NoModel {
            model: name.to_owned(),
            why: why.to_owned(),
        };
        let entry = all
            .into_iter()
            .find(|e| e.name == name || e.name == latest)
            .ok_or_else(|| no("it is not installed in ollama"))?;
        if !entry.local() {
            return Err(no("a cloud model would send the text off this device"));
        }
        if entry.capabilities.is_some() && !entry.embeds() {
            return Err(no("it does not make embeddings"));
        }
        Ok(Self {
            agent,
            host: base(host),
            tag: format!("{PREFIX}{}@{}", entry.name, entry.digest),
            name: entry.name,
        })
    }

    fn batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let body = json!({
            "model": self.name,
            "input": texts,
            "truncate": true,
            "keep_alive": KEEP_ALIVE,
        })
        .to_string();
        let mut reply = self
            .agent
            .post(&format!("{}/api/embed", self.host))
            .header("content-type", "application/json")
            .send(body)
            .map_err(|e| EmbedError::Unreachable(e.to_string()))?;
        let status = reply.status().as_u16();
        let text = reply
            .body_mut()
            .read_to_string()
            .map_err(|e| EmbedError::Unreachable(e.to_string()))?;
        read_answer(&self.name, status, &text, texts.len())
    }
}

pub(crate) fn read_answer(
    name: &str,
    status: u16,
    text: &str,
    want: usize,
) -> Result<Vec<Vec<f32>>, EmbedError> {
    if status != 200 {
        let why = serde_json::from_str::<Failed>(text)
            .map_or_else(|_| format!("HTTP {status}"), |f| f.error);
        return Err(if status == 404 {
            EmbedError::NoModel {
                model: name.to_owned(),
                why,
            }
        } else {
            EmbedError::Refused(why)
        });
    }
    let got: Embedded =
        serde_json::from_str(text).map_err(|e| EmbedError::Malformed(e.to_string()))?;
    if got.embeddings.len() != want {
        return Err(EmbedError::Malformed(format!(
            "{} vectors for {want} texts",
            got.embeddings.len()
        )));
    }
    let dims = got.embeddings.first().map_or(0, Vec::len);
    if dims == 0 || got.embeddings.iter().any(|v| v.len() != dims) {
        return Err(EmbedError::Malformed(
            "vectors of no or different lengths".into(),
        ));
    }
    let mut out = got.embeddings;
    for v in &mut out {
        normalize(v);
    }
    Ok(out)
}

impl Embedder for Ollama {
    fn tag(&self) -> &str {
        &self.tag
    }

    fn embed(&self, role: Role, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let pre = prefix(&self.name, role);
        let mut out = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(BATCH) {
            let input: Vec<String> = chunk.iter().map(|t| format!("{pre}{t}")).collect();
            out.extend(self.batch(&input)?);
        }
        Ok(out)
    }
}

#[derive(Clone, Default)]
pub struct Shared(std::sync::Arc<std::sync::RwLock<Option<std::sync::Arc<dyn Embedder>>>>);

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tag = self.get().map(|e| e.tag().to_owned());
        f.debug_tuple("Shared").field(&tag).finish()
    }
}

impl Shared {
    pub fn get(&self) -> Option<std::sync::Arc<dyn Embedder>> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn set(&self, e: Option<std::sync::Arc<dyn Embedder>>) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = e;
    }
}

pub fn connect(
    host: Option<&str>,
    model: &str,
) -> Result<std::sync::Arc<dyn Embedder>, EmbedError> {
    let o = Ollama::connect(host.unwrap_or(HOST_DEFAULT), model)?;
    Ok(std::sync::Arc::new(o))
}

pub mod index;

#[cfg(test)]
mod tests;
