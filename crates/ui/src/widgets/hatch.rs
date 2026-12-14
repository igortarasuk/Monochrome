use std::cell::RefCell;
use std::collections::HashMap;

use iced::widget::canvas::{self, Canvas, Path, Stroke};
use iced::{Element, Length, Point, Rectangle, Size};

use crate::theme::{self, Look};

pub(crate) const PITCH: f32 = 8.0;
const KEEP: usize = 32;

pub(crate) fn segments(w: f32, h: f32, pitch: f32) -> Vec<(Point, Point)> {
    let mut out = Vec::new();
    if w <= 0.0 || h <= 0.0 || pitch <= 0.0 {
        return out;
    }
    let mut c = pitch;
    while c < w + h {
        let (x0, x1) = ((c - h).max(0.0), c.min(w));
        out.push((Point::new(x0, c - x0), Point::new(x1, c - x1)));
        c += pitch;
    }
    out
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "row sizes are small, positive and rounded"
)]
fn key(size: Size) -> (u32, u32) {
    (size.width.round() as u32, size.height.round() as u32)
}

thread_local! {
    static PATHS: RefCell<HashMap<(u32, u32), Path>> = RefCell::new(HashMap::new());
}

fn path(size: Size) -> Path {
    PATHS.with(|all| {
        let mut all = all.borrow_mut();
        if all.len() > KEEP {
            all.clear();
        }
        all.entry(key(size))
            .or_insert_with(|| {
                Path::new(|b| {
                    for (from, to) in segments(size.width, size.height, PITCH) {
                        b.move_to(from);
                        b.line_to(to);
                    }
                })
            })
            .clone()
    })
}

struct Hatch {
    tone: u32,
}

impl<M> canvas::Program<M> for Hatch {
    type State = canvas::Cache;

    fn draw(
        &self,
        cache: &canvas::Cache,
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let size = bounds.size();
        vec![cache.draw(renderer, size, |frame| {
            let stroke = Stroke::default()
                .with_width(1.0)
                .with_color(theme::color(self.tone));
            frame.stroke(&path(size), stroke);
        })]
    }
}

pub(crate) fn hatch<'a, M: 'a>(l: Look, height: f32) -> Element<'a, M> {
    Canvas::new(Hatch { tone: l.border() })
        .width(Length::Fill)
        .height(height)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_count_follows_the_size_and_the_pitch() {
        let table = [
            (80.0, 24.0, 12),
            (8.0, 8.0, 1),
            (16.0, 24.0, 4),
            (0.0, 24.0, 0),
            (400.0, 24.0, 52),
        ];
        for (w, h, n) in table {
            assert_eq!(segments(w, h, PITCH).len(), n, "{w} x {h}");
        }
    }

    #[test]
    fn segments_stay_inside_the_box_at_45_degrees() {
        let (w, h) = (100.0, 24.0);
        for (a, b) in segments(w, h, PITCH) {
            for p in [a, b] {
                assert!(
                    (0.0..=w).contains(&p.x) && (0.0..=h).contains(&p.y),
                    "{p:?}"
                );
            }
            assert!(((b.x - a.x) - (a.y - b.y)).abs() < 1e-3, "45 degrees");
        }
    }

    #[test]
    fn a_size_builds_its_path_once() {
        let s = Size::new(120.0, 24.0);
        let _ = path(s);
        let n = PATHS.with(|all| all.borrow().len());
        let _ = path(s);
        assert_eq!(PATHS.with(|all| all.borrow().len()), n);
        assert_eq!(key(Size::new(9.6, 23.4)), (10, 23));
    }

    #[test]
    fn the_hatch_draws_in_each_themes_hairline() {
        let black = Look {
            theme: mono_core::settings::Theme::Black,
            ..Look::DEFAULT
        };
        for (l, tone) in [(Look::DEFAULT, theme::BORDER), (black, theme::BORDER_BLACK)] {
            let mut ui = crate::testing::simulator(hatch::<()>(l, 24.0));
            assert!(ui.snapshot(&l.iced_theme()).is_ok());
            assert_eq!(Hatch { tone: l.border() }.tone, tone);
        }
    }
}
