use iced::Element;
use iced::widget::text::Wrapping;
use iced::widget::{column, container};

use super::Msg;
use crate::kit::{row, section};
use crate::theme::{self, Look, color};
use crate::widgets::virtual_list::{VirtualList, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MonoState {
    Idle,
    Working,
}

impl MonoState {
    pub(crate) fn word(self, l: Look) -> (&'static str, u32) {
        match self {
            MonoState::Idle => ("Idle", l.ink_faint()),
            MonoState::Working => ("Working", theme::ACCENT),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MonoRow {
    pub(crate) id: mono_core::domain::MonoId,
    pub(crate) glyph: String,
    pub(crate) name: String,
    pub(crate) state: MonoState,
}

pub(crate) fn row_view(l: Look, m: &MonoRow) -> Element<'_, Msg> {
    let (word, tone) = m.state.word(l);
    let t = row::tones(l, false, true);
    row::nav_row(
        l,
        l.text(m.glyph.as_str()).color(t.icon).into(),
        l.text(m.name.as_str())
            .color(t.label)
            .wrapping(Wrapping::None)
            .into(),
        Some(l.text(word).size(l.meta()).color(color(tone)).into()),
        false,
        Some(Msg::OpenMono(m.id)),
    )
}

pub(crate) const MAX_ROWS: usize = 4;

pub(crate) fn section<'a>(l: Look, rows: &'a [MonoRow], list: &VirtualList) -> Element<'a, Msg> {
    let header = section::section_label(l, "Monos", Some(section::plus(l, Some(Msg::OpenMonos))));
    let mut col = column![header];
    if rows.is_empty() {
        col = col.push(
            container(
                l.text("No monos yet")
                    .size(l.meta())
                    .color(color(l.ink_faint())),
            )
            .padding([0.0, row::PAD])
            .height(l.row_h())
            .center_y(l.row_h()),
        );
    } else {
        let body = list.view(rows.len(), |ix| row_view(l, &rows[ix]), Msg::MonosScrolled);
        col = col.push(container(body).height(px(rows.len().min(MAX_ROWS), list.row_height())));
    }
    col.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::simulator;

    fn fake() -> Vec<MonoRow> {
        vec![
            MonoRow {
                id: mono_core::domain::MonoId::new(),
                glyph: "◆".into(),
                name: "Laya".into(),
                state: MonoState::Working,
            },
            MonoRow {
                id: mono_core::domain::MonoId::new(),
                glyph: "●".into(),
                name: "Ops".into(),
                state: MonoState::Idle,
            },
        ]
    }

    #[test]
    fn the_empty_section_says_so_and_plus_opens_the_page() {
        let mut ui = simulator(section(
            Look::DEFAULT,
            &[],
            &VirtualList::token("m", Look::ctrl),
        ));
        assert!(ui.find("Monos").is_ok());
        assert!(ui.find("No monos yet").is_ok());
        ui.click(crate::testing::ph(crate::icons::ui::Ui::Plus).as_str())
            .unwrap();
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(matches!(msgs.as_slice(), [Msg::OpenMonos]), "{msgs:?}");
    }

    #[test]
    fn many_monos_scroll_in_the_shared_list() {
        let rows: Vec<MonoRow> = (0..12)
            .map(|i| MonoRow {
                id: mono_core::domain::MonoId::new(),
                glyph: "●".into(),
                name: format!("m{i}"),
                state: MonoState::Idle,
            })
            .collect();
        let list = VirtualList::token("m", Look::ctrl);
        let mut ui = simulator(section(Look::DEFAULT, &rows, &list));
        assert!(ui.find("m0").is_ok());
        let seen = crate::testing::scroll(
            section(Look::DEFAULT, &rows, &list),
            iced::Size::new(180.0, 400.0),
            iced::Point::new(90.0, 60.0),
        );
        assert!(
            seen.iter().any(|m| matches!(m, Msg::MonosScrolled(_))),
            "{}",
            seen.len()
        );
    }

    #[test]
    fn rows_show_glyph_name_and_state() {
        let rows = fake();
        let mut ui = simulator(section(
            Look::DEFAULT,
            &rows,
            &VirtualList::token("m", Look::ctrl),
        ));
        for label in ["◆", "Laya", "Working", "●", "Ops", "Idle"] {
            assert!(ui.find(label).is_ok(), "{label}");
        }
        assert!(ui.find("No monos yet").is_err());
        assert!(ui.snapshot(&theme::Look::DEFAULT.iced_theme()).is_ok());
        ui.click("Laya").unwrap();
        let msgs: Vec<_> = ui.into_messages().collect();
        let laya = rows[0].id;
        assert!(
            matches!(msgs.as_slice(), [Msg::OpenMono(id)] if *id == laya),
            "{msgs:?}"
        );
        assert_eq!(
            MonoState::Idle.word(Look::DEFAULT),
            ("Idle", Look::DEFAULT.ink_faint())
        );
        assert_eq!(MonoState::Working.word(Look::DEFAULT).0, "Working");
    }
}
