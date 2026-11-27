use std::collections::BTreeMap;

use time::Date;

pub const DAY_CAPACITY: f64 = 8.0;

const MAX_PLAN: f64 = 200.0;

const MAX_LOG: f64 = 24.0;

pub const NOTE_CHARS: usize = 500;

const DELTA_MIN: f64 = 0.05;

const SUMMARY_LINES: usize = 4;
const SUMMARY_CHARS: usize = 360;

pub const BAD_PLAN: &str = "Plan must be a number of hours";

pub const BAD_LOG: &str = "Enter hours above 0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanSource {
    Local,
    Marker,
    Linear,
    None,
}

impl PlanSource {
    pub fn caption(self) -> &'static str {
        match self {
            PlanSource::Local => "local plan",
            PlanSource::Marker => "from plan marker",
            PlanSource::Linear => "Linear estimate",
            PlanSource::None => "not planned",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planned {
    pub hours: Option<f64>,
    pub source: PlanSource,
}

pub fn planned(local: Option<f64>, description: Option<&str>, estimate: Option<u32>) -> Planned {
    let (hours, source) = if let Some(h) = local {
        (Some(h), PlanSource::Local)
    } else if let Some(h) = description.and_then(marker_hours) {
        (Some(f64::from(h)), PlanSource::Marker)
    } else if let Some(h) = estimate {
        (Some(f64::from(h)), PlanSource::Linear)
    } else {
        (None, PlanSource::None)
    };
    Planned { hours, source }
}

pub fn marker_hours(description: &str) -> Option<u32> {
    description.lines().find_map(|line| {
        let line = line.trim();
        let inner = ['*', '_'].into_iter().find_map(|m| {
            line.strip_prefix(m)?
                .strip_suffix(m)
                .filter(|_| line.len() > 1)
        })?;
        let rest = inner.strip_prefix("Planned: ")?;
        let (number, tail) = rest.split_once("h, week ")?;
        if tail.trim().is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        number.parse().ok()
    })
}

pub fn hours_label(hours: f64) -> String {
    let tenths = (hours * 10.0).round() / 10.0;
    if (tenths - tenths.round()).abs() < f64::EPSILON {
        format!("{tenths:.0}h")
    } else {
        format!("{tenths:.1}h")
    }
}

fn number(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

pub fn parse_plan(text: &str) -> Result<Option<f64>, &'static str> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    match number(text) {
        Some(n) if (0.0..=MAX_PLAN).contains(&n) => Ok(Some(n)),
        _ => Err(BAD_PLAN),
    }
}

pub fn parse_log(text: &str) -> Result<f64, &'static str> {
    match number(text) {
        Some(n) if n > 0.0 && n <= MAX_LOG => Ok(n),
        _ => Err(BAD_LOG),
    }
}

pub fn clean_note(text: &str) -> String {
    text.trim().chars().take(NOTE_CHARS).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Empty,
    Partial,
    Full,
    Over,
}

pub fn day_load(hours: f64) -> Load {
    let half = DELTA_MIN / 2.0;
    if hours > DAY_CAPACITY + half {
        Load::Over
    } else if (hours - DAY_CAPACITY).abs() <= half {
        Load::Full
    } else if hours <= half {
        Load::Empty
    } else {
        Load::Partial
    }
}

pub fn delta(spent: f64, plan: f64) -> Option<f64> {
    let d = spent - plan;
    (spent > 0.0 && d.abs() >= DELTA_MIN).then_some(d)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoursItem {
    pub parent: bool,
    pub day: Option<Date>,
    pub planned: Option<f64>,
    pub spent: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoursSummary {
    pub planned: f64,
    pub spent: f64,
    pub delta: f64,
    pub planned_by_day: BTreeMap<Date, f64>,
}

pub fn summarize_hours(items: &[HoursItem]) -> HoursSummary {
    let mut out = HoursSummary::default();
    for item in items.iter().filter(|i| !i.parent) {
        let planned = item.planned.unwrap_or(0.0);
        out.planned += planned;
        out.spent += item.spent;
        if let Some(day) = item.day {
            *out.planned_by_day.entry(day).or_insert(0.0) += planned;
        }
    }
    out.delta = out.spent - out.planned;
    out
}

pub fn session_span_hours(spans: &[(i64, i64)]) -> f64 {
    let ms: i64 = spans.iter().map(|(a, b)| (b - a).max(0)).sum();
    #[allow(clippy::cast_precision_loss, reason = "spans stay far below 2^52 ms")]
    let hours = ms as f64 / 3_600_000.0;
    (hours * 10.0).round() / 10.0
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub text: String,
    pub fits: bool,
    pub images: usize,
}

fn plain_line(text: &str, images: &mut usize) -> String {
    let mut s = text.trim();
    s = s.trim_start_matches('#').trim_start_matches('>').trim();
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(bullet) {
            s = rest;
        }
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find('[') {
        let image = rest[..at].ends_with('!');
        let head = if image { &rest[..at - 1] } else { &rest[..at] };
        let tail = &rest[at + 1..];
        let link = tail
            .split_once("](")
            .and_then(|(label, after)| Some((label, after.split_once(')')?.1)));
        let Some((label, after)) = link else {
            out.push_str(&rest[..=at]);
            rest = tail;
            continue;
        };
        out.push_str(head);
        if image {
            *images += 1;
        } else {
            out.push_str(label);
        }
        rest = after;
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "").trim().to_owned()
}

pub fn summary(description: &str) -> Summary {
    let mut images = 0;
    let lines: Vec<String> = description
        .lines()
        .map(|l| plain_line(l, &mut images))
        .filter(|l| !l.is_empty())
        .collect();
    let mut text = lines
        .iter()
        .take(SUMMARY_LINES)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let mut fits = lines.len() <= SUMMARY_LINES && images == 0;
    if text.chars().count() > SUMMARY_CHARS {
        text = text.chars().take(SUMMARY_CHARS).collect();
        fits = false;
    }
    if !fits {
        text.push('…');
    }
    Summary { text, fits, images }
}

pub fn session_title(identifier: &str, title: &str) -> String {
    format!("{identifier} {}", title.trim())
}

pub fn agent_prompt(identifier: &str, title: &str, url: &str, description: Option<&str>) -> String {
    let title = Some(title.trim())
        .filter(|t| !t.is_empty())
        .unwrap_or(identifier);
    let mut text = format!("Work on this Linear issue:\n\n{identifier} {title}\n{url}\n");
    if let Some(body) = description.map(str::trim).filter(|d| !d.is_empty()) {
        text.push('\n');
        text.push_str(body);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests;
