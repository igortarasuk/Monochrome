use std::collections::HashMap;

use mono_core::redact::{Ctx, Rules, Surface};
use serde_json::Value;

#[derive(Debug, Default)]
pub(crate) struct Reads {
    pending: HashMap<String, String>,
}

const PENDING_MAX: usize = 256;

impl Reads {
    pub(crate) fn line(&mut self, rules: &Rules, line: String) -> String {
        let uses = line.contains("\"tool_use\"");
        let results = !self.pending.is_empty() && line.contains("\"tool_result\"");
        if !uses && !results {
            return line;
        }
        let Ok(mut v) = serde_json::from_str::<Value>(&line) else {
            return line;
        };
        let mut changed = false;
        let mut hit: Option<String> = None;
        if let Some(blocks) = v
            .pointer_mut("/message/content")
            .and_then(Value::as_array_mut)
        {
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("tool_use") => self.note(rules, b),
                    Some("tool_result") => {
                        let id = b.get("tool_use_id").and_then(Value::as_str);
                        let Some(path) = id.and_then(|i| self.pending.remove(i)) else {
                            continue;
                        };
                        if let Some(c) = b.get_mut("content") {
                            changed |= mask_all(rules, &path, c);
                        }
                        hit = Some(path);
                    }
                    _ => {}
                }
            }
        }
        if let (Some(path), Some(extra)) = (hit, v.get_mut("tool_use_result")) {
            changed |= mask_all(rules, &path, extra);
        }
        if changed { v.to_string() } else { line }
    }

    fn note(&mut self, rules: &Rules, block: &Value) {
        let Some(id) = block.get("id").and_then(Value::as_str) else {
            return;
        };
        let input = block.get("input");
        let field = |k: &str| input.and_then(|i| i.get(k)).and_then(Value::as_str);
        let path = ["file_path", "notebook_path", "path"]
            .iter()
            .find_map(|k| field(k));
        if let Some(read) = rules.sensitive_read(path, field("command")) {
            if self.pending.len() >= PENDING_MAX {
                self.pending.clear();
            }
            self.pending.insert(id.to_owned(), read);
        }
    }
}

fn mask_all(rules: &Rules, path: &str, v: &mut Value) -> bool {
    match v {
        Value::String(s) => {
            let ctx = Ctx {
                surface: Surface::Archive,
                tool: None,
                path: Some(path),
                project: None,
            };
            let out = rules.apply(s, &ctx);
            let changed = out.changed();
            if changed {
                *s = out.text;
            }
            changed
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |acc, i| mask_all(rules, path, i) | acc),
        Value::Object(map) => map
            .values_mut()
            .fold(false, |acc, i| mask_all(rules, path, i) | acc),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
