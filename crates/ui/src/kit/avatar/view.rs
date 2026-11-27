use std::cell::Cell;
use std::time::Duration;

use iced::widget::canvas::{self, Action, Cache, Event, Frame, Geometry, Path, Stroke};
use iced::{Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};

use super::{Animal, FPS, GRID, PLATE, State, frame_at, tone, tone_rgb};
use crate::kit::activity::Clock;
use crate::theme::{self, Look};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) animal: Animal,
    pub(crate) plate: Option<u32>,
}

const ART: f32 = 20.0;

pub(crate) fn side(l: Look) -> f32 {
    l.icon() / Look::DEFAULT.icon() * ART
}

fn margin(face: Face) -> usize {
    if face.plate.is_some() { PLATE } else { 0 }
}

pub(super) fn cell(l: Look, face: Face) -> f32 {
    side(l) / f32::from(u16::try_from(GRID + 2 * margin(face)).unwrap_or(20))
}

pub(crate) fn view<'a, M: 'a>(l: Look, face: Face, state: State) -> Element<'a, M> {
    let side = side(l);
    canvas::Canvas::new(Avatar {
        look: l,
        face,
        state,
        cell: cell(l, face),
        margin: margin(face),
    })
    .width(Length::Fixed(side))
    .height(Length::Fixed(side))
    .into()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Avatar {
    pub(super) look: Look,
    pub(super) face: Face,
    pub(super) state: State,
    pub(super) cell: f32,
    pub(super) margin: usize,
}

#[derive(Default)]
pub(super) struct Own {
    pub(super) clock: Clock,
    cache: Cache,
    key: Cell<Option<u64>>,
}

impl Avatar {
    pub(super) fn opacity(&self) -> f32 {
        if self.state == State::Ended {
            theme::ENDED_ALPHA
        } else {
            1.0
        }
    }

    pub(super) fn moves(&self) -> bool {
        self.look.motion && self.state.moves()
    }

    pub(super) fn tick(&self, own: &Own) -> u64 {
        if self.moves() {
            let ms = u64::try_from(own.clock.t().as_millis()).unwrap_or(0);
            ms * u64::from(FPS) / 1000
        } else {
            0
        }
    }

    fn paint(&self, f: &mut Frame, tick: u64) {
        let c = self.cell;
        let side = f.width();
        if let Some(rgb) = self.face.plate {
            let plate = Path::rounded_rectangle(
                Point::ORIGIN,
                Size::new(side, side),
                self.look.radius_row().into(),
            );
            f.fill(&plate, theme::alpha(rgb, theme::PLATE_FILL_ALPHA));
            f.stroke(
                &plate,
                Stroke::default()
                    .with_width(1.0)
                    .with_color(theme::alpha(rgb, theme::PLATE_RING_ALPHA)),
            );
        }
        let opacity = self.opacity();
        let frame = frame_at(self.face.animal, self.state, tick);
        let origin = f32::from(u16::try_from(self.margin).unwrap_or(0)) * c;
        for (y, row) in frame.iter().enumerate() {
            let y = f32::from(u16::try_from(y).unwrap_or(0));
            let mut x = 0;
            while x < GRID {
                let t = row[x];
                let mut end = x + 1;
                while end < GRID && row[end] == t {
                    end += 1;
                }
                if t != tone::CLEAR
                    && let Some(rgb) = tone_rgb(self.look, t, self.state, theme::ACCENT)
                {
                    let (x0, len) = (
                        f32::from(u16::try_from(x).unwrap_or(0)),
                        f32::from(u16::try_from(end - x).unwrap_or(0)),
                    );
                    let (left, top) = ((origin + x0 * c).round(), (origin + y * c).round());
                    let (right, bottom) = (
                        (origin + (x0 + len) * c).round(),
                        (origin + (y + 1.0) * c).round(),
                    );
                    f.fill_rectangle(
                        Point::new(left, top),
                        Size::new(right - left, bottom - top),
                        theme::alpha(rgb, opacity),
                    );
                }
                x = end;
            }
        }
    }
}

impl<M> canvas::Program<M> for Avatar {
    type State = Own;

    fn update(
        &self,
        own: &mut Own,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<Action<M>> {
        let every = Duration::from_millis(1000 / u64::from(FPS));
        own.clock.tick(event, self.moves(), every)
    }

    fn draw(
        &self,
        own: &Own,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let tick = self.tick(own);
        if own.key.get() != Some(tick) {
            own.cache.clear();
            own.key.set(Some(tick));
        }
        vec![
            own.cache
                .draw(renderer, bounds.size(), |f| self.paint(f, tick)),
        ]
    }
}
