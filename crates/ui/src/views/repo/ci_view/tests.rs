use crate::testing::simulator;
use mono_agents::forge::{Job, Pipeline, StageStatus, Status};
use mono_core::events::Bus;

use super::*;
use crate::pool::Pool;
use crate::views::repo::model::fixtures::at;

const L: Look = Look::DEFAULT;

fn job(id: u64, name: &str, stage: &str, status: Status, url: &str) -> Job {
    Job {
        id,
        name: name.into(),
        stage: stage.into(),
        status,
        url: url.into(),
        allow_failure: false,
    }
}

fn pipeline(jobs: Vec<Job>) -> Pipeline {
    let stages = ["check", "test"]
        .iter()
        .map(|n| StageStatus {
            name: (*n).into(),
            status: Status::Failed,
        })
        .collect();
    Pipeline {
        number: 12,
        url: "https://forge.example.com/acme/x/-/pipelines/12".into(),
        branch: "feat/x".into(),
        status: Status::Failed,
        stages,
        jobs,
    }
}

fn view_with(p: Option<Pipeline>, open: bool) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::wiring::AgentWiring::default(),
    );
    v.model.snapshot = Some(at(1));
    let _ = v.apply(model::Msg::Pipeline(p.map(|p| Box::new((4, p)))));
    if open {
        let _ = v.apply(model::Msg::ToggleCi);
    }
    (v, rt)
}

fn jobs() -> Vec<Job> {
    vec![
        job(
            1,
            "fmt",
            "check",
            Status::Success,
            "https://f.example.com/1",
        ),
        job(2, "unit", "test", Status::Failed, "https://f.example.com/2"),
        job(3, "e2e", "test", Status::Pending, ""),
    ]
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<String> {
    let mut ui = simulator(el);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages().map(|m| format!("{m:?}")).collect()
}

#[test]
fn the_item_shows_the_failed_glyph_and_the_marks_and_a_press_toggles_the_panel() {
    let (v, _rt) = view_with(Some(pipeline(jobs())), false);
    let mut ui = simulator(v.ci_item(L).unwrap());
    let glyph = ui
        .find(crate::testing::ph(Ui::XCircle).as_str())
        .unwrap()
        .bounds();
    let label = ui.find("CI ✗✗ #12 · 1 pending").unwrap().bounds();
    assert!(glyph.x + glyph.width <= label.x, "glyph, then the label");
    let sent = click(v.ci_item(L).unwrap(), "CI ✗✗ #12 · 1 pending");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("ToggleCi"), "{sent:?}");
}

#[test]
fn the_glyph_follows_the_worst_stage() {
    assert_eq!(glyph(theme::ERROR), Ui::XCircle);
    assert_eq!(glyph(theme::ADDED), Ui::CheckCircle);
    assert_eq!(glyph(theme::TEXT_MUTED), Ui::Clock);
}

#[test]
fn without_a_pipeline_there_is_no_item() {
    let (v, _rt) = view_with(None, false);
    assert!(v.ci_item(L).is_none());
}

#[test]
fn a_pipeline_of_another_branch_shows_no_item() {
    let (mut v, _rt) = view_with(Some(pipeline(jobs())), false);
    let mut other = pipeline(jobs());
    other.branch = "main".into();
    let _ = v.apply(model::Msg::Pipeline(Some(Box::new((9, other)))));
    assert!(v.ci_item(L).is_none());
}

#[test]
fn the_panel_is_drawn_only_while_open_and_with_a_pipeline() {
    let (closed, _rt) = view_with(Some(pipeline(jobs())), false);
    assert!(closed.ci_view(L).is_none());
    let (open, _rt) = view_with(Some(pipeline(jobs())), true);
    assert!(open.ci_view(L).is_some());
    let (mut gone, _rt) = view_with(Some(pipeline(jobs())), true);
    let _ = gone.apply(model::Msg::Pipeline(None));
    assert!(gone.ci_view(L).is_none());
}

