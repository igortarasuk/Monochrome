use mono_core::redact::{Action, Match, Rule, builtin_rules};
use zeroize::Zeroizing;

use super::*;

pub(crate) fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/../../tests/fixtures/proxy/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

const SECRET: &str = "acme-token-s3cr3t";

fn vault_rules() -> Rules {
    Rules::compile(
        &builtin_rules(),
        &[("acme".into(), Zeroizing::new(SECRET.to_owned()))],
    )
    .unwrap_or_else(|e| panic!("{e}"))
}

fn planted() -> Vec<u8> {
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let planted = text
        .replacen("hello from acme", &format!("hello from {SECRET}"), 1)
        .replacen("\"echo hello\"", &format!("\"echo {SECRET}\""), 1)
        .replacen(
            "Use the Bash tool",
            &format!("Use {SECRET} the Bash tool"),
            1,
        );
    assert_eq!(planted.matches(SECRET).count(), 3);
    planted.into_bytes()
}

#[test]
fn captured_bodies_without_secrets_go_out_as_they_came() {
    for name in ["messages-first.json", "messages-tools.json"] {
        let body = fixture(name);
        let r = apply(&body, &vault_rules(), None);
        assert!(!r.unparsed, "{name}");
        assert_eq!(r.body, None, "{name}: {:?}", r.hits);
        assert!(
            r.hits.is_empty() && r.denied.is_none(),
            "{name}: {:?}",
            r.hits
        );
        assert_eq!(r.stored, body);
    }
}

#[test]
fn a_planted_secret_is_masked_in_text_tool_result_and_tool_input_only() {
    let body = planted();
    let r = apply(&body, &vault_rules(), Some("widget"));
    let sent = r.body.clone().unwrap_or_default();
    let want = String::from_utf8(body)
        .unwrap_or_default()
        .replace(SECRET, &"*".repeat(32));
    assert_eq!(String::from_utf8(sent.clone()).unwrap_or_default(), want);
    assert_eq!(r.hits.len(), 3, "{:?}", r.hits);
    assert_eq!(r.stored, sent);
    for h in &r.hits {
        assert_eq!(
            &sent[h.hit.start..h.hit.start + h.hit.len],
            "*".repeat(32).as_bytes()
        );
        assert_eq!(h.hit.rule, "vault");
        assert!(h.excerpt.contains("********") && !h.excerpt.contains(SECRET));
    }
    let parts: Vec<(Part, Option<&str>)> = r
        .hits
        .iter()
        .map(|h| (h.part, h.tool_use_id.as_deref()))
        .collect();
    assert_eq!(
        parts,
        [
            (Part::Text, None),
            (Part::ToolUse, Some("toolu_01AcmeBash0000000000001")),
            (Part::ToolResult, Some("toolu_01AcmeRead0000000000002")),
        ]
    );
    let v: serde_json::Value = serde_json::from_slice(&sent).unwrap_or_default();
    assert_eq!(v["messages"].as_array().map(Vec::len), Some(5));
    assert_eq!(r.messages.len(), 5);
    for (s, e) in &r.messages {
        let m: serde_json::Value = serde_json::from_slice(&sent[*s..*e]).unwrap_or_default();
        assert!(
            m["role"].is_string(),
            "{}",
            String::from_utf8_lossy(&sent[*s..*e])
        );
    }
}

#[test]
fn a_rule_narrowed_to_a_tool_and_path_hits_only_that_result() {
    let mut r = Rule::new("read-acme", Match::Literal("hello from acme".into()));
    r.tool = Some("Read".into());
    r.path = Some("/srv/acme/widget/note.txt".into());
    let rules = Rules::compile(&[r], &[]).unwrap_or_else(|e| panic!("{e}"));
    let out = apply(&fixture("messages-tools.json"), &rules, None);
    assert_eq!(out.hits.len(), 1, "{:?}", out.hits);
    assert_eq!(out.hits[0].part, Part::ToolResult);
}

#[test]
fn a_deny_hit_names_its_rule_with_a_masked_excerpt() {
    let mut r = Rule::new("no-acme", Match::Literal(SECRET.into()));
    r.action = Action::Deny;
    let rules = Rules::compile(&[r], &[]).unwrap_or_else(|e| panic!("{e}"));
    let out = apply(&planted(), &rules, None);
    let (rule, excerpt) = out.denied.unwrap_or_default();
    assert_eq!(rule, "no-acme");
    assert!(
        excerpt.contains("****") && !excerpt.contains(SECRET),
        "{excerpt}"
    );
}

