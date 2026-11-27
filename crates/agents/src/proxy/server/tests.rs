use mono_core::redact::{Action, Hit};

use super::*;
use crate::proxy::rewrite::Part;

fn hit(start: usize) -> BodyHit {
    BodyHit {
        hit: Hit {
            rule: "r".into(),
            action: Action::Mask,
            start,
            len: 2,
            class: 8,
        },
        part: Part::Text,
        tool_use_id: None,
        excerpt: String::new(),
    }
}

#[test]
fn shared_leading_messages_are_omitted_and_hits_shifted() {
    let body = br#"{"messages":[{"a":1},{"b":2},{"c":3}],"x":1}"#;
    let messages = vec![(13, 20), (21, 28), (29, 36)];
    let digests: Vec<[u8; 32]> = messages
        .iter()
        .map(|(s, e)| sha2::Sha256::digest(&body[*s..*e]).into())
        .collect();
    let prev = Prev {
        digests: digests[..2].to_vec(),
        event: Some(7),
    };
    let hits = [hit(14), hit(30), hit(40)];
    let (stored, kept, omitted) = omit(body, &messages, &hits, &prev, &digests);
    assert_eq!(
        String::from_utf8_lossy(&stored),
        r#"{"messages":[{"c":3}],"x":1}"#
    );
    assert_eq!(omitted, Some((2, 7)));
    let starts: Vec<usize> = kept.iter().map(|h| h.hit.start).collect();
    assert_eq!(starts, [14, 24]);
    let all_same = Prev {
        digests: digests.clone(),
        event: Some(8),
    };
    let (stored, _, omitted) = omit(body, &messages, &[], &all_same, &digests);
    assert_eq!(String::from_utf8_lossy(&stored), r#"{"messages":[],"x":1}"#);
    assert_eq!(omitted, Some((3, 8)));
    let first = Prev::default();
    let (stored, kept, omitted) = omit(body, &messages, &hits, &first, &digests);
    assert_eq!(
        (stored.as_slice(), kept.len(), omitted),
        (&body[..], 3, None)
    );
}

#[test]
fn the_target_joins_the_upstream_and_the_path() {
    let t = |u: &str, p: &str| target(u, p).map(|u| u.to_string()).unwrap_or_default();
    assert_eq!(
        t("https://api.example.com", "/v1/messages?beta=true"),
        "https://api.example.com/v1/messages?beta=true"
    );
    assert_eq!(
        t("https://gw.example.com/anthropic/", "/v1/models"),
        "https://gw.example.com/anthropic/v1/models"
    );
    assert!(target("not a url", "/x").is_err());
}

#[test]
fn hop_headers_and_host_stay_and_a_new_length_is_set() {
    let mut from = HeaderMap::new();
    for (k, v) in [
        ("host", "127.0.0.1:1"),
        ("connection", "keep-alive"),
        ("authorization", "Bearer acme-token-1"),
        ("content-length", "10"),
        ("x-app", "cli"),
    ] {
        from.append(
            header::HeaderName::from_static(k),
            header::HeaderValue::from_static(v),
        );
    }
    let mut to = HeaderMap::new();
    forward_headers(&from, &mut to, Some(42));
    let names: Vec<&str> = to.keys().map(header::HeaderName::as_str).collect();
    assert_eq!(names, ["authorization", "x-app", "content-length"]);
    assert_eq!(to["authorization"], "Bearer acme-token-1");
    assert_eq!(to["content-length"], "42");
    let mut kept = HeaderMap::new();
    forward_headers(&from, &mut kept, None);
    assert_eq!(kept["content-length"], "10");
}
