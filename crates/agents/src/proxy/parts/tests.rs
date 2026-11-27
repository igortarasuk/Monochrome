use super::*;
use crate::proxy::rewrite::tests::fixture;

#[test]
fn the_captured_requests_split_into_system_tools_and_messages() {
    for name in ["messages-first.json", "messages-tools.json"] {
        let body = fixture(name);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let p = of(&body).unwrap();
        for (key, start, end) in spans(&body) {
            let part: serde_json::Value = serde_json::from_slice(&body[start..end]).unwrap();
            assert_eq!(part, v[key.as_str()], "{name}: {key}");
        }
        assert_eq!((p.system, p.tools), (12_774, 5_407), "{name}");
        assert!(p.messages > 3_000 && p.system + p.tools + p.messages < body.len());
    }
    assert_eq!(of(&fixture("messages-first.json")).unwrap().messages, 3_004);
    assert_eq!(of(&fixture("messages-tools.json")).unwrap().messages, 3_867);
}

#[test]
fn the_cache_ends_after_the_last_cache_control_block() {
    let body = fixture("messages-tools.json");
    let p = of(&body).unwrap();
    let end = p.cache_end.unwrap();
    let at = body
        .windows(15)
        .rposition(|w| w == b"\"cache_control\"")
        .unwrap();
    assert!(end > at, "the end is past the marker");
    assert_eq!(body[end - 1], b'}', "it closes the carrying object");
    assert!(
        of(br#"{"system":"x","tools":[],"messages":[]}"#)
            .unwrap()
            .cache_end
            .is_none()
    );
}

#[test]
fn a_body_that_is_not_an_object_has_no_parts() {
    assert_eq!(of(b"[1,2]"), None);
    assert_eq!(of(b"{\"a\":"), None);
    assert_eq!(of(b""), None);
    let tight = of(br#"{ "system" : "a\"b", "tools":[ ], "messages":[{"x":1}] }"#).unwrap();
    assert_eq!((tight.system, tight.tools, tight.messages), (6, 3, 9));
}

#[test]
fn the_cached_prefix_is_tools_and_system_in_api_order() {
    let p = of(&fixture("messages-tools.json")).unwrap();
    assert_eq!(p.cached, Some(5_407 + 12_774));
    assert_eq!(p.cached, Some(18_181));
    assert_eq!(p.system + p.tools + p.messages, 22_048);
    let first = of(&fixture("messages-first.json")).unwrap();
    assert!(
        first
            .cached
            .is_some_and(|c| c <= first.tools + first.system)
    );
    let mid =
        br#"{"tools":[{"a":1}],"system":[{"t":"x","cache_control":{}},{"t":"y"}],"messages":[]}"#;
    let m = of(mid).unwrap();
    let tools = br#"[{"a":1}]"#.len();
    assert_eq!(
        m.cached,
        Some(tools + br#"[{"t":"x","cache_control":{}}"#.len())
    );
    let tail = br#"{"tools":[],"system":[{"t":"x"}],"messages":[{"c":[{"cache_control":{}}]}]}"#;
    assert_eq!(of(tail).unwrap().cached, None);
}
