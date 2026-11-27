use super::*;
use time::macros::date;

#[test]
fn the_spec_precedence_of_planned_hours_holds() {
    let marker = Some("*Planned: 3h, week 2026-10-05*");
    assert_eq!(
        planned(Some(5.0), marker, Some(1)),
        Planned {
            hours: Some(5.0),
            source: PlanSource::Local
        }
    );
    assert_eq!(
        planned(None, marker, Some(1)),
        Planned {
            hours: Some(3.0),
            source: PlanSource::Marker
        }
    );
    assert_eq!(
        planned(None, None, Some(2)),
        Planned {
            hours: Some(2.0),
            source: PlanSource::Linear
        }
    );
    assert_eq!(
        planned(None, None, None),
        Planned {
            hours: None,
            source: PlanSource::None
        }
    );
}

#[test]
fn the_spec_marker_lines_parse_or_not() {
    let last = "What is delivered.\n\n*Planned: 3h, week 2026-10-05*";
    assert_eq!(marker_hours(last), Some(3));
    assert_eq!(marker_hours("_Planned: 7h, week 2026-10-05_"), Some(7));
    assert_eq!(marker_hours("Planned: 3h, week 2026-10-05"), None);
    assert_eq!(marker_hours("no marker"), None);
    assert_eq!(marker_hours("*Planned: 1.5h, week 2026-10-05*"), None);
    assert_eq!(marker_hours("*Planned: 3h, week *"), None);
    assert_eq!(marker_hours("*"), None);
}

#[test]
fn every_source_has_its_caption() {
    assert_eq!(PlanSource::Local.caption(), "local plan");
    assert_eq!(PlanSource::Marker.caption(), "from plan marker");
    assert_eq!(PlanSource::Linear.caption(), "Linear estimate");
    assert_eq!(PlanSource::None.caption(), "not planned");
}

#[test]
fn hours_read_whole_or_with_one_decimal() {
    assert_eq!(hours_label(3.0), "3h");
    assert_eq!(hours_label(1.5), "1.5h");
    assert_eq!(hours_label(0.0), "0h");
    assert_eq!(hours_label(2.04), "2h");
}

#[test]
fn the_plan_field_takes_a_comma_and_refuses_out_of_range() {
    assert_eq!(parse_plan(""), Ok(None));
    assert_eq!(parse_plan(" 2,5 "), Ok(Some(2.5)));
    assert_eq!(parse_plan("0"), Ok(Some(0.0)));
    assert_eq!(parse_plan("200"), Ok(Some(200.0)));
    assert_eq!(parse_plan("201"), Err(BAD_PLAN));
    assert_eq!(parse_plan("-1"), Err(BAD_PLAN));
    assert_eq!(parse_plan("lots"), Err(BAD_PLAN));
    assert_eq!(parse_plan("inf"), Err(BAD_PLAN));
}

#[test]
fn logged_hours_are_above_zero_and_at_most_a_day() {
    assert_eq!(parse_log("1,5"), Ok(1.5));
    assert_eq!(parse_log("24"), Ok(24.0));
    assert_eq!(parse_log("0"), Err(BAD_LOG));
    assert_eq!(parse_log("25"), Err(BAD_LOG));
    assert_eq!(parse_log(""), Err(BAD_LOG));
}

#[test]
fn a_note_is_trimmed_and_cut() {
    assert_eq!(clean_note("  done  "), "done");
    let long = "ä".repeat(NOTE_CHARS + 20);
    assert_eq!(clean_note(&long).chars().count(), NOTE_CHARS);
}

#[test]
fn the_spec_day_badge_rule_holds() {
    assert_eq!(day_load(9.0), Load::Over);
    assert_eq!(day_load(8.0), Load::Full);
    assert_eq!(day_load(0.0), Load::Empty);
    assert_eq!(day_load(3.5), Load::Partial);
}

#[test]
fn a_delta_shows_only_after_spending_and_past_the_rounding() {
    assert_eq!(delta(0.0, 3.0), None);
    assert_eq!(delta(3.02, 3.0), None);
    assert_eq!(delta(4.0, 3.0), Some(1.0));
    assert_eq!(delta(1.0, 3.0), Some(-2.0));
}

#[test]
fn the_spec_summary_counts_leaves_by_their_placed_day() {
    let tue = date!(2026 - 09 - 29);
    let items = [
        HoursItem {
            parent: false,
            day: Some(tue),
            planned: Some(4.0),
            spent: 3.0,
        },
        HoursItem {
            parent: false,
            day: None,
            planned: Some(2.0),
            spent: 1.5,
        },
        HoursItem {
            parent: true,
            day: None,
            planned: Some(9.0),
            spent: 0.0,
        },
    ];
    let s = summarize_hours(&items);
    assert!((s.planned - 6.0).abs() < 1e-9);
    assert!((s.spent - 4.5).abs() < 1e-9);
    assert!((s.delta + 1.5).abs() < 1e-9);
    assert_eq!(s.planned_by_day, BTreeMap::from([(tue, 4.0)]));
    let wed = date!(2026 - 09 - 30);
    let closed = [HoursItem {
        parent: false,
        day: Some(wed),
        planned: Some(2.0),
        spent: 0.0,
    }];
    assert_eq!(
        summarize_hours(&closed).planned_by_day,
        BTreeMap::from([(wed, 2.0)])
    );
}

#[test]
fn the_spec_session_span_is_rounded_to_a_tenth() {
    let spans = [(1_000, 1_000 + 5_400_000), (9_000, 1_000)];
    assert!((session_span_hours(&spans) - 1.5).abs() < 1e-9);
    assert!(session_span_hours(&[]).abs() < 1e-9);
}

#[test]
fn a_short_description_fits_and_a_long_one_is_cut() {
    let short = "## Background\n\nWhy this task **exists**.";
    let s = summary(short);
    assert_eq!(s.text, "Background\nWhy this task exists.");
    assert!(s.fits);
    let long = "a\nb\nc\nd\ne";
    let s = summary(long);
    assert_eq!(s.text, "a\nb\nc\nd…");
    assert!(!s.fits);
    let wide = "x".repeat(400);
    assert_eq!(summary(&wide).text.chars().count(), 361);
}

#[test]
fn links_keep_their_text_and_images_are_counted() {
    let s = summary("- see [the doc](https://example.com) `now`\n![shot](a.png)");
    assert_eq!(s.text, "see the doc now…");
    assert_eq!(s.images, 1);
    assert!(!s.fits);
    let odd = summary("[open bracket only\n[a](no close");
    assert_eq!(odd.text, "[open bracket only\n[a](no close");
}

#[test]
fn the_spec_prompt_and_title_of_an_agent_session() {
    let url = "https://linear.app/acme/issue/ENG-1/task";
    assert_eq!(
        agent_prompt("ENG-1", "Rotate keys", url, Some("## Scope\n")),
        format!("Work on this Linear issue:\n\nENG-1 Rotate keys\n{url}\n\n## Scope\n")
    );
    assert_eq!(
        agent_prompt("ENG-1", "  ", url, Some("  ")),
        format!("Work on this Linear issue:\n\nENG-1 ENG-1\n{url}\n")
    );
    assert_eq!(session_title("ENG-1", " Rotate keys "), "ENG-1 Rotate keys");
}
