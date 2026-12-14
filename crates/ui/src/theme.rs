#![allow(
    clippy::unreadable_literal,
    reason = "colours read as 0xRRGGBB; the palette test parses six-digit literals"
)]

use iced::Color;
use iced::theme::Palette;
use mono_core::settings::{CodeColours, FileIcons, GeneralSettings, Theme};

pub(crate) mod motion;

pub(crate) const BG: u32 = 0x1c1b19;
pub(crate) const SURFACE: u32 = 0x161513;
pub(crate) const BG_BLACK: u32 = 0x100f0e;
pub(crate) const SURFACE_BLACK: u32 = 0x0b0a09;
pub(crate) const SURFACE_HI: u32 = 0x23211e;
pub(crate) const SURFACE_HI_BLACK: u32 = 0x1d1b19;
pub(crate) const BORDER: u32 = 0x2c2a26;
pub(crate) const BORDER_STRONG: u32 = 0x3d3a35;
pub(crate) const BORDER_BLACK: u32 = 0x211f1c;
pub(crate) const BORDER_STRONG_BLACK: u32 = 0x34312d;
pub(crate) const TEXT: u32 = 0xc9c4bc;
pub(crate) const TEXT_STRONG: u32 = 0xefebe4;
pub(crate) const TEXT_MUTED: u32 = 0x948e85;
pub(crate) const TEXT_FAINT: u32 = 0x67625b;
pub(crate) const ACCENT: u32 = 0x8e9cf5;
pub(crate) const ACCENT_TEXT: u32 = 0x161513;
pub(crate) const ACCENT_TEXT_BLACK: u32 = 0x0b0a09;
pub(crate) const BG_SELECTED: u32 = 0x34312d;
pub(crate) const BG_SELECTED_BLACK: u32 = 0x2b2925;

pub(crate) const ADDED: u32 = 0x74c27a;
pub(crate) const REMOVED: u32 = 0xef6b5f;
pub(crate) const MODIFIED: u32 = 0xe48c34;
pub(crate) const UNTRACKED: u32 = 0xa39b8f;
pub(crate) const TAG: u32 = 0xa992cf;
pub(crate) const LANES: [u32; 8] = [
    0xd4c48e, 0xb5b06a, 0xa9c48a, 0x8fc0a6, 0x7fbdb4, 0xb9a3d6, 0xcf9fc9, 0xb08aa8,
];
pub(crate) const EPICS: [u32; 8] = [
    0xd8c879, 0x79d8d0, 0xd879d8, 0xb0d879, 0x79b8d8, 0xd879a8, 0x79d8a8, 0xa079d8,
];
pub(crate) const COMMIT: u32 = 0xd6b98a;
pub(crate) const ERROR: u32 = REMOVED;
pub(crate) const INFO: u32 = 0x0061_afef;

pub(crate) const WAITING: u32 = 0xe8cc4a;
pub(crate) const QUESTION: u32 = 0xe08fb0;
pub(crate) const WARNING: u32 = WAITING;
pub(crate) const WORKING: u32 = ACCENT;
pub(crate) const DONE: u32 = ADDED;
pub(crate) const FAILED: u32 = REMOVED;

pub(crate) const SYN_KEYWORD: u32 = 0xc678dd;
pub(crate) const SYN_STRING: u32 = 0x98c379;
pub(crate) const SYN_NUMBER: u32 = 0xd19a66;
pub(crate) const SYN_TYPE: u32 = 0xe5c07b;
pub(crate) const SYN_FUNCTION: u32 = 0x61afef;
pub(crate) const SYN_PROPERTY: u32 = 0xe57d85;
pub(crate) const SYN_COMMENT: u32 = 0x969696;
pub(crate) const SYN_PUNCT: u32 = 0xabb2bf;
pub(crate) const SYN_TAG: u32 = 0xe57d85;
pub(crate) const SYN_ATTRIBUTE: u32 = 0xd19a66;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Chrome {
    pub bg: u32,
    pub surface: u32,
    pub raised: u32,
    pub border: u32,
    pub border_strong: u32,
    pub selected: u32,
    pub accent_text: u32,
    pub ink: u32,
    pub ink_strong: u32,
    pub ink_muted: u32,
    pub ink_faint: u32,
}

pub(crate) const STONE: Chrome = Chrome {
    bg: BG,
    surface: SURFACE,
    raised: SURFACE_HI,
    border: BORDER,
    border_strong: BORDER_STRONG,
    selected: BG_SELECTED,
    accent_text: ACCENT_TEXT,
    ink: TEXT,
    ink_strong: TEXT_STRONG,
    ink_muted: TEXT_MUTED,
    ink_faint: TEXT_FAINT,
};

pub(crate) const BLACK: Chrome = Chrome {
    bg: BG_BLACK,
    surface: SURFACE_BLACK,
    raised: SURFACE_HI_BLACK,
    border: BORDER_BLACK,
    border_strong: BORDER_STRONG_BLACK,
    selected: BG_SELECTED_BLACK,
    accent_text: ACCENT_TEXT_BLACK,
    ink: TEXT,
    ink_strong: TEXT_STRONG,
    ink_muted: TEXT_MUTED,
    ink_faint: TEXT_FAINT,
};

