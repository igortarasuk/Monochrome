use mono_core::domain::SkillId;
use mono_sync::share::Masked;

use super::*;

fn preview(team: bool, preselected: Choice) -> Preview {
    let bytes = "monochrome-share/v1\nkind: record\n---\nurl postgres://app:SECRETPW@db/app\nend\n";
    let start = bytes.find("SECRETPW").unwrap();
    Preview {
        item: Item::Note(1),
        bytes: bytes.replace("SECRETPW", "********"),
        masked: vec![Masked {
            start,
            len: 8,
            rule: "url-password".into(),
        }],
        denied: None,
        team_allowed: team,
        team: team.then(|| "team:acme".to_owned()),
        team_denied: (!team).then_some(TeamDenied::NoteMine),
        preselected,
        reason: "its session committed limits.rs in 9c41e2a".into(),
    }
}

fn card(p: Preview, joined: bool) -> Card {
    let mut c = Card::new(p.item.clone(), RepoId::new());
    c.loaded = Some(Ok(Arc::new(Loaded { preview: p, joined })));
    c
}

#[test]
fn a_tenant_names_its_badge() {
    assert_eq!(Badge::of("personal:dev"), Badge::MyDevices);
    assert_eq!(Badge::of("team:acme"), Badge::Team);
    assert_eq!(Badge::Team.word(), TEAM);
}

#[test]
fn the_preselected_destination_holds_until_the_engineer_picks_and_team_needs_a_team() {
    let mut c = card(preview(true, Choice::Team), true);
    assert_eq!(c.choice(), Choice::Team);
    assert_eq!(c.dest(), Some(Dest::Team("team:acme".into())));
    c.pick(Choice::MyDevices);
    assert_eq!(c.dest(), Some(Dest::MyDevices));
    let (item, dest, seen) = c.sendable().unwrap();
    assert_eq!((item, dest), (Item::Note(1), Dest::MyDevices));
    assert!(seen.contains("********") && !seen.contains("SECRETPW"));
    let mut p = preview(true, Choice::Team);
    p.team = None;
    p.team_denied = Some(TeamDenied::NoTeam);
    let lone = card(p, true);
    assert_eq!(lone.dest(), Some(Dest::MyDevices), "no team: My devices");
    assert_eq!(
        shut_line(&lone.ready().unwrap().preview).as_deref(),
        Some("Team: this project has no team")
    );
    let note = card(preview(false, Choice::MyDevices), true);
    assert_eq!(
        shut_line(&note.ready().unwrap().preview).as_deref(),
        Some(TEAM_GLOBAL_ONLY)
    );
    assert_eq!(shut_line(&preview(true, Choice::Team)), None);
    let away = card(preview(true, Choice::MyDevices), false);
    assert_eq!(away.dest(), None, "not joined: nothing to send");
}

#[test]
fn a_note_keeps_team_shut_and_a_denied_text_sends_nothing() {
    let mut c = card(preview(false, Choice::MyDevices), true);
    c.pick(Choice::Team);
    assert_eq!(c.choice(), Choice::MyDevices, "AT1: Team is shut");
    let mut p = preview(true, Choice::MyDevices);
    p.denied = Some("pk-block".into());
    assert_eq!(card(p, true).sendable(), None);
}

#[test]
fn the_card_steps_pick_confirm_once_and_cancel() {
    let mut c = Some(card(preview(true, Choice::Team), true));
    let mut busy = false;
    assert_eq!(
        step(&mut c, &mut busy, CardMsg::Pick(Choice::MyDevices)),
        None
    );
    let sent = step(&mut c, &mut busy, CardMsg::Confirm).unwrap();
    assert_eq!(sent.dest, Dest::MyDevices);
    assert!(busy);
    assert_eq!(step(&mut c, &mut busy, CardMsg::Confirm), None, "busy");
    assert_eq!(step(&mut c, &mut busy, CardMsg::Cancel), None);
    assert!(c.is_none());
    let mut c = Some(Card::new(Item::Skill(SkillId::new()), RepoId::new()));
    let wrong = Item::Note(9);
    previewed(&mut c, &wrong, Err("x".into()));
    assert!(
        c.as_ref().unwrap().loaded.is_none(),
        "another item's preview"
    );
}

#[test]
fn masked_spans_are_tinted_in_the_bytes_and_listed_with_their_rule() {
    let p = preview(true, Choice::Team);
    assert_eq!(
        mask_lines(&p),
        [("********".to_owned(), "url-password".to_owned())]
    );
    let lines = byte_lines(&p);
    assert_eq!(lines.len(), 5);
    assert_eq!(
        lines[3],
        [
            ("url postgres://app:".to_owned(), false),
            ("********".to_owned(), true),
            ("@db/app".to_owned(), false)
        ]
    );
    let l = Look::DEFAULT;
    let c = card(p, true);
    let mut ui = crate::testing::simulator(super::card(l, &c, false, |m| m));
    for want in [
        TITLE,
        MY_DEVICES,
        TEAM,
        EXACT,
        "preselected · Team: its session committed limits.rs in 9c41e2a",
        "Share to Team",
    ] {
        assert!(ui.find(want).is_ok(), "{want}");
    }
    ui.click(MY_DEVICES).unwrap();
    ui.click("Share to Team").unwrap();
    let sent: Vec<CardMsg> = ui.into_messages().collect();
    assert_eq!(sent, [CardMsg::Pick(Choice::MyDevices), CardMsg::Confirm]);
}

