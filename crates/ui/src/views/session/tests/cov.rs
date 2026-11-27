use super::*;

#[test]
fn a_press_on_a_composer_chip_reports_its_knob_for_its_tab() {
    for (knob, label) in [
        (choice::Knob::Model, "Sonnet"),
        (choice::Knob::Mode, "Accept edits"),
        (choice::Knob::Effort, "Xhigh"),
    ] {
        let mut v = transcript_page();
        let id = v.model.active.unwrap();
        v.model
            .choose(id, choice::Knob::Model, Some("sonnet".into()));
        v.model
            .choose(id, choice::Knob::Mode, Some("acceptEdits".into()));
        v.model
            .choose(id, choice::Knob::Effort, Some("xhigh".into()));
        v.follow(Look::DEFAULT);
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        ui.click(label).unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        assert!(
            sent.iter()
                .any(|m| matches!(m, Msg::Knob(t, k, _) if *t == id && *k == knob)),
            "{label}: {} messages",
            sent.len()
        );
    }
}
