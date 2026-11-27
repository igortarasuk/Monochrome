use std::sync::Arc;

use mono_core::domain::SecretApproval;
use mono_core::settings::{Branches, EnvKind, EnvValue, EnvVar};
use zeroize::Zeroizing;

use super::*;
use crate::broker::VaultSlot;
use crate::vault::{Vault, mock};

const SECRET: &str = "s3cr3t-acme-9f2d";

fn var(name: &str, value: EnvValue, masked: bool, default_only: bool) -> EnvVar {
    EnvVar {
        name: name.into(),
        value,
        kind: if masked {
            EnvKind::Masked
        } else {
            EnvKind::Public
        },
        branches: if default_only {
            Branches::default_only()
        } else {
            Branches::Any
        },
    }
}

const NOWHERE: At<'static> = At {
    branch: None,
    default: None,
    allow: &[],
};

fn from_vault(entry: &str) -> EnvValue {
    EnvValue::Vault(entry.into())
}

fn values() -> Vec<Named> {
    vec![
        ("acme-token".into(), Zeroizing::new(SECRET.into())),
        ("short".into(), Zeroizing::new("abc123\n".into())),
    ]
}

#[test]
fn plain_and_vault_values_are_given_in_the_stored_order() {
    let vars = [
        var("RUST_LOG", EnvValue::Plain("debug".into()), false, false),
        var("TOKEN", from_vault("acme-token"), false, false),
    ];
    let inj = resolve(&vars, NOWHERE, &values(), true).unwrap();
    let got: Vec<(&str, &str)> = inj
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(got, [("RUST_LOG", "debug"), ("TOKEN", SECRET)]);
    assert!(inj.masked_names.is_empty());
    let ids: Vec<&str> = inj.rules.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["env-TOKEN"], "a long public value only");
}

#[test]
fn a_vault_variable_with_the_vault_shut_or_no_entry_refuses_by_name() {
    let vars = [var("TOKEN", from_vault("acme-token"), false, false)];
    let why = resolve(&vars, NOWHERE, &[], false).unwrap_err();
    assert_eq!(why, "variable TOKEN: the vault is not open");
    let vars = [var("TOKEN", from_vault("gone"), false, false)];
    let why = resolve(&vars, NOWHERE, &values(), true).unwrap_err();
    assert_eq!(why, "variable TOKEN: no vault entry gone");
}

#[test]
fn a_masked_variable_gets_a_session_rule_and_a_short_one_is_refused() {
    let vars = [var("TOKEN", from_vault("acme-token"), true, false)];
    let inj = resolve(&vars, NOWHERE, &values(), true).unwrap();
    assert_eq!(inj.rules.len(), 1);
    let r = &inj.rules[0];
    assert_eq!(r.id, "env-TOKEN");
    assert_eq!(r.matcher, Match::Secret("acme-token".into()));
    assert_eq!(r.scope, Scope::Session);
    assert_eq!(inj.masked_names, ["TOKEN"]);
    assert_eq!(inj.vault[0].0, "acme-token");
    let vars = [var("SHORT", from_vault("short"), true, false)];
    let why = resolve(&vars, NOWHERE, &values(), true).unwrap_err();
    assert!(why.contains("SHORT") && why.contains("at least 8"), "{why}");
    assert!(!why.contains("abc123"), "{why}");
}

#[test]
fn a_masked_plain_value_is_refused_even_if_stored() {
    let vars = [var(
        "A",
        EnvValue::Plain("plain-value-long".into()),
        true,
        false,
    )];
    let why = resolve(&vars, NOWHERE, &[], true).unwrap_err();
    assert!(
        why.contains("vault entry") && !why.contains("plain-value"),
        "{why}"
    );
}

