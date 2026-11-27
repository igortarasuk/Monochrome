use iced::{Color, window};

use crate::theme::{self, Look};

pub(crate) const PLATFORM: bool = cfg!(any(target_os = "macos", target_os = "linux"));
pub(crate) const UNSTABLE: bool = cfg!(target_os = "linux");
pub(crate) const UNSTABLE_TAG: &str = "unstable";
pub(crate) const UNSTABLE_HINT: &str = "Applies at next start. Unstable on Linux: flicker, artifacts, blur ghosting; the compositor may drop transparency.";
pub(crate) const WINDOW: f32 = 0.62;
pub(crate) const PANE: f32 = 0.0;

pub(crate) fn on(setting: bool) -> bool {
    PLATFORM && setting
}

pub(crate) fn window(settings: window::Settings, glass: bool) -> window::Settings {
    window::Settings {
        transparent: on(glass),
        blur: on(glass),
        ..settings
    }
}

pub(crate) fn fill(l: Look, hex: u32, _layer: f32) -> Color {
    if l.glass {
        theme::alpha(hex, l.glass_alpha)
    } else {
        theme::color(hex)
    }
}

pub(crate) fn style(l: Look) -> iced::theme::Style {
    iced::theme::Style {
        background_color: if l.glass {
            Color::TRANSPARENT
        } else {
            theme::color(l.bg())
        },
        text_color: theme::color(theme::TEXT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLASS: Look = Look {
        glass: true,
        ..Look::DEFAULT
    };

    #[test]
    fn the_setting_turns_glass_on_on_macos_and_linux() {
        assert!(!on(false));
        assert_eq!(on(true), PLATFORM);
        assert_eq!(
            PLATFORM,
            cfg!(any(target_os = "macos", target_os = "linux"))
        );
    }

    #[test]
    fn the_window_is_transparent_and_blurred_only_with_glass_on_the_glass_platform() {
        let base = window::Settings {
            decorations: false,
            ..window::Settings::default()
        };
        let w = window(base.clone(), true);
        assert_eq!((w.transparent, w.blur), (PLATFORM, PLATFORM));
        assert!(!w.decorations, "the rest is kept");
        let w = window(base, false);
        assert_eq!(
            (w.transparent, w.blur),
            (false, false),
            "opaque without glass"
        );
        assert!(!w.decorations, "the rest is kept");
    }

    #[test]
    fn the_opacity_setting_gives_the_window_and_every_block_one_alpha() {
        let l = Look {
            glass_alpha: 0.5,
            ..GLASS
        };
        assert_eq!(fill(l, l.bg(), WINDOW), theme::alpha(l.bg(), 0.5));
        assert_eq!(fill(l, l.surface(), PANE), theme::alpha(l.surface(), 0.5));
        assert!(
            fill(l, l.surface(), PANE).a > 0.0,
            "a block is never see-through"
        );
    }

    #[test]
    fn without_glass_every_fill_is_opaque() {
        let l = Look::DEFAULT;
        assert_eq!(fill(l, l.bg(), WINDOW), theme::color(l.bg()));
        assert_eq!(fill(l, l.surface(), PANE), theme::color(l.surface()));
        assert_eq!(style(l).background_color, theme::color(l.bg()));
        assert_eq!(style(l).text_color, theme::color(theme::TEXT));
    }
}
