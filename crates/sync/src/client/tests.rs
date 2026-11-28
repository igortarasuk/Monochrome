use super::*;

#[test]
fn a_reason_from_the_server_is_carried_as_the_variant() {
    let body = br#"{"error":"whatever","reason":"other_profile"}"#;
    assert_eq!(refused(403, body).reason(), Some(Reason::OtherProfile));
}

#[test]
fn a_reason_from_a_newer_server_is_unknown_not_a_failure_to_read() {
    let body = br#"{"error":"new","reason":"something_later"}"#;
    assert_eq!(refused(403, body).reason(), Some(Reason::Unknown));
}

#[test]
fn an_old_server_sends_only_the_text_and_the_client_still_knows_it() {
    let body = format!(r#"{{"error":"{}"}}"#, Reason::OtherProfile.text());
    assert_eq!(
        refused(403, body.as_bytes()).reason(),
        Some(Reason::OtherProfile)
    );
    assert_eq!(
        refused(403, br#"{"error":"no such tenant"}"#).reason(),
        None
    );
    assert_eq!(refused(502, b"bad gateway").reason(), None);
}

#[test]
fn a_refusal_without_a_reason_serialises_as_the_old_shape() {
    let r = Refusal {
        error: "x".into(),
        reason: None,
    };
    assert_eq!(serde_json::to_string(&r).unwrap(), r#"{"error":"x"}"#);
}