#[test]
fn a_variable_off_its_branches_is_left_out_with_a_notice_unless_allowed() {
    let vars = [
        var("DEPLOY", EnvValue::Plain("1".into()), false, true),
        var("ALWAYS", EnvValue::Plain("1".into()), false, false),
    ];
    let allow = vec!["DEPLOY".to_owned()];
    let names = |branch: Option<&str>, allow: &[String]| -> (Vec<String>, Vec<String>) {
        let at = At {
            branch,
            default: Some("main"),
            allow,
        };
        let inj = resolve(&vars, at, &[], true).unwrap();
        (inj.env.into_iter().map(|(k, _)| k).collect(), inj.skipped)
    };
    assert_eq!(names(Some("main"), &[]).0, ["DEPLOY", "ALWAYS"]);
    let (given, skipped) = names(Some("ENG-1-fix"), &[]);
    assert_eq!(given, ["ALWAYS"]);
    assert_eq!(
        skipped,
        ["session variable DEPLOY skipped: not allowed on ENG-1-fix"]
    );
    assert_eq!(names(Some("ENG-1-fix"), &allow).0, ["DEPLOY", "ALWAYS"]);
    let (given, skipped) = names(None, &[]);
    assert_eq!(given, ["ALWAYS"], "detached is no branch");
    assert!(skipped[0].ends_with("a detached checkout"), "{skipped:?}");
}

#[test]
fn a_vault_variable_off_its_branches_needs_no_vault() {
    let vars = [var("DEPLOY", from_vault("acme-token"), true, true)];
    let at = At {
        branch: Some("ENG-1"),
        default: Some("main"),
        allow: &[],
    };
    let inj = resolve(&vars, at, &[], false).unwrap();
    assert!(inj.env.is_empty() && inj.rules.is_empty());
}

#[test]
fn asks_name_the_variables_off_the_branch_not_yet_answered() {
    let vars = [
        var("DEPLOY", from_vault("acme-token"), true, true),
        var("ALWAYS", EnvValue::Plain("1".into()), false, false),
        var("OTHER", EnvValue::Plain("1".into()), false, true),
    ];
    let names = |b: Option<&str>, allow: &[String], skip: &[String]| -> Vec<String> {
        asks(&vars, b, Some("main"), allow, skip)
            .into_iter()
            .map(|a| a.name)
            .collect()
    };
    assert!(names(Some("main"), &[], &[]).is_empty());
    assert_eq!(names(Some("feat"), &[], &[]), ["DEPLOY", "OTHER"]);
    assert_eq!(names(None, &[], &[]), ["DEPLOY", "OTHER"]);
    assert_eq!(
        names(Some("feat"), &["DEPLOY".into()], &["OTHER".into()]),
        Vec::<String>::new()
    );
    let ask = &asks(&vars, Some("feat"), Some("main"), &[], &[])[0];
    assert_eq!(
        (ask.kind, &ask.branches),
        (EnvKind::Masked, &Branches::default_only())
    );
}

#[test]
fn a_long_public_value_is_masked_on_the_wire_and_in_lines_and_a_short_one_is_not() {
    let vars = [
        var(
            "URL",
            EnvValue::Plain("https://api.example.com".into()),
            false,
            false,
        ),
        var("LOG", EnvValue::Plain("debug".into()), false, false),
        var("TOKEN", from_vault("acme-token"), false, false),
    ];
    let inj = resolve(&vars, NOWHERE, &values(), true).unwrap();
    let ids: Vec<&str> = inj.rules.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids[0], "env-URL");
    assert_eq!(
        inj.rules[0].matcher,
        Match::Plain("https://api.example.com".into()),
        "one rule; `Known` adds the encodings"
    );
    assert_eq!(ids.iter().filter(|i| i.starts_with("env-URL")).count(), 1);
    assert!(ids.contains(&"env-TOKEN"), "{ids:?}");
    assert!(!ids.iter().any(|i| i.contains("LOG")), "{ids:?}");
    assert!(inj.rules.iter().all(|r| r.scope == Scope::Session));
    assert!(inj.masked_names.is_empty(), "public ones need no proxy");
    let mask = line_mask(&inj).unwrap().unwrap();
    let out = mask_line(&mask, "GET https://api.example.com level=debug");
    assert!(
        !out.contains("api.example.com") && out.contains("debug"),
        "{out}"
    );
}

#[test]
fn the_minimum_ignores_one_trailing_newline() {
    assert!(long_enough("A", "1234567\n").is_err());
    assert!(long_enough("A", "12345678\n").is_ok());
    assert!(long_enough("A", "1234567\r\n").is_err());
    assert!(
        long_enough("A", "ünïcödé!").is_ok(),
        "characters, not bytes"
    );
}

#[test]
fn the_json_form_is_kept_only_when_escaping_changes_the_value() {
    assert!(json_form("plain-value").is_none());
    assert_eq!(json_form("a\"b\\c").unwrap().as_str(), "a\\\"b\\\\c");
}

