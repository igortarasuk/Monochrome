use crate::theme::Look;
use std::fmt::Write as _;
use std::time::Instant;

use mono_agents::approver::{Asked, Pending};
use mono_agents::harness::{Permission, PermissionAsk, Question};

use super::{Effect, Kind, SessionModel, TabId, visible};

use crate::views::session::gate::{self, GateAsk};
use crate::views::session::transcript;

pub(super) const CARD_LINES: usize = 12;

pub(super) const CARD_CHARS: usize = 2000;

pub(super) const SUGGEST_CHARS: usize = 200;

pub(crate) const ARM: std::time::Duration = std::time::Duration::from_millis(600);

pub(super) const DENY_MESSAGE: &str = mono_agents::harness::claude::DENIED;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Muted,
    Alert,
}

impl Tone {
    pub(crate) fn colour(self, l: Look) -> u32 {
        match self {
            Self::Muted => l.ink_muted(),
            Self::Alert => crate::theme::REMOVED,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Detail {
    pub(crate) text: String,
    pub(crate) tone: Tone,
}

impl Detail {
    pub(crate) fn muted(text: String) -> Self {
        Self {
            text,
            tone: Tone::Muted,
        }
    }
}

fn suggestion_details(suggestions: &serde_json::Value) -> Vec<Detail> {
    let list = suggestions.as_array().map_or(&[][..], Vec::as_slice);
    list.iter()
        .filter_map(suggestion_text)
        .map(Detail::muted)
        .collect()
}

pub(super) fn suggestion_text(s: &serde_json::Value) -> Option<String> {
    let strings = |key: &str, each: fn(&serde_json::Value) -> Option<String>| {
        let all: Vec<String> = s[key].as_array()?.iter().filter_map(each).collect();
        (!all.is_empty()).then(|| all.join(", "))
    };
    let said = match s["type"].as_str()? {
        "addRules" => {
            let behavior = s["behavior"].as_str()?;
            if !["allow", "deny", "ask"].contains(&behavior) {
                return None;
            }
            format!("{behavior} {}", strings("rules", rule_text)?)
        }
        "addDirectories" => format!(
            "add directory {}",
            strings("directories", |d| d.as_str().map(visible))?
        ),
        "setMode" => format!("mode {}", visible(s["mode"].as_str()?)),
        _ => return None,
    };
    let line = format!("suggests: {said}");
    Some(match line.char_indices().nth(SUGGEST_CHARS) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    })
}

fn rule_text(r: &serde_json::Value) -> Option<String> {
    let tool = visible(r["toolName"].as_str()?);
    Some(match r["ruleContent"].as_str() {
        Some(content) => format!("{tool}({})", visible(content)),
        None => tool,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ApprovalCard {
    pub(crate) run: u64,
    pub(crate) request_id: String,
    pub(crate) tool: String,
    pub(crate) tool_name: String,
    pub(crate) summary: String,
    pub(crate) input: String,
    pub(crate) cut: bool,
    pub(crate) description: String,
    pub(crate) front_since: Option<Instant>,
    pub(crate) details: Vec<Detail>,
    pub(crate) gate: Option<GateAsk>,
    pub(crate) question: bool,
}

impl ApprovalCard {
    pub(crate) fn of(run: u64, a: &PermissionAsk) -> Self {
        let (input, cut) = card_input(&a.input);
        Self {
            run,
            request_id: a.request_id.clone(),
            tool: a.display_name.clone(),
            tool_name: a.tool_name.clone(),
            question: a.is_question() && !a.questions().is_empty(),
            summary: transcript::summary(&a.input),
            input,
            cut,
            description: a.description.clone(),
            front_since: None,
            details: suggestion_details(&a.suggestions),
            gate: None,
        }
    }

    pub(crate) fn title(&self) -> String {
        if self.gate.is_some() {
            self.tool.clone()
        } else if self.tool_name.is_empty() || self.tool_name == self.tool {
            format!("{} asks for permission", self.tool)
        } else {
            format!("{} ({}) asks for permission", self.tool, self.tool_name)
        }
    }

    fn armed(&self, now: Instant) -> bool {
        self.front_since
            .is_some_and(|t| now.saturating_duration_since(t) >= ARM)
    }
}

const FIRST_KEYS: [&str; 4] = ["file_path", "path", "url", "pattern"];

fn card_input(input: &serde_json::Value) -> (String, bool) {
    let command = input.get("command").and_then(|c| c.as_str());
    let mut whole: Vec<String> = command.map(str::to_owned).into_iter().collect();
    if let Some(map) = input.as_object() {
        let first = |k: &&String| !FIRST_KEYS.contains(&k.as_str());
        let mut keys: Vec<&String> = map.keys().collect();
        keys.sort_by_key(first);
        for k in keys {
            let v = &map[k];
            if k == "description" || (k == "command" && command.is_some()) {
                continue;
            }
            let shown = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            whole.push(format!("{k}: {shown}"));
        }
    } else if command.is_none() {
        whole.push(input.to_string());
    }
    let whole = whole.join("\n");
    let lines: Vec<&str> = whole.lines().collect();
    let mut out = lines[..lines.len().min(CARD_LINES)].join("\n");
    let mut cut = false;
    if let Some((at, _)) = out.char_indices().nth(CARD_CHARS) {
        let more = out[at..].chars().count();
        out.truncate(at);
        let _ = write!(out, "… {more} more characters");
        cut = true;
    }
    if lines.len() > CARD_LINES {
        let more = lines.len() - CARD_LINES;
        let _ = write!(out, "\n… {more} more lines");
        cut = true;
    }
    (out, cut)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuestionAsk {
    pub(crate) questions: Vec<Question>,
    pub(crate) given: Vec<(String, String)>,
}

pub(super) fn decided(id: TabId, card: ApprovalCard, allowed: bool, delivered: bool) -> Effect {
    Effect::Decided {
        id,
        allowed,
        delivered,
        tool: card.tool,
        summary: card.summary,
        input: card.input,
    }
}

impl SessionModel {
    pub(crate) fn permit(
        &mut self,
        id: TabId,
        run: u64,
        request_id: &str,
        allowed: bool,
        now: Instant,
    ) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let first = a.asks.approval.front();
        let current =
            first.is_some_and(|c| c.run == run && c.request_id == request_id && c.armed(now));
        if current && first.is_some_and(|c| c.gate.is_some()) {
            let gate = a.asks.approval.pop_front().and_then(|c| c.gate);
            let late = gate.and_then(|g| g.answer(allowed)) == Some(false);
            if let Some(next) = a.asks.approval.front_mut() {
                next.front_since = Some(now);
            }
            return if late {
                self.note(id, gate::TOO_LATE.to_owned())
            } else {
                Vec::new()
            };
        }
        if run != a.wire.run || !a.live() || !current {
            return Vec::new();
        }
        if allowed && a.asks.question_pending() {
            return Vec::new();
        }
        let (Some(card), Some(link)) = (a.asks.approval.pop_front(), a.wire.link.as_ref()) else {
            return Vec::new();
        };
        a.asks.questions.remove(&card.request_id);
        let answer = if allowed {
            Permission::Allow
        } else {
            Permission::Deny {
                message: DENY_MESSAGE.to_owned(),
            }
        };
        link.answer(card.request_id.clone(), answer);
        a.asks.answering.push_back((card, allowed));
        if let Some(next) = a.asks.approval.front_mut() {
            next.front_since = Some(now);
        }
        Vec::new()
    }

    pub(super) fn answer_question(
        &mut self,
        id: TabId,
        run: u64,
        request_id: &str,
        answer: &str,
        now: Instant,
    ) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let current = a
            .asks
            .approval
            .front()
            .is_some_and(|c| c.run == run && c.request_id == request_id && c.armed(now));
        if run != a.wire.run || !a.live() || !current || answer.trim().is_empty() {
            return Vec::new();
        }
        let Some(asked) = a.asks.questions.get_mut(request_id) else {
            return Vec::new();
        };
        let Some(next) = asked.questions.get(asked.given.len()) else {
            return Vec::new();
        };
        asked
            .given
            .push((next.question.clone(), answer.trim().to_owned()));
        if asked.given.len() < asked.questions.len() {
            return Vec::new();
        }
        let given = a.asks.questions.remove(request_id).map(|q| q.given);
        let (Some(card), Some(link), Some(given)) =
            (a.asks.approval.pop_front(), a.wire.link.as_ref(), given)
        else {
            return Vec::new();
        };
        a.transcript.answered(&card.request_id, &given);
        link.answer(card.request_id.clone(), Permission::Answer(given));
        a.asks.answering.push_back((card, true));
        if let Some(next) = a.asks.approval.front_mut() {
            next.front_since = Some(now);
        }
        Vec::new()
    }

    pub(crate) fn answer_card(
        &mut self,
        id: TabId,
        run: u64,
        request_id: &str,
        answer: &str,
        now: Instant,
    ) -> Vec<Effect> {
        let fx = self.answer_question(id, run, request_id, answer, now);
        if let Some(a) = self.agent_mut(id) {
            a.asks.picks.clear();
            a.asks.typed.clear();
        }
        fx
    }

    pub(crate) fn pick(&mut self, id: TabId, label: String) {
        if let Some(a) = self.agent_mut(id) {
            match a.asks.picks.iter().position(|p| *p == label) {
                Some(at) => {
                    a.asks.picks.remove(at);
                }
                None => a.asks.picks.push(label),
            }
        }
    }

    pub(crate) fn type_answer(&mut self, id: TabId, text: String) {
        if let Some(a) = self.agent_mut(id) {
            a.asks.typed = text;
        }
    }

    pub(crate) fn gate_target(&self, asked: &Asked, fallback: bool) -> Option<(TabId, bool)> {
        if let Some(id) = asked.session().and_then(|s| self.tab_of(s)) {
            return Some((id, true));
        }
        if !fallback {
            return None;
        }
        let active = self.active.filter(|id| self.agent(*id).is_some());
        let any = || self.tabs.iter().find(|t| matches!(t.kind, Kind::Agent(_)));
        active.or_else(|| any().map(|t| t.id)).map(|id| (id, false))
    }

    pub(crate) fn offer(&mut self, (id, own): (TabId, bool), pending: Pending, now: Instant) {
        let Some(a) = self.agent_mut(id) else {
            return;
        };
        let mut card = gate::card(a.wire.run, pending, !own);
        card.front_since = a.asks.approval.is_empty().then_some(now);
        a.asks.approval.push_back(card);
    }

    pub(crate) fn close_gate(&mut self, gate: u64, now: Instant) -> bool {
        for t in &mut self.tabs {
            let Kind::Agent(a) = &mut t.kind else {
                continue;
            };
            let at = a
                .asks
                .approval
                .iter()
                .position(|c| c.gate.as_ref().is_some_and(|g| g.id == gate));
            let Some(at) = at else {
                continue;
            };
            a.asks.approval.remove(at);
            if at == 0
                && let Some(next) = a.asks.approval.front_mut()
            {
                next.front_since = Some(now);
            }
            return true;
        }
        false
    }
}