#[test]
fn a_note_card_says_team_takes_global_memory_only_and_unjoined_points_to_settings() {
    let l = Look::DEFAULT;
    let c = card(preview(false, Choice::MyDevices), false);
    let mut ui = crate::testing::simulator(super::card(l, &c, false, |m| m));
    assert!(ui.find(TEAM_GLOBAL_ONLY).is_ok() && ui.find(NOT_JOINED).is_ok());
    let _ = ui.click("Share to My devices");
    assert!(ui.into_messages().next().is_none(), "nothing to send");
}

#[test]
fn marks_join_incoming_tenants_with_this_devices_live_shares() {
    let store = Store::open_in_memory().unwrap();
    let incoming = vec![(
        "a".to_owned(),
        tenancy::Mark {
            tenant: "team:acme".into(),
            origin: Some("alex · desktop-19c2".into()),
        },
    )];
    let out = shares::Out {
        tenant: "personal:dev".into(),
        item_kind: "note".into(),
        item_key: "b".into(),
        body: "x".into(),
    };
    let now = time::OffsetDateTime::now_utc();
    let id = shares::record_out(store.conn(), &out, now).unwrap();
    let gone = shares::record_out(
        store.conn(),
        &shares::Out {
            item_key: "c".into(),
            ..out
        },
        now,
    )
    .unwrap();
    shares::retract_out(store.conn(), &gone, now).unwrap();
    let m = marks(&store, "note", incoming).unwrap();
    assert_eq!(m["a"].badge, Some(Badge::Team));
    assert!(m["a"].foreign());
    assert_eq!(m["b"].badge, Some(Badge::MyDevices));
    assert_eq!(m["b"].shares, [id]);
    assert!(!m.contains_key("c"), "retracted");
    assert!(marks(&store, "skill", Vec::new()).unwrap().is_empty());
}

#[test]
fn the_destinations_sit_in_one_framed_group_each_with_its_icon() {
    let l = Look::DEFAULT;
    let group = segments(
        l,
        [
            (Badge::MyDevices, false, Some(1u8)),
            (Badge::Team, true, None),
        ],
    );
    let framed = container(group).id("seg");
    let mut ui = crate::testing::simulator(framed);
    let frame = ui.find(iced::widget::Id::new("seg")).unwrap().bounds();
    let mine = ui.find(MY_DEVICES).unwrap().bounds();
    let team = ui.find(TEAM).unwrap().bounds();
    let laptop = ui.find(Ui::Laptop.glyph().to_string()).unwrap().bounds();
    let users = ui.find(Ui::Users.glyph().to_string()).unwrap().bounds();
    assert!(laptop.x + laptop.width <= mine.x && mine.x + mine.width < users.x);
    assert!(users.x + users.width <= team.x, "icon before its word");
    assert!(
        frame.x + SEG_PAD <= laptop.x && team.x + team.width + SEG_PAD <= frame.x + frame.width
    );
    assert!(
        (frame.height - (l.ctrl() - 6.0 + 2.0 * SEG_PAD)).abs() < 1.0,
        "{frame:?}"
    );
    ui.click(MY_DEVICES).unwrap();
    let _ = ui.click(TEAM);
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1]);
}

#[test]
fn the_vector_line_folds_to_its_size_and_model_and_opens_to_the_exact_bytes() {
    let b64 = "AAAAAAAAAAAAAAAAAAAAAA==";
    let bytes = format!(
        "monochrome-share/v1\nkind: record\nvector-model: bge-m3\nvector: {b64}\n---\n- [note] plain\n"
    );
    let p = Preview {
        bytes,
        masked: Vec::new(),
        ..preview(true, Choice::Team)
    };
    let v = p.vector().unwrap();
    assert_eq!(vector_word(&v), "vector: 4 floats, model bge-m3");
    let full = format!("vector: {b64}");
    let words = |open| -> Vec<String> {
        shown_lines(&p, open)
            .into_iter()
            .map(|s| match s {
                Shown::Fold(w) | Shown::Unfold(w) => w,
                Shown::Bytes(b) => b.into_iter().map(|(t, _)| t).collect(),
            })
            .collect()
    };
    let shut = words(false);
    assert!(shut.contains(&"▸ vector: 4 floats, model bge-m3".to_owned()));
    assert!(!shut.contains(&full), "folded");
    assert!(
        shut.contains(&"vector-model: bge-m3".to_owned()),
        "other lines stay"
    );
    let open = words(true);
    let at = open
        .iter()
        .position(|w| w == "▾ vector: 4 floats, model bge-m3");
    assert_eq!(
        at.map(|i| &open[i + 1]),
        Some(&full),
        "the exact bytes under it"
    );
    let l = Look::DEFAULT;
    let mut c = card(p, true);
    {
        let mut ui = crate::testing::simulator(super::card(l, &c, false, |m| m));
        ui.click("▸ vector: 4 floats, model bge-m3").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [CardMsg::Vector]);
    }
    let mut opened = Some(c.clone());
    let mut busy = false;
    assert_eq!(step(&mut opened, &mut busy, CardMsg::Vector), None);
    c = opened.unwrap();
    assert!(c.vector_open);
    let mut ui = crate::testing::simulator(super::card(l, &c, false, |m| m));
    ui.click("▾ vector: 4 floats, model bge-m3").unwrap();
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [CardMsg::Vector]);
    assert_eq!(
        c.sendable().map(|s| s.2.contains(&full)),
        Some(true),
        "what leaves is unchanged"
    );
}
