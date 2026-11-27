use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::harness::SessionEvent;
use crate::harness::profiles::{Home, Profile};

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub name: String,
    pub used: Option<f64>,
    pub resets_at: Option<i64>,
}

impl Window {
    pub fn label(&self) -> String {
        self.name
            .replacen("five_hour", "5h", 1)
            .replacen("seven_day", "7d", 1)
            .replace('_', " ")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Calm,
    Warn,
    Alert,
}

impl Window {
    pub fn title(&self) -> String {
        let name = self.name.replace('_', " ");
        let name = match name.strip_prefix("five hour") {
            Some(rest) => format!("5-hour{rest}"),
            None => match name.strip_prefix("seven day") {
                Some(rest) => format!("Weekly{rest}"),
                None => name,
            },
        };
        let mut chars = name.chars();
        let head: String = chars
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .collect();
        format!("{head}{} limit", chars.as_str())
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0 to 100 before the cast"
    )]
    pub fn percent(&self) -> Option<u32> {
        self.used.map(|u| u.clamp(0.0, 100.0).round() as u32)
    }

    pub fn remaining(&self) -> Option<u32> {
        self.percent().map(|p| 100 - p)
    }

    pub fn level(&self) -> Level {
        match self.percent() {
            Some(p) if p > 90 => Level::Alert,
            Some(p) if p >= 70 => Level::Warn,
            _ => Level::Calm,
        }
    }

    pub fn resets_text(&self, now: i64) -> Option<String> {
        let at = self.resets_at?;
        Some(match resets_in(at, now).as_str() {
            "now" => "Resets now".to_owned(),
            span => format!("Resets in {span}"),
        })
    }
}

pub fn resets_in(at: i64, now: i64) -> String {
    let secs = at - now;
    if secs <= 0 {
        return "now".to_owned();
    }
    let (days, hours, mins) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    let (big, small, unit) = match (days, hours) {
        (0, 0) if mins == 0 => return "under 1m".to_owned(),
        (0, 0) => return format!("{mins}m"),
        (0, h) => (h, mins, 'm'),
        (d, h) => (d, h, 'h'),
    };
    let big_unit = if days > 0 { 'd' } else { 'h' };
    if small == 0 {
        format!("{big}{big_unit}")
    } else {
        format!("{big}{big_unit} {small}{unit}")
    }
}

