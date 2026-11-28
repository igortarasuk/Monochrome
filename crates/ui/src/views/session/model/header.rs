use std::fmt::Write as _;
use std::time::Instant;

use mono_agents::harness::{SessionEvent, Usage};
use mono_agents::limits::Limits;

const BIDI: [char; 12] = [
    '\u{061c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];

pub(crate) fn visible(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        if c.is_control() || BIDI.contains(&c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
        out
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Header {
    pub(crate) task: Option<String>,
    pub(crate) workstream: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) cost: Option<f64>,
    pub(crate) prior_cost: f64,
    pub(crate) context: Option<u64>,
    pub(crate) window: Option<u64>,
    pub(crate) limits: Option<Limits>,
    pub(crate) limits_at: Option<i64>,
    pub(crate) stamp: Option<i64>,
    pub(crate) started: Option<Instant>,
    pub(crate) last: Option<Instant>,
    pub(crate) changed: Option<usize>,
    pub(crate) requests: Vec<Usage>,
}

impl Header {
    pub(crate) fn fold_run(&mut self) {
        self.prior_cost += self.cost.take().unwrap_or(0.0);
    }

    pub(crate) fn session_cost(&self) -> Option<f64> {
        (self.prior_cost > 0.0).then(|| self.prior_cost + self.cost.unwrap_or(0.0))
    }

    fn request(&mut self, u: &Usage) {
        match self
            .requests
            .iter_mut()
            .find(|r| r.message_id == u.message_id)
        {
            Some(r) => r.output = u.output.or(r.output),
            None => self.requests.push(u.clone()),
        }
    }

    pub(crate) fn absorb(&mut self, e: &SessionEvent) {
        match e {
            SessionEvent::Started { model, .. } => {
                self.model = Some(model.clone());
                self.fold_run();
            }
            SessionEvent::Cost { usd } => self.cost = Some(*usd),
            SessionEvent::Context { used, window } => {
                self.context = used.or(self.context);
                self.window = window.or(self.window);
            }
            SessionEvent::Limits(l) => {
                self.limits = Some(l.clone());
                self.limits_at = self.stamp.map(|ms| ms.div_euclid(1000));
            }
            SessionEvent::Usage(u) => {
                self.stamp = u.at.or(self.stamp);
                self.request(u);
            }
            _ => {}
        }
    }
}

pub(crate) fn elapsed(from: Instant, to: Instant) -> String {
    let s = to.saturating_duration_since(from).as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}
