use std::sync::LazyLock;

use super::{Animal, Frame, GRID, State, tone};

const COMMON: [&str; 12] = [
    "...bbbbbbbbbb...",
    "...bbbbbbbbbb...",
    "...bbebbbbebb...",
    "...bbebbbbebb...",
    "...bbllllllbb...",
    "....bbllllbb....",
    ".....bbbbbb.....",
    "....aaaaaaaa....",
    "....bbllllbb....",
    "....bbllllbb....",
    "....bbllllbb....",
    "....bbbbbbbb....",
];

const COMMON_FROM: usize = 3;
const HEAD_ROWS: usize = 10;

struct Spec {
    eye_base: u8,
    cells: &'static [(usize, usize, char)],
}

const CAT: Spec = Spec {
    eye_base: tone::BODY,
    cells: &[
        (4, 1, 'b'),
        (11, 1, 'b'),
        (4, 2, 'b'),
        (5, 2, 'b'),
        (10, 2, 'b'),
        (11, 2, 'b'),
        (7, 7, 'd'),
        (8, 7, 'd'),
        (12, 12, 'b'),
        (13, 12, 'b'),
        (13, 11, 'b'),
        (13, 10, 'd'),
    ],
};

const DOG: Spec = Spec {
    eye_base: tone::BODY,
    cells: &[
        (5, 2, 'b'),
        (6, 2, 'b'),
        (7, 2, 'b'),
        (8, 2, 'b'),
        (9, 2, 'b'),
        (10, 2, 'b'),
        (2, 3, 'd'),
        (2, 4, 'd'),
        (2, 5, 'd'),
        (2, 6, 'd'),
        (13, 3, 'd'),
        (13, 4, 'd'),
        (13, 5, 'd'),
        (13, 6, 'd'),
        (7, 7, 'd'),
        (8, 7, 'd'),
        (12, 13, 'b'),
        (13, 13, 'b'),
        (13, 12, 'b'),
    ],
};

const FOX: Spec = Spec {
    eye_base: tone::BODY,
    cells: &[
        (3, 1, 'd'),
        (12, 1, 'd'),
        (3, 2, 'b'),
        (4, 2, 'b'),
        (11, 2, 'b'),
        (12, 2, 'b'),
        (3, 7, 'l'),
        (12, 7, 'l'),
        (7, 7, 'd'),
        (8, 7, 'd'),
        (12, 10, 'b'),
        (13, 10, 'b'),
        (14, 10, 'b'),
        (12, 11, 'b'),
        (13, 11, 'b'),
        (14, 11, 'b'),
        (12, 12, 'b'),
        (13, 12, 'b'),
        (14, 12, 'b'),
        (12, 13, 'l'),
        (13, 13, 'l'),
        (14, 13, 'l'),
    ],
};

const OWL: Spec = Spec {
    eye_base: tone::LIGHT,
    cells: &[
        (4, 1, 'b'),
        (5, 1, 'b'),
        (10, 1, 'b'),
        (11, 1, 'b'),
        (4, 2, 'b'),
        (5, 2, 'b'),
        (6, 2, 'b'),
        (7, 2, 'b'),
        (8, 2, 'b'),
        (9, 2, 'b'),
        (10, 2, 'b'),
        (11, 2, 'b'),
        (4, 4, 'l'),
        (5, 4, 'l'),
        (6, 4, 'l'),
        (9, 4, 'l'),
        (10, 4, 'l'),
        (11, 4, 'l'),
        (4, 5, 'l'),
        (6, 5, 'l'),
        (9, 5, 'l'),
        (11, 5, 'l'),
        (4, 6, 'l'),
        (6, 6, 'l'),
        (9, 6, 'l'),
        (11, 6, 'l'),
        (4, 7, 'l'),
        (11, 7, 'l'),
        (7, 7, 'd'),
        (8, 7, 'd'),
        (7, 8, 'd'),
        (8, 8, 'd'),
        (3, 11, 'd'),
        (3, 12, 'd'),
        (3, 13, 'd'),
        (12, 11, 'd'),
        (12, 12, 'd'),
        (12, 13, 'd'),
    ],
};

const HAMSTER: Spec = Spec {
    eye_base: tone::BODY,
    cells: &[
        (3, 2, 'b'),
        (4, 2, 'l'),
        (11, 2, 'l'),
        (12, 2, 'b'),
        (7, 3, 'd'),
        (8, 3, 'd'),
        (7, 4, 'd'),
        (8, 4, 'd'),
        (3, 8, 'b'),
        (12, 8, 'b'),
        (4, 9, 'b'),
        (11, 9, 'b'),
        (7, 7, 'd'),
        (8, 7, 'd'),
        (3, 11, 'b'),
        (3, 12, 'b'),
        (3, 13, 'b'),
        (12, 11, 'b'),
        (12, 12, 'b'),
        (12, 13, 'b'),
    ],
};

