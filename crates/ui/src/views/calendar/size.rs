use std::collections::HashMap;

use iced::Color;
use mono_core::rules::sprint::SprintIssue;

use super::model::doc::{SprintDoc, short_date};
use super::model::done_off_due;
use super::view::{problem_tone, state_tone};
use crate::icons::ui::Ui;
use crate::kit;
use crate::theme::{self, Look};

pub(crate) const GAP: f32 = kit::section::TOP;
pub(crate) const ROW_GAP: f32 = kit::section::GAP;
pub(crate) const PAD: f32 = kit::card::PAD;
pub(crate) use super::model::doc::DAYS;
pub(crate) const MAX_LABELS: usize = 3;

pub(crate) fn line(l: Look) -> f32 {
    (l.ui * 20.0 / 13.0).round()
}

pub(crate) fn epic_min(l: Look) -> f32 {
    (l.ui * 220.0 / 13.0).round()
}

pub(crate) fn project_max(l: Look) -> f32 {
    (l.ui * 96.0 / 13.0).round()
}

pub(crate) fn panel_width(l: Look, width: f32) -> f32 {
    (l.ui * 520.0 / 13.0).round().min(width * 0.45)
}

pub(crate) fn label_color(hex: Option<&str>) -> Option<Color> {
    let h = hex?.trim().trim_start_matches('#');
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(h, 16).ok().map(theme::color)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tag {
    pub(crate) text: String,
    pub(crate) tone: u32,
    pub(crate) mark: Option<Color>,
    pub(crate) icon: Option<Ui>,
    pub(crate) capped: bool,
}

impl Tag {
    fn plain(text: impl Into<String>, tone: u32) -> Self {
        Self {
            text: text.into(),
            tone,
            mark: None,
            icon: None,
            capped: false,
        }
    }

    fn extra(&self, l: Look) -> f32 {
        let lead = if self.mark.is_some() {
            kit::chip::dot_lead(l)
        } else {
            0.0
        };
        kit::chip::chip_extra(l, self.icon.is_some(), false) + lead
    }

    pub(crate) fn text_room(&self, l: Look, room: f32) -> f32 {
        let cap = if self.capped {
            project_max(l).min(room)
        } else {
            room
        };
        (cap - self.extra(l)).max(0.0)
    }

    pub(crate) fn width(&self, l: Look, room: f32, width: &dyn Fn(&str) -> f32) -> f32 {
        self.extra(l) + width(&self.text).min(self.text_room(l, room))
    }
}

pub(crate) fn tags(doc: &SprintDoc, issue: &SprintIssue) -> Vec<Tag> {
    let mut out = vec![Tag::plain(
        issue.state_name.clone(),
        state_tone(issue.state_type, &issue.state_name),
    )];
    if let Some((due, late)) = done_off_due(doc, issue) {
        let tone = if late {
            theme::REMOVED
        } else {
            theme::TEXT_MUTED
        };
        out.push(Tag::plain(format!("due {}", short_date(due)), tone));
    }
    if let Some(p) = &issue.project {
        out.push(Tag {
            capped: true,
            ..Tag::plain(p.clone(), theme::TEXT_MUTED)
        });
    }
    let labels = doc.labels_of(issue);
    for label in labels.iter().take(MAX_LABELS) {
        out.push(Tag {
            mark: label_color(label.color.as_deref()),
            ..Tag::plain(label.name.clone(), theme::TEXT)
        });
    }
    if labels.len() > MAX_LABELS {
        let more = labels.len() - MAX_LABELS;
        out.push(Tag::plain(format!("+{more}"), theme::TEXT_MUTED));
    }
    out
}

pub(crate) fn problem_tags(doc: &SprintDoc, id: &str) -> Vec<Tag> {
    doc.problems_of(id)
        .iter()
        .map(|p| Tag {
            icon: Some(Ui::Warning),
            ..Tag::plain(p.label.clone(), problem_tone(p))
        })
        .collect()
}

pub(crate) fn chip_lines(widths: &[f32], room: f32) -> usize {
    if widths.is_empty() {
        return 0;
    }
    let mut lines = 1;
    let mut used = 0.0;
    for w in widths {
        let need = if used > 0.0 { used + ROW_GAP + w } else { *w };
        if need > room && used > 0.0 {
            lines += 1;
            used = *w;
        } else {
            used = need;
        }
    }
    lines
}

pub(crate) fn card_height(
    l: Look,
    title_lines: usize,
    tag_lines: usize,
    problem_lines: usize,
) -> f32 {
    let c = l.chip();
    let n = |x: usize| f32::from(u16::try_from(x).unwrap_or(u16::MAX));
    let mut h = PAD + c + ROW_GAP + n(title_lines.max(1)) * line(l);
    for rows in [tag_lines, problem_lines] {
        if rows > 0 {
            h += ROW_GAP + n(rows) * c + (n(rows) - 1.0) * ROW_GAP;
        }
    }
    h + PAD + GAP
}

fn widths(l: Look, tags: &[Tag], room: f32, width: &dyn Fn(&str) -> f32) -> Vec<f32> {
    tags.iter().map(|t| t.width(l, room, width)).collect()
}

fn tag_rows(
    l: Look,
    doc: &SprintDoc,
    issue: &SprintIssue,
    room: f32,
    width: &dyn Fn(&str) -> f32,
) -> (usize, usize) {
    let row = widths(l, &tags(doc, issue), room, width);
    let problems = widths(l, &problem_tags(doc, &issue.id), room, width);
    (chip_lines(&row, room), chip_lines(&problems, room))
}

fn guess(text: &str, size: f32) -> f32 {
    let n = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
    f32::from(n) * size * 0.6
}

fn guess_lines(width: f32, room: f32) -> usize {
    if room <= 1.0 {
        return 1;
    }
    let mut lines = 1;
    let mut left = width;
    while left > room && lines < 64 {
        left -= room;
        lines += 1;
    }
    lines
}

pub(crate) fn part_of(issue: &SprintIssue) -> Option<String> {
    issue
        .parent_identifier
        .as_ref()
        .map(|p| format!("Part of {p}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    None,
    Beside,
    Below,
}

pub(crate) fn part_place(l: Look, issue: &SprintIssue, room: f32) -> Part {
    match part_of(issue) {
        None => Part::None,
        Some(t) if crate::views::repo::chrome::mono_width(&t, l.meta()) + ROW_GAP <= room / 2.0 => {
            Part::Beside
        }
        Some(_) => Part::Below,
    }
}

pub(crate) fn title_room(l: Look, issue: &SprintIssue, room: f32) -> f32 {
    match (part_place(l, issue, room), part_of(issue)) {
        (Part::Beside, Some(t)) => {
            (room - crate::views::repo::chrome::mono_width(&t, l.meta()) - ROW_GAP).max(1.0)
        }
        _ => room,
    }
}

fn part_extra(l: Look, issue: &SprintIssue, room: f32) -> f32 {
    if part_place(l, issue, room) == Part::Below {
        ROW_GAP + line(l)
    } else {
        0.0
    }
}

/// The room a card's body gets in a column of `room`: a card under a parent
/// carries the parent's coloured line inside its left edge.
pub(crate) fn body_room(doc: &SprintDoc, issue: &SprintIssue, room: f32) -> f32 {
    let lined = issue
        .parent_identifier
        .as_ref()
        .is_some_and(|p| doc.parent_tones.contains_key(p));
    if lined {
        (room - kit::line::ACCENT_LINE).max(1.0)
    } else {
        room
    }
}

pub(crate) fn estimate(l: Look, doc: &SprintDoc, issue: &SprintIssue, room: f32) -> f32 {
    let room = body_room(doc, issue, room);
    let title = guess_lines(guess(&issue.title, l.ui), title_room(l, issue, room));
    let (tags, problems) = tag_rows(l, doc, issue, room, &|t: &str| guess(t, l.meta()));
    card_height(l, title, tags, problems) + part_extra(l, issue, room)
}

fn title_lines(l: Look, text: &str, room: f32) -> usize {
    use iced::advanced::text::{self as adv, Paragraph as _};
    type Paragraph = <iced::Renderer as adv::Renderer>::Paragraph;
    let lh = line(l);
    let p = Paragraph::with_text(adv::Text {
        content: text,
        bounds: iced::Size::new(room.max(1.0), f32::INFINITY),
        size: iced::Pixels(l.ui),
        line_height: adv::LineHeight::Absolute(iced::Pixels(lh)),
        font: crate::theme::ui_font(),
        align_x: adv::Alignment::Left,
        align_y: iced::alignment::Vertical::Top,
        shaping: adv::Shaping::Advanced,
        wrapping: adv::Wrapping::WordOrGlyph,
    });
    let h = p.min_bounds().height;
    guess_lines(h - lh * 0.5, lh)
}

pub(crate) fn measure(l: Look, doc: &SprintDoc, room: f32) -> HashMap<String, f32> {
    let width = |t: &str| crate::views::repo::chrome::ui_width(t, l.meta());
    doc.issues
        .iter()
        .filter(|i| i.child_count == 0)
        .map(|i| {
            let room = body_room(doc, i, room);
            let (tags, problems) = tag_rows(l, doc, i, room, &width);
            let h = card_height(
                l,
                title_lines(l, &i.title, title_room(l, i, room)),
                tags,
                problems,
            ) + part_extra(l, i, room);
            (i.id.clone(), h)
        })
        .collect()
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=1e6 and rounded before the cast"
)]
fn whole(x: f32) -> u32 {
    x.clamp(0.0, 1_000_000.0).round() as u32
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=1e6 and floored before the cast"
)]
fn floor(x: f32) -> u32 {
    x.clamp(0.0, 1_000_000.0).floor() as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SizeKey {
    pub(crate) generation: u64,
    pub(crate) room: u32,
    pub(crate) ui: u32,
}

impl SizeKey {
    pub(crate) fn new(generation: u64, room: f32, l: Look) -> Self {
        Self {
            generation,
            room: floor(room),
            ui: whole(l.ui * 10.0),
        }
    }

    pub(crate) fn room(self) -> f32 {
        f32::from(u16::try_from(self.room).unwrap_or(u16::MAX))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Sizes {
    pub(crate) key: Option<SizeKey>,
    pub(crate) heights: std::sync::Arc<HashMap<String, f32>>,
}

impl Sizes {
    pub(crate) fn of(&self, key: SizeKey, id: &str) -> Option<f32> {
        (self.key == Some(key))
            .then(|| self.heights.get(id).copied())
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::calendar::model::tests::sample_doc;

    fn at(ui: f32) -> Look {
        Look {
            ui,
            mono: ui,
            ..Look::DEFAULT
        }
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "whole pixel sizes")]
    fn sizes_follow_the_ui_font_at_13_and_16_px() {
        let (small, big) = (at(13.0), at(16.0));
        assert_eq!(line(small), 20.0);
        assert_eq!(line(big), 25.0);
        assert_eq!((epic_min(small), epic_min(big)), (220.0, 271.0));
        assert_eq!((project_max(small), project_max(big)), (96.0, 118.0));
        assert_eq!(panel_width(small, 2000.0), 520.0);
        assert_eq!(panel_width(big, 2000.0), 640.0);
        assert_eq!(panel_width(big, 1000.0), 450.0, "at most 45 %");
        assert_eq!((GAP, ROW_GAP, PAD), (12.0, 4.0, 8.0), "doc 12 steps");
    }

    #[test]
    fn a_card_is_measured_at_a_room_no_wider_than_the_drawn_one() {
        let l = at(14.0);
        let text = "Upgrade Teleport auth and proxy to 18.11.10";
        let mut lost = Vec::new();
        for n in 60_u16..400 {
            let drawn = f32::from(n) + 0.6;
            let room = SizeKey::new(1, drawn, l).room();
            if title_lines(l, text, room) < title_lines(l, text, drawn) {
                lost.push(drawn);
            }
        }
        assert!(lost.is_empty(), "a line lost at {lost:?}");
    }

    #[test]
    fn chips_wrap_at_the_room_and_never_drop() {
        assert_eq!(chip_lines(&[], 100.0), 0);
        assert_eq!(chip_lines(&[40.0, 40.0], 84.0), 1, "40 + 4 + 40 fits");
        assert_eq!(chip_lines(&[40.0, 40.0], 83.0), 2);
        assert_eq!(
            chip_lines(&[150.0, 10.0], 100.0),
            2,
            "a wide chip keeps a line"
        );
        assert_eq!(chip_lines(&[10.0, 10.0], 0.0), 2, "no room: one per line");
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "whole pixel sizes")]
    fn a_card_is_its_rows_gaps_padding_and_gap() {
        for l in [at(13.0), at(16.0)] {
            let (c, t) = (l.chip(), line(l));
            let base = PAD + c + ROW_GAP + t + PAD + GAP;
            assert_eq!(card_height(l, 1, 0, 0), base);
            assert_eq!(card_height(l, 0, 0, 0), base, "a title takes a line");
            assert_eq!(card_height(l, 2, 0, 0), base + t);
            assert_eq!(card_height(l, 1, 1, 0), base + ROW_GAP + c);
            assert_eq!(
                card_height(l, 1, 1, 2),
                base + 2.0 * ROW_GAP + c + 2.0 * c + ROW_GAP
            );
        }
        assert_eq!(Look::DEFAULT.chip(), 24.0, "kit chips at the defaults");
    }

    #[test]
    fn guessed_lines_round_up_and_survive_no_room() {
        assert_eq!(guess_lines(0.0, 100.0), 1);
        assert_eq!(guess_lines(100.0, 100.0), 1);
        assert_eq!(guess_lines(101.0, 100.0), 2);
        assert_eq!(guess_lines(500.0, 0.0), 1);
        assert_eq!(guess_lines(1e9, 2.0), 64, "capped");
    }

    #[test]
    fn the_parent_sits_beside_a_roomy_title_and_under_a_tight_one() {
        let l = at(13.0);
        let doc = sample_doc();
        let mut issue = doc.issue("id-1").unwrap().clone();
        assert_eq!(part_place(l, &issue, 400.0), Part::None);
        assert!((title_room(l, &issue, 400.0) - 400.0).abs() < f32::EPSILON);
        issue.parent_identifier = Some("ENG-5".into());
        assert_eq!(part_place(l, &issue, 400.0), Part::Beside);
        assert!(
            title_room(l, &issue, 400.0) >= 200.0,
            "the title keeps half or more"
        );
        assert_eq!(part_place(l, &issue, 120.0), Part::Below);
        assert!((title_room(l, &issue, 120.0) - 120.0).abs() < f32::EPSILON);
        let tight = estimate(l, &doc, &issue, 120.0);
        issue.parent_identifier = None;
        assert!(
            (tight - estimate(l, &doc, &issue, 120.0) - ROW_GAP - line(l)).abs() < 0.01,
            "a parent under the title adds one line"
        );
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "whole pixel sizes")]
    fn a_cards_tags_are_state_parent_project_labels_and_more_in_that_order() {
        let l = at(13.0);
        let doc = sample_doc();
        let mut issue = doc.issue("id-1").unwrap().clone();
        let w = |t: &str| f32::from(u16::try_from(t.chars().count()).unwrap()) * 10.0;
        let words: Vec<String> = tags(&doc, &issue).into_iter().map(|t| t.text).collect();
        assert_eq!(words, ["In Progress", "api"]);
        let api = &tags(&doc, &issue)[1];
        assert!(api.mark.is_some(), "the label keeps its colour");
        let extra = kit::chip::chip_extra(l, false, false);
        assert_eq!(
            api.width(l, 500.0, &w),
            extra + kit::chip::dot_lead(l) + 30.0
        );
        issue.project = Some("a very long project name".into());
        issue.parent_identifier = Some("ENG-5".into());
        issue.label_ids = vec!["l1".into(), "l2".into(), "l1".into(), "l2".into()];
        let all = tags(&doc, &issue);
        let words: Vec<&str> = all.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(words[..2], ["In Progress", "a very long project name"]);
        assert!(
            !words.iter().any(|w| w.contains("ENG-5")),
            "the parent sits in the title row"
        );
        assert_eq!(
            all[1].width(l, 500.0, &w),
            project_max(l),
            "the project is capped"
        );
        assert_eq!(all[1].width(l, 50.0, &w), 50.0, "and held to the room");
        assert_eq!(all.len(), 4, "the two team labels after the project");
        let problems = problem_tags(&doc, "id-1");
        assert!(problems.iter().all(|p| p.icon == Some(Ui::Warning)));
        assert_eq!(problems[0].tone, theme::REMOVED, "overdue is red");
        assert!(problems[0].width(l, 500.0, &w) > extra + w(&problems[0].text));
    }

    #[test]
    fn titles_and_estimates_grow_with_their_text() {
        let l = at(13.0);
        assert_eq!(title_lines(l, "Short", 300.0), 1);
        let long = "word ".repeat(40);
        assert!(title_lines(l, &long, 120.0) > 3);
        let doc = sample_doc();
        let issue = doc.issue("id-7").unwrap();
        let narrow = estimate(l, &doc, issue, 30.0);
        let wide = estimate(l, &doc, issue, 600.0);
        assert!(narrow > wide, "{narrow} {wide}");
        let measured = measure(l, &doc, 200.0);
        assert!(measured["id-7"] >= card_height(l, 1, 1, 0));
    }

    #[test]
    fn a_size_key_matches_only_its_room_and_font() {
        let l = at(13.0);
        let key = SizeKey::new(3, 201.6, l);
        assert_eq!(key.room, 201);
        assert!((key.room() - 201.0).abs() < f32::EPSILON);
        let sizes = Sizes {
            key: Some(key),
            heights: std::sync::Arc::new([("id-1".to_owned(), 99.0)].into()),
        };
        assert_eq!(sizes.of(key, "id-1"), Some(99.0));
        assert_eq!(sizes.of(key, "id-2"), None);
        assert_eq!(sizes.of(SizeKey::new(3, 150.0, l), "id-1"), None, "room");
        assert_eq!(
            sizes.of(SizeKey::new(3, 201.6, at(16.0)), "id-1"),
            None,
            "font"
        );
        assert_eq!(SizeKey::new(0, -5.0, l).room, 0);
    }
}
