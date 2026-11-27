use super::*;

const SENT: &str = include_str!("../../../../../../tests/fixtures/proxy/messages-tools.json");

#[test]
fn the_ttl_is_read_from_every_cache_mark_and_the_shortest_wins() {
    assert_eq!(
        ttl_of(SENT),
        Some(Ttl::OneHour),
        "Claude Code 2.1.309 sends 1h"
    );
    let stored = serde_json::json!({ "body": SENT }).to_string();
    assert!(stored.contains("\\\"cache_control\\\""));
    assert_eq!(ttl_of(&stored), Some(Ttl::OneHour), "as kept in a payload");
    let mixed = SENT.replacen("\"ttl\":\"1h\"", "\"ttl\":\"5m\"", 1);
    assert_eq!(ttl_of(&mixed), Some(Ttl::FiveMinutes));
    let bare = SENT.replace(",\"ttl\":\"1h\"", "");
    assert_eq!(ttl_of(&bare), Some(Ttl::FiveMinutes), "the API default");
    let none = SENT.replace(
        ",\"cache_control\":{\"type\":\"ephemeral\",\"ttl\":\"1h\"}",
        "",
    );
    assert_eq!(ttl_of(&none), None);
    let odd = SENT.replace("\"ttl\":\"1h\"", "\"ttl\":\"2d\"");
    assert_eq!(ttl_of(&odd), None, "an unknown word is no countdown");
}

#[test]
fn a_mark_quoted_inside_a_message_is_not_a_mark() {
    let said =
        r#"{"messages":[{"role":"user","content":"paste: \"cache_control\":{\"ttl\":\"1h\"}"}]}"#;
    let stored = serde_json::json!({ "body": said }).to_string();
    assert_eq!(ttl_of(&stored), None);
}

#[test]
fn durations_are_the_api_ones() {
    assert_eq!(Ttl::FiveMinutes.duration(), time::Duration::minutes(5));
    assert_eq!(Ttl::OneHour.duration(), time::Duration::hours(1));
}
