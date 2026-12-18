use iced::widget::text::LineHeight;

use crate::theme::{Look, color};

pub(crate) const FONT: &[u8] = include_bytes!("../../assets/phosphor/phosphor.ttf");

const FAMILY: &str = "Phosphor";

macro_rules! glyphs {
    ($($(#[$attr:meta])* $name:ident => $code:literal,
    )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum Ui {
            $($(#[$attr])* $name,)*
        }

        impl Ui {
            #[cfg(test)]
            const ALL: &[Ui] = &[$(Ui::$name,)*];

            pub(crate) fn glyph(self) -> char {
                let code: u32 = match self {
                    $($(#[$attr])* Ui::$name => $code,)*
                };
                char::from_u32(code).unwrap_or('?')
            }
        }
    };
}

glyphs! {
    Plus => 0xE3D4,
    Minus => 0xE32A,
    Square => 0xE45E,
    MagnifyingGlass => 0xE30C,
    X => 0xE4F6,
    Columns => 0xE546,
    ArrowsOutSimple => 0xE0A6,
    ArrowsInSimple => 0xE09E,
    CaretRight => 0xE13A,
    CaretLeft => 0xE138,
    CaretDown => 0xE136,
    SidebarSimple => 0xEC24,
    CalendarBlank => 0xE10A,
    CalendarDot => 0xE7B2,
    CalendarPlus => 0xE714,
    Copy => 0xE1CA,
    Warning => 0xE4E0,
    Clock => 0xE19A,
    Trash => 0xE4A6,
    ArrowsClockwise => 0xE094,
    ArrowSquareOut => 0xE5DE,
    Sparkle => 0xE6A2,
    SquaresFour => 0xE464,
    HardDrives => 0xE2A0,
    Vault => 0xE76E,
    Lightbulb => 0xE2DC,
    ShieldCheck => 0xE40C,
    Robot => 0xE762,
    UserCircle => 0xE4C4,
    Laptop => 0xE586,
    Users => 0xE4D6,
    LockSimple => 0xE308,
    Key => 0xE2D6,
    GitBranch => 0xE278,
    Bell => 0xE0CE,
    Gear => 0xE270,
    Notepad => 0xE63E,
    Diamond => 0xE1EC,
    DotsThree => 0xE1FE,
    Star => 0xE46A,
    BellSlash => 0xE0D4,
    Check => 0xE182,
    XCircle => 0xE4F8,
    CheckCircle => 0xE184,
    Stop => 0xE46C,
    Microphone => 0xE326,
    StopCircle => 0xE46E,
    PaperPlaneRight => 0xE396,
    Rows => 0xE5A2,
    CaretUpDown => 0xE140,
    CaretUp => 0xE13C,
    List => 0xE2F0,
    TextColumns => 0xEC96,
    ArrowUDownLeft => 0xE07E,
    ArrowLineUp => 0xE066,
    ArrowLineDown => 0xE05C,
    PlusCircle => 0xE3D6,
    MinusCircle => 0xE32C,
    TextAa => 0xE6EE,
    TextUnderline => 0xE5C4,
    Asterisk => 0xE0AA,
    Folder => 0xE24A,
    TreeStructure => 0xE67C,
    DownloadSimple => 0xE20C,
    Info => 0xE2CE,
    GitDiff => 0xE27C,
    GitCommit => 0xE27A,
    ChatCircle => 0xE168,
    PencilSimple => 0xE3B4,
    #[cfg(test)]
    Kanban => 0xEB54,
    Terminal => 0xE47E,
    Funnel => 0xE266,
    ArrowCounterClockwise => 0xE038,
    ListBullets => 0xE2F2,
    Cpu => 0xE610,
    Gauge => 0xE628,
    Shield => 0xE40A,
    ShieldSlash => 0xE410,
    HandPalm => 0xE57E,
    Prohibit => 0xE3DE,
    MapTrifold => 0xE31A,
    FastForward => 0xE6A6,
    PencilSimpleLine => 0xEBC6,
    Eye => 0xE220,
    EyeSlash => 0xE224,
    Mouse => 0xE33A,
}

pub(crate) fn font() -> iced::Font {
    iced::Font::with_name(FAMILY)
}

pub(crate) fn size(l: Look) -> f32 {
    l.icon()
}

pub(crate) fn small(l: Look) -> f32 {
    l.icon_sm()
}

pub(crate) fn bare<'a>(icon: Ui, size: f32) -> iced::widget::Text<'a> {
    iced::widget::text(icon.glyph().to_string())
        .font(font())
        .size(size)
        .line_height(LineHeight::Absolute(size.into()))
}

pub(crate) fn view<'a>(l: Look, icon: Ui, size: f32) -> iced::widget::Text<'a> {
    bare(icon, size).color(color(l.ink_muted()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_is_in_the_font() {
        use iced::advanced::graphics::text::cosmic_text::{Font, fontdb};
        let mut db = fontdb::Database::new();
        db.load_font_data(FONT.to_vec());
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(FAMILY)],
            ..fontdb::Query::default()
        };
        let id = db.query(&query).unwrap();
        let font = Font::new(&db, id, fontdb::Weight::NORMAL).unwrap();
        let charmap = font.as_swash().charmap();
        for icon in Ui::ALL {
            assert_ne!(charmap.map(icon.glyph()), 0, "{icon:?}");
        }
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "whole pixel sizes")]
    fn the_size_follows_the_ui_font_and_the_glyph_draws_square() {
        assert_eq!(size(Look::DEFAULT), 16.0);
        assert_eq!(small(Look::DEFAULT), 14.0);
        assert_eq!(
            size(Look {
                ui: 16.0,
                ..Look::DEFAULT
            }),
            20.0
        );
        crate::testing::load_fonts();
        let el: iced::Element<'_, ()> = view(Look::DEFAULT, Ui::X, 16.0).into();
        let mut ui = crate::testing::simulator(el);
        let b = ui
            .find(Ui::X.glyph().to_string().as_str())
            .unwrap()
            .bounds();
        assert_eq!(b.height, 16.0);
    }
}