#[test]
fn an_allow_hit_is_reported_and_leaves_the_bytes() {
    let mut r = Rule::new("ok", Match::Literal("hello from acme".into()));
    r.action = Action::Allow;
    let rules = Rules::compile(&[r], &[]).unwrap_or_else(|e| panic!("{e}"));
    let body = fixture("messages-tools.json");
    let out = apply(&body, &rules, None);
    assert_eq!(out.body, None);
    assert_eq!(out.hits.len(), 1);
    let h = &out.hits[0].hit;
    assert_eq!(&body[h.start..h.start + h.len], b"hello from acme");
}

#[test]
fn thinking_goes_upstream_unchanged_and_is_masked_only_in_the_stored_copy() {
    let body = format!(
        r#"{{"model":"m","metadata":{{"user_id":"{SECRET}"}},"tools":[{{"name":"t","description":"{SECRET}"}}],"messages":[{{"role":"assistant","content":[{{"type":"thinking","thinking":"{SECRET}","signature":"{SECRET}"}},{{"type":"tool_use","id":"{SECRET}","name":"Bash","input":{{"command":"{SECRET}","id":"{SECRET}"}}}}]}}]}}"#
    );
    let out = apply(body.as_bytes(), &vault_rules(), None);
    let sent = String::from_utf8(out.body.unwrap_or_default()).unwrap_or_default();
    assert_eq!(sent.matches(SECRET).count(), 5, "{sent}");
    assert!(sent.contains(&format!(r#""thinking":"{SECRET}","signature":"{SECRET}""#)));
    assert_eq!(out.thinking_unmasked, 1);
    let stored = String::from_utf8(out.stored).unwrap_or_default();
    assert_eq!(
        stored.matches(SECRET).count(),
        2,
        "signature and id stay: {stored}"
    );
    let parts: Vec<Part> = out.hits.iter().map(|h| h.part).collect();
    assert_eq!(
        parts,
        [
            Part::Other,
            Part::Other,
            Part::Thinking,
            Part::ToolUse,
            Part::ToolUse
        ]
    );
    for h in &out.hits {
        assert!(
            stored.as_bytes()[h.hit.start..h.hit.start + h.hit.len]
                .iter()
                .all(|b| *b == b'*')
        );
    }
}

#[test]
fn system_strings_and_string_content_are_masked() {
    let bs = char::from(92);
    let body = format!(
        r#"{{"system":"a {SECRET}","messages":[{{"role":"user","content":"b {SECRET}"}},{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t","content":[{{"type":"text","text":"c{bs}u00e9\n{SECRET}"}}]}}]}}]}}"#
    );
    let out = apply(body.as_bytes(), &vault_rules(), None);
    let sent = out.body.unwrap_or_default();
    assert!(!String::from_utf8_lossy(&sent).contains(SECRET));
    assert_eq!(out.stored, sent);
    let parts: Vec<Part> = out.hits.iter().map(|h| h.part).collect();
    assert_eq!(parts, [Part::System, Part::Text, Part::ToolResult]);
    for h in &out.hits {
        assert!(
            sent[h.hit.start..h.hit.start + h.hit.len]
                .iter()
                .all(|b| *b == b'*')
        );
    }
}

#[test]
fn a_body_that_is_not_json_is_unparsed() {
    for bad in [
        &b"not json"[..],
        b"{\"a\":",
        b"{\"a\":1}x",
        b"[1,]",
        b"{\"a\":tru}",
    ] {
        let out = apply(bad, &vault_rules(), None);
        assert!(
            out.unparsed && out.body.is_none() && out.stored.is_empty(),
            "{bad:?}"
        );
    }
    let deep = format!("{}{}", "[".repeat(DEPTH_MAX + 2), "]".repeat(DEPTH_MAX + 2));
    assert!(apply(deep.as_bytes(), &vault_rules(), None).unparsed);
}

#[test]
fn a_lone_surrogate_beside_a_secret_never_lets_it_through() {
    let bs = char::from(92);
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let planted = text.replacen(
        "hello from acme",
        &format!("cut here {bs}ud83d {SECRET} after"),
        1,
    );
    assert!(serde_json::from_str::<serde_json::Value>(&planted).is_err());
    let out = apply(planted.as_bytes(), &vault_rules(), None);
    assert!(!out.unparsed);
    let sent = String::from_utf8(out.body.unwrap_or_default()).unwrap_or_default();
    assert!(
        !sent.contains(SECRET) && sent.contains(&format!("{bs}ud83d ****")),
        "{sent}"
    );
    assert!(!String::from_utf8_lossy(&out.stored).contains(SECRET));
}

#[test]
fn a_string_that_does_not_decode_is_masked_whole() {
    let mut body = br#"{"messages":[{"role":"user","content":"ab"#.to_vec();
    body.extend_from_slice(&[0xff, 0xfe]);
    body.extend_from_slice(br#"cd"}]}"#);
    let out = apply(&body, &vault_rules(), None);
    let sent = out.body.unwrap_or_default();
    assert_eq!(
        sent,
        br#"{"messages":[{"role":"user","content":"********"}]}"#
    );
    assert_eq!(out.hits[0].hit.rule, UNREADABLE);
}

#[test]
fn escapes_decode_and_map_back_to_their_raw_offsets() {
    let bs = char::from(92);
    let raw = format!("a{bs}nb{bs}u00e9{bs}ud83d{bs}ude00{bs}ud83dz{bs}q");
    let d = decode(raw.as_bytes()).unwrap_or_else(|| panic!("decodes"));
    assert_eq!(d.text, format!("a\nbé😀{bs}ud83dzq"));
    assert_eq!(d.raw_at(1, false), 1);
    assert_eq!(d.raw_at(2, false), 3);
    assert_eq!(d.raw_at(3, false), 4);
    let lone = d.text.find(bs).unwrap_or_default();
    assert_eq!(
        d.raw_at(lone + 2, false),
        d.raw_at(lone, false),
        "snaps to the start"
    );
    assert_eq!(
        d.raw_at(lone + 2, true),
        d.raw_at(lone + 6, false),
        "or to the end"
    );
    assert!(decode(&[0xff]).is_none());
    assert_eq!(decode(b"x\\").map(|d| d.text), Some("x\\".into()));
}

#[test]
fn an_excerpt_is_forty_characters_around_the_hit() {
    let text = format!("{}{}{}", "a".repeat(50), "********", "b".repeat(50));
    let e = excerpt(&text, 50, 8);
    assert_eq!(e.chars().count(), 40);
    assert!(e.contains("********"));
    assert_eq!(excerpt("x\ny", 0, 1), "x y");
}

#[test]
fn a_sensitive_read_or_shell_reader_loses_every_value_upstream() {
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let body = text
        .replacen("/srv/acme/widget/note.txt", "/srv/acme/widget/.env", 1)
        .replacen(r"1\thello from acme\n2\t", r"1\tAPP_MODE=fast\n2\t", 1)
        .replacen("\"echo hello\"", "\"cat -n config/.env.local\"", 1)
        .replacen("\"content\":\"hello\"", "\"content\":\"COLOR=teal\"", 1);
    assert!(body.contains("APP_MODE=fast") && body.contains("COLOR=teal"));
    let r = apply(body.as_bytes(), &vault_rules(), None);
    let sent = String::from_utf8(r.body.unwrap_or_default()).unwrap_or_default();
    assert!(sent.contains("APP_MODE=********"), "{sent}");
    assert!(sent.contains("COLOR=********"), "{sent}");
    assert!(
        r.hits
            .iter()
            .any(|h| h.hit.rule == "file-values" && h.part == Part::ToolResult)
    );
    let plain = text.replacen(r"1\thello from acme\n2\t", r"1\tAPP_MODE=fast\n2\t", 1);
    let r = apply(plain.as_bytes(), &vault_rules(), None);
    assert_eq!(r.body, None);
}

#[test]
fn a_value_masked_late_in_a_body_is_masked_early_too_and_next_time() {
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let secret = "qmzrkxtw4plovezu";
    let body = text
        .replacen("hello from acme", &format!("bare {secret}"), 1)
        .replacen(
            "\"content\":\"hello\"",
            &format!("\"content\":\"password={secret}\""),
            1,
        );
    assert_eq!(body.matches("kxtw").count(), 2);
    let mut bash = mono_core::redact::Rule::new(
        "q",
        mono_core::redact::Match::Pattern("qmzrkxtw[0-9a-z]+".into()),
    );
    bash.tool = Some("Bash".into());
    let mut list = builtin_rules();
    list.insert(0, bash);
    let rules = Rules::compile(&list, &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering();
    let r = apply(body.as_bytes(), &rules, None);
    let sent = String::from_utf8(r.body.unwrap_or_default()).unwrap_or_default();
    assert!(!sent.contains("kxtw"), "{sent}");
    assert!(!String::from_utf8_lossy(&r.stored).contains("kxtw"));
    let next = text.replacen("hello from acme", &format!("again {secret}"), 1);
    let r = apply(next.as_bytes(), &rules, None);
    let sent = String::from_utf8(r.body.unwrap_or_default()).unwrap_or_default();
    assert!(!sent.contains("kxtw") && r.hits.iter().any(|h| h.hit.rule == "memory"));
}

fn with_image() -> (Vec<u8>, String) {
    let captured = include_str!("../../../../../tests/fixtures/claude/image-message.jsonl");
    let block: serde_json::Value = captured
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find_map(|v| {
            let b = v["message"]["content"][0]["content"][0].clone();
            (b["type"] == "image").then_some(b)
        })
        .expect("the capture holds an image block");
    let data = block["source"]["data"].as_str().unwrap().to_owned();
    let mut body: serde_json::Value =
        serde_json::from_slice(&fixture("messages-first.json")).unwrap();
    let said = serde_json::json!({ "type": "text", "text": format!("look: {SECRET}") });
    body["messages"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({ "role": "user", "content": [block, said] }));
    (serde_json::to_vec(&body).unwrap(), data)
}

#[test]
fn an_image_goes_upstream_and_into_the_archive_untouched() {
    let (body, data) = with_image();
    let r = apply(&body, &vault_rules(), None);
    assert!(!r.unparsed);
    let sent = String::from_utf8(r.body.clone().expect("the secret beside it is masked")).unwrap();
    assert!(!sent.contains(SECRET), "the text is masked");
    assert!(sent.contains(&data), "the image is not touched");
    let stored = String::from_utf8(r.stored).unwrap();
    assert!(!stored.contains(SECRET));
    assert!(stored.contains(&data), "the archive keeps the image whole");
    let back: serde_json::Value = serde_json::from_str(&sent).unwrap();
    let last = back["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["content"][0]["source"]["data"], data);
}

#[test]
fn the_gateway_sends_the_home_folder_as_a_tilde_and_keeps_the_session_folder() {
    let gate =
        crate::policy::Gatekeeper::new(None).with_home(mono_core::redact::Home::new("/home/dev"));
    let live = gate
        .set_rules("s-home", builtin_rules(), Vec::new(), Vec::new())
        .unwrap_or_else(|e| panic!("{e}"));
    gate.keep_whole("s-home", &["/srv/acme/widget".to_owned()])
        .unwrap_or_else(|e| panic!("{e}"));
    let rules = crate::proxy::current(&live);
    let body = fixture("messages-tools.json");
    let out = apply(&body, &rules, None);
    let sent = String::from_utf8(out.body.clone().unwrap_or_default()).unwrap_or_default();
    assert!(
        !sent.contains("/home/dev"),
        "home left in the upstream body"
    );
    assert!(sent.contains("~/.claude/CLAUDE.md"));
    assert!(sent.contains("~/.claude/projects/-srv-acme-widget/memory/"));
    assert!(sent.contains("/srv/acme/widget/note.txt"));
    assert!(serde_json::from_str::<serde_json::Value>(&sent).is_ok());
    let stored = String::from_utf8(out.stored.clone()).unwrap_or_default();
    assert!(
        !stored.contains("/home/dev"),
        "home left in the stored body"
    );
    let homes: Vec<&BodyHit> = out
        .hits
        .iter()
        .filter(|h| h.hit.rule == mono_core::redact::HOME_RULE)
        .collect();
    assert!(!homes.is_empty());
    assert!(
        homes
            .iter()
            .all(|h| h.hit.len == 1 && &sent[h.hit.start..=h.hit.start] == "~")
    );
}