#[test]
fn debug_names_variables_and_counts_masks_only() {
    let vars = [var("TOKEN", from_vault("acme-token"), true, false)];
    let inj = resolve(&vars, NOWHERE, &values(), true).unwrap();
    let shown = format!("{inj:?}");
    assert!(
        shown.contains("TOKEN") && !shown.contains(SECRET),
        "{shown}"
    );
}

#[test]
fn no_vault_variable_means_no_line_mask() {
    assert!(line_mask(&Injected::default()).unwrap().is_none());
}

#[test]
fn the_line_mask_catches_raw_encoded_and_json_escaped_values() {
    let quoted = "pa\"ss-w0rd-acme";
    let entries = vec![
        ("acme-token".to_owned(), Zeroizing::new(SECRET.to_owned())),
        ("q".to_owned(), Zeroizing::new(quoted.to_owned())),
    ];
    let vars = [
        var("TOKEN", from_vault("acme-token"), true, false),
        var("Q", from_vault("q"), true, false),
    ];
    let inj = resolve(&vars, NOWHERE, &entries, true).unwrap();
    let mask = line_mask(&inj).unwrap().unwrap();
    let b64 = "czNjcjN0LWFjbWUtOWYyZA==";
    let line = serde_json::json!({ "out": format!("{SECRET} {b64} {quoted}") }).to_string();
    let out = mask_line(&mask, &line);
    assert!(!out.contains(SECRET), "{out}");
    assert!(!out.contains("czNjcjN0LWFjbWUtOWYyZA"), "{out}");
    assert!(!out.contains("ss-w0rd"), "{out}");
    assert!(
        serde_json::from_str::<serde_json::Value>(&out).is_ok(),
        "{out}"
    );
}

fn gate_with(vault: Option<Arc<Vault>>, rt: &tokio::runtime::Runtime) -> Gatekeeper {
    let slot = VaultSlot::default();
    if let Some(v) = vault {
        slot.set(v).unwrap();
    }
    let resolve: Arc<crate::proxy::Resolve> = Arc::new(|_: &std::path::Path| Err("unused".into()));
    let hub = crate::proxy::Hub::new(rt.handle().clone(), None, resolve).with_vault(slot);
    Gatekeeper::new(None).with_proxy(Arc::new(hub))
}

#[test]
fn the_block_checks_a_masked_vault_entry_through_the_vault() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&dir.path().join("m.db"), &mock()).unwrap());
    vault
        .set("acme-token", SECRET, Vec::new(), SecretApproval::AlwaysAsk)
        .unwrap();
    vault
        .set("short", "abc", Vec::new(), SecretApproval::AlwaysAsk)
        .unwrap();
    let plain = var("A", EnvValue::Plain("x".into()), false, false);
    assert!(check_masked(None, &plain).is_ok(), "nothing to read");
    let token = var("TOKEN", from_vault("acme-token"), true, false);
    assert_eq!(check_masked(None, &token).unwrap_err(), VAULT_SHUT);
    let shut = gate_with(None, &rt);
    assert_eq!(check_masked(Some(&shut), &token).unwrap_err(), VAULT_SHUT);
    let open = gate_with(Some(vault), &rt);
    assert!(check_masked(Some(&open), &token).is_ok());
    let short = var("S", from_vault("short"), true, false);
    let why = check_masked(Some(&open), &short).unwrap_err();
    assert!(why.contains("at least 8") && !why.contains("abc"), "{why}");
    let gone = var("G", from_vault("gone"), true, false);
    assert_eq!(
        check_masked(Some(&open), &gone).unwrap_err(),
        "variable G: no vault entry gone"
    );
}

#[test]
fn a_masked_variable_needs_the_proxy_and_an_unmasked_one_does_not() {
    let vars = [
        var("RUST_LOG", EnvValue::Plain("debug".into()), false, false),
        var("TOKEN", from_vault("acme-token"), true, false),
    ];
    let inj = resolve(&vars, NOWHERE, &values(), true).unwrap();
    assert_eq!(inj.masked_names, ["TOKEN"]);
    assert!(require_proxy(&inj, true).is_ok());
    let why = require_proxy(&inj, false).unwrap_err();
    assert_eq!(why, format!("variable TOKEN: {NEEDS_PROXY}"));
    let plain = resolve(&vars[..1], NOWHERE, &[], true).unwrap();
    assert!(require_proxy(&plain, false).is_ok(), "nothing to mask");
}

