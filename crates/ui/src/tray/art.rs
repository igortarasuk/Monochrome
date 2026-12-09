//! The tray icon as pixels: the four lines of the app mark, drawn for one mood.

/// What the icon says about the agents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mood {
    Idle,
    /// An agent works; the phase picks the line that is lit.
    Working(u8),
    /// An agent waits for an answer.
    Asking,
}

/// How the pixels are coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    /// Black with alpha only: the menu bar tints it (macOS template image).
    #[cfg_attr(
        not(target_os = "macos"),
        allow(
            dead_code,
            reason = "only the macOS status item draws a template image"
        )
    )]
    Template,
    /// The app mark on its own dark tile: readable on a light and on a dark panel.
    Tile,
}

/// The mark is drawn in the 128 unit box of `assets/app/monochrome.svg`.
const BOX: f32 = 128.0;
const STROKE: f32 = 11.0;
const LINES: [(f32, f32, f32); 4] = [
    (32.0, 74.0, 40.0),
    (44.0, 96.0, 58.0),
    (44.0, 84.0, 76.0),
    (32.0, 62.0, 94.0),
];
const DOT: (f32, f32, f32) = (102.0, 28.0, 17.0);
const TILE_RADIUS: f32 = 28.0;
const SAMPLES: usize = 4;

const DIM: f32 = 0.42;
const TILE: [u8; 3] = [0x28, 0x2c, 0x34];
const LINE: [u8; 3] = [0x7f, 0x84, 0x8e];
const LIT: [u8; 3] = [0x61, 0xaf, 0xef];
const ASK: [u8; 3] = [0xe5, 0xc0, 0x7b];

pub(crate) const PHASES: u8 = 4;

fn in_line(x: f32, y: f32, (x1, x2, cy): (f32, f32, f32)) -> bool {
    let r = STROKE / 2.0;
    let nearest = x.clamp(x1, x2);
    let (dx, dy) = (x - nearest, y - cy);
    dx * dx + dy * dy <= r * r
}

fn in_dot(x: f32, y: f32) -> bool {
    let (cx, cy, r) = DOT;
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= r * r
}

fn in_tile(x: f32, y: f32) -> bool {
    let lo = TILE_RADIUS;
    let hi = BOX - TILE_RADIUS;
    let nx = x.clamp(lo, hi);
    let ny = y.clamp(lo, hi);
    let (dx, dy) = (x - nx, y - ny);
    dx * dx + dy * dy <= TILE_RADIUS * TILE_RADIUS
}

/// The template has no tile around the mark, so its lines are drawn larger.
const TEMPLATE_ZOOM: f32 = 1.3;

/// Colour and strength of one sample point, front layer first.
fn sample(x: f32, y: f32, mood: Mood, ink: Ink) -> Option<([u8; 3], f32)> {
    if mood == Mood::Asking && in_dot(x, y) {
        return Some(match ink {
            Ink::Template => ([0, 0, 0], 1.0),
            Ink::Tile => (ASK, 1.0),
        });
    }
    let (lx, ly) = match ink {
        Ink::Template => {
            let centre = BOX / 2.0;
            (
                (x - centre) / TEMPLATE_ZOOM + centre,
                (y - centre) / TEMPLATE_ZOOM + centre,
            )
        }
        Ink::Tile => (x, y),
    };
    for (ix, line) in LINES.iter().enumerate() {
        if !in_line(lx, ly, *line) {
            continue;
        }
        let lit = match mood {
            Mood::Working(phase) => usize::from(phase % PHASES) == ix,
            Mood::Idle | Mood::Asking => true,
        };
        return Some(match (ink, lit, mood) {
            (Ink::Template, true, _) => ([0, 0, 0], 1.0),
            (Ink::Template, false, _) => ([0, 0, 0], DIM),
            (Ink::Tile, true, Mood::Working(_)) => (LIT, 1.0),
            (Ink::Tile, _, _) => (LINE, 1.0),
        });
    }
    (ink == Ink::Tile && in_tile(x, y)).then_some((TILE, 1.0))
}

/// The icon as `size` by `size` RGBA pixels with premultiplied alpha, top row first.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel coordinates of an icon a few dozen pixels wide, and channels kept in 0..=255"
)]
pub(crate) fn draw(mood: Mood, size: usize, ink: Ink) -> Vec<u8> {
    let mut out = Vec::with_capacity(size * size * 4);
    let step = BOX / size as f32;
    let weight = 1.0 / (SAMPLES * SAMPLES) as f32;
    for py in 0..size {
        for px in 0..size {
            let mut sum = [0.0_f32; 4];
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * step;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * step;
                    if let Some((rgb, a)) = sample(x, y, mood, ink) {
                        for (acc, c) in sum.iter_mut().zip(rgb) {
                            *acc += f32::from(c) * a * weight;
                        }
                        sum[3] += 255.0 * a * weight;
                    }
                }
            }
            out.extend(sum.map(|c| c.round().clamp(0.0, 255.0) as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(px: &[u8], size: usize, x: usize, y: usize) -> u8 {
        px[(y * size + x) * 4 + 3]
    }

    #[test]
    fn the_template_is_black_ink_on_nothing() {
        let px = draw(Mood::Idle, 36, Ink::Template);
        assert_eq!(px.len(), 36 * 36 * 4);
        assert!(px.chunks(4).all(|p| p[..3] == [0, 0, 0]));
        assert_eq!(alpha(&px, 36, 0, 0), 0, "the corner is empty");
        assert!(px.chunks(4).any(|p| p[3] == 255), "a line is solid");
    }

    #[test]
    fn a_working_icon_lights_one_line_and_the_phase_moves_it() {
        let frames: Vec<_> = (0..PHASES)
            .map(|p| draw(Mood::Working(p), 36, Ink::Template))
            .collect();
        for (i, a) in frames.iter().enumerate() {
            assert_ne!(*a, draw(Mood::Idle, 36, Ink::Template));
            for b in &frames[i + 1..] {
                assert_ne!(a, b, "every phase is its own frame");
            }
        }
        assert_eq!(
            draw(Mood::Working(PHASES), 36, Ink::Template),
            frames[0],
            "the phase wraps"
        );
    }

    #[test]
    fn asking_adds_the_dot() {
        let idle = draw(Mood::Idle, 44, Ink::Tile);
        let asking = draw(Mood::Asking, 44, Ink::Tile);
        assert_ne!(idle, asking);
        let has = |px: &[u8], rgb: [u8; 3]| px.chunks(4).any(|p| p[..3] == rgb && p[3] == 255);
        assert!(has(&asking, ASK));
        assert!(!has(&idle, ASK));
    }

    #[test]
    fn the_tile_is_opaque_in_the_middle_and_round_at_the_corner() {
        let px = draw(Mood::Idle, 44, Ink::Tile);
        assert_eq!(alpha(&px, 44, 22, 3), 255);
        assert_eq!(alpha(&px, 44, 0, 0), 0);
        assert!(
            px.chunks(4)
                .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
        );
    }
}