pub fn ago(secs: u64) -> String {
    match secs {
        0..10 => "just now".to_owned(),
        10..60 => format!("{secs}s ago"),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86_400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limits {
    pub windows: Vec<Window>,
    pub limited: bool,
    pub refused: Option<String>,
}

impl Limits {
    pub fn worst(&self) -> Option<&Window> {
        self.windows
            .iter()
            .filter(|w| w.used.is_some())
            .max_by(|a, b| {
                a.used
                    .partial_cmp(&b.used)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }

    pub fn summary(&self) -> String {
        self.windows
            .iter()
            .map(|w| match w.used {
                Some(used) => format!("{} {}%", w.label(), used.round()),
                None => w.label(),
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

fn ordered(mut windows: Vec<Window>) -> Vec<Window> {
    let rank = |w: &Window| match w.name.as_str() {
        "five_hour" => 0,
        "seven_day" => 1,
        _ => 2,
    };
    windows.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name)));
    windows
}

pub(crate) fn from_event(info: &Value) -> Option<Limits> {
    let info = info.as_object()?;
    let mut windows: Vec<Window> = info
        .get("unifiedWindows")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, w)| w.is_object())
        .map(|(name, w)| Window {
            name: name.clone(),
            used: w["utilization"].as_f64().map(|u| u * 100.0),
            resets_at: w["resetsAt"].as_i64(),
        })
        .collect();
    if windows.is_empty()
        && let Some(name) = info.get("rateLimitType").and_then(Value::as_str)
    {
        windows.push(Window {
            name: name.to_owned(),
            used: None,
            resets_at: info.get("resetsAt").and_then(Value::as_i64),
        });
    }
    if windows.is_empty() {
        return None;
    }
    let status = |v: &Value| v.get("status").and_then(Value::as_str) == Some("rejected");
    let named = info
        .get("unifiedWindows")
        .and_then(Value::as_object)
        .and_then(|ws| ws.iter().find(|(_, w)| status(w)))
        .map(|(name, _)| name.clone());
    let kind = info.get("rateLimitType").and_then(Value::as_str);
    let limited = info.get("status").and_then(Value::as_str) == Some("rejected");
    let refused = named.or_else(|| {
        kind.filter(|k| limited && windows.iter().any(|w| w.name == *k))
            .map(str::to_owned)
    });
    Some(Limits {
        windows: ordered(windows),
        limited: limited || refused.is_some(),
        refused,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub session: String,
    pub limits: Limits,
    pub at: Option<i64>,
}

pub fn last_in(path: &Path, cap: u64) -> std::io::Result<Option<(Limits, Option<i64>)>> {
    let reader = std::io::BufReader::new(std::fs::File::open(path)?.take(cap));
    let mut turns = crate::harness::claude::Turns::default();
    let (mut stamp, mut last) = (None::<i64>, None);
    for line in reader.split(b'\n') {
        let line = line?;
        let Ok(line) = std::str::from_utf8(&line) else {
            continue;
        };
        if !line.contains("assistant") && !line.contains("rate_limit_event") {
            continue;
        }
        for e in turns.events(line).unwrap_or_default() {
            match e {
                SessionEvent::Usage(u) => stamp = u.at.or(stamp),
                SessionEvent::Limits(l) => last = Some((l, stamp.map(|ms| ms.div_euclid(1000)))),
                _ => {}
            }
        }
    }
    Ok(last)
}

pub fn newest(store_dir: &Path, cap: u64) -> std::io::Result<Option<Found>> {
    let mut files = crate::harness::transcript::transcripts(store_dir)?;
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut best: Option<Found> = None;
    for (mtime, path) in files {
        if let (Some(at), Some(m)) = (best.as_ref().and_then(|b| b.at), mtime)
            && m < at
        {
            break;
        }
        let found = match last_in(&path, cap) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let Some((limits, at)) = found else {
            continue;
        };
        if best.as_ref().is_none_or(|b| at > b.at) {
            let session = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            best = Some(Found {
                session,
                limits,
                at,
            });
        }
    }
    Ok(best)
}

const CONFIG_FILE: &str = ".claude.json";

pub fn cache_path(home: &Home, profile: &Profile) -> Option<PathBuf> {
    home.dir_for(Some(profile)).map(|d| d.join(CONFIG_FILE))
}

#[derive(Deserialize)]
struct ConfigFile {
    #[serde(rename = "cachedUsageUtilization")]
    cached: Option<Cached>,
}

#[derive(Deserialize)]
struct Cached {
    #[serde(rename = "fetchedAtMs")]
    fetched_at_ms: i64,
    utilization: Map<String, Value>,
}

fn rfc3339(text: &str) -> Option<i64> {
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(time::OffsetDateTime::unix_timestamp)
}

fn from_cached(c: &Cached) -> Option<(Limits, i64)> {
    let windows: Vec<Window> = c
        .utilization
        .iter()
        .filter_map(|(name, w)| {
            let w = w.as_object()?;
            let used = w.get("utilization")?.as_f64()?;
            let resets = w.get("resets_at")?;
            Some(Window {
                name: name.clone(),
                used: Some(used),
                resets_at: resets.as_str().and_then(rfc3339),
            })
        })
        .collect();
    let mut windows = windows;
    for w in scoped(&c.utilization) {
        if !windows.iter().any(|o| o.name.eq_ignore_ascii_case(&w.name)) {
            windows.push(w);
        }
    }
    if windows.is_empty() {
        return None;
    }
    let limits = Limits {
        windows: ordered(windows),
        limited: false,
        refused: None,
    };
    Some((limits, c.fetched_at_ms.div_euclid(1000)))
}

fn scoped(utilization: &Map<String, Value>) -> Vec<Window> {
    let all = utilization.get("limits").and_then(Value::as_array);
    all.into_iter()
        .flatten()
        .filter(|l| l.get("group").and_then(Value::as_str) == Some("weekly"))
        .filter_map(|l| {
            let model = l
                .get("scope")?
                .get("model")?
                .get("display_name")?
                .as_str()?;
            let model = model.trim();
            if model.is_empty() {
                return None;
            }
            Some(Window {
                name: format!("seven_day_{model}"),
                used: Some(l.get("percent")?.as_f64()?),
                resets_at: l.get("resets_at").and_then(Value::as_str).and_then(rfc3339),
            })
        })
        .collect()
}

pub fn cached(path: &Path) -> Option<(Limits, i64)> {
    let file = std::fs::File::open(path).ok()?;
    let reader = std::io::BufReader::new(file);
    let config: ConfigFile = serde_json::from_reader(reader).ok()?;
    from_cached(&config.cached?)
}

#[cfg(test)]
mod tests;