pub(crate) const GRAPHITE: Chrome = Chrome {
    bg: 0x1e1f21,
    surface: 0x18191b,
    raised: 0x242528,
    border: 0x2a2b2e,
    border_strong: 0x3a3c40,
    selected: 0x323438,
    accent_text: 0x18191b,
    ink: 0xc8cacd,
    ink_strong: 0xe2e4e7,
    ink_muted: 0x8b8f94,
    ink_faint: 0x63676c,
};

pub(crate) const SOFT_BLACK: Chrome = Chrome {
    bg: 0x131313,
    surface: 0x0e0e0e,
    raised: 0x1c1c1c,
    border: 0x222222,
    border_strong: 0x323232,
    selected: 0x2a2a2a,
    accent_text: 0x0e0e0e,
    ink: 0xbcbcbc,
    ink_strong: 0xd6d6d6,
    ink_muted: 0x838383,
    ink_faint: 0x5c5c5c,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Code {
    pub keyword: u32,
    pub string: u32,
    pub number: u32,
    pub ty: u32,
    pub function: u32,
    pub property: u32,
    pub comment: u32,
    pub punct: u32,
    pub tag: u32,
    pub attribute: u32,
}

pub(crate) const VIVID: Code = Code {
    keyword: SYN_KEYWORD,
    string: SYN_STRING,
    number: SYN_NUMBER,
    ty: SYN_TYPE,
    function: SYN_FUNCTION,
    property: SYN_PROPERTY,
    comment: SYN_COMMENT,
    punct: SYN_PUNCT,
    tag: SYN_TAG,
    attribute: SYN_ATTRIBUTE,
};

pub(crate) const MUTED: Code = Code {
    keyword: 0xbc93c8,
    string: 0xabbf9c,
    number: 0xc6ad95,
    ty: 0xccb68f,
    function: 0x89b1d2,
    property: 0xcb8f94,
    comment: 0x878a8f,
    punct: 0xa9adb3,
    tag: 0xcb8f94,
    attribute: 0xc6ad95,
};

#[cfg(test)]
pub(crate) const CHROME: [u32; 18] = [
    BG,
    SURFACE,
    SURFACE_HI,
    BG_SELECTED,
    ACCENT_TEXT,
    BORDER,
    BORDER_STRONG,
    TEXT,
    TEXT_STRONG,
    TEXT_MUTED,
    TEXT_FAINT,
    BG_BLACK,
    SURFACE_BLACK,
    SURFACE_HI_BLACK,
    BG_SELECTED_BLACK,
    ACCENT_TEXT_BLACK,
    BORDER_BLACK,
    BORDER_STRONG_BLACK,
];
#[cfg(test)]
pub(crate) const SYNTAX: [u32; 10] = [
    SYN_KEYWORD,
    SYN_STRING,
    SYN_NUMBER,
    SYN_TYPE,
    SYN_FUNCTION,
    SYN_PROPERTY,
    SYN_COMMENT,
    SYN_PUNCT,
    SYN_TAG,
    SYN_ATTRIBUTE,
];

pub(crate) const DIFF_TINT: f32 = 0.14;
pub(crate) const DIFF_WORD_TINT: f32 = 0.32;
pub(crate) const CONFLICT_TINT: f32 = 0.18;
pub(crate) const SELECTION_TINT: f32 = 0.22;
pub(crate) const RAISED_SHADOW_ALPHA: f32 = 0.35;
const RAISED_SHADOW: (f32, f32) = (2.0, 4.0);

pub(crate) fn raised_shadow() -> iced::Shadow {
    iced::Shadow {
        color: Color {
            a: RAISED_SHADOW_ALPHA,
            ..Color::BLACK
        },
        offset: iced::Vector::new(0.0, RAISED_SHADOW.0),
        blur_radius: RAISED_SHADOW.1,
    }
}

pub(crate) const ENDED_ALPHA: f32 = 0.55;
pub(crate) const PLATE_FILL_ALPHA: f32 = 0.2;
pub(crate) const PLATE_RING_ALPHA: f32 = 0.6;
pub(crate) const DIM_ALPHA: f32 = 0.45;

pub(crate) const CURSOR_ALPHA: f32 = 0.6;

pub(crate) const DISABLED: f32 = 0.4;
pub(crate) const LANE_DIM: f32 = 0.55;

pub(crate) const UI_FONT: &str = "IBM Plex Sans";
pub(crate) const MONO_FONT: &str = "JetBrains Mono";
pub(crate) const FONTS: [&[u8]; 7] = [
    include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf"),
];
pub(crate) const MAX_PAD: f32 = 8.0;
pub(crate) const DOC_PAD: f32 = 24.0;
pub(crate) const DOC_CODE_PAD: f32 = 12.0;

const HEADER: f32 = 36.0;
const TAB: f32 = 34.0;
const ROW: f32 = 24.0;
const ROW2: f32 = 44.0;
const CTRL: f32 = 28.0;
const CHIP: f32 = 24.0;
const PILL: f32 = 26.0;
const STATUS: f32 = 24.0;
const MINI: f32 = 20.0;
const ICON: f32 = 16.0;
const ICON_SM: f32 = 14.0;
const LANE: f32 = 8.0;
const SIDE: f32 = 240.0;
const RADIUS: f32 = 8.0;
const RADIUS_INNER: f32 = 4.0;
const BOX_FONT: f32 = 14.0;
const TEXT_FONT: f32 = 13.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub theme: Theme,
    pub code: CodeColours,
    pub ui: f32,
    pub mono: f32,
    pub files: FileIcons,
    pub minimap: bool,
    pub motion: bool,
    pub term_copy: bool,
    pub glass: bool,
    pub glass_alpha: f32,
}

