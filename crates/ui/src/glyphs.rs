use std::sync::Arc;

use crate::theme;

use crate::kit::avatar::{self, Animal, PLATE, State, tone};
use crate::widgets::pixmap::Pixmap;

pub(crate) const SIDE: usize = 8;

#[cfg(test)]
const FOLDER: &str = include_str!("../assets/glyphs/folder.txt");
const PERSON: &str = include_str!("../assets/glyphs/person.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Glyph([[bool; SIDE]; SIDE]);

impl Glyph {
    fn parse(text: &str) -> Option<Self> {
        let mut cells = [[false; SIDE]; SIDE];
        let mut lines = text.lines();
        for row in &mut cells {
            let line = lines.next()?;
            if line.chars().count() != SIDE {
                return None;
            }
            for (cell, c) in row.iter_mut().zip(line.chars()) {
                *cell = match c {
                    '#' => true,
                    '.' => false,
                    _ => return None,
                };
            }
        }
        lines.next().is_none().then_some(Self(cells))
    }

    pub(crate) fn on(&self, x: usize, y: usize) -> bool {
        self.0
            .get(y)
            .and_then(|r| r.get(x))
            .copied()
            .unwrap_or(false)
    }
}

#[cfg(test)]
pub(crate) fn folder() -> Glyph {
    Glyph::parse(FOLDER).unwrap_or(Glyph([[false; SIDE]; SIDE]))
}

static PERSON_GLYPH: std::sync::LazyLock<Glyph> =
    std::sync::LazyLock::new(|| Glyph::parse(PERSON).unwrap_or(Glyph([[false; SIDE]; SIDE])));

pub(crate) fn person(rgb: u32) -> Arc<Pixmap> {
    PICTURES.with(|all| {
        let key = ("@person".to_owned(), rgb);
        Arc::clone(
            all.borrow_mut()
                .entry(key)
                .or_insert_with(|| Arc::new(Pixmap::glyph(&PERSON_GLYPH, rgb))),
        )
    })
}

type Pictures = std::collections::HashMap<(String, u32), Arc<Pixmap>>;

thread_local! {
    static PICTURES: std::cell::RefCell<Pictures> = std::cell::RefCell::new(Pictures::new());
}

const NO_PLATE: u32 = u32::MAX;
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an opacity in 0..1 as a byte"
)]
const FILL: u32 = (crate::theme::PLATE_FILL_ALPHA * 255.0).round() as u32;
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an opacity in 0..1 as a byte"
)]
const RING: u32 = (crate::theme::PLATE_RING_ALPHA * 255.0).round() as u32;

pub(crate) const fn avatar_side(scale: usize) -> usize {
    (avatar::GRID + 2 * PLATE) * scale
}

pub(crate) fn avatar(animal: Animal, plate: Option<u32>, scale: usize) -> Arc<Pixmap> {
    let key = (
        format!("avatar:{}:{scale}", animal.name()),
        plate.unwrap_or(NO_PLATE),
    );
    PICTURES.with(|all| {
        Arc::clone(all.borrow_mut().entry(key).or_insert_with(|| {
            let side = avatar_side(scale);
            let rgba = avatar_rgba(animal, plate, scale);
            Arc::new(
                Pixmap::from_rgba(side, side, &rgba)
                    .unwrap_or_else(|| Pixmap::glyph(&PERSON_GLYPH, theme::TEXT_MUTED)),
            )
        }))
    })
}