#[test]
fn the_panel_lists_stages_with_their_jobs_and_links_them() {
    let (v, _rt) = view_with(Some(pipeline(jobs())), true);
    let mut ui = simulator(v.ci_view(L).unwrap());
    for text in [
        "Pipeline #12",
        "feat/x",
        "▾ ✗ check · failed · 1 job",
        "▾ ✗ test · failed · 2 jobs",
        "pending",
        "fmt",
        "unit",
        "e2e",
    ] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
    let sent = click(v.ci_view(L).unwrap(), "unit");
    assert!(sent[0].contains("OpenCi") && sent[0].contains("f.example.com/2"));
    assert!(sent[0].contains("generation: 4"), "{sent:?}");
    let sent = click(v.ci_view(L).unwrap(), "Pipeline #12");
    assert!(sent[0].contains("pipelines/12"), "{sent:?}");
    let sent = click(v.ci_view(L).unwrap(), "▾ ✗ test · failed · 2 jobs");
    assert!(sent[0].contains("FoldCiStage(\"test\")"), "{sent:?}");
}

#[test]
fn a_folded_stage_hides_its_jobs_until_pressed_again() {
    let (mut v, _rt) = view_with(Some(pipeline(jobs())), true);
    let _ = v.apply(model::Msg::FoldCiStage("test".into()));
    let mut ui = simulator(v.ci_view(L).unwrap());
    assert!(ui.find("▸ ✗ test · failed · 2 jobs").is_ok());
    assert!(ui.find("unit").is_err() && ui.find("fmt").is_ok());
    drop(ui);
    let _ = v.apply(model::Msg::FoldCiStage("test".into()));
    assert!(simulator(v.ci_view(L).unwrap()).find("unit").is_ok());
}

#[test]
fn a_job_without_a_page_is_text_and_a_press_sends_nothing() {
    let (v, _rt) = view_with(Some(pipeline(jobs())), true);
    assert!(click(v.ci_view(L).unwrap(), "e2e").is_empty());
}

#[test]
fn the_close_button_toggles_and_a_pipeline_without_rows_says_so() {
    let (v, _rt) = view_with(Some(pipeline(Vec::new())), true);
    let sent = click(v.ci_view(L).unwrap(), "×");
    assert!(sent[0].contains("ToggleCi"), "{sent:?}");
    let mut bare = pipeline(Vec::new());
    bare.stages.clear();
    let (v, _rt) = view_with(Some(bare), true);
    assert!(simulator(v.ci_view(L).unwrap()).find("no jobs").is_ok());
}

#[test]
fn a_long_job_list_scrolls_through_the_virtual_list() {
    let many: Vec<Job> = (0..60)
        .map(|i| {
            job(
                i,
                &format!("job{i}"),
                "check",
                Status::Success,
                "https://f.example.com/j",
            )
        })
        .collect();
    let (v, _rt) = view_with(Some(pipeline(many)), true);
    let sent = crate::testing::scroll(
        v.ci_view(L).unwrap(),
        iced::Size::new(800.0, 600.0),
        iced::Point::new(200.0, 400.0),
    );
    assert!(
        sent.iter().any(|m| matches!(m, Msg::Scrolled(List::Ci, _))),
        "{sent:?}"
    );
}

#[test]
fn the_panel_card_is_drawn() {
    let (v, _rt) = view_with(Some(pipeline(jobs())), true);
    let mut ui = crate::testing::simulator(v.ci_view(L).unwrap());
    assert!(ui.snapshot(&L.iced_theme()).is_ok());
}

const WIN: iced::Size = iced::Size::new(1000.0, 600.0);

fn card_bounds(v: &RepoView, size: iced::Size) -> iced::Rectangle {
    let settings = crate::testing::settings();
    let el = v.ci_view(L).unwrap();
    let mut ui = iced_test::Simulator::with_size(settings, size, el);
    ui.find(iced::widget::Id::new(CARD_ID)).unwrap().bounds()
}

fn many(n: u64) -> Vec<Job> {
    (0..n)
        .map(|i| {
            job(
                i,
                &format!("job{i}"),
                "check",
                Status::Success,
                "https://f.example.com/j",
            )
        })
        .collect()
}

