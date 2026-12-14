use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{container, row, space};
use iced::{Element, Length};

use super::start::RowKey;
use crate::icons::ui::{self, Ui};
use crate::kit::avatar::{self, Face};
use crate::kit::button::mini_tool;
use crate::kit::chip::{tag_mini, tag_width};
use crate::kit::row::{GAP, RowState, fit_meta, text_room, three_line_row};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::{mono_width, ui_width};
use crate::views::session::choice::{self, Knob};
use crate::views::session::view::{MARK_GAP, knob_mark, knob_mark_width};
use mono_core::domain::SessionId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionRow {
    pub(crate) model: String,
    pub(crate) title: String,
    pub(crate) project: String,
    pub(crate) branch: Option<String>,
    pub(crate) profile: Option<String>,
    pub(crate) at: i64,
    pub(crate) age: String,
    pub(crate) state: String,
    pub(crate) working: bool,
    pub(crate) avatar: avatar::State,
    pub(crate) face: Face,
    pub(crate) key: RowKey,
    pub(crate) audited: Option<u64>,
    pub(crate) worktree: Option<String>,
    pub(crate) synced: Option<String>,
    pub(crate) drop: bool,
    pub(crate) marks: Vec<(Ui, String)>,
    pub(crate) session: Option<SessionId>,
    pub(crate) archived: bool,
}

pub(crate) fn marks(knobs: &[(Knob, String)]) -> Vec<(Ui, String)> {
    knobs
        .iter()
        .filter(|(k, _)| *k != Knob::Model)
        .map(|(k, v)| (choice::icon(*k, Some(v)), v.clone()))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Facet {
    State,
    Model,
}

impl Facet {
    pub(crate) const ALL: [Facet; 2] = [Facet::State, Facet::Model];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Facet::State => "State",
            Facet::Model => "Model",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    state: Option<String>,
    model: Option<String>,
    pub(crate) archived: bool,
}

impl Filter {
    fn slot(&mut self, f: Facet) -> &mut Option<String> {
        match f {
            Facet::State => &mut self.state,
            Facet::Model => &mut self.model,
        }
    }

    pub(crate) fn get(&self, f: Facet) -> Option<&str> {
        match f {
            Facet::State => self.state.as_deref(),
            Facet::Model => self.model.as_deref(),
        }
    }

    pub(crate) fn set(&mut self, f: Facet, v: Option<String>) {
        *self.slot(f) = v;
    }

    pub(crate) fn is_empty(&self) -> bool {
        !self.archived && Facet::ALL.iter().all(|f| self.get(*f).is_none())
    }

    fn keeps(&self, r: &SessionRow) -> bool {
        (self.archived || !r.archived)
            && Facet::ALL
                .iter()
                .all(|f| self.get(*f).is_none_or(|v| value(r, *f) == v))
    }
}

pub(crate) fn value(r: &SessionRow, f: Facet) -> &str {
    match f {
        Facet::State => &r.state,
        Facet::Model => &r.model,
    }
}

pub(crate) fn values(rows: &[SessionRow], f: Facet) -> Vec<String> {
    let mut out: Vec<String> = rows.iter().map(|r| value(r, f).to_owned()).collect();
    out.sort();
    out.dedup();
    out
}

pub(crate) fn filter(rows: &[SessionRow], query: &str, by: &Filter) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut hits: Vec<usize> = (0..rows.len())
        .filter(|ix| {
            let r = &rows[*ix];
            let found = q.is_empty()
                || [
                    r.title.as_str(),
                    r.model.as_str(),
                    r.profile.as_deref().unwrap_or(""),
                    r.project.as_str(),
                    r.branch.as_deref().unwrap_or(""),
                ]
                .iter()
                .any(|f| f.to_lowercase().contains(&q));
            found && by.keeps(r)
        })
        .collect();
    hits.sort_by_key(|ix| std::cmp::Reverse(rows[*ix].at));
    hits
}

pub(crate) fn state_tag(l: Look, r: &SessionRow) -> Option<u32> {
    match r.state.as_str() {
        "working…" | "starting…" | "ended" | "done" => None,
        "failed" => Some(theme::FAILED),
        super::start::QUESTION_WORD => Some(theme::QUESTION),
        _ => Some(l.ink_muted()),
    }
}

fn top_parts(r: &SessionRow) -> [String; 1] {
    [r.model.clone()]
}

