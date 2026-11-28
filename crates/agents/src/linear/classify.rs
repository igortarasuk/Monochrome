use std::path::Path;
use std::time::Duration;

use mono_core::process::Program;
use mono_core::rules::linear_flow::MAX_TAGS;
use serde::Deserialize;
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(60);
const OUTPUT_MAX: usize = 256 * 1024;

pub fn schema(projects: &[String], tags: &[String]) -> Value {
    json!({
        "type": "object",
        "properties": {
            "project": { "type": "string", "enum": projects },
            "tags": {
                "type": "array",
                "items": { "type": "string", "enum": tags },
                "maxItems": MAX_TAGS,
                "uniqueItems": true
            }
        },
        "required": ["project", "tags"]
    })
}

pub fn prompt(title: &str, description: &str, projects: &[String], tags: &[String]) -> String {
    format!(
        "Classify this ticket.\n\nTitle: {title}\nDescription: {description}\n\n\
Pick exactly one project from: {}.\n\
Pick 0 to {MAX_TAGS} labels from: {} - only ones that clearly and specifically apply. \
If the ticket is vague or none fit well, pick fewer, not more; never pick most or all of the list.",
        projects.join(", "),
        tags.join(", ")
    )
}

#[derive(Deserialize)]
struct Choice {
    project: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct Reply {
    structured_output: Option<Choice>,
}

pub fn parse(stdout: &[u8]) -> Option<(String, Vec<String>)> {
    let reply: Reply = serde_json::from_slice(stdout).ok()?;
    reply.structured_output.map(|c| (c.project, c.tags))
}

#[derive(Clone, Debug)]
pub struct Claude {
    pub runner: Program,
}

impl Claude {
    pub fn classify(
        &self,
        title: &str,
        description: &str,
        projects: &[String],
        tags: &[String],
    ) -> Option<(String, Vec<String>)> {
        if projects.is_empty() {
            return None;
        }
        let schema = schema(projects, tags).to_string();
        let argv = [
            "-p",
            "--restricted",
            "--no-session-persistence",
            "--model",
            "haiku",
            "--output-format",
            "json",
            "--json-schema",
            schema.as_str(),
        ];
        let runner = self.runner.clone();
        let text = prompt(title, description, projects, tags);
        let cwd = std::env::temp_dir();
        match runner.run_stdin(
            Path::new(&cwd),
            &argv,
            text.as_bytes(),
            TIMEOUT,
            Some(OUTPUT_MAX),
        ) {
            Ok(out) if out.status.success() => {
                let got = parse(&out.stdout);
                if got.is_none() {
                    tracing::warn!("linear classification: no structured output");
                }
                got
            }
            Ok(out) => {
                tracing::warn!(code = ?out.status.code(), "linear classification: claude failed");
                None
            }
            Err(e) => {
                tracing::warn!("linear classification: {e}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests;