const DEFAULT_LOOK: Look = Look {
    theme: Theme::Stone,
    code: CodeColours::Vivid,
    ui: 13.0,
    mono: 14.0,
    files: FileIcons::Material,
    minimap: true,
    motion: true,
    term_copy: true,
    glass: false,
    glass_alpha: 0.7,
};

impl Default for Look {
    fn default() -> Self {
        DEFAULT_LOOK
    }
}

impl Look {
    pub(crate) const DEFAULT: Look = DEFAULT_LOOK;
    pub(crate) const WRAP_LINES: usize = 8;
}

impl Look {
    pub(crate) fn of(g: &GeneralSettings) -> Self {
        Self {
            theme: g.theme,
            code: g.code_colours,
            ui: f32::from(g.ui_font_size),
            mono: f32::from(g.mono_font_size),
            files: g.file_icons,
            minimap: g.minimap,
            motion: g.motion,
            term_copy: g.terminal_copy,
            glass: crate::glass::on(g.glass),
            glass_alpha: f32::from(g.glass_opacity) / 100.0,
        }
    }

    fn boxed(self, px: f32) -> f32 {
        (px * self.ui.max(self.mono) / BOX_FONT).round()
    }

    fn glyph(self, px: f32) -> f32 {
        (px * self.ui / TEXT_FONT).round()
    }

    pub(crate) fn header(self) -> f32 {
        self.boxed(HEADER)
    }

    pub(crate) fn tab(self) -> f32 {
        self.boxed(TAB)
    }

    pub(crate) fn row_h(self) -> f32 {
        self.boxed(ROW)
    }

    pub(crate) fn row2(self) -> f32 {
        self.boxed(ROW2)
    }

    pub(crate) fn ctrl(self) -> f32 {
        self.boxed(CTRL)
    }

    pub(crate) fn chip(self) -> f32 {
        self.boxed(CHIP)
    }

    pub(crate) fn pill(self) -> f32 {
        self.boxed(PILL)
    }

    pub(crate) fn mini(self) -> f32 {
        self.boxed(MINI)
    }

    pub(crate) fn status(self) -> f32 {
        self.boxed(STATUS)
    }

    pub(crate) fn radius(self) -> f32 {
        self.boxed(RADIUS)
    }

    pub(crate) fn radius_row(self) -> f32 {
        self.boxed(RADIUS_INNER)
    }

    pub(crate) fn radius_popover(self) -> f32 {
        self.radius()
    }

    pub(crate) fn radius_card(self) -> f32 {
        self.radius()
    }

    pub(crate) fn icon(self) -> f32 {
        self.glyph(ICON)
    }

    pub(crate) fn icon_sm(self) -> f32 {
        self.glyph(ICON_SM)
    }

    pub(crate) fn meta(self) -> f32 {
        (self.ui * 12.0 / 13.0).round()
    }

    pub(crate) fn title(self) -> f32 {
        (self.ui * 15.0 / 13.0).round()
    }

    pub(crate) fn lane(self) -> f32 {
        self.boxed(LANE)
    }

    pub(crate) fn side(self) -> f32 {
        self.boxed(SIDE)
    }
}

impl Look {
    pub(crate) fn chrome(self) -> &'static Chrome {
        match self.theme {
            Theme::Graphite => &GRAPHITE,
            Theme::SoftBlack => &SOFT_BLACK,
            Theme::Stone => &STONE,
            Theme::Black => &BLACK,
        }
    }

    pub(crate) fn code(self) -> &'static Code {
        match self.code {
            CodeColours::Muted => &MUTED,
            CodeColours::Vivid => &VIVID,
        }
    }

    pub(crate) fn bg(self) -> u32 {
        self.chrome().bg
    }

    pub(crate) fn surface(self) -> u32 {
        self.chrome().surface
    }

    pub(crate) fn raised(self) -> u32 {
        self.chrome().raised
    }

    pub(crate) fn border(self) -> u32 {
        self.chrome().border
    }

    pub(crate) fn border_strong(self) -> u32 {
        self.chrome().border_strong
    }

    pub(crate) fn ink(self) -> u32 {
        self.chrome().ink
    }

    pub(crate) fn ink_strong(self) -> u32 {
        self.chrome().ink_strong
    }

    pub(crate) fn ink_muted(self) -> u32 {
        self.chrome().ink_muted
    }

    pub(crate) fn ink_faint(self) -> u32 {
        self.chrome().ink_faint
    }

    #[must_use]
    pub(crate) fn themed(self, tone: u32) -> u32 {
        let c = self.chrome();
        match tone {
            BG => c.bg,
            SURFACE => c.surface,
            SURFACE_HI => c.raised,
            BG_SELECTED => c.selected,
            BORDER => c.border,
            BORDER_STRONG => c.border_strong,
            TEXT => c.ink,
            TEXT_STRONG => c.ink_strong,
            TEXT_MUTED => c.ink_muted,
            TEXT_FAINT => c.ink_faint,
            _ => self.coded(tone),
        }
    }

    fn coded(self, tone: u32) -> u32 {
        let c = self.code();
        match tone {
            SYN_KEYWORD => c.keyword,
            SYN_STRING => c.string,
            SYN_NUMBER => c.number,
            SYN_TYPE => c.ty,
            SYN_FUNCTION => c.function,
            SYN_PROPERTY => c.property,
            SYN_COMMENT => c.comment,
            SYN_PUNCT => c.punct,
            _ => tone,
        }
    }

    pub(crate) fn accent_text(self) -> u32 {
        self.chrome().accent_text
    }

    pub(crate) fn selected(self) -> u32 {
        self.chrome().selected
    }

    pub(crate) fn text<'a>(
        self,
        content: impl iced::widget::text::IntoFragment<'a>,
    ) -> iced::widget::Text<'a> {
        iced::widget::text(content).size(self.ui)
    }

    pub(crate) fn iced_theme(self) -> iced::Theme {
        iced::Theme::custom(
            "Monochrome",
            Palette {
                background: color(self.bg()),
                text: color(self.ink()),
                primary: color(ACCENT),
                success: color(ADDED),
                warning: color(MODIFIED),
                danger: color(REMOVED),
            },
        )
    }
}