fn place(r: &SessionRow) -> String {
    match &r.branch {
        Some(b) => format!("{}/{b}", r.project),
        None => r.project.clone(),
    }
}

fn foot_parts(r: &SessionRow) -> [String; 5] {
    [
        place(r),
        if r.archived {
            ARCHIVED.into()
        } else {
            String::new()
        },
        r.worktree.clone().unwrap_or_default(),
        r.synced.clone().unwrap_or_default(),
        r.audited
            .map(|n| format!("{n} audited calls"))
            .unwrap_or_default(),
    ]
}

pub(crate) const ARCHIVED: &str = "archived";
pub(crate) const ARCHIVED_FILTER: &str = "Archived";

fn split_foot(l: Look, feet: &[String; 5], room: f32) -> (String, String) {
    let measure = |t: &str| mono_width(t, l.meta());
    let place = elide_to(&feet[0], room, &measure);
    let dot = "• ";
    let left = room - measure(&place) - GAP - ui_width(dot, l.meta());
    let others: Vec<&str> = feet[1..]
        .iter()
        .map(String::as_str)
        .filter(|p| !p.is_empty())
        .collect();
    let mut keep = others.len();
    while keep > 0 && ui_width(&crate::kit::row::meta_line(&others[..keep]), l.meta()) > left {
        keep -= 1;
    }
    let rest = if keep == 0 {
        String::new()
    } else {
        format!("{dot}{}", crate::kit::row::meta_line(&others[..keep]))
    };
    (place, rest)
}

fn place_text<'a>(l: Look, place: String) -> iced::widget::Text<'a> {
    meta_text(l, place, l.ink_muted()).font(theme::mono_font())
}

fn meta_text<'a>(l: Look, s: String, tone: u32) -> iced::widget::Text<'a> {
    l.text(s)
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::None)
}

