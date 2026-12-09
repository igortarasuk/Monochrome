use super::*;
use crate::views::calendar::size::{self, PAD};
use crate::widgets::virtual_list::Port;

const LONG: [&str; 6] = [
    "Rotate the staging certificates before they run out and tell every team which hosts were touched",
    "Collect the validator restart logs from last week and write down what broke and why it took so long",
    "Move the alert routing rules into the shared config repository and drop the copies kept on each host",
    "Write the runbook for a failed validator migration so that the next person on call can follow it",
    "Audit the firewall rules on the public load balancers and close every port that nobody can explain",
    "Drop the legacy metrics exporter from every host once the new collector has run for a full week",
];

fn board() -> Arc<super::super::model::doc::SprintDoc> {
    use super::super::model::tests::{issue, label, sample_sprint};
    let mut sprint = sample_sprint();
    for (n, title) in (300..).zip(LONG) {
        let mut it = issue(n, StateKind::Started, Some(date!(2026 - 10 - 12)), Some(2));
        it.title = title.into();
        it.parent_identifier = Some("DEV7-6953".into());
        it.project = Some("Infrastructure".into());
        it.label_ids = vec!["l1".into(), "l2".into()];
        sprint.issues.push(it);
    }
    let base = sample_doc();
    let labels = [
        label("l1", "devops", Some("4cb782")),
        label("l2", "security", Some("5e6ad2")),
    ];
    Arc::new(super::super::model::doc::build_doc(
        sprint,
        &labels,
        base.settings.clone(),
        &base.zone,
        base.now,
    ))
}

fn frame(v: &mut CalendarView, size: Size) -> Option<Port> {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(v.look));
    let _ = ui.simulate([redraw()]);
    let msgs: Vec<Msg> = ui.into_messages().collect();
    let port = msgs.iter().find_map(|m| match m {
        Msg::Scrolled(Pane::Column(0), p) => Some(*p),
        _ => None,
    });
    let mut out = Vec::new();
    for m in msgs {
        out.extend(drain(v.update(m)));
    }
    press(v, out);
    port
}

fn column_height(v: &CalendarView, room: f32) -> f32 {
    let doc = v.model.doc.get().unwrap();
    let heights = size::measure(v.look, doc, room);
    doc.plan.days[0].issues.iter().map(|i| heights[&i.id]).sum()
}

#[test]
fn a_column_on_the_edge_of_its_scroll_bar_settles_and_its_cards_do_not_overlap() {
    let (mut v, _rt) = calendar();
    model(&mut v, M::Action(CalendarAction::Refresh));
    model(
        &mut v,
        M::Loaded {
            generation: 2,
            which: Which::Active,
            result: Ok(board()),
        },
    );
    let width = 1520.0;
    let short = Size::new(width, 1000.0);
    let port = frame(&mut v, short).unwrap();
    assert!(port.content > port.height, "the bar shows: {port:?}");
    let barred = port.width - 2.0 * PAD;
    let bare = barred + crate::kit::scroll::ROOM;
    let (tight, roomy) = (column_height(&v, barred), column_height(&v, bare));
    assert!(
        roomy > tight,
        "the parent goes beside the title at the wider room and halves it: {tight} {roomy}"
    );
    let size = Size::new(width, short.height + tight.midpoint(roomy) - port.height);
    let mut viewport = 0.0;
    let seen: Vec<Option<f32>> = (0..8)
        .map(|_| {
            viewport = frame(&mut v, size).map_or(viewport, |p| p.height);
            v.lists.card_room()
        })
        .collect();
    assert!(
        tight <= viewport && viewport < roomy,
        "the viewport must sit between the two column heights, or nothing is on the edge: \
         {tight} <= {viewport} < {roomy}"
    );
    assert!(
        seen[2..].windows(2).all(|w| w[0] == w[1]),
        "the card room keeps flipping with the scroll bar: {seen:?}"
    );
    let doc = v.model.doc.get().unwrap().clone();
    let key = v.sizes.key.unwrap();
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(v.look));
    let column = list_at(&mut ui, "calendar-col-0");
    let mut bodies = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Container {
            id: Some(id),
            bounds,
            ..
        } = c
            && *id == iced::widget::Id::new(super::super::view::CARD_ID)
            && inside(bounds, column)
        {
            bodies.push(bounds);
        }
        None::<()>
    });
    let monday = &doc.plan.days[0].issues;
    assert_eq!(bodies.len(), monday.len(), "every card in view");
    for (k, (body, issue)) in bodies.iter().zip(monday).enumerate() {
        let want = v.sizes.of(key, &issue.id).unwrap();
        let drawn = body.height + 2.0 * PAD + size::GAP;
        assert!(
            (drawn - want).abs() < 0.5,
            "{}: drawn {drawn}, measured {want}",
            issue.id
        );
        if let Some(next) = bodies.get(k + 1) {
            assert!(
                body.y + body.height + PAD + size::GAP <= next.y - PAD + 0.5,
                "{} runs into the next card: {body:?} {next:?}",
                issue.id
            );
        }
        let room = size::body_room(&doc, issue, key.room());
        assert!(
            (body.width - room).abs() < 1.0,
            "{}: drawn {} wide, measured at {room}",
            issue.id,
            body.width,
        );
    }
}