pub(crate) fn ui_font() -> iced::Font {
    iced::Font::with_name(UI_FONT)
}

pub(crate) fn mono_font() -> iced::Font {
    iced::Font::with_name(MONO_FONT)
}

pub(crate) fn color(hex: u32) -> Color {
    let [_, r, g, b] = hex.to_be_bytes();
    Color::from_rgb8(r, g, b)
}

pub(crate) fn alpha(hex: u32, a: f32) -> Color {
    Color { a, ..color(hex) }
}

pub(crate) fn mix(base: u32, top: u32, a: f32) -> Color {
    let (b, t) = (color(base), color(top));
    Color {
        r: b.r + (t.r - b.r) * a,
        g: b.g + (t.g - b.g) * a,
        b: b.b + (t.b - b.b) * a,
        a: 1.0,
    }
}

pub(crate) fn selection() -> Color {
    alpha(ACCENT, SELECTION_TINT)
}

pub(crate) fn hover_tint() -> Color {
    alpha(TEXT, 0.05)
}

pub(crate) fn scroller(hot: bool) -> Color {
    alpha(TEXT, if hot { 0.32 } else { 0.14 })
}

pub(crate) fn bracket_pair() -> Color {
    alpha(ACCENT, 0.28)
}

pub(crate) fn find_match() -> Color {
    alpha(ACCENT, 0.12)
}

pub(crate) fn hit_span() -> Color {
    alpha(ACCENT, 0.35)
}

pub(crate) fn chip_on() -> Color {
    alpha(ACCENT, 0.28)
}

pub(crate) const PROJECT_COLOURS: [&str; 10] = [
    "lane0",
    "lane1",
    "lane2",
    "lane3",
    "lane4",
    "lane5",
    "lane6",
    "lane7",
    "tag",
    "untracked",
];

pub(crate) fn project_colour(name: &str) -> Option<u32> {
    match name {
        "tag" => Some(TAG),
        "untracked" => Some(UNTRACKED),
        _ => {
            let lane: usize = name.strip_prefix("lane")?.parse().ok()?;
            LANES
                .get(lane)
                .copied()
                .filter(|_| name == format!("lane{lane}"))
        }
    }
}

pub(crate) fn pixel(rgba: u32, alpha: f32) -> Color {
    let [r, g, b, a] = rgba.to_be_bytes();
    Color::from_rgba8(r, g, b, f32::from(a) / 255.0 * alpha)
}

