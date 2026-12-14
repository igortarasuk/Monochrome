#![allow(
    clippy::cast_precision_loss,
    reason = "pictures are at most a few thousand cells on a side, far below 2^24"
)]

use std::sync::Arc;

use iced::widget::canvas::{self, Canvas};
use iced::{Element, Length, Point, Rectangle, Size};

use crate::glyphs::{Glyph, SIDE};
use crate::theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pixmap {
    w: usize,
    h: usize,
    cells: Vec<u32>,
}

impl Pixmap {
    pub(crate) fn glyph(g: &Glyph, rgb: u32) -> Self {
        let cells = (0..SIDE * SIDE)
            .map(|i| {
                if g.on(i % SIDE, i / SIDE) {
                    rgb << 8 | 0xff
                } else {
                    0
                }
            })
            .collect();
        Self {
            w: SIDE,
            h: SIDE,
            cells,
        }
    }

    pub(crate) fn from_rgba(w: usize, h: usize, rgba: &[u8]) -> Option<Self> {
        if w == 0 || h == 0 || rgba.len() != w.checked_mul(h)?.checked_mul(4)? {
            return None;
        }
        let cells = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from_be_bytes(*p))
            .collect();
        Some(Self { w, h, cells })
    }

    pub(crate) fn size(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    fn runs(&self, y: usize) -> Vec<(usize, usize, u32)> {
        let mut out: Vec<(usize, usize, u32)> = Vec::new();
        for (x, c) in self.cells[y * self.w..(y + 1) * self.w].iter().enumerate() {
            if c.to_be_bytes()[3] == 0 {
                continue;
            }
            match out.last_mut() {
                Some((x0, len, colour)) if *colour == *c && *x0 + *len == x => *len += 1,
                _ => out.push((x, 1, *c)),
            }
        }
        out
    }

    pub(crate) fn view<'a, M: 'a>(self: &Arc<Self>, side: f32, alpha: f32) -> Element<'a, M> {
        Canvas::new(Drawn {
            pix: Arc::clone(self),
            alpha,
            cover: false,
        })
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .into()
    }

    pub(crate) fn cover<'a, M: 'a>(self: &Arc<Self>, alpha: f32) -> Element<'a, M> {
        Canvas::new(Drawn {
            pix: Arc::clone(self),
            alpha,
            cover: true,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}

fn cover_scale(w: usize, h: usize, bw: f32, bh: f32) -> f32 {
    (bw / w as f32).max(bh / h as f32).ceil().max(1.0)
}

fn scale(w: usize, h: usize, side: f32) -> f32 {
    let longest = w.max(h) as f32;
    if side >= longest {
        (side / longest).floor()
    } else {
        side / longest
    }
}

struct Drawn {
    pix: Arc<Pixmap>,
    alpha: f32,
    cover: bool,
}

#[derive(Default)]
struct Memo {
    cache: canvas::Cache,
    of: std::cell::Cell<usize>,
}

impl Drawn {
    fn key(&self) -> usize {
        Arc::as_ptr(&self.pix) as usize
            ^ (self.alpha.to_bits() as usize).rotate_left(32)
            ^ usize::from(self.cover)
    }
}

impl<M> canvas::Program<M> for Drawn {
    type State = Memo;

    fn draw(
        &self,
        memo: &Memo,
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        if memo.of.replace(self.key()) != self.key() {
            memo.cache.clear();
        }
        vec![memo.cache.draw(renderer, bounds.size(), |frame| {
            self.paint(frame, bounds.size());
        })]
    }
}

impl Drawn {
    fn paint(&self, frame: &mut canvas::Frame, size: Size) {
        let bounds = Rectangle::with_size(size);
        let (w, h) = self.pix.size();
        let s = if self.cover {
            cover_scale(w, h, bounds.width, bounds.height)
        } else {
            scale(w, h, bounds.width.min(bounds.height))
        };
        let centre = |room: f32, len: usize| ((room - len as f32 * s) / 2.0).floor();
        let (ox, oy) = (centre(bounds.width, w), centre(bounds.height, h));
        let (ox, oy) = if self.cover {
            (ox, oy)
        } else {
            (ox.max(0.0), oy.max(0.0))
        };
        for y in 0..h {
            for (x, len, c) in self.pix.runs(y) {
                frame.fill_rectangle(
                    Point::new(ox + x as f32 * s, oy + y as f32 * s),
                    Size::new(len as f32 * s, s),
                    theme::pixel(c, self.alpha),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs;
    use crate::theme::Look;

    fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
        u32::from_be_bytes([r, g, b, a])
    }

    #[test]
    fn a_glyph_becomes_cells_of_one_colour() {
        let p = Pixmap::glyph(&glyphs::folder(), Look::DEFAULT.ink_muted());
        assert_eq!(p.size(), (8, 8));
        let on: Vec<u32> = p.cells.iter().copied().filter(|c| *c != 0).collect();
        assert!(
            !on.is_empty()
                && on
                    .iter()
                    .all(|c| *c == Look::DEFAULT.ink_muted() << 8 | 0xff)
        );
        assert_eq!(p.runs(1), [(0, 3, Look::DEFAULT.ink_muted() << 8 | 0xff)]);
        assert!(p.runs(0).is_empty());
    }

    #[test]
    fn rgba_bytes_must_fit_their_size() {
        assert!(Pixmap::from_rgba(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]).is_some());
        assert!(Pixmap::from_rgba(2, 1, &[0; 7]).is_none());
        assert!(Pixmap::from_rgba(0, 1, &[]).is_none());
        assert!(Pixmap::from_rgba(usize::MAX, 2, &[0; 8]).is_none());
        let p = Pixmap::from_rgba(2, 1, &[1, 2, 3, 255, 1, 2, 3, 255]).unwrap();
        assert_eq!(
            p.runs(0),
            [(0, 2, rgba(1, 2, 3, 255))],
            "equal neighbours merge"
        );
        let q = Pixmap::from_rgba(3, 1, &[1, 2, 3, 255, 0, 0, 0, 0, 1, 2, 3, 255]).unwrap();
        assert_eq!(
            q.runs(0),
            [(0, 1, rgba(1, 2, 3, 255)), (2, 1, rgba(1, 2, 3, 255))]
        );
    }

    #[test]
    fn the_scale_is_whole_when_it_fits_and_a_fraction_when_it_does_not() {
        assert!((scale(8, 8, 16.0) - 2.0).abs() < f32::EPSILON);
        assert!((scale(8, 8, 32.0) - 4.0).abs() < f32::EPSILON);
        assert!((scale(8, 8, 20.0) - 2.0).abs() < f32::EPSILON, "never 2.5");
        assert!((scale(16, 16, 16.0) - 1.0).abs() < f32::EPSILON);
        assert!((scale(64, 40, 32.0) - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn a_covering_picture_is_the_smallest_whole_scale_that_leaves_nothing_bare() {
        assert!((cover_scale(80, 50, 1000.0, 600.0) - 13.0).abs() < f32::EPSILON);
        assert!(
            (cover_scale(80, 50, 100.0, 1000.0) - 20.0).abs() < f32::EPSILON,
            "tall area"
        );
        assert!(
            (cover_scale(80, 50, 10.0, 10.0) - 1.0).abs() < f32::EPSILON,
            "never below 1"
        );
    }

    #[test]
    fn the_view_draws_without_a_window() {
        let p = Arc::new(Pixmap::glyph(&glyphs::folder(), Look::DEFAULT.ink()));
        let el: Element<'_, ()> = p.view(16.0, 1.0);
        let mut ui = iced_test::simulator(el);
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        let el: Element<'_, ()> = p.cover(0.2);
        assert!(
            iced_test::simulator(el)
                .snapshot(&iced::Theme::Dark)
                .is_ok()
        );
    }
}