const CHINCHILLA: Spec = Spec {
    eye_base: tone::BODY,
    cells: &[
        (3, 1, 'b'),
        (4, 1, 'b'),
        (5, 1, 'b'),
        (3, 2, 'b'),
        (4, 2, 'l'),
        (5, 2, 'b'),
        (10, 1, 'b'),
        (11, 1, 'b'),
        (12, 1, 'b'),
        (10, 2, 'b'),
        (11, 2, 'l'),
        (12, 2, 'b'),
        (7, 7, 'd'),
        (8, 7, 'd'),
        (12, 11, 'b'),
        (13, 11, 'b'),
        (12, 12, 'b'),
        (13, 12, 'b'),
        (14, 12, 'l'),
        (12, 13, 'b'),
        (13, 13, 'b'),
        (14, 13, 'l'),
        (13, 14, 'b'),
    ],
};

const RAT: Spec = Spec {
    eye_base: tone::BODY,
    cells: &[
        (4, 1, 'b'),
        (3, 2, 'b'),
        (4, 2, 'l'),
        (11, 1, 'b'),
        (11, 2, 'l'),
        (12, 2, 'b'),
        (7, 9, 'd'),
        (8, 9, 'd'),
        (2, 7, 'd'),
        (13, 7, 'd'),
        (12, 14, 'l'),
        (13, 14, 'l'),
        (14, 14, 'l'),
        (14, 13, 'l'),
        (14, 12, 'l'),
    ],
};

const HEDGEHOG: Spec = Spec {
    eye_base: tone::LIGHT,
    cells: &[
        (4, 1, 'd'),
        (6, 1, 'd'),
        (8, 1, 'd'),
        (10, 1, 'd'),
        (3, 2, 'd'),
        (4, 2, 'd'),
        (5, 2, 'd'),
        (6, 2, 'd'),
        (7, 2, 'd'),
        (8, 2, 'd'),
        (9, 2, 'd'),
        (10, 2, 'd'),
        (11, 2, 'd'),
        (12, 2, 'd'),
        (3, 3, 'd'),
        (4, 3, 'd'),
        (11, 3, 'd'),
        (12, 3, 'd'),
        (5, 4, 'l'),
        (6, 4, 'l'),
        (7, 4, 'l'),
        (8, 4, 'l'),
        (9, 4, 'l'),
        (10, 4, 'l'),
        (6, 5, 'l'),
        (7, 5, 'l'),
        (8, 5, 'l'),
        (9, 5, 'l'),
        (6, 6, 'l'),
        (7, 6, 'l'),
        (8, 6, 'l'),
        (9, 6, 'l'),
        (7, 7, 'd'),
        (8, 7, 'd'),
        (3, 11, 'd'),
        (3, 12, 'd'),
        (3, 13, 'd'),
        (12, 11, 'd'),
        (12, 12, 'd'),
        (12, 13, 'd'),
    ],
};

fn spec(animal: Animal) -> &'static Spec {
    match animal {
        Animal::Cat => &CAT,
        Animal::Dog => &DOG,
        Animal::Fox => &FOX,
        Animal::Owl => &OWL,
        Animal::Hamster => &HAMSTER,
        Animal::Chinchilla => &CHINCHILLA,
        Animal::Rat => &RAT,
        Animal::Hedgehog => &HEDGEHOG,
    }
}

fn tone_of(c: char) -> u8 {
    match c {
        'b' => tone::BODY,
        'l' => tone::LIGHT,
        'd' => tone::DARK,
        'a' => tone::ACCENT,
        'e' => tone::INK,
        _ => tone::CLEAR,
    }
}

fn template(animal: Animal) -> [[char; GRID]; GRID] {
    let mut t = [['.'; GRID]; GRID];
    for (i, row) in COMMON.iter().enumerate() {
        for (x, c) in row.chars().enumerate() {
            t[COMMON_FROM + i][x] = c;
        }
    }
    for &(x, y, c) in spec(animal).cells {
        t[y][x] = c;
    }
    t
}

fn build(animal: Animal, dy: usize, shut: bool, extra: impl FnOnce(&mut Frame)) -> Frame {
    let t = template(animal);
    let base = spec(animal).eye_base;
    let mut f: Frame = [[tone::CLEAR; GRID]; GRID];
    let cell = |c: char, y: usize| {
        if c == 'e' && y == COMMON_FROM + 2 && shut {
            base
        } else {
            tone_of(c)
        }
    };
    for y in HEAD_ROWS..GRID {
        for x in 0..GRID {
            f[y][x] = cell(t[y][x], y);
        }
    }
    for y in 0..HEAD_ROWS {
        for x in 0..GRID {
            if t[y][x] != '.' && y + dy < GRID {
                f[y + dy][x] = cell(t[y][x], y);
            }
        }
    }
    extra(&mut f);
    outline(&mut f);
    f
}

