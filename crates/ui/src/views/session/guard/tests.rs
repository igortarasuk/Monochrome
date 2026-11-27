use super::*;

const PW: &str = "qmzr&*Kxtwplo4ve;u31%*";

fn found(text: &str) -> Vec<Finding> {
    scan(Rules::builtin(), text)
}

#[test]
fn a_token_assignment_is_found_and_plain_prose_is_not() {
    let text = format!("- `TOKEN={PW}`, ťóþťó");
    let f = found(&text);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(&text[f[0].start..f[0].end], PW);
    assert!(found("please fix the failing test in widget.rs").is_empty());
}

#[test]
fn masked_and_referenced_texts_never_hold_the_value() {
    let text = format!("TOKEN={PW} and again password={PW} and API_KEY=Other-77-key");
    let f = found(&text);
    assert_eq!(distinct(&text, &f), [PW, "Other-77-key"]);
    let m = masked(&text, &f);
    assert!(!m.contains("Kxtw") && m.contains("TOKEN=*"), "{m}");
    let names = vec![
        "COMPOSER_SECRET_1".to_owned(),
        "COMPOSER_SECRET_2".to_owned(),
    ];
    let r = referenced(&text, &f, &names);
    assert_eq!(
        r,
        "TOKEN=$COMPOSER_SECRET_1 and again password=$COMPOSER_SECRET_1 and API_KEY=$COMPOSER_SECRET_2"
    );
    assert_eq!(referenced("x", &[], &[]), "x");
}

#[test]
fn the_guard_goes_scan_card_store_and_back_on_failure() {
    let mut g = Guards::default();
    let text = format!("TOKEN={PW}");
    assert!(g.scan(1, &text));
    assert!(!g.scan(1, &text), "one at a time");
    assert_eq!(g.scanned(1, "other", sent(None, None, "other")), None);
    assert_eq!(g.scanned(1, &text, sent(None, None, &text)), None);
    assert!(matches!(g.get(1), Some(Guard::Asking { .. })));
    assert_eq!(g.store(1), Some(vec![PW.to_owned()]));
    assert!(matches!(g.get(1), Some(Guard::Storing { .. })));
    assert_eq!(g.send_masked(1), None, "not while storing");
    assert_eq!(g.stored(1, Err("the vault is not open".into())), None);
    assert_eq!(g.failure(1), Some("the vault is not open"));
    assert!(g.store(1).is_some());
    assert_eq!(
        g.stored(1, Ok(vec!["COMPOSER_SECRET_1".into()])).as_deref(),
        Some("TOKEN=$COMPOSER_SECRET_1")
    );
    assert!(g.get(1).is_none());
    assert_eq!(g.stored(1, Ok(Vec::new())), None);
    assert_eq!(g.store(1), None);
}

#[test]
fn a_clean_text_goes_at_once_and_cancel_keeps_nothing() {
    let mut g = Guards::default();
    assert!(g.scan(2, "hello"));
    assert_eq!(
        g.scanned(2, "hello", sent(None, None, "hello")).as_deref(),
        Some("hello")
    );
    assert!(g.get(2).is_none());
    let text = format!("TOKEN={PW}");
    assert!(g.scan(2, &text));
    let _ = g.scanned(2, &text, sent(None, None, &text));
    let m = g.send_masked(2).unwrap_or_default();
    assert!(m.starts_with("TOKEN=*") && !m.contains("Kxtw"), "{m}");
    assert!(g.scan(2, &text));
    g.cancel(2);
    assert!(g.get(2).is_none() && g.failure(2).is_none());
    assert_eq!(g.send_masked(2), None);
}

#[test]
fn a_bare_password_with_no_key_is_found_too() {
    let text = format!("- `{PW}`, ťóþťó ðářóľł");
    let f = found(&text);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].rule, "password-like");
    assert_eq!(&text[f[0].start..f[0].end], PW);
}

#[test]
fn a_vault_value_goes_by_name_and_the_card_holds_no_value() {
    let gate = Gatekeeper::new(None);
    let values: Vec<mono_core::redact::Named> = vec![(
        "TEST_DB_PASSWORD".to_owned(),
        "hunter2-fake-2026".to_owned().into(),
    )];
    gate.set_rules(
        "s-1",
        mono_core::redact::builtin_rules(),
        values,
        Vec::new(),
    )
    .unwrap();
    let clean = "log in with hunter2-fake-2026";
    let s = sent(Some(&gate), Some("s-1"), clean);
    assert_eq!(s.sent, "log in with ${TEST_DB_PASSWORD}");
    assert!(s.found.is_empty(), "{:?}", s.found);
    let mut g = Guards::default();
    assert!(g.scan(3, clean));
    assert_eq!(
        g.scanned(3, clean, s).as_deref(),
        Some("log in with ${TEST_DB_PASSWORD}")
    );
    let both = format!("hunter2-fake-2026 and TOKEN={PW}");
    assert!(g.scan(3, &both));
    assert_eq!(
        g.scanned(3, &both, sent(Some(&gate), Some("s-1"), &both)),
        None
    );
    let Some(Guard::Asking { text, .. }) = g.get(3) else {
        panic!("the card shows");
    };
    assert!(!text.contains("hunter2-fake-2026"), "{text}");
    assert_eq!(g.store(3), Some(vec![PW.to_owned()]), "only the new value");
    let out = g.stored(3, Ok(vec!["COMPOSER_SECRET_1".into()]));
    assert_eq!(
        out.as_deref(),
        Some("${TEST_DB_PASSWORD} and TOKEN=$COMPOSER_SECRET_1")
    );
}

#[test]
fn a_huge_paste_previews_a_short_masked_excerpt() {
    let filler = "lorem ipsum dolor sit amet ".repeat(4000);
    let text = format!("{filler}TOKEN={PW}\n{filler}password={PW} end");
    let f = found(&text);
    assert!(!f.is_empty());
    let p = preview(&text, &f);
    assert!(!p.contains(PW), "{p}");
    assert!(p.contains('*'), "{p}");
    assert!(p.chars().count() < 600, "{} chars", p.chars().count());
    assert!(
        p.starts_with('…'),
        "the long head before the first secret is cut: {p}"
    );
}

#[test]
fn context_around_one_secret_never_reaches_into_the_next() {
    let text = format!("a={PW} b={PW}");
    let p = preview(&text, &found(&text));
    assert!(!p.contains(PW), "{p}");
}