#[test]
fn an_unmasked_vault_value_is_masked_in_the_output_lines_too() {
    let vars = [
        var("RUST_LOG", EnvValue::Plain("debug".into()), false, false),
        var("TOKEN", from_vault("acme-token"), false, false),
    ];
    let inj = resolve(&vars, NOWHERE, &values(), true).unwrap();
    let mask = line_mask(&inj).unwrap().expect("a vault value is masked");
    let out = mask_line(&mask, &format!("TOKEN={SECRET} RUST_LOG=debug"));
    assert!(!out.contains(SECRET), "{out}");
    assert!(
        out.contains("RUST_LOG=debug"),
        "a short plain value stays: {out}"
    );
}

#[test]
fn the_json_form_of_a_trimmed_value_is_masked() {
    let quoted = "pa\"ss-w0rd-acme";
    let entries = vec![("q".to_owned(), Zeroizing::new(format!("{quoted}\n")))];
    let vars = [var("Q", from_vault("q"), true, false)];
    let inj = resolve(&vars, NOWHERE, &entries, true).unwrap();
    let mask = line_mask(&inj).unwrap().unwrap();
    let line = serde_json::json!({ "out": quoted }).to_string();
    let out = mask_line(&mask, &line);
    assert!(!out.contains("ss-w0rd"), "{out}");
}

#[test]
fn a_plain_value_with_quotes_is_masked_in_its_json_form_too() {
    let nested = r#"{"mode":"pa-ss-w0rd-acme"}"#;
    let vars = [var("CONF", EnvValue::Plain(nested.into()), false, false)];
    let inj = resolve(&vars, NOWHERE, &[], true).unwrap();
    let mask = line_mask(&inj)
        .unwrap()
        .expect("a long plain value is masked");
    let line = serde_json::json!({ "out": nested }).to_string();
    assert!(line.contains(r#"\"mode\""#), "the wire form is escaped");
    let out = mask_line(&mask, &line);
    assert!(!out.contains("pa-ss-w0rd"), "{out}");
    assert!(
        serde_json::from_str::<serde_json::Value>(&out).is_ok(),
        "{out}"
    );
}

#[test]
fn a_vault_that_cannot_write_its_audit_refuses_the_masked_check_by_name() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let vault = Arc::new(Vault::open(&db, &mock()).unwrap());
    vault
        .set("acme-token", SECRET, Vec::new(), SecretApproval::AlwaysAsk)
        .unwrap();
    let open = gate_with(Some(vault), &rt);
    let token = var("TOKEN", from_vault("acme-token"), true, false);
    assert!(check_masked(Some(&open), &token).is_ok());
    let other = rusqlite::Connection::open(&db).unwrap();
    other.execute_batch("DROP TABLE vault_audit").unwrap();
    let why = check_masked(Some(&open), &token).unwrap_err();
    assert!(why.starts_with("variable TOKEN: "), "{why}");
    assert!(!why.contains(SECRET), "{why}");
}

#[test]
fn a_blank_vault_name_cannot_compile_into_a_line_mask() {
    let inj = Injected {
        vault: vec![(" ".into(), Zeroizing::new(SECRET.into()))],
        ..Injected::default()
    };
    let Err(why) = line_mask(&inj) else {
        panic!("a blank name is refused");
    };
    assert!(why.starts_with("session variables: "), "{why}");
    assert!(!why.contains(SECRET), "{why}");
}

#[test]
fn a_variable_of_another_profile_s_secret_is_left_out_with_a_notice() {
    let vars = vec![
        var("WORK", from_vault("work"), true, false),
        var("HOME", from_vault("home"), true, false),
        var("SHARED", from_vault("shared"), true, false),
        var("LEVEL", EnvValue::Plain("debug".into()), false, false),
    ];
    let owner = |e: &str| match e {
        "work" => Some("/dev/work".to_owned()),
        "home" => Some("/dev/home".to_owned()),
        _ => None,
    };
    let (kept, skipped) = own_profile(&vars, Some("/dev/work"), owner);
    let names: Vec<&str> = kept.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["WORK", "SHARED", "LEVEL"]);
    assert_eq!(skipped.len(), 1);
    assert!(skipped[0].contains("HOME") && skipped[0].contains("another profile"));
}