pub(crate) fn row_view_named<'a, M: Clone + 'a>(
    l: Look,
    r: &'a SessionRow,
    width: f32,
    (selected, press): (bool, M),
    drop: Option<M>,
    rename: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let room = text_room(width);
    let meta_w = |t: &str| ui_width(t, l.meta());
    let lead = avatar::view(l, r.face, r.avatar);
    let side = avatar::side(l);
    let top_room = (room - side - GAP - meta_w(&r.age) - 2.0 * GAP).max(0.0);
    let parts = top_parts(r);
    let glyph = ui::small(l);
    let model_room = top_room - glyph - MARK_GAP;
    let each_w = |m: &(Ui, String)| knob_mark_width(l, &m.1) + GAP;
    let mut keep = r.marks.len();
    let kept_w = |n: usize| r.marks[..n].iter().map(each_w).sum::<f32>();
    while keep > 0 && model_room - kept_w(keep) < meta_w(&parts[0]) {
        keep -= 1;
    }
    let text_room = (model_room - kept_w(keep)).max(0.0);
    let model = fit_meta(l, &parts.each_ref().map(String::as_str), text_room);
    let model = row![
        ui::bare(Ui::Cpu, glyph).color(color(l.ink_muted())),
        meta_text(l, model, l.ink_muted()),
    ]
    .spacing(MARK_GAP)
    .align_y(Vertical::Center);
    let mut top = row![model];
    for (g, v) in &r.marks[..keep] {
        top = top.push(knob_mark(l, *g, v.clone()));
    }
    let top = top
        .push(space().width(Length::Fill))
        .push(meta_text(l, r.age.clone(), l.ink_muted()))
        .spacing(GAP)
        .align_y(Vertical::Center);
    let drop = drop.filter(|_| r.drop);
    let tag = state_tag(l, r);
    let tag_room = tag.map_or(0.0, |_| tag_width(l, &r.state, false) + GAP);
    let tool_room = if drop.is_some() { l.mini() + GAP } else { 0.0 };
    let title_room = (room - tag_room - tool_room).max(0.0);
    let tone = if selected { l.ink_strong() } else { l.ink() };
    let measure = |t: &str| ui_width(t, l.ui);
    let title = l
        .text(elide_to(&r.title, title_room, &measure))
        .color(color(tone))
        .wrapping(Wrapping::None);
    let title: Element<'a, M> = rename.unwrap_or_else(|| title.into());
    let mut name = row![container(title).width(Length::Fill)]
        .spacing(GAP)
        .align_y(Vertical::Center);
    if let Some(t) = tag {
        name = name.push(tag_mini(l, r.state.clone(), t));
    }
    if let Some(m) = drop {
        name = name.push(mini_tool(l, Ui::Trash, "Drop worktree".into(), Some(m)));
    }
    let branch = ui::bare(Ui::GitBranch, l.icon_sm()).color(color(l.ink_faint()));
    let feet = foot_parts(r);
    let foot_room = (room - side - GAP).max(0.0);
    let (place, rest) = split_foot(l, &feet, foot_room);
    let mut foot = row![container(branch).center_x(side), place_text(l, place),]
        .spacing(GAP)
        .align_y(Vertical::Center);
    if !rest.is_empty() {
        foot = foot.push(meta_text(l, rest, l.ink_muted()));
    }
    let state = if selected {
        RowState::Selected
    } else {
        RowState::Rest
    };
    three_line_row(
        l,
        lead,
        top.into(),
        name.into(),
        foot.into(),
        state,
        Some(press),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kit::row::{meta_line, row3};
    use crate::testing::simulator;

    pub(crate) fn row_view<'a, M: Clone + 'a>(
        l: Look,
        r: &'a SessionRow,
        width: f32,
        selected: bool,
        press: M,
        drop: Option<M>,
    ) -> Element<'a, M> {
        row_view_named(l, r, width, (selected, press), drop, None)
    }

    fn foot(r: &SessionRow) -> String {
        let parts = foot_parts(r);
        meta_line(&parts.each_ref().map(String::as_str))
    }

    pub(crate) fn fake() -> Vec<SessionRow> {
        let s = |model: &str, title: &str, branch: Option<&str>, at, working: bool| SessionRow {
            model: model.into(),
            title: title.into(),
            project: "acme".into(),
            branch: branch.map(Into::into),
            profile: working.then(|| "work".into()),
            at,
            age: format!("{at} min ago"),
            state: if working { "working…" } else { "ended" }.into(),
            working,
            avatar: if working {
                avatar::State::Working
            } else {
                avatar::State::Idle
            },
            face: Face {
                animal: avatar::Animal::Cat,
                plate: None,
            },
            key: RowKey::Tab(u64::try_from(at).unwrap()),
            audited: (!working).then_some(2),
            worktree: None,
            synced: None,
            drop: false,
            marks: Vec::new(),
            session: None,
            archived: false,
        };
        vec![
            s("model-a", "Fix the login", Some("ENG-1-login"), 10, false),
            s("model-b", "Write the README", None, 30, true),
            s("model-a", "Review graph", Some("feat/graph"), 20, false),
        ]
    }

    #[test]
    fn newest_first_and_search_over_every_field() {
        let rows = fake();
        let all = Filter::default();
        assert_eq!(filter(&rows, "", &all), [1, 2, 0]);
        assert_eq!(filter(&rows, "  readme ", &all), [1]);
        assert_eq!(filter(&rows, "MODEL-A", &all), [2, 0]);
        assert_eq!(filter(&rows, "eng-1", &all), [0]);
        assert_eq!(filter(&rows, "Work", &all), [1]);
        assert_eq!(filter(&rows, "acme", &all).len(), 3);
        assert!(filter(&rows, "nothing", &all).is_empty());
        assert!(filter(&[], "", &all).is_empty());
    }

    #[test]
    fn the_filter_keeps_rows_of_each_picked_facet_and_lists_the_values() {
        let rows = fake();
        assert_eq!(values(&rows, Facet::State), ["ended", "working…"]);
        assert_eq!(values(&rows, Facet::Model), ["model-a", "model-b"]);
        let mut by = Filter::default();
        assert!(by.is_empty());
        by.set(Facet::Model, Some("model-a".into()));
        assert_eq!(by.get(Facet::Model), Some("model-a"));
        assert!(!by.is_empty());
        assert_eq!(filter(&rows, "", &by), [2, 0]);
        assert_eq!(filter(&rows, "graph", &by), [2], "with the query");
        by.set(Facet::State, Some("working…".into()));
        assert!(filter(&rows, "", &by).is_empty(), "every facet holds");
        by.set(Facet::Model, None);
        assert_eq!(filter(&rows, "", &by), [1]);
        let titles: Vec<&str> = Facet::ALL.iter().map(|f| f.title()).collect();
        assert_eq!(
            titles,
            ["State", "Model"],
            "no Profile facet: the window has one profile (AM1)"
        );
    }

    #[test]
    fn only_a_state_neither_working_nor_ended_is_a_tag() {
        let mut r = fake()[0].clone();
        for (word, tag) in [
            ("working…", None),
            ("starting…", None),
            ("ended", None),
            ("done", None),
            ("failed", Some(theme::ERROR)),
            ("interrupted", Some(Look::DEFAULT.ink_muted())),
            ("stopped", Some(Look::DEFAULT.ink_muted())),
        ] {
            r.state = word.into();
            assert_eq!(state_tag(Look::DEFAULT, &r), tag, "{word}");
        }
        r.state = "interrupted".into();
        let mut ui = simulator(row_view(Look::DEFAULT, &r, 400.0, false, 0, None));
        assert!(ui.find("interrupted").is_ok(), "drawn as a tag");
        drop(ui);
        r.state = "ended".into();
        let mut ui = simulator(row_view(Look::DEFAULT, &r, 400.0, false, 0, None));
        assert!(ui.find("ended").is_err(), "no state word");
    }

    #[test]
    fn a_row_shows_model_age_title_and_where_it_ran_and_leads_with_no_glyph() {
        let rows = fake();
        assert_eq!(foot(&rows[0]), "acme/ENG-1-login • 2 audited calls");
        assert_eq!(foot(&rows[1]), "acme");
        let mut ui = simulator(row_view(Look::DEFAULT, &rows[0], 400.0, false, 7, None));
        let sparkle = crate::testing::ph(Ui::Sparkle);
        let branch = crate::testing::ph(Ui::GitBranch);
        assert!(
            ui.find(sparkle.as_str()).is_err(),
            "the avatar leads the row, not the sparkle"
        );
        let want = [
            "model-a",
            "10 min ago",
            "Fix the login",
            branch.as_str(),
            "acme/ENG-1-login",
            "• 2 audited calls",
        ];
        for label in want {
            assert!(ui.find(label).is_ok(), "{label}");
        }
        assert!(ui.snapshot(&theme::Look::DEFAULT.iced_theme()).is_ok());
        ui.click("Fix the login").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
        let mut ui = simulator(row_view(Look::DEFAULT, &rows[1], 400.0, true, 7, None));
        assert!(ui.find("model-b").is_ok());
        assert!(
            ui.find("model-b • work").is_err() && ui.find("work").is_err(),
            "the window already names the profile"
        );
    }

    #[test]
    fn a_row_is_three_lines_flush_left_with_the_avatar_and_the_age_at_the_right() {
        let rows = fake();
        for ui_px in [13.0, 16.0] {
            let l = Look {
                ui: ui_px,
                mono: ui_px + 1.0,
                ..Look::DEFAULT
            };
            let width = 240.0;
            let size = iced::Size::new(width, 100.0);
            let mut ui = iced_test::Simulator::with_size(
                crate::testing::settings(),
                size,
                row_view(l, &rows[1], width, false, 0, None),
            );
            let top = "model-b";
            let mut at = |t: &str| ui.find(t).unwrap().visible_bounds().unwrap();
            let model = at(top);
            let age = at("30 min ago");
            let title = at("Write the README");
            let branch = at(&crate::testing::ph(Ui::GitBranch));
            let place = at("acme");
            let lead_w = crate::kit::avatar::side(l);
            let lead = iced::Rectangle::new(
                iced::Point::new(title.x, model.y),
                iced::Size::new(lead_w, lead_w),
            );
            assert!(model.x >= lead.x + lead.width, "{ui_px}");
            assert!(title.y >= model.y + model.height - 0.5, "{ui_px}");
            assert!(place.y >= title.y + title.height - 0.5, "{ui_px}");
            let mid = |r: iced::Rectangle| r.x + r.width / 2.0;
            assert!(
                (mid(branch) - mid(lead)).abs() < 1.0,
                "{ui_px}: under the avatar"
            );
            let right = width - crate::kit::row::PAD;
            assert!((age.x + age.width - right).abs() < 1.0, "{ui_px}: {age:?}");
            assert!(place.y + place.height <= row3(l), "{ui_px}: inside");
        }
    }

    #[test]
    fn a_row_with_its_state_chip_trash_and_plate_keeps_the_foot_whole_inside_its_slot() {
        for ui_px in [13.0, 16.0] {
            let l = Look {
                ui: ui_px,
                ..Look::DEFAULT
            };
            let mut r = fake()[0].clone();
            r.model = "opus".into();
            r.marks = vec![(Ui::Robot, "Work".into()), (Ui::FastForward, "auto".into())];
            r.age = "1 d ago".into();
            r.title = "Fix limits window".into();
            r.state = "interrupted".into();
            r.working = false;
            r.drop = true;
            r.branch = Some("orf/main".into());
            r.audited = Some(0);
            r.face.plate = Some(theme::ACCENT);
            let width = 280.0;
            let mut ui = iced_test::Simulator::with_size(
                crate::testing::settings(),
                iced::Size::new(width, 200.0),
                row_view(l, &r, width, false, 0, Some(1)),
            );
            let chip = ui.find("interrupted").unwrap().bounds();
            let foot = ui.find("acme/orf/main").unwrap().bounds();
            let natural = l.meta() * 1.3;
            assert!(
                (foot.height - natural).abs() < 0.5,
                "{ui_px}: the foot keeps its height {foot:?}"
            );
            assert!(
                foot.y >= chip.y + chip.height,
                "{ui_px}: below the chip line"
            );
            assert!(
                foot.y + foot.height <= row3(l) + 0.5,
                "{ui_px}: inside the slot {foot:?}"
            );
        }
    }

    #[test]
    fn a_synced_session_says_where_it_left_the_checkout_after_its_worktree() {
        let mut r = fake()[0].clone();
        r.worktree = Some("worktree kept: 1 file changed".into());
        r.synced = Some("synced at 1a2b3c4".into());
        let line = "acme/ENG-1-login • worktree kept: 1 file changed • synced at 1a2b3c4 \
                    • 2 audited calls";
        assert_eq!(foot(&r), line);
        let l = Look::DEFAULT;
        let parts = foot_parts(&r);
        let want = "acme/ENG-1-login • worktree kept: 1 file changed • synced at 1a2b3c4";
        let room = ui_width(want, l.meta());
        let fit = fit_meta(l, &parts.each_ref().map(String::as_str), room + 1.0);
        assert_eq!(fit, want);
    }

    #[test]
    fn a_kept_worktree_is_said_and_its_row_drops_it() {
        let mut r = fake()[0].clone();
        r.worktree = Some("worktree kept: 3 files changed".into());
        r.drop = true;
        let line = "acme/ENG-1-login • worktree kept: 3 files changed • 2 audited calls";
        assert_eq!(foot(&r), line);
        let mut ui = simulator(row_view(Look::DEFAULT, &r, 600.0, false, 1, Some(2)));
        let trash = crate::testing::ph(Ui::Trash);
        ui.click(trash.as_str()).unwrap();
        assert_eq!(
            ui.into_messages().collect::<Vec<_>>(),
            [2],
            "the tool, not the row"
        );
        r.drop = false;
        let mut ui = simulator(row_view(Look::DEFAULT, &r, 600.0, false, 1, Some(2)));
        assert!(
            ui.find(trash.as_str()).is_err(),
            "only a row that offers it"
        );
    }

    #[test]
    fn a_narrow_row_cuts_only_a_long_title() {
        crate::testing::load_fonts();
        let l = Look::DEFAULT;
        let mut r = fake()[0].clone();
        let width = 200.0;
        let room = text_room(width);
        r.title = "A very long first message that no narrow pane holds".into();
        let mut ui = simulator(row_view(l, &r, width, false, 0, None));
        let cut = elide_to(&r.title, room, &|t| ui_width(t, l.ui));
        assert!(cut.ends_with('…'));
        assert!(ui.find(cut.as_str()).is_ok());
        for whole in ["model-a", "10 min ago", "acme/ENG-1-login"] {
            assert!(ui.find(whole).is_ok(), "{whole} whole");
        }
        drop(ui);
        r.state = "failed".into();
        let tagged = (room - tag_width(l, "failed", false) - GAP).max(0.0);
        let mut ui = simulator(row_view(l, &r, width, false, 0, None));
        let cut = elide_to(&r.title, tagged, &|t| ui_width(t, l.ui));
        assert!(ui.find(cut.as_str()).is_ok(), "the tag takes its room");
        assert!(ui.find("failed").is_ok());
    }

    #[test]
    fn the_place_is_drawn_whole_in_mono_and_the_rest_fits_after_it() {
        let l = Look::DEFAULT;
        let r = fake()[0].clone();
        let feet = foot_parts(&r);
        let (place, rest) = split_foot(l, &feet, 1000.0);
        assert_eq!(place, feet[0]);
        assert_eq!(rest, "• 2 audited calls");
        let snug = mono_width(&feet[0], l.meta());
        let (place, rest) = split_foot(l, &feet, snug);
        assert_eq!((place.as_str(), rest.as_str()), (feet[0].as_str(), ""));
        let (cut, _) = split_foot(l, &feet, snug / 2.0);
        assert!(cut.ends_with('…'), "{cut}");
        let el: Element<'_, ()> = place_text(l, "acme/main".into()).into();
        assert!(simulator(el).find("acme/main").is_ok());
    }

    #[test]
    fn marks_are_effort_and_mode_with_their_chip_glyphs() {
        let knobs = [
            (Knob::Model, "opus".to_owned()),
            (Knob::Effort, "high".to_owned()),
            (Knob::Mode, "plan".to_owned()),
        ];
        assert_eq!(
            marks(&knobs),
            [
                (Ui::Gauge, "high".to_owned()),
                (Ui::MapTrifold, "plan".to_owned())
            ]
        );
        assert!(marks(&[]).is_empty());
    }

    #[test]
    fn line_one_leads_the_model_with_its_glyph_then_the_marks_that_fit() {
        crate::testing::load_fonts();
        let l = Look::DEFAULT;
        let mut r = fake()[0].clone();
        r.marks = vec![(Ui::Gauge, "high".into()), (Ui::MapTrifold, "plan".into())];
        let mut ui = simulator(row_view(l, &r, 400.0, false, 0, None));
        let mut at = |t: &str| ui.find(t).unwrap().bounds();
        let cpu = at(&crate::testing::ph(Ui::Cpu));
        let model = at("model-a");
        let gauge = at(&crate::testing::ph(Ui::Gauge));
        let high = at("high");
        let map = at(&crate::testing::ph(Ui::MapTrifold));
        let plan = at("plan");
        let age = at("10 min ago");
        assert!(cpu.x + cpu.width <= model.x, "the glyph leads the model");
        assert!(model.x + model.width <= gauge.x && gauge.x + gauge.width <= high.x);
        assert!(high.x + high.width <= map.x && map.x + map.width <= plan.x);
        assert!(plan.x + plan.width <= age.x, "the age stays at the right");
        assert!((high.center_y() - model.center_y()).abs() < 1.0, "one line");
        for width in (150..=400).step_by(10) {
            #[allow(clippy::cast_precision_loss, reason = "small widths")]
            let width = width as f32;
            let mut ui = iced_test::Simulator::with_size(
                crate::testing::settings(),
                iced::Size::new(width, 100.0),
                row_view(l, &r, width, false, 0, None),
            );
            let plan_shown = ui.find("plan").is_ok();
            assert!(
                !plan_shown || ui.find("high").is_ok(),
                "{width}: from the end"
            );
            if ui.find("model-a").is_err() {
                assert!(
                    ui.find("high").is_err(),
                    "{width}: marks go before the model is cut"
                );
            }
        }
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            iced::Size::new(150.0, 100.0),
            row_view(l, &r, 150.0, false, 0, None),
        );
        assert!(
            ui.find("high").is_err() && ui.find("plan").is_err(),
            "none fit"
        );
    }

    #[test]
    fn the_age_is_never_squeezed_by_a_model_that_fills_its_room() {
        crate::testing::load_fonts();
        let rows = fake();
        for ui_px in [13.0, 16.0] {
            let l = Look {
                ui: ui_px,
                mono: ui_px + 1.0,
                ..Look::DEFAULT
            };
            let want = ui_width(&rows[1].age, l.meta());
            for width in (180..=320).step_by(5) {
                #[allow(clippy::cast_precision_loss, reason = "small widths")]
                let width = width as f32;
                let mut ui = iced_test::Simulator::with_size(
                    crate::testing::settings(),
                    iced::Size::new(width, 100.0),
                    row_view(l, &rows[1], width, false, 0, None),
                );
                let age = ui.find(rows[1].age.as_str()).unwrap().bounds();
                assert!(
                    (age.width - want).abs() < 0.5,
                    "{ui_px} px at {width}: {} of {want}",
                    age.width
                );
            }
        }
    }
}
