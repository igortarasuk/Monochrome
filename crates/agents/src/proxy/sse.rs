use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Block {
    pub kind: String,
    pub text: String,
    pub id: Option<String>,
    pub name: Option<String>,
}

const BLOCKS_MAX: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Message {
    pub id: Option<String>,
    pub blocks: Vec<Block>,
    pub stop_reason: Option<String>,
    pub model: Option<String>,
    pub tokens: Option<u64>,
    pub usage: Option<Usage>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Usage {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
}

fn usage(u: &Value) -> Option<Usage> {
    let keys = [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "output_tokens",
    ];
    keys.iter().any(|k| u[*k].is_u64()).then(|| {
        let n = |k: &str| u[k].as_u64().unwrap_or(0);
        Usage {
            input: n(keys[0]),
            cache_read: n(keys[1]),
            cache_write: n(keys[2]),
            output: n(keys[3]),
        }
    })
}

fn tokens(usage: &Value) -> Option<u64> {
    let keys = [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "output_tokens",
    ];
    let counts: Vec<u64> = keys.iter().filter_map(|k| usage[*k].as_u64()).collect();
    (!counts.is_empty()).then(|| counts.iter().sum())
}

fn text_of(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn block(v: &Value) -> Block {
    let kind = text_of(&v["type"]).unwrap_or_default();
    let text = match kind.as_str() {
        "tool_use" => match &v["input"] {
            Value::Object(m) if m.is_empty() => String::new(),
            Value::Null => String::new(),
            other => other.to_string(),
        },
        "thinking" => text_of(&v["thinking"]).unwrap_or_default(),
        _ => text_of(&v["text"]).unwrap_or_default(),
    };
    Block {
        kind,
        text,
        id: text_of(&v["id"]),
        name: text_of(&v["name"]),
    }
}

pub(crate) fn read(body: &str) -> Message {
    if body.trim_start().starts_with('{')
        && let Ok(v) = serde_json::from_str::<Value>(body)
    {
        return Message {
            id: text_of(&v["id"]),
            blocks: v["content"]
                .as_array()
                .map(|a| a.iter().map(block).collect())
                .unwrap_or_default(),
            stop_reason: text_of(&v["stop_reason"]),
            model: text_of(&v["model"]),
            tokens: tokens(&v["usage"]),
            usage: usage(&v["usage"]),
        };
    }
    let mut m = Message::default();
    let mut usage = serde_json::Map::new();
    let mut merge = |u: &Value| {
        if let Some(o) = u.as_object() {
            usage.extend(o.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
    };
    for line in body.lines() {
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        let index = v["index"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < BLOCKS_MAX);
        match v["type"].as_str() {
            Some("message_start") => {
                m.id = text_of(&v["message"]["id"]);
                m.model = text_of(&v["message"]["model"]);
                merge(&v["message"]["usage"]);
            }
            Some("content_block_start") => {
                if let Some(i) = index {
                    if m.blocks.len() <= i {
                        m.blocks.resize(i + 1, Block::default());
                    }
                    m.blocks[i] = block(&v["content_block"]);
                }
            }
            Some("content_block_delta") => {
                if let Some(b) = index.and_then(|i| m.blocks.get_mut(i)) {
                    let d = &v["delta"];
                    let piece = match d["type"].as_str() {
                        Some("text_delta") => text_of(&d["text"]),
                        Some("input_json_delta") => text_of(&d["partial_json"]),
                        Some("thinking_delta") => text_of(&d["thinking"]),
                        _ => None,
                    };
                    b.text.push_str(&piece.unwrap_or_default());
                }
            }
            Some("message_delta") => {
                if let Some(r) = text_of(&v["delta"]["stop_reason"]) {
                    m.stop_reason = Some(r);
                }
                merge(&v["usage"]);
            }
            _ => {}
        }
    }
    let usage = Value::Object(usage);
    m.tokens = tokens(&usage);
    m.usage = self::usage(&usage);
    m
}

#[cfg(test)]
mod tests;
