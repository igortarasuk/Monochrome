use std::collections::{HashMap, HashSet};

use mono_agents::audit::TraceRow;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::views::session::transcript::SUBAGENT_TOOLS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lane {
    Model,
    Tool,
    Agent,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step {
    pub(crate) event: i64,
    pub(crate) depth: usize,
    pub(crate) lane: Lane,
    pub(crate) name: String,
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) tokens: Option<u64>,
    pub(crate) hits: u32,
    pub(crate) failed: bool,
    pub(crate) open: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Totals {
    pub(crate) seconds: f64,
    pub(crate) tokens: u64,
    pub(crate) model_calls: usize,
    pub(crate) tool_calls: usize,
    pub(crate) hits: u32,
    pub(crate) errors: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Trace {
    pub(crate) steps: Vec<Step>,
    pub(crate) totals: Totals,
}

fn at(row: &TraceRow) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(&row.at, &Rfc3339).ok()
}

fn seconds(from: OffsetDateTime, to: OffsetDateTime) -> f64 {
    (to - from).as_seconds_f64().max(0.0)
}

fn is_agent(row: &TraceRow) -> bool {
    SUBAGENT_TOOLS.contains(&row.subject.as_str())
}

fn short_model(model: &str) -> String {
    let name = model.strip_prefix("claude-").unwrap_or(model);
    let family = name.split('-').next().unwrap_or(name);
    let mut c = family.chars();
    c.next().map_or_else(
        || "Model".to_owned(),
        |f| f.to_uppercase().chain(c).collect(),
    )
}

struct Node {
    step: Step,
    under: Option<i64>,
    start: f64,
}

pub(crate) fn build(rows: &[TraceRow]) -> Trace {
    let Some(t0) = rows.iter().find_map(at) else {
        return Trace::default();
    };
    let last = rows
        .iter()
        .filter_map(at)
        .map(|t| seconds(t0, t))
        .fold(0.0, f64::max);
    let when = |r: &TraceRow| at(r).map_or(0.0, |t| seconds(t0, t));
    let ends: HashMap<i64, &TraceRow> = rows
        .iter()
        .filter(|r| matches!(r.kind.as_str(), "response" | "tool_result"))
        .filter_map(|r| r.parent.map(|p| (p, r)))
        .collect();
    let agents: HashSet<i64> = rows
        .iter()
        .filter(|r| r.kind == "tool_call" && is_agent(r))
        .map(|r| r.id)
        .collect();
    let agent_of = |r: &TraceRow| r.parent.filter(|p| agents.contains(p));
    let mut asked: HashMap<i64, i64> = HashMap::new();
    for r in rows.iter().filter(|r| r.kind == "tool_call") {
        if let (Some(answer), Some(agent)) = (r.asked_by, agent_of(r)) {
            asked.insert(answer, agent);
        }
    }
    let mut nodes: Vec<Node> = Vec::new();
    for r in rows {
        let from = when(r);
        let end = ends.get(&r.id).copied();
        let to = end.map_or(last, when).max(from);
        let (lane, name, under, tokens, failed) = match r.kind.as_str() {
            "request" => {
                let model = end.and_then(|e| e.model.as_deref());
                let failed = end.is_some_and(|e| !e.outcome.starts_with("status:2"));
                let under = end.and_then(|e| asked.get(&e.id).copied());
                let name = model.map_or_else(|| "Model".to_owned(), short_model);
                (Lane::Model, name, under, end.and_then(|e| e.tokens), failed)
            }
            "tool_call" => {
                let lane = if is_agent(r) { Lane::Agent } else { Lane::Tool };
                let failed = end.is_some_and(|e| e.outcome == "error");
                (lane, r.subject.clone(), agent_of(r), None, failed)
            }
            _ => continue,
        };
        let hits = r.hits.unwrap_or(0) + end.and_then(|e| e.hits).unwrap_or(0);
        nodes.push(Node {
            step: Step {
                event: r.id,
                depth: 0,
                lane,
                name,
                from,
                to,
                tokens,
                hits,
                failed,
                open: end.is_none(),
            },
            under,
            start: from,
        });
    }
    let totals = Totals {
        seconds: last,
        tokens: nodes.iter().filter_map(|n| n.step.tokens).sum(),
        model_calls: nodes.iter().filter(|n| n.step.lane == Lane::Model).count(),
        tool_calls: nodes.iter().filter(|n| n.step.lane != Lane::Model).count(),
        hits: nodes.iter().map(|n| n.step.hits).sum(),
        errors: nodes.iter().filter(|n| n.step.failed).count(),
    };
    let mut by: HashMap<Option<i64>, Vec<Node>> = HashMap::new();
    for n in nodes {
        by.entry(n.under).or_default().push(n);
    }
    for kids in by.values_mut() {
        kids.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
    let mut steps = Vec::new();
    place(&mut by, None, 0, &mut steps);
    for orphans in by.into_values() {
        steps.extend(orphans.into_iter().map(|n| n.step));
    }
    Trace { steps, totals }
}

fn place(
    by: &mut HashMap<Option<i64>, Vec<Node>>,
    under: Option<i64>,
    depth: usize,
    out: &mut Vec<Step>,
) {
    for mut n in by.remove(&under).unwrap_or_default() {
        n.step.depth = depth;
        let id = n.step.event;
        out.push(n.step);
        place(by, Some(id), depth + 1, out);
    }
}

#[cfg(test)]
mod tests;
