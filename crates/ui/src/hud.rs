use std::collections::VecDeque;
use std::time::{Duration, Instant};

use iced::alignment::{Horizontal, Vertical};
use iced::widget::container;
use iced::{Border, Element, Length};

use crate::theme::{self, Look, color};

const IDLE_MS: f64 = 250.0;
const SLOW_MS: f64 = 16.7;

#[derive(Debug, Default)]
pub(crate) struct Hud {
    visible: bool,
    last_at: Option<Instant>,
    last_ms: Option<f64>,
    recent: VecDeque<(Instant, f64)>,
}

impl Hud {
    pub(crate) fn visible(&self) -> bool {
        self.visible
    }

    pub(crate) fn toggle(&mut self) {
        *self = Self {
            visible: !self.visible,
            ..Self::default()
        };
    }

    pub(crate) fn frame(&mut self, at: Instant) {
        if let Some(last) = self.last_at.filter(|last| at > *last) {
            let ms = (at - last).as_secs_f64() * 1000.0;
            if ms <= IDLE_MS {
                self.last_ms = Some(ms);
                self.recent.push_back((at, ms));
            }
        }
        self.last_at = Some(at);
        while self
            .recent
            .front()
            .is_some_and(|(t, _)| at.duration_since(*t) > Duration::from_secs(1))
        {
            self.recent.pop_front();
        }
    }

    pub(crate) fn values(&self) -> (Option<f64>, f64) {
        let max = self.recent.iter().map(|(_, v)| *v).fold(0.0, f64::max);
        (self.last_ms, max)
    }

    pub(crate) fn label(&self) -> String {
        match self.values() {
            (Some(last), max) => format!("frame: {last:.2} ms · max per second: {max:.2} ms"),
            (None, _) => "frame: idle".to_string(),
        }
    }

    pub(crate) fn view<'a, M: 'a>(&self, l: Look) -> Element<'a, M> {
        let slow = self.values().1 > SLOW_MS;
        let border = if slow {
            theme::ACCENT
        } else {
            l.border_strong()
        };
        container(
            container(l.text(self.label()).size(l.mono).color(color(theme::TEXT)))
                .padding([4, 8])
                .style(move |_| container::Style {
                    background: Some(color(l.raised()).into()),
                    border: Border {
                        color: color(border),
                        width: 1.0,
                        radius: 0.0.into(),
                    },
                    ..Default::default()
                }),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Right)
        .align_y(Vertical::Bottom)
        .padding(8)
        .into()
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "the values compared are exact")]
mod tests {
    use super::*;

    #[test]
    fn intervals_and_idle_gaps() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut hud = Hud::default();
        hud.toggle();
        assert!(hud.visible());
        hud.frame(at(0));
        assert_eq!(hud.label(), "frame: idle");
        hud.frame(at(10));
        hud.frame(at(30));
        assert_eq!(hud.values(), (Some(20.0), 20.0));
        hud.frame(at(2000));
        assert_eq!(hud.values().1, 0.0);
        hud.frame(at(2008));
        assert_eq!(hud.values(), (Some(8.0), 8.0));
        assert!(hud.label().starts_with("frame: 8.00 ms"));
        hud.toggle();
        assert!(!hud.visible());
        assert_eq!(hud.values(), (None, 0.0));
    }
}
