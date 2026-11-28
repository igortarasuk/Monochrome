use std::collections::HashMap;

use serde_json::Value;
use time::OffsetDateTime;

use super::{NewEvent, after, append, last_line, logged_sessions, set_tail, tail};
use crate::domain::SessionId;
use crate::memory::RecordId;
use crate::redact::{Home, Redacted};
use crate::store::{Result, Store, sessions};

pub const MESSAGE: &str = "user/message";
pub const TOOL_RESULT: &str = "user/tool_result";
pub const REPLAY: &str = "user/replay";
pub const UNLOGGED: [&str; 3] = ["stream_event", "mono_conversation", "mono_choice"];

#[derive(Default)]
pub struct Causes {
    calls: HashMap<String, RecordId>,
    said: Option<RecordId>,
    last_user: Option<RecordId>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub kind: String,
    pub request_id: Option<String>,
    pub calls: Vec<String>,
    pub results: Vec<String>,
    pub under: Option<String>,
}

pub fn shape(line: &str) -> Shape {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Shape {
            kind: "raw".into(),
            ..Shape::default()
        };
    };
    let kind = v["type"].as_str().unwrap_or("raw").to_owned();
    let blocks = v["message"]["content"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let ids = |ty: &str, key: &str| -> Vec<String> {
        blocks
            .iter()
            .filter(|b| b["type"].as_str() == Some(ty))
            .filter_map(|b| b[key].as_str().map(str::to_owned))
            .collect()
    };
    let calls = ids("tool_use", "id");
    let results = ids("tool_result", "tool_use_id");
    let under = v["parent_tool_use_id"].as_str().map(str::to_owned);
    let kind = match (kind.as_str(), v["subtype"].as_str()) {
        ("user", _) if v["isReplay"] == true => REPLAY.to_owned(),
        ("user", _) if !results.is_empty() => TOOL_RESULT.to_owned(),
        ("user", _) if under.is_none() => MESSAGE.to_owned(),
        (_, Some(sub)) => format!("{kind}/{sub}"),
        _ => kind,
    };
    Shape {
        kind,
        request_id: v["request_id"].as_str().map(str::to_owned),
        calls,
        results,
        under,
    }
}

fn parent_of(causes: &Causes, s: &Shape) -> Option<RecordId> {
    match s.kind.as_str() {
        TOOL_RESULT => s.results.iter().find_map(|r| causes.calls.get(r)).cloned(),
        MESSAGE => None,
        "assistant" => match &s.under {
            Some(call) => causes.calls.get(call).cloned(),
            None => causes.last_user.clone(),
        },
        k if k.starts_with("result") => causes.said.clone(),
        _ => s.under.as_ref().and_then(|c| causes.calls.get(c)).cloned(),
    }
}

fn learn(causes: &mut Causes, s: Shape, id: RecordId) {
    for call in s.calls {
        causes.calls.insert(call, id.clone());
    }
    match s.kind.as_str() {
        MESSAGE => {
            causes.said = Some(id.clone());
            causes.last_user = Some(id);
        }
        TOOL_RESULT if s.under.is_none() => causes.last_user = Some(id),
        _ => {}
    }
}

pub fn log_line(
    store: &Store,
    causes: &mut Causes,
    home: &Home,
    (session, line): (SessionId, u64),
    text: &Redacted,
    at: OffsetDateTime,
) -> Result<()> {
    let s = shape(text);
    if UNLOGGED.contains(&s.kind.as_str()) {
        return Ok(());
    }
    let new = NewEvent {
        session,
        line: Some(line),
        parent: parent_of(causes, &s),
        kind: s.kind.clone(),
        at,
        body: text.under(home),
        request_id: s.request_id.clone(),
    };
    if let Some(id) = append(store.conn(), &new)? {
        learn(causes, s, id);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Backfilled {
    pub sessions: usize,
    pub events: usize,
}

pub fn backfill(store: &Store, home: &Home, at: OffsetDateTime) -> Result<Backfilled> {
    let conn = store.conn();
    let mut out = Backfilled::default();
    for session in logged_sessions(conn)? {
        let Some(row) = sessions::get(conn, session)? else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&row.transcript_path) else {
            continue;
        };
        let size = u64::try_from(text.len()).unwrap_or(u64::MAX);
        if tail(conn, session)? == Some(size) {
            continue;
        }
        let last = last_line(conn, session)?;
        let mut causes = Causes::default();
        for e in after(conn, session, None)? {
            let id = e.id.clone();
            learn(&mut causes, shape(&e.body), id);
        }
        let before = after(conn, session, None)?.len();
        for (n, line) in text.lines().enumerate() {
            let n = u64::try_from(n).unwrap_or(u64::MAX);
            if last.is_some_and(|l| n <= l) {
                continue;
            }
            log_line(
                store,
                &mut causes,
                home,
                (session, n),
                &Redacted::from_archive(line),
                at,
            )?;
        }
        let added = after(conn, session, None)?.len() - before;
        set_tail(conn, session, size)?;
        out.events += added;
        out.sessions += usize::from(added > 0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