pub(crate) fn marker(letter: &str) -> u32 {
    match letter {
        "A" => ADDED,
        "D" | "!" | "C" => REMOVED,
        "M" | "R" | "T" => MODIFIED,
        "?" | "U" => UNTRACKED,
        _ => TEXT_FAINT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_literals(source: &str) -> Vec<u32> {
        let bytes = source.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'0' && bytes[i + 1] == b'x' {
                let digits: String = source[i + 2..]
                    .chars()
                    .take_while(|c| c.is_ascii_hexdigit() || *c == '_')
                    .filter(|c| *c != '_')
                    .collect();
                if digits.len() == 6 || digits.len() == 8 {
                    out.push(u32::from_str_radix(&digits, 16).unwrap());
                }
                i += 2;
            } else {
                i += 1;
            }
        }
        out
    }

    fn is_grey(hex: u32) -> bool {
        let (r, g, b) = ((hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff);
        r == g && g == b
    }

    fn tokens_source() -> &'static str {
        let all = include_str!("theme.rs");
        &all[..all.find("#[cfg(test)]\nmod tests").unwrap()]
    }

    const ALL_CHROMES: [Chrome; 4] = [STONE, BLACK, GRAPHITE, SOFT_BLACK];
    const ALL_CODES: [Code; 2] = [VIVID, MUTED];

    fn chrome_tones(c: &Chrome) -> [u32; 11] {
        [
            c.bg,
            c.surface,
            c.raised,
            c.border,
            c.border_strong,
            c.selected,
            c.accent_text,
            c.ink,
            c.ink_strong,
            c.ink_muted,
            c.ink_faint,
        ]
    }

    fn code_tones(c: &Code) -> [u32; 10] {
        [
            c.keyword,
            c.string,
            c.number,
            c.ty,
            c.function,
            c.property,
            c.comment,
            c.punct,
            c.tag,
            c.attribute,
        ]
    }

    fn semantic() -> Vec<u32> {
        vec![
            ACCENT, ADDED, REMOVED, MODIFIED, UNTRACKED, TAG, WAITING, QUESTION, COMMIT,
        ]
    }

    #[test]
    fn every_colour_is_grey_a_chrome_tone_or_in_a_named_set() {
        let literals = hex_literals(tokens_source());
        assert!(literals.len() >= 30, "parser found {literals:?}");
        let mut coloured: Vec<u32> = literals.into_iter().filter(|c| !is_grey(*c)).collect();
        let syntax: Vec<u32> = SYNTAX.into_iter().filter(|c| !is_grey(*c)).collect();
        let mut allowed = semantic();
        allowed.extend(LANES);
        allowed.extend(EPICS);
        allowed.extend(&syntax);
        allowed.extend(CHROME.into_iter().filter(|c| !is_grey(*c)));
        for c in &ALL_CHROMES {
            allowed.extend(chrome_tones(c).into_iter().filter(|t| !is_grey(*t)));
        }
        for c in &ALL_CODES {
            allowed.extend(code_tones(c).into_iter().filter(|t| !is_grey(*t)));
        }
        coloured.sort_unstable();
        coloured.dedup();
        allowed.sort_unstable();
        allowed.dedup();
        assert_eq!(coloured, allowed, "exactly the named sets");
        let state: std::collections::HashSet<u32> = semantic().into_iter().chain(LANES).collect();
        assert_eq!(state.len(), 9 + LANES.len(), "every state hue is distinct");
        for e in EPICS {
            assert!(!state.contains(&e), "{e:06x} is a state colour");
        }
        for s in ALL_CODES.iter().flat_map(code_tones) {
            assert!(!state.contains(&s), "{s:06x} is a state colour");
        }
        assert!(SYNTAX.iter().filter(|c| is_grey(**c)).eq([&SYN_COMMENT]));
        assert_eq!(ERROR, REMOVED);
        assert_eq!(INFO, 0x0061_afef, "doc 12 INFO");
    }

    fn luminance(hex: u32) -> f64 {
        let channel = |shift: u32| {
            let v = f64::from((hex >> shift) & 0xff) / 255.0;
            if v <= 0.039_28 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn state_and_syntax_text_read_on_every_background() {
        let need = |fg: u32| if fg == REMOVED { 3.0 } else { 4.5 };
        for c in &ALL_CHROMES {
            let mut text = vec![ADDED, REMOVED, MODIFIED, UNTRACKED, TAG, ACCENT, c.ink];
            text.extend(LANES);
            text.extend(EPICS);
            for fg in &text {
                for bg in [c.raised, c.bg, c.surface] {
                    let r = contrast(*fg, bg);
                    assert!(r >= need(*fg), "{fg:06x} on {bg:06x}: {r:.2}");
                }
            }
            for fg in ALL_CODES.iter().flat_map(code_tones) {
                for bg in [c.bg, c.surface] {
                    let r = contrast(fg, bg);
                    assert!(r >= 4.5, "code {fg:06x} on {bg:06x}: {r:.2}");
                }
            }
        }
    }

    #[test]
    fn text_reads_at_seven_and_muted_at_four_and_a_half_in_every_theme() {
        for c in &ALL_CHROMES {
            let text = contrast(c.ink, c.bg);
            assert!(text >= 7.0, "ink on {:06x}: {text:.2}", c.bg);
            let muted = contrast(c.ink_muted, c.bg);
            assert!(muted >= 4.5, "muted ink on {:06x}: {muted:.2}", c.bg);
            assert!(contrast(REMOVED, c.bg) >= 3.0);
        }
    }

    #[test]
    fn the_new_themes_soften_the_glare_of_black() {
        for c in [GRAPHITE, SOFT_BLACK] {
            let strong = contrast(c.ink_strong, c.bg);
            assert!(strong <= 13.5, "strong ink on {:06x}: {strong:.2}", c.bg);
        }
        assert!(contrast(BLACK.ink_strong, BLACK.bg) > 15.0);
    }

    #[test]
    fn lane_hues_stay_clear_of_added_modified_and_removed() {
        let hue = |hex: u32| {
            let [r, g, b] = [16, 8, 0].map(|s| f64::from((hex >> s) & 0xff) / 255.0);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let d = max - min;
            let h = if d == 0.0 {
                0.0
            } else if (max - r).abs() < f64::EPSILON {
                60.0 * (((g - b) / d).rem_euclid(6.0))
            } else if (max - g).abs() < f64::EPSILON {
                60.0 * ((b - r) / d + 2.0)
            } else {
                60.0 * ((r - g) / d + 4.0)
            };
            h.rem_euclid(360.0)
        };
        let gap = |a: f64, b: f64| {
            let d = (a - b).abs();
            d.min(360.0 - d)
        };
        for lane in LANES.into_iter().chain(EPICS) {
            for meaning in [ADDED, MODIFIED, REMOVED] {
                let g = gap(hue(lane), hue(meaning));
                assert!(g >= 15.0, "{lane:06x} is {g:.0}° from {meaning:06x}");
            }
        }
    }

    #[test]
    fn the_chosen_theme_and_code_colours_reach_every_token() {
        use mono_core::settings::CodeColours;
        let pick = |theme, code| Look {
            theme,
            code,
            ..Look::DEFAULT
        };
        let cases = [
            (Theme::Graphite, GRAPHITE),
            (Theme::SoftBlack, SOFT_BLACK),
            (Theme::Stone, STONE),
            (Theme::Black, BLACK),
        ];
        for (theme, want) in cases {
            let l = pick(theme, CodeColours::Muted);
            assert_eq!(*l.chrome(), want, "{theme:?}");
            assert_eq!(
                (l.bg(), l.ink(), l.ink_muted(), l.selected()),
                (want.bg, want.ink, want.ink_muted, want.selected)
            );
            assert_eq!(l.themed(TEXT_MUTED), want.ink_muted, "{theme:?}");
            assert_eq!(l.themed(BG_SELECTED), want.selected, "{theme:?}");
            assert_eq!(l.themed(SYN_KEYWORD), MUTED.keyword, "{theme:?}");
            assert_eq!(l.themed(ADDED), ADDED, "states stay in every theme");
            let color = l.iced_theme().palette().background;
            assert_eq!(color, super::color(want.bg));
        }
        let vivid = pick(Theme::Graphite, CodeColours::Vivid);
        assert_eq!(*vivid.code(), VIVID);
        assert_eq!(vivid.themed(SYN_COMMENT), SYN_COMMENT);
        assert_ne!(GRAPHITE.ink, STONE.ink, "graphite drops the warm text");
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "the sizes compared are exact")]
    fn the_look_follows_the_general_settings() {
        let g = GeneralSettings {
            glass_opacity: 70,
            editor: String::new(),
            theme: Theme::Black,
            code_colours: mono_core::settings::CodeColours::Vivid,
            glass: false,
            ui_font_size: 16,
            mono_font_size: 14,
            trailing_newline: mono_core::settings::TrailingNewline::Keep,
            inline_blame: true,
            diff_layout: mono_core::settings::DiffLayout::Mirror,
            diff_wrap: true,
            soft_wrap: mono_core::settings::SoftWrap::None,
            file_icons: FileIcons::SetiGrey,
            minimap: false,
            motion: false,
            terminal_copy: false,
        };
        let l = Look::of(&g);
        assert_eq!((l.files, l.minimap), (FileIcons::SetiGrey, false));
        assert!(!l.motion, "motion off follows the setting");
        assert!(!l.term_copy && Look::DEFAULT.term_copy);
        const { assert!(Look::DEFAULT.minimap, "on by default") };
        const { assert!(Look::DEFAULT.motion, "motion on by default") };
        assert_eq!((Look::DEFAULT.meta(), Look::DEFAULT.ctrl()), (12.0, 28.0));
        assert_eq!((l.meta(), l.ctrl()), (15.0, 32.0));
        assert_eq!((Look::DEFAULT.title(), l.title()), (15.0, 18.0));
        assert_eq!((Look::DEFAULT.lane(), l.lane()), (8.0, 9.0));
        assert_eq!((Look::DEFAULT.side(), l.side()), (240.0, 274.0));
        assert_eq!(
            (l.theme == Theme::Black, l.ui, l.mono, l.row_h()),
            (true, 16.0, 14.0, 27.0)
        );
        assert_eq!((l.bg(), l.surface()), (BG_BLACK, SURFACE_BLACK));
        assert_eq!(
            (l.raised(), Look::DEFAULT.raised()),
            (SURFACE_HI_BLACK, SURFACE_HI)
        );
        const { assert!(SURFACE_HI > SURFACE && SURFACE_HI_BLACK > SURFACE_BLACK) };
        assert_eq!(l.iced_theme().palette().background, color(BG_BLACK));
        let grey = Look::default();
        assert_eq!(
            (grey.row_h(), grey.bg(), grey.surface()),
            (24.0, BG, SURFACE)
        );
        assert_eq!(grey.iced_theme().palette().danger, color(REMOVED));
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "whole pixel sizes")]
    fn size_tokens_are_the_doc_sizes_at_the_defaults_and_scale_with_the_fonts() {
        let size = |l: Look| {
            [
                l.header(),
                l.tab(),
                l.row_h(),
                l.row2(),
                l.ctrl(),
                l.chip(),
                l.pill(),
                l.status(),
                l.radius_row(),
                l.radius_popover(),
                l.radius_card(),
                l.icon(),
                l.icon_sm(),
            ]
        };
        let doc = [
            36.0, 34.0, 24.0, 44.0, 28.0, 24.0, 26.0, 24.0, 4.0, 8.0, 8.0, 16.0, 14.0,
        ];
        assert_eq!(size(Look::DEFAULT), doc);
        let big_mono = Look {
            mono: 28.0,
            ..Look::DEFAULT
        };
        let boxes = [
            72.0, 68.0, 48.0, 88.0, 56.0, 48.0, 52.0, 48.0, 8.0, 16.0, 16.0, 16.0, 14.0,
        ];
        assert_eq!(size(big_mono), boxes);
        let big_ui = Look {
            ui: 26.0,
            ..Look::DEFAULT
        };
        let both = [
            67.0, 63.0, 45.0, 82.0, 52.0, 45.0, 48.0, 45.0, 7.0, 15.0, 15.0, 32.0, 28.0,
        ];
        assert_eq!(size(big_ui), both);
        for (ui, mono, row, ctrl) in [(13.0, 12.0, 22.0, 26.0), (15.0, 13.0, 26.0, 30.0)] {
            let l = Look {
                ui,
                mono,
                ..Look::DEFAULT
            };
            assert_eq!((l.row_h(), l.ctrl()), (row, ctrl), "{ui}/{mono}");
        }
        assert_eq!(
            (
                Look::DEFAULT.selected(),
                Look {
                    theme: mono_core::settings::Theme::Black,
                    ..Look::DEFAULT
                }
                .selected()
            ),
            (BG_SELECTED, BG_SELECTED_BLACK)
        );
    }

    #[test]
    fn a_tint_mixes_in_display_space_and_stays_opaque() {
        let c = mix(0x00_0000, 0xff_ffff, 0.1);
        assert!((c.r - 0.1).abs() < 1e-6 && (c.a - 1.0).abs() < f32::EPSILON);
        assert_eq!(mix(BG, ACCENT, 0.0), color(BG));
        assert_eq!(mix(BG, ACCENT, 1.0), color(ACCENT));
    }

    #[test]
    fn each_theme_draws_its_own_borders() {
        let black = Look {
            theme: mono_core::settings::Theme::Black,
            ..Look::DEFAULT
        };
        let one = Look::DEFAULT;
        assert_eq!((one.border(), one.border_strong()), (BORDER, BORDER_STRONG));
        assert_eq!(
            (black.border(), black.border_strong()),
            (0x21_1f1c, 0x34_312d)
        );
    }

    #[test]
    fn a_raised_surface_casts_one_low_shadow_two_down_four_blurred() {
        let s = raised_shadow();
        assert_eq!(s.offset, iced::Vector::new(0.0, 2.0));
        assert!((s.blur_radius - 4.0).abs() < f32::EPSILON);
        assert!(s.color.a > 0.0 && s.color.a < 0.5, "a low alpha");
        assert_eq!((s.color.r, s.color.g, s.color.b), (0.0, 0.0, 0.0));
        let black = Look {
            theme: mono_core::settings::Theme::Black,
            ..Look::DEFAULT
        };
        for l in [Look::DEFAULT, black] {
            assert_eq!(
                (l.radius_row(), l.radius_popover(), l.radius_card()),
                (l.radius() / 2.0, l.radius(), l.radius())
            );
        }
    }

    #[test]
    fn a_main_theme_chrome_tone_turns_into_the_black_themes_own() {
        let black = Look {
            theme: mono_core::settings::Theme::Black,
            ..Look::DEFAULT
        };
        let pairs = [
            (BG, BG_BLACK),
            (SURFACE, SURFACE_BLACK),
            (SURFACE_HI, SURFACE_HI_BLACK),
            (BG_SELECTED, BG_SELECTED_BLACK),
            (BORDER, BORDER_BLACK),
            (BORDER_STRONG, BORDER_STRONG_BLACK),
        ];
        for (main, own) in pairs {
            assert_eq!(black.themed(main), own, "{main:06x}");
            assert_eq!(Look::DEFAULT.themed(main), main, "the main theme keeps it");
        }
        for tone in [TEXT, ACCENT, ADDED, REMOVED, WAITING, SYN_KEYWORD] {
            assert_eq!(black.themed(tone), tone, "{tone:06x} is not chrome");
        }
        const { assert!(CURSOR_ALPHA > 0.0 && CURSOR_ALPHA < 1.0) };
    }

    #[test]
    fn the_commit_tone_and_the_warm_lanes_read_on_every_background_with_no_blue() {
        for bg in [
            BG,
            SURFACE,
            SURFACE_HI,
            BG_BLACK,
            SURFACE_BLACK,
            SURFACE_HI_BLACK,
        ] {
            let r = contrast(COMMIT, bg);
            assert!(r >= 4.5, "COMMIT on {bg:06x}: {r:.2}");
        }
        for text in [ACCENT_TEXT, ACCENT_TEXT_BLACK] {
            let r = contrast(text, COMMIT);
            assert!(r >= 4.5, "{text:06x} on COMMIT: {r:.2}");
        }
        let [r, g, b] = [16, 8, 0].map(|s| (COMMIT >> s) & 0xff);
        assert!(r > g && g > b, "COMMIT is warm: {COMMIT:06x}");
        for lane in LANES {
            let [r, g, b] = [16, 8, 0].map(|s| f64::from((lane >> s) & 0xff) / 255.0);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let blue = (max - b).abs() < f64::EPSILON && max > min && g - r > 0.0;
            assert!(!blue, "{lane:06x} leans blue");
        }
    }

    #[test]
    fn the_avatar_and_dim_opacities_are_named_and_between_clear_and_solid() {
        const {
            assert!(PLATE_FILL_ALPHA < PLATE_RING_ALPHA && PLATE_RING_ALPHA < 1.0);
            assert!(ENDED_ALPHA > DIM_ALPHA && DIM_ALPHA > PLATE_FILL_ALPHA);
        };
    }

    #[test]
    fn one_diff_tint_and_one_disabled_opacity_are_the_doc_values() {
        assert!((DIFF_TINT - 0.14).abs() < f32::EPSILON);
        assert!((DIFF_WORD_TINT - 0.32).abs() < f32::EPSILON);
        assert!((DISABLED - 0.4).abs() < f32::EPSILON);
    }

    #[test]
    fn status_tokens_are_the_flow_colours_and_distinct() {
        assert_eq!(
            (WORKING, DONE, FAILED, TEXT_MUTED),
            (ACCENT, ADDED, REMOVED, TEXT_MUTED)
        );
        let all = [WAITING, QUESTION, WORKING, DONE, FAILED, TEXT_MUTED];
        let set: std::collections::HashSet<u32> = all.into_iter().collect();
        assert_eq!(set.len(), all.len(), "five statuses, five tones");
        assert!(!is_grey(WAITING), "waiting is a colour, not grey");
        for bg in [BG, BG_BLACK] {
            let r = contrast(QUESTION, bg);
            assert!(r >= 4.5, "QUESTION on {bg:06x}: {r:.2}");
        }
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "the alpha compared is exact")]
    fn tints_and_markers_come_from_the_tokens() {
        assert_eq!(
            alpha(ADDED, 0.5),
            Color {
                a: 0.5,
                ..color(ADDED)
            }
        );
        assert_eq!(selection(), alpha(ACCENT, SELECTION_TINT));
        assert_eq!(
            Color {
                a: 1.0,
                ..bracket_pair()
            },
            color(ACCENT)
        );
        assert!(bracket_pair().a < 0.5);
        assert_eq!(
            Color {
                a: 1.0,
                ..hover_tint()
            },
            color(TEXT)
        );
        assert!(hover_tint().a < 0.1);
        assert_eq!(
            Color {
                a: 1.0,
                ..find_match()
            },
            color(ACCENT)
        );
        assert!(
            find_match().a < selection().a,
            "a match is fainter than the selection"
        );
        for (letter, want) in [
            ("A", ADDED),
            ("D", REMOVED),
            ("!", REMOVED),
            ("M", MODIFIED),
            ("R", MODIFIED),
            ("T", MODIFIED),
            ("?", UNTRACKED),
            ("U", UNTRACKED),
            ("C", REMOVED),
            (" ", TEXT_FAINT),
        ] {
            assert_eq!(marker(letter), want, "{letter}");
        }
    }

    #[test]
    fn project_colours_are_palette_entries_and_nothing_else() {
        let palette: Vec<u32> = LANES.iter().copied().chain([TAG, UNTRACKED]).collect();
        let named: Vec<u32> = PROJECT_COLOURS
            .iter()
            .map(|n| {
                let Some(c) = project_colour(n) else {
                    panic!("{n}");
                };
                c
            })
            .collect();
        assert_eq!(named, palette);
        for meaning in [ADDED, MODIFIED, REMOVED, ACCENT] {
            assert!(!named.contains(&meaning), "{meaning:06x} carries a meaning");
        }
        for bad in [
            "", "lane", "lane8", "lane01", "lane-1", "red", "Tag", "ACCENT",
        ] {
            assert_eq!(project_colour(bad), None, "{bad:?}");
        }
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "the alphas compared are exact")]
    fn a_picture_pixel_keeps_its_colour_and_scales_its_alpha() {
        let c = pixel(0x1020_3080, 0.5);
        assert_eq!(
            (c.r, c.g, c.b),
            (color(0x10_2030).r, color(0x10_2030).g, color(0x10_2030).b)
        );
        assert!((c.a - 128.0 / 255.0 * 0.5).abs() < 1e-6);
        assert_eq!(pixel(0xffff_ffff, 1.0).a, 1.0);
        assert_eq!(pixel(0xffff_ff00, 1.0).a, 0.0);
    }

    #[test]
    fn fonts_are_named_and_text_takes_the_ui_size() {
        assert_eq!(ui_font(), iced::Font::with_name("IBM Plex Sans"));
        assert_eq!(mono_font(), iced::Font::with_name("JetBrains Mono"));
        let db = {
            let mut db = iced::advanced::graphics::text::cosmic_text::fontdb::Database::new();
            for f in FONTS {
                db.load_font_data(f.to_vec());
            }
            db
        };
        let families: std::collections::BTreeSet<String> = db
            .faces()
            .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
            .collect();
        assert!(
            families.contains(UI_FONT) && families.contains(MONO_FONT),
            "{families:?}"
        );
        assert!(
            db.faces()
                .any(|f| f.families.iter().any(|(n, _)| n == MONO_FONT)
                    && f.style
                        == iced::advanced::graphics::text::cosmic_text::fontdb::Style::Italic),
            "thinking has a real italic mono face (B1)"
        );
        let big = Look {
            ui: 20.0,
            ..Look::default()
        };
        let height = |l: Look| {
            let el: iced::Element<'_, ()> = l.text("Ag").into();
            let mut ui = crate::testing::simulator(el);
            ui.find("Ag").unwrap().bounds().height
        };
        assert!(height(big) > height(Look::default()));
    }
}