fn avatar_rgba(animal: Animal, plate: Option<u32>, scale: usize) -> Vec<u8> {
    let side = avatar_side(scale);
    let cells = avatar::GRID + 2 * PLATE;
    let mut rgba = vec![0_u8; side * side * 4];
    let mut put = |x: usize, y: usize, rgb: u32, a: u32| {
        let px = (rgb << 8 | a).to_be_bytes();
        for dy in 0..scale {
            for dx in 0..scale {
                let at = ((y * scale + dy) * side + x * scale + dx) * 4;
                rgba[at..at + 4].copy_from_slice(&px);
            }
        }
    };
    if let Some(rgb) = plate {
        for y in 0..cells {
            for x in 0..cells {
                let (edge_x, edge_y) = (x == 0 || x == cells - 1, y == 0 || y == cells - 1);
                if edge_x && edge_y {
                    continue;
                }
                put(x, y, rgb, if edge_x || edge_y { RING } else { FILL });
            }
        }
    }
    let frame = avatar::frame_at(animal, State::Idle, 0);
    for (y, row) in frame.iter().enumerate() {
        for (x, t) in row.iter().enumerate() {
            if *t == tone::CLEAR {
                continue;
            }
            if let Some(rgb) = avatar::tone_rgb(
                crate::theme::Look::DEFAULT,
                *t,
                State::Idle,
                crate::theme::ACCENT,
            ) {
                put(x + PLATE, y + PLATE, rgb, 0xff);
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_author_and_folder_glyphs_are_eight_by_eight_and_not_empty() {
        for (name, text) in [("folder", FOLDER), ("person", PERSON)] {
            let Some(g) = Glyph::parse(text) else {
                panic!("{name} is malformed");
            };
            let on = (0..SIDE)
                .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
                .filter(|(x, y)| g.on(*x, *y))
                .count();
            assert!((12..=60).contains(&on), "{name}: {on} pixels");
        }
    }

    #[test]
    fn an_avatar_is_built_once_per_animal_plate_and_scale() {
        let a = avatar(Animal::Cat, Some(7), 1);
        assert!(Arc::ptr_eq(&a, &avatar(Animal::Cat, Some(7), 1)));
        assert!(!Arc::ptr_eq(&a, &avatar(Animal::Cat, Some(8), 1)));
        assert!(!Arc::ptr_eq(&a, &avatar(Animal::Cat, None, 1)));
        assert!(!Arc::ptr_eq(&a, &avatar(Animal::Cat, Some(7), 2)));
        assert!(!Arc::ptr_eq(&a, &avatar(Animal::Dog, Some(7), 1)));
    }

    fn px(rgba: &[u8], side: usize, x: usize, y: usize) -> u32 {
        let at = (y * side + x) * 4;
        u32::from_be_bytes([rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]])
    }

    #[test]
    fn an_avatar_is_its_idle_frame_on_a_plate_with_rounded_corners() {
        let side = avatar_side(1);
        let plated = avatar_rgba(Animal::Owl, Some(1_122_867), 1);
        let bare = avatar_rgba(Animal::Owl, None, 1);
        for pix in [
            avatar(Animal::Owl, Some(1), 1),
            avatar(Animal::Owl, None, 1),
        ] {
            assert_eq!(pix.size(), (side, side));
        }
        assert_eq!(px(&plated, side, 0, 0), 0, "the corner is cut");
        assert_eq!(px(&plated, side, side - 1, side - 1), 0);
        assert_eq!(px(&plated, side, 5, 0) & 0xff, RING, "the ring");
        assert_eq!(px(&plated, side, 1, 1), 1_122_867 << 8 | FILL, "the fill");
        assert_eq!(px(&bare, side, 1, 1), 0, "no plate, nothing there");
        let eye = px(&bare, side, 5 + PLATE, 5 + PLATE);
        assert_eq!(eye, crate::theme::BG_BLACK << 8 | 0xff);
        assert_eq!(
            px(&plated, side, 5 + PLATE, 5 + PLATE),
            eye,
            "art over plate"
        );
        assert_ne!(
            avatar_rgba(Animal::Cat, None, 1),
            avatar_rgba(Animal::Fox, None, 1),
            "each animal has its own picture"
        );
    }

    #[test]
    fn a_larger_scale_repeats_each_cell() {
        let one = avatar_rgba(Animal::Rat, Some(1), 1);
        let two = avatar_rgba(Animal::Rat, Some(1), 2);
        let (s1, s2) = (avatar_side(1), avatar_side(2));
        assert_eq!(two.len(), s2 * s2 * 4);
        for (x, y) in [(0, 0), (3, 4), (9, 9), (19, 19), (2, 7), (7, 2)] {
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                assert_eq!(
                    px(&two, s2, x * 2 + dx, y * 2 + dy),
                    px(&one, s1, x, y),
                    "{x},{y}"
                );
            }
        }
    }

    #[test]
    fn a_malformed_file_is_refused() {
        let ok = "........\n".repeat(8);
        assert!(Glyph::parse(&ok).is_some());
        assert!(
            Glyph::parse(&"........\n".repeat(7)).is_none(),
            "too few rows"
        );
        assert!(
            Glyph::parse(&"........\n".repeat(9)).is_none(),
            "too many rows"
        );
        assert!(Glyph::parse(&"......\n".repeat(8)).is_none(), "too narrow");
        assert!(
            Glyph::parse(&"..x.....\n".repeat(8)).is_none(),
            "unknown cell"
        );
    }

    #[test]
    fn cells_outside_the_grid_are_empty_and_the_folder_has_a_tab() {
        let f = folder();
        assert!(!f.on(8, 0) && !f.on(0, 8));
        assert!(f.on(0, 1) && !f.on(5, 1), "the tab is at the left");
    }
}