fn outline(f: &mut Frame) {
    let src = *f;
    for y in 0..GRID {
        for x in 0..GRID {
            if src[y][x] != tone::CLEAR {
                continue;
            }
            let near = (x > 0 && src[y][x - 1] != tone::CLEAR)
                || (x + 1 < GRID && src[y][x + 1] != tone::CLEAR)
                || (y > 0 && src[y - 1][x] != tone::CLEAR)
                || (y + 1 < GRID && src[y + 1][x] != tone::CLEAR);
            if near {
                f[y][x] = tone::INK;
            }
        }
    }
}

fn put(f: &mut Frame, x: usize, y: usize, t: u8) {
    if x < GRID && y < GRID {
        f[y][x] = t;
    }
}

const BANG: [(usize, usize); 8] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (1, 1),
    (0, 2),
    (1, 2),
    (0, 4),
    (1, 4),
];
const CROSS: [(usize, usize); 5] = [(0, 0), (2, 0), (1, 1), (0, 2), (2, 2)];
const PAUSE: [(usize, usize); 6] = [(0, 0), (0, 1), (0, 2), (2, 0), (2, 1), (2, 2)];
const ZED: [(usize, usize); 7] = [(0, 0), (1, 0), (2, 0), (1, 1), (0, 2), (1, 2), (2, 2)];

fn working(animal: Animal, fi: usize) -> Frame {
    let mut f = build(animal, usize::from(fi.is_multiple_of(4)), false, |_| {});
    for y in 10..=13 {
        for x in 2..=13 {
            let t = if y == 10 {
                if fi % 2 == 1 {
                    tone::ACCENT
                } else {
                    tone::LIGHT
                }
            } else if x == 2 || x == 13 {
                tone::BODY
            } else {
                tone::DARK
            };
            put(&mut f, x, y, t);
        }
    }
    let logo = if (fi / 2) % 2 == 1 {
        tone::LIGHT
    } else {
        tone::ACCENT
    };
    for (x, y) in [(7, 11), (8, 11), (7, 12), (8, 12)] {
        put(&mut f, x, y, logo);
    }
    for x in 1..=14 {
        put(
            &mut f,
            x,
            14,
            if x % 2 == fi % 2 {
                tone::DARK
            } else {
                tone::INK
            },
        );
    }
    let left = fi % 2;
    for x in [4, 5] {
        put(&mut f, x, if left == 1 { 13 } else { 14 }, tone::BODY);
    }
    for x in [10, 11] {
        put(&mut f, x, if left == 1 { 14 } else { 13 }, tone::BODY);
    }
    f
}

fn waiting(animal: Animal, fi: usize) -> Frame {
    let ax = if (fi / 2) % 2 == 1 { 14 } else { 13 };
    let mut f = build(animal, 0, false, |g| {
        for y in 8..=11 {
            put(g, ax, y, tone::BODY);
        }
        put(g, ax, 7, tone::LIGHT);
    });
    for (x, y) in BANG {
        put(&mut f, x, y, tone::MARK);
    }
    f
}

fn done(animal: Animal, fi: usize) -> Frame {
    let mut f = build(animal, 3, true, |_| {});
    let top = if (1..8).contains(&fi) { 11 } else { 12 };
    for y in top..GRID {
        for x in 0..GRID {
            if y == top && x % 4 == 0 {
                continue;
            }
            put(
                &mut f,
                x,
                y,
                if y % 2 == 0 {
                    tone::ACCENT
                } else {
                    tone::ACCENT_DIM
                },
            );
        }
    }
    let rise = fi * 3 / 16;
    if fi < 14 {
        for (x, y) in ZED {
            put(&mut f, 12 + x, 2 - rise + y, tone::MARK);
        }
    }
    f
}

fn render(animal: Animal, state: State, fi: usize) -> Frame {
    match state {
        State::Working => working(animal, fi),
        State::Waiting | State::Question => waiting(animal, fi),
        State::Done => done(animal, fi),
        State::Failed => {
            let mut f = build(animal, 1, false, |_| {});
            for (x, y) in CROSS {
                put(&mut f, x, y, tone::MARK);
            }
            f
        }
        State::Stopped => {
            let mut f = build(animal, 0, false, |_| {});
            for (x, y) in PAUSE {
                put(&mut f, x, y, tone::MARK);
            }
            f
        }
        State::Idle | State::Ended => build(animal, 0, false, |_| {}),
    }
}

static TABLE: LazyLock<Vec<Vec<Vec<Frame>>>> = LazyLock::new(|| {
    Animal::ALL
        .into_iter()
        .map(|a| {
            State::ALL
                .into_iter()
                .map(|s| (0..s.frame_count()).map(|fi| render(a, s, fi)).collect())
                .collect()
        })
        .collect()
});

fn position<T: Copy + PartialEq, const N: usize>(all: [T; N], x: T) -> usize {
    all.iter().position(|a| *a == x).unwrap_or(0)
}

pub(super) fn frames(animal: Animal, state: State) -> &'static [Frame] {
    &TABLE[position(Animal::ALL, animal)][position(State::ALL, state)]
}
