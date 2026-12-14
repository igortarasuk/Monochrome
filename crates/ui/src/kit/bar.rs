use iced::widget::{container, row, space};
use iced::{Border, Element, Length};

use crate::theme::{Look, color};

const PARTS: u16 = 1000;

pub(crate) fn portions(share: f32) -> (u16, u16) {
    let filled = (share.clamp(0.0, 1.0) * f32::from(PARTS)).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let filled = filled as u16;
    (filled, PARTS - filled)
}

pub(crate) fn bar<'a, M: 'a>(
    l: Look,
    id: &'static str,
    share: f32,
    tone: u32,
    width: impl Into<Length>,
    height: f32,
) -> Element<'a, M> {
    let radius = height / 2.0;
    let (filled, rest) = portions(share);
    let mut line = row![].height(Length::Fill);
    if filled > 0 {
        line = line.push(
            container(space())
                .id(id)
                .width(Length::FillPortion(filled))
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(color(tone).into()),
                    border: Border {
                        radius: radius.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
        );
    }
    if rest > 0 {
        line = line.push(space().width(Length::FillPortion(rest)));
    }
    container(line)
        .width(width)
        .height(height)
        .style(move |_| container::Style {
            background: Some(color(l.border_strong()).into()),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::simulator;
    use iced::widget::Id;

    const L: Look = Look::DEFAULT;

    #[test]
    fn the_portions_follow_the_share_and_add_to_the_whole() {
        let table = [
            (0.0, (0, 1000)),
            (0.25, (250, 750)),
            (0.0004, (0, 1000)),
            (0.0006, (1, 999)),
            (1.0, (1000, 0)),
            (1.7, (1000, 0)),
            (-0.3, (0, 1000)),
        ];
        for (share, want) in table {
            assert_eq!(portions(share), want, "{share}");
        }
    }

    fn widths(share: f32, width: f32) -> (f32, Option<f32>) {
        let el = container(bar::<u8>(
            L,
            "fill",
            share,
            Look::DEFAULT.ink_muted(),
            width,
            6.0,
        ))
        .id("track");
        let mut ui = simulator(el);
        let track = ui.find(Id::new("track")).unwrap().bounds().width;
        let fill = ui.find(Id::new("fill")).ok().map(|f| f.bounds().width);
        (track, fill)
    }

    #[test]
    fn the_fill_is_the_share_of_the_track_wide() {
        for (share, want) in [(0.5, 40.0), (0.25, 20.0), (1.0, 80.0)] {
            let (track, fill) = widths(share, 80.0);
            assert!((track - 80.0).abs() < 0.5, "{track}");
            assert!((fill.unwrap() - want).abs() < 0.5, "{share}: {fill:?}");
        }
        assert_eq!(widths(0.0, 80.0).1, None, "an empty bar has no fill");
    }

    #[test]
    fn the_bar_is_as_tall_as_asked() {
        let el = container(bar::<u8>(
            L,
            "fill",
            0.5,
            Look::DEFAULT.ink_muted(),
            40.0,
            6.0,
        ))
        .id("track");
        let mut ui = simulator(el);
        let h = ui.find(Id::new("track")).unwrap().bounds().height;
        assert!((h - 6.0).abs() < 0.5, "{h}");
    }
}