#[test]
fn the_popover_opens_at_the_chip_and_ends_at_the_status_bar_top() {
    let (v, _rt) = view_with(Some(pipeline(jobs())), true);
    let b = card_bounds(&v, WIN);
    let x = v.ci_chip_x(L);
    assert!((b.x - x).abs() < 0.5, "{b:?} {x}");
    let top = WIN.height - L.status() - 1.0;
    assert!((b.y + b.height - top).abs() < 0.5, "{b:?} {top}");
    assert!(b.width >= 280.0, "{b:?}");
}

#[test]
fn the_popover_is_sized_to_its_content_and_capped() {
    let (few, _rt) = view_with(Some(pipeline(jobs())), true);
    let small = card_bounds(&few, WIN);
    assert!(small.height < 0.6 * WIN.height, "{small:?}");
    let (lots, _rt) = view_with(Some(pipeline(many(60))), true);
    let row = lots.ci_list.row_height();
    let bottom = L.status() + 1.0;
    let big = card_bounds(&lots, WIN);
    let cap = popover::max_height(WIN.height, bottom);
    assert!(
        big.height <= cap + 0.5 && big.height > cap - row - 0.5,
        "{big:?} {cap}"
    );
    let tall = iced::Size::new(1000.0, 1000.0);
    let taller = card_bounds(&lots, tall);
    let cap = popover::max_height(tall.height, bottom);
    assert!(taller.height > big.height, "grows with the window");
    assert!(
        taller.height <= cap + 0.5 && taller.height > cap - row - 0.5,
        "{taller:?} {cap}"
    );
    let name = "a-very-long-job-name-".repeat(5);
    let (wide, _rt) = view_with(
        Some(pipeline(vec![job(1, &name, "check", Status::Success, "")])),
        true,
    );
    assert!(
        card_bounds(&wide, WIN).width > small.width,
        "grows with the longest line"
    );
}

#[test]
fn a_narrow_window_keeps_the_popover_inside() {
    let (v, _rt) = view_with(Some(pipeline(many(3))), true);
    let size = iced::Size::new(300.0, 400.0);
    let b = card_bounds(&v, size);
    assert!(b.x >= 0.0 && b.x + b.width <= size.width + 0.5, "{b:?}");
}

#[test]
fn a_long_list_draws_only_the_rows_the_card_holds() {
    let (mut v, _rt) = view_with(Some(pipeline(many(300))), true);
    let drawn = |v: &RepoView| {
        let settings = crate::testing::settings();
        let mut ui = iced_test::Simulator::with_size(settings, WIN, v.ci_view(L).unwrap());
        (0..300)
            .filter(|i| ui.find(format!("job{i}").as_str()).is_ok())
            .count()
    };
    let sent = crate::testing::scroll(v.ci_view(L).unwrap(), WIN, iced::Point::new(200.0, 400.0));
    for m in sent {
        let _ = v.update(m);
    }
    let cap = popover::max_height(WIN.height, L.status() + 1.0);
    let holds = crate::widgets::virtual_list::rows_in(cap, v.ci_list.row_height(), f32::ceil) + 1;
    let n = drawn(&v);
    assert!(n > 0 && n <= holds && n < 300, "{n} of {holds}");
}

#[test]
fn a_press_outside_the_card_toggles_the_popover_and_one_inside_does_not() {
    let (v, _rt) = view_with(Some(pipeline(jobs())), true);
    let el = v.ci_view(L).unwrap();
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), WIN, el);
    ui.point_at(iced::Point::new(900.0, 100.0));
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("ToggleCi"), "{sent:?}");
    assert!(
        click(v.ci_view(L).unwrap(), "fmt").len() == 1,
        "a job link only"
    );
}

#[test]
fn escape_and_the_palette_action_close_the_open_popover() {
    let (mut v, _rt) = view_with(Some(pipeline(jobs())), true);
    let _ = v.apply(model::Msg::Escape);
    assert!(v.ci_view(L).is_none());
    let _ = v.apply(model::Msg::Action {
        action: model::RepoAction::ToggleCiJobs,
        top: 0,
    });
    assert!(v.ci_view(L).is_some());
    let _ = v.apply(model::Msg::Action {
        action: model::RepoAction::ToggleCiJobs,
        top: 0,
    });
    assert!(v.ci_view(L).is_none());
}
