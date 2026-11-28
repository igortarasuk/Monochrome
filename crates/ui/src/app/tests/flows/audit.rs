use super::*;
use crate::views::audit::model::Msg as AuditMsg;
use crate::views::audit::rules::Msg as RulesMsg;
use crate::views::audit::shape::Section as AuditSection;
use crate::wiring::Trust;

fn stored(f: &Flow) -> Vec<mono_core::redact::Rule> {
    let settings = mono_core::settings::Settings::open_at(&f.fx.db()).unwrap();
    let scope = f
        .app
        .pages
        .audit
        .model
        .rules()
        .scope()
        .map_or(Scope::Global, Scope::Repo);
    mono_core::settings::SessionAudit::load(&settings, &scope)
        .unwrap()
        .rules
}

fn rules_msg(m: RulesMsg) -> Message {
    Message::Page(pages::Msg::Audit(AuditMsg::Rules(m).into()))
}

#[test]
fn flow_two_rules_toggled_faster_than_a_write_are_both_on_disk() {
    let mut f = Flow::start(|_| {});
    f.press(Message::Run(Action::OpenPage(Page::Audit)));
    f.press(Message::Page(pages::Msg::Audit(
        AuditMsg::Section(AuditSection::Rules).into(),
    )));
    let page = f.app.pages.audit.model.rules();
    assert_eq!(page.loaded(), Some(&Ok(())), "the list is read");
    let before: Vec<bool> = page.rules().iter().map(|r| r.enabled).collect();
    assert!(before.len() >= 2, "{before:?}");
    assert!(f.sees(page.rules()[0].id.as_str()));
    f.send(rules_msg(RulesMsg::Toggle(0)));
    f.send(rules_msg(RulesMsg::Toggle(1)));
    f.settle();
    let page = f.app.pages.audit.model.rules();
    let shown: Vec<bool> = page.rules().iter().map(|r| r.enabled).collect();
    assert_eq!(shown[..2], [!before[0], !before[1]], "the page shows both");
    assert_eq!(page.status(), Some(&Ok("Saved".into())));
    let disk: Vec<bool> = stored(&f).iter().map(|r| r.enabled).collect();
    assert_eq!(disk, shown, "the disk holds both");
}

fn redraw(f: &mut Flow) {
    let msgs: Vec<Message> = {
        let mut ui = f.ui();
        let _ = ui.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
            Instant::now(),
        ))]);
        ui.into_messages().collect()
    };
    for m in msgs {
        f.send(m);
    }
    f.settle();
}

#[test]
fn flow_a_stored_request_shows_key_rows_full_screen_and_esc_returns() {
    use crate::views::audit::model::Pane;
    use mono_agents::audit::{AuditStore, Entry, Kind, Source};
    let mut f = Flow::start(|_| {});
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let long = "word ".repeat(120);
    let body = format!(
        r#"{{"model":"m","metadata":{{"user_id":"{{\"device_id\":\"****************\"}}"}},"system":"{long}"}}"#
    );
    let at = str::find(&body, "****************").unwrap();
    let payload = serde_json::json!({
        "method": "POST",
        "path": "/v1/messages",
        "body": body,
        "hits": [{"rule": "assign", "action": "mask", "start": at, "len": 16,
            "class": 16, "part": "text"}],
    });
    let mut req = Entry::new(Kind::Request, "agent", "POST /v1/messages", "allowed")
        .with_source(Source::Proxy);
    req.session = Some("0192f0a0-0000-7000-8000-000000000000".into());
    req.payload = Some(payload.to_string());
    let id = store.append(req).unwrap();
    store.flush().unwrap();
    f.app.pages.audit = crate::views::audit::AuditView::new(
        f.app.pool.clone(),
        Trust::audited(Some(store)),
        Some(f.fx.db()),
        mono_core::zone::LocalZone::utc(),
    );
    f.press(Message::Run(Action::OpenPage(Page::Audit)));
    f.press(Message::Page(pages::Msg::Audit(
        AuditMsg::Section(AuditSection::Gateway).into(),
    )));
    f.press(Message::Page(pages::Msg::Audit(AuditMsg::Press(id).into())));
    redraw(&mut f);
    for text in ["model", "metadata", "user_id", "device_id"] {
        assert!(f.sees(text), "{text} is drawn");
    }
    let changed = iced::widget::Id::new(crate::views::audit::BLOCK_IDS[2]);
    assert!(f.sees(changed.clone()));
    f.click(iced::widget::Id::new(crate::views::audit::EXPAND_IDS[1]));
    let full = f.app.pages.audit.model.selected().and_then(|s| s.full);
    assert_eq!(full, Some(Pane::Sent));
    assert!(f.sees(iced::widget::Id::new(crate::views::audit::FULL_ID)));
    assert!(!f.sees(changed.clone()), "the blocks are under it");
    redraw(&mut f);
    assert!(
        f.app.pages.audit.full_wraps() > 0,
        "the long line wraps at the page's width"
    );
    assert!(f.sees("device_id"), "the same rows");
    assert!(
        f.sees(crate::views::audit::doc::EMBEDDED),
        "marked as embedded"
    );
    f.press(Message::Run(Action::CloseOverlay));
    assert_eq!(
        f.app.pages.audit.model.selected().and_then(|s| s.full),
        None
    );
    assert!(!f.sees(iced::widget::Id::new(crate::views::audit::FULL_ID)));
    assert!(f.sees(changed));
}
