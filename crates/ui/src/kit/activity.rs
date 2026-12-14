use std::sync::LazyLock;
use std::time::{Duration, Instant};

use iced::widget::canvas::{self, Action, Event};
use iced::widget::stack;
use iced::widget::text::{LineHeight, Wrapping};
use iced::{Element, Length, Point, Rectangle, Size, mouse, window};

use crate::theme::{self, Look, motion};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Thinking,
    Tool,
    Waiting,
    Question,
    Done,
    Failed,
    Idle,
}

impl Mark {
    pub(crate) fn tone(self, l: Look) -> u32 {
        match self {
            Mark::Thinking => l.ink_muted(),
            Mark::Tool => theme::WORKING,
            Mark::Waiting => theme::WAITING,
            Mark::Question => theme::QUESTION,
            Mark::Done => theme::DONE,
            Mark::Failed => theme::FAILED,
            Mark::Idle => l.ink_faint(),
        }
    }

    pub(crate) fn moves(self) -> bool {
        matches!(self, Mark::Thinking | Mark::Tool)
    }
}

pub(crate) const PASS: Duration = Duration::from_millis(2200);
pub(crate) const LIGHT: f32 = 16.0;

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

pub(crate) fn light(t: Duration, width: f32) -> f32 {
    let pass = (t.as_secs_f32() / PASS.as_secs_f32()).fract();
    -LIGHT + (width + 2.0 * LIGHT) * motion::linear(pass)
}

#[derive(Debug)]
pub(crate) struct Clock {
    now: Option<Instant>,
    focused: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            now: None,
            focused: true,
        }
    }
}

impl Clock {
    pub(crate) fn tick<M>(
        &mut self,
        event: &Event,
        moves: bool,
        every: Duration,
    ) -> Option<Action<M>> {
        match event {
            Event::Window(window::Event::Focused) => {
                self.focused = true;
                moves.then(Action::request_redraw)
            }
            Event::Window(window::Event::Unfocused) => {
                self.focused = false;
                None
            }
            Event::Window(window::Event::RedrawRequested(now)) if moves && self.focused => {
                self.now = Some(*now);
                Some(Action::request_redraw_at(*now + every))
            }
            _ => None,
        }
    }

    pub(crate) fn t(&self) -> Duration {
        self.now
            .map_or(Duration::ZERO, |n| n.saturating_duration_since(*EPOCH))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Light {
    pub(crate) look: Look,
    pub(crate) text: String,
    pub(crate) font: iced::Font,
}

impl Light {
    fn moves(&self) -> bool {
        self.look.motion
    }

    fn copy(&self, tone: u32) -> canvas::Text {
        canvas::Text {
            content: self.text.clone(),
            position: Point::ORIGIN,
            color: theme::color(tone),
            size: self.look.meta().into(),
            line_height: LineHeight::default(),
            font: self.font,
            ..canvas::Text::default()
        }
    }
}

impl<M> canvas::Program<M> for Light {
    type State = Clock;

    fn update(
        &self,
        clock: &mut Clock,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<Action<M>> {
        clock.tick(event, self.moves(), motion::AMBIENT_TICK)
    }

    fn draw(
        &self,
        clock: &Clock,
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let l = self.look;
        let size = bounds.size();
        let mut frame = canvas::Frame::new(renderer, size);
        if self.moves() {
            let at = light(clock.t(), size.width);
            for (half, tone) in [(LIGHT, l.ink()), (LIGHT / 2.0, l.ink_strong())] {
                let band = Rectangle::new(
                    Point::new(at - half, 0.0),
                    Size::new(2.0 * half, size.height),
                );
                frame.with_clip(band, |f| f.fill_text(self.copy(tone)));
            }
        }
        vec![frame.into_geometry()]
    }
}

pub(crate) fn words<'a, M: 'a>(look: Look, mark: Mark, text: String) -> Element<'a, M> {
    words_in(look, (mark, mark.tone(look)), text, theme::mono_font())
}

pub(crate) fn shimmer<'a, M: 'a>(look: Look, text: String, tone: u32) -> Element<'a, M> {
    words_in(look, (Mark::Tool, tone), text, theme::mono_font())
}

fn words_in<'a, M: 'a>(
    look: Look,
    (mark, tone): (Mark, u32),
    text: String,
    font: iced::Font,
) -> Element<'a, M> {
    let moving = mark.moves();
    let base = look
        .text(text.clone())
        .size(look.meta())
        .font(font)
        .color(theme::color(tone))
        .wrapping(Wrapping::None);
    if !moving {
        return base.into();
    }
    let light = canvas::Canvas::new(Light { look, text, font })
        .width(Length::Fill)
        .height(Length::Fill);
    stack![base, light].into()
}

#[cfg(test)]
mod tests;
