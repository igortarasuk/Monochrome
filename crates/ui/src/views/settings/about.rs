use iced::Element;
use iced::widget::text::Wrapping;
use iced::widget::{column, row};

use super::Msg;
use crate::kit;
use crate::theme::{self, Look, color};

pub(crate) const TITLE: &str = "About";
pub(crate) const COPY: &str = "Copy";
const WORDS: [&str; 5] = ["about", "version", "commit", "built", "build"];
const KEY_EM: f32 = 7.0;

pub(crate) fn matches(query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || WORDS.iter().any(|w| w.contains(&q))
}

pub(crate) fn lines() -> [(&'static str, String); 4] {
    [
        ("Version", env!("CARGO_PKG_VERSION").to_owned()),
        ("Commit", env!("MONO_COMMIT").to_owned()),
        ("Built", env!("MONO_BUILT").to_owned()),
        (
            "Platform",
            format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        ),
    ]
}

pub(crate) fn text() -> String {
    let mut out = String::from("Monochrome");
    for (k, v) in lines() {
        out.push('\n');
        out.push_str(k);
        out.push_str(": ");
        out.push_str(&v);
    }
    out
}

pub(crate) fn view<'a>(l: Look) -> Element<'a, Msg> {
    let mut col = column![
        l.text("Monochrome")
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::None)
    ]
    .spacing(theme::MAX_PAD / 2.0);
    for (k, v) in lines() {
        col = col.push(
            row![
                l.text(k)
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None)
                    .width(super::rows::em_w(l, KEY_EM)),
                l.text(v).font(theme::mono_font()).wrapping(Wrapping::None),
            ]
            .spacing(theme::MAX_PAD),
        );
    }
    col.push(kit::button::secondary(l, COPY, Some(Msg::CopyAbout)))
        .into()
}
