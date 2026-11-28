use zeroize::Zeroizing;

use super::*;

const M8: &str = "********";

#[test]
fn a_masked_value_never_prints_its_text() {
    let m = Masked::new("lin_api_secret");
    assert_eq!(format!("{m:?}"), "Masked(..)");
    assert_eq!((m.expose(), m.is_empty()), ("lin_api_secret", false));
    assert!(Masked::default().is_empty());
}

#[test]
fn url_credentials_are_masked() {
    assert_eq!(
        redact_text("git clone https://bob:hunter2@example.com/x.git"),
        format!("git clone https://bob:{M8}@example.com/x.git")
    );
    let old = ["https:", "//", "***@example.com"].concat();
    assert_eq!(mask_urls("https://bob:pw@example.com"), old);
}

#[test]
fn an_at_sign_in_the_query_or_fragment_is_not_userinfo() {
    for src in [
        "http://host.example?email=a@b.com",
        "http://host.example/p?email=a@b.com",
        "http://host.example#a@b.com",
    ] {
        assert_eq!(mask_urls(src), src);
        assert_eq!(redact_text(src), src);
    }
    assert_eq!(
        mask_urls("http://u:p@host.example?e=a@b.com"),
        "http://***@host.example?e=a@b.com"
    );
}

#[test]
fn the_value_after_a_key_is_masked_in_every_common_shape() {
    for (src, want) in [
        ("TOKEN=abc123", format!("TOKEN={M8}")),
        (
            r#"{"password": "hunter2", "user": "bob"}"#,
            format!(r#"{{"password": "{M8}", "user": "bob"}}"#),
        ),
        (
            "Authorization: Bearer abc.def",
            format!("Authorization: Bearer {M8}"),
        ),
        ("curl -H 'Bearer xyz'", format!("curl -H 'Bearer {M8}'")),
        ("api_key: 'k'", format!("api_key: '{M8}'")),
    ] {
        assert_eq!(redact_text(src), want, "{src}");
    }
}

#[test]
fn a_key_word_without_a_value_changes_nothing() {
    for src in [
        "the token is gone",
        "secrets: none",
        "tokenizer=fast",
        "password",
    ] {
        assert_eq!(redact_text(src), src);
    }
}

#[test]
fn token_shaped_words_are_masked_and_plain_words_and_paths_are_not() {
    let fake = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
    assert_eq!(
        redact_text(&format!("got {fake} ok")),
        format!("got {} ok", "*".repeat(64))
    );
    assert_eq!(redact_text("AKIAABCDEFGHIJKLMNOP"), "*".repeat(32));
    assert_eq!(
        redact_text("Zm9vYmFyMTIzNDU2Nzg5MGFiY2RlZg"),
        "*".repeat(32)
    );
    for plain in [
        "we ran the deploy twice",
        "crates/core/src/store/sessions/search.rs",
        "an-exceptionally-long-project-name-for-the-rail",
        "short1",
    ] {
        assert_eq!(redact_text(plain), plain);
    }
}

#[test]
fn multibyte_text_survives() {
    assert_eq!(redact_text("ťóķéń=áþŵ óķ"), "ťóķéń=áþŵ óķ");
    assert_eq!(
        redact_text("ðářóľł ✓ token=x"),
        format!("ðářóľł ✓ token={M8}")
    );
}

#[test]
fn every_pattern_built_in_compiles() {
    assert!(builtin::all_compile());
    let all = builtin::all_ids().len();
    assert!(all > builtin::IDS.len() + 200, "{all}");
    assert_eq!(builtin_rules().len(), all);
    assert!(Rules::builtin().len() == all && !Rules::builtin().is_empty());
}

fn samples() -> Vec<(&'static str, String)> {
    let pem = format!(
        "{}\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n{}",
        "-----BEGIN PRIVATE KEY-----", "-----END PRIVATE KEY-----"
    );
    vec![
        ("pk-block", format!("key:\n{pem}\nafter")),
        ("aws-key", "id AKIAIOSFODNN7EXAMPLE end".into()),
        (
            "github",
            "t ghp_abcdefghijklmnopqrstuvwxyzABCDEFGHIJ end".into(),
        ),
        ("gitlab", "t glpat-abcdefghij0123456789 end".into()),
        ("slack", "t xoxb-1234567890-abcdefghij end".into()),
        (
            "telegram",
            "bot 123456789:AAabcdefghijklmnopqrstuvwxyz0123456 end".into(),
        ),
        ("api-key", "k sk-ant-api03-abcdefghijklmnop end".into()),
        (
            "jwt",
            "j eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl end".into(),
        ),
        (
            "teleport-id",
            format!(
                "ssh-ed25519-cert-v01{}openssh.com {} host",
                '@', "AAAAIHNzaC1lZDI1NTE5LWNlcnQtdjAxQG9wZW5zc2guY29tAAAA"
            ),
        ),
        ("url-userinfo", "https://bob:pw@example.com/x".into()),
        (
            "auth-header",
            "> Authorization: Basic Ym9iOmh1bnRlcg==".into(),
        ),
        (
            "netrc",
            "machine example.com login bob password hunter".into(),
        ),
        ("assign", "password=hunter22 ok".into()),
        ("long-word", "id 0123456789abcdefghijklmnopq end".into()),
    ]
}

#[test]
fn each_built_in_claims_its_sample() {
    for (id, text) in samples() {
        let one: Vec<Rule> = builtin_rules().into_iter().filter(|r| r.id == id).collect();
        let only = Rules::compile(&one, &[]).unwrap_or_else(|e| panic!("{e}"));
        let out = only.apply(&text, &Ctx::archive());
        assert_eq!(out.hits.len(), 1, "{id}: {:?}", out.hits);
        assert_eq!(out.hits[0].rule, id);
        let h = &out.hits[0];
        assert!(
            out.text[h.start..h.start + h.len]
                .bytes()
                .all(|b| b == b'*'),
            "{id}"
        );
    }
}

#[test]
fn a_vault_value_is_masked_raw_base64_hex_and_url_encoded() {
    let value = Zeroizing::new("acme-token-s3cr3t/x".to_owned());
    let rules = Rules::compile(&builtin_rules(), &[("k".into(), value.clone())])
        .unwrap_or_else(|e| panic!("{e}"));
    let b64 = encode::base64(value.as_bytes());
    let hex = encode::hex(value.as_bytes());
    let url = encode::url(value.as_bytes());
    assert_eq!(url.as_str(), "acme-token-s3cr3t%2Fx");
    for form in [value.as_str(), b64.as_str(), hex.as_str(), url.as_str()] {
        let out = rules.apply(&format!("before {form} after"), &Ctx::wire());
        assert!(!out.text.contains(form), "{form}");
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].rule, "vault");
    }
    assert!(format!("{rules:?}").starts_with("Rules("));
    assert!(!format!("{rules:?}").contains("acme"));
}

#[test]
fn a_short_vault_value_is_not_searched() {
    let rules = Rules::compile(
        &builtin_rules(),
        &[("k".into(), Zeroizing::new("ab".into()))],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rules.apply("a b ab", &Ctx::wire()).text, "a b ab");
}

fn rule(id: &str, m: Match, action: Action) -> Rule {
    let mut r = Rule::new(id, m);
    r.action = action;
    r
}

fn compiled(rules: &[Rule]) -> Rules {
    Rules::compile(rules, &[]).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_first_rule_to_claim_a_span_wins() {
    let rules = compiled(&[
        rule("mine", Match::Literal("ghp_".into()), Action::Mask),
        rule("github", Match::Builtin, Action::Mask),
    ]);
    let out = rules.apply("x ghp_abcdefghijklmnopqrstuvwxyzABCDEFGHIJ", &Ctx::wire());
    assert_eq!(out.hits.len(), 1, "{:?}", out.hits);
    assert_eq!(out.hits[0].rule, "mine");
    assert_eq!(
        rules.apply("x ghp_ y", &Ctx::wire()).text,
        format!("x {M8} y")
    );
}

#[test]
fn an_allow_rule_exempts_its_span_from_later_rules() {
    let rules = compiled(&[
        rule("ok", Match::Literal("ghp_test".into()), Action::Allow),
        rule("p", Match::Pattern("ghp_[a-z]+".into()), Action::Mask),
    ]);
    let out = rules.apply("a ghp_test b ghp_real", &Ctx::wire());
    assert_eq!(out.text, format!("a ghp_test b {M8}"));
    assert_eq!(out.hits[0].action, Action::Allow);
    assert_eq!(
        (out.hits[0].start, out.hits[0].len, out.hits[0].class),
        (2, 8, 0)
    );
    assert!(out.changed());
    assert!(!rules.apply("a ghp_test", &Ctx::wire()).changed());
}

#[test]
fn a_deny_rule_is_reported_and_still_masks() {
    let rules = compiled(&[
        rule("m", Match::Literal("one".into()), Action::Mask),
        rule("d2", Match::Literal("three".into()), Action::Deny),
        rule("d1", Match::Literal("two".into()), Action::Deny),
    ]);
    let out = rules.apply("two one three", &Ctx::wire());
    assert_eq!(out.denied.as_deref(), Some("d2"));
    assert_eq!(out.text, format!("{M8} {M8} {M8}"));
    assert_eq!(rules.apply("one", &Ctx::wire()).denied, None);
}

#[test]
fn masks_are_deterministic_and_keep_a_length_class() {
    assert_eq!(
        [1, 8, 9, 16, 17, 32, 33, 500].map(class),
        [8, 8, 16, 16, 32, 32, 64, 64]
    );
    let text = "token=abc123 and AKIAIOSFODNN7EXAMPLE";
    let a = Rules::builtin().apply(text, &Ctx::wire());
    let b = Rules::builtin().apply(text, &Ctx::wire());
    assert_eq!(a, b);
    for h in &a.hits {
        assert_eq!(&a.text[h.start..h.start + h.len], "*".repeat(h.class));
    }
    assert_eq!(a.hits.len(), 2);
}

#[test]
fn offsets_point_into_the_output_after_earlier_masks() {
    let rules = compiled(&[rule("x", Match::Literal("abc".into()), Action::Mask)]);
    let out = rules.apply("abc-abc", &Ctx::wire());
    let starts: Vec<usize> = out.hits.iter().map(|h| h.start).collect();
    assert_eq!(starts, [0, 9]);
    assert_eq!(out.text, format!("{M8}-{M8}"));
}

#[test]
fn code_sent_to_the_model_keeps_its_key_words_but_secrets_go() {
    let code = "struct A { token: String, password: Option<Secret> }";
    assert_eq!(Rules::builtin().apply(code, &Ctx::wire()).text, code);
    assert_ne!(Rules::builtin().apply(code, &Ctx::archive()).text, code);
    let secret = r#"let token = "abc"; password=hunter22"#;
    let out = Rules::builtin().apply(secret, &Ctx::wire());
    assert_eq!(out.text, format!(r#"let token = "{M8}"; password={M8}"#));
}

#[test]
fn long_words_are_masked_only_in_the_archive() {
    let id = "acmewidgetbuild2026releasecut";
    assert_eq!(Rules::builtin().apply(id, &Ctx::wire()).text, id);
    assert_eq!(
        Rules::builtin().apply(id, &Ctx::archive()).text,
        "*".repeat(32)
    );
}

#[test]
fn entropy_applies_to_long_random_words_under_its_globs() {
    let env_glob = ["**", "/", "*.env"].concat();
    let r = rule(
        "ent",
        Match::Entropy {
            threshold: 3.5,
            min_len: 16,
            globs: vec![env_glob],
        },
        Action::Mask,
    );
    let rules = compiled(&[r]);
    let text = "KEY=q8Zr2LmX0vB7nT4wPa9s and aaaaaaaaaaaaaaaaaaaa";
    let ctx = |path| Ctx {
        surface: Surface::Wire,
        path,
        ..Ctx::default()
    };
    let inside = rules.apply(text, &ctx(Some("/srv/acme/widget/.env")));
    assert_eq!(inside.hits.len(), 1, "{:?}", inside.hits);
    assert!(inside.text.ends_with("aaaaaaaaaaaaaaaaaaaa"));
    assert!(
        rules
            .apply(text, &ctx(Some("/srv/acme/widget/a.rs")))
            .hits
            .is_empty()
    );
    assert!(rules.apply(text, &ctx(None)).hits.is_empty());
    assert!(builtin::entropy("aaaa") < 0.01);
}

#[test]
fn tool_path_and_project_narrow_a_rule() {
    let mut r = rule("t", Match::Literal("acme-token-1".into()), Action::Mask);
    r.tool = Some("Bash".into());
    r.path = Some(["/srv/", "**"].concat());
    r.project = Some("widget".into());
    let rules = compiled(&[r]);
    let hit = |tool, path, project| {
        let ctx = Ctx {
            surface: Surface::Wire,
            tool,
            path,
            project,
        };
        rules.apply("acme-token-1", &ctx).changed()
    };
    assert!(hit(Some("Bash"), Some("/srv/a"), Some("widget")));
    assert!(!hit(Some("Read"), Some("/srv/a"), Some("widget")));
    assert!(!hit(Some("Bash"), Some("/etc/a"), Some("widget")));
    assert!(!hit(Some("Bash"), Some("/srv/a"), Some("other")));
    assert!(!hit(None, Some("/srv/a"), Some("widget")));
}

#[test]
fn a_disabled_rule_finds_nothing() {
    let mut r = rule("x", Match::Literal("abc".into()), Action::Mask);
    r.enabled = false;
    assert_eq!(compiled(&[r]).apply("abc", &Ctx::wire()).text, "abc");
}

#[test]
fn bad_lists_and_rules_are_refused_with_the_rule_id() {
    let ok = with_builtins(vec![rule("mine", Match::Secret("x1".into()), Action::Deny)]);
    let literal = with_builtins(vec![rule("lit", Match::Literal("x1".into()), Action::Mask)]);
    assert!(validate(&literal).is_err_and(|e| e.reason.contains("vault")));
    assert_eq!(validate(&ok), Ok(()));
    let id = |rules: &[Rule]| validate(rules).err().map(|e| e.id);
    let mut twice = ok.clone();
    twice.push(rule("mine", Match::Secret("y".into()), Action::Mask));
    assert_eq!(id(&twice), Some("mine".into()));
    let gone: Vec<Rule> = ok.iter().filter(|r| r.id != "jwt").cloned().collect();
    assert_eq!(id(&gone), Some("jwt".into()));
    let mut altered = ok.clone();
    altered[1].matcher = Match::Literal("x".into());
    assert!(id(&altered).is_some());
    let mut off = ok;
    off[1].enabled = false;
    assert_eq!(validate(&off), Ok(()));
    for bad in [
        rule("p", Match::Pattern("(".into()), Action::Mask),
        rule(
            "p",
            Match::Pattern("a".repeat(PATTERN_MAX + 1)),
            Action::Mask,
        ),
        rule("p", Match::Pattern("x{1000}{1000}".into()), Action::Mask),
        rule("l", Match::Literal(String::new()), Action::Mask),
        rule("b", Match::Builtin, Action::Mask),
        rule("v", Match::Vault, Action::Mask),
        rule(
            "e",
            Match::Entropy {
                threshold: 9.0,
                min_len: 16,
                globs: Vec::new(),
            },
            Action::Mask,
        ),
        rule(
            "e",
            Match::Entropy {
                threshold: 3.0,
                min_len: 16,
                globs: vec!["[".into()],
            },
            Action::Mask,
        ),
    ] {
        assert!(
            validate(&with_builtins(vec![bad.clone()])).is_err(),
            "{bad:?}"
        );
        assert!(
            Rules::compile(std::slice::from_ref(&bad), &[]).is_err(),
            "{bad:?}"
        );
    }
    let blank = rule(" ", Match::Secret("x".into()), Action::Mask);
    assert!(check_one(&rule("s", Match::Secret(" ".into()), Action::Mask)).is_err());
    assert!(validate(&with_builtins(vec![blank])).is_err());
    let mut glob = rule("g", Match::Literal("x".into()), Action::Mask);
    glob.path = Some("[".into());
    assert!(check_one(&glob).is_err());
    let mut session = rule("s", Match::Secret("x".into()), Action::Mask);
    session.scope = Scope::Session;
    assert!(validate(&with_builtins(vec![session])).is_err());
}

#[test]
fn rules_round_trip_through_json_and_debug_hides_literals() {
    let mut r = rule("mine", Match::Literal("acme-token-9".into()), Action::Deny);
    r.tool = Some("Bash".into());
    let text = serde_json::to_string(&r).unwrap_or_default();
    assert_eq!(
        text,
        r#"{"id":"mine","match":{"literal":"acme-token-9"},"action":"deny","scope":"all","enabled":true,"tool":"Bash"}"#
    );
    let back: Rule = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back, r);
    let short: Rule =
        serde_json::from_str(r#"{"id":"jwt","match":"builtin"}"#).unwrap_or_else(|e| panic!("{e}"));
    assert!(short.enabled && short.is_builtin() && short.action == Action::Mask);
    assert!(!format!("{r:?}").contains("acme-token-9"));
    assert!(format!("{:?}", Match::Pattern("a+".into())).contains("a+"));
    assert_eq!(
        [Action::Mask, Action::Deny, Action::Allow].map(Action::as_str),
        ["mask", "deny", "allow"]
    );
    let e = Match::Entropy {
        threshold: 4.0,
        min_len: 20,
        globs: Vec::new(),
    };
    assert_eq!(format!("{e:?}"), "Entropy(4, 20)");
    assert_eq!(
        format!("{:?} {:?}", Match::Vault, Match::Builtin),
        "Vault Builtin"
    );
    assert_eq!(
        format!("{:?}", Match::Secret("db".into())),
        "Secret(\"db\")"
    );
    let named: Rule = serde_json::from_str(r#"{"id":"db","match":{"secret":"db-pass"}}"#)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(named.matcher, Match::Secret("db-pass".into()));
}

#[test]
fn encodings_match_their_reference_vectors() {
    for (raw, want) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(encode::base64(raw.as_bytes()).as_str(), want);
    }
    assert_eq!(encode::hex(b"\x00\xffA").as_str(), "00ff41");
    assert_eq!(encode::url(b"a b/~").as_str(), "a%20b%2F~");
    let forms = encode::needles("abcdef\n");
    assert!(forms.iter().any(|f| f.as_str() == "abcdef"));
    assert!(forms.windows(2).all(|w| w[0].len() >= w[1].len()));
}

#[test]
fn a_secret_rule_masks_only_its_named_vault_value() {
    let values = [
        (
            "db-pass".to_owned(),
            Zeroizing::new("acme-db-pass-1".to_owned()),
        ),
        (
            "other".to_owned(),
            Zeroizing::new("acme-other-22".to_owned()),
        ),
    ];
    let mut r = rule("db", Match::Secret("db-pass".into()), Action::Deny);
    r.tool = Some("Bash".into());
    let missing = rule("gone", Match::Secret("nope".into()), Action::Mask);
    let rules = Rules::compile(&[r, missing], &values).unwrap_or_else(|e| panic!("{e}"));
    let ctx = Ctx {
        surface: Surface::Wire,
        tool: Some("Bash"),
        ..Ctx::default()
    };
    let b64 = encode::base64(b"acme-db-pass-1");
    let out = rules.apply(
        &format!("a acme-db-pass-1 {} acme-other-22", b64.as_str()),
        &ctx,
    );
    assert_eq!(out.denied.as_deref(), Some("db"));
    assert_eq!(out.hits.len(), 2);
    assert!(out.text.ends_with("acme-other-22"));
}

#[test]
fn overlapping_masks_join_into_one_span_and_an_allow_is_never_joined() {
    let rules = compiled(&[
        rule("a", Match::Pattern("abc".into()), Action::Mask),
        rule("b", Match::Pattern("cdef".into()), Action::Deny),
        rule("ok", Match::Pattern("xyz".into()), Action::Allow),
        rule("c", Match::Pattern("yz12".into()), Action::Mask),
    ]);
    let out = rules.apply("abcdefg xyz12", &Ctx::wire());
    assert_eq!(out.text, format!("{M8}g xyz12"));
    assert_eq!(out.hits.len(), 2);
    assert_eq!(
        (out.hits[0].rule.as_str(), out.hits[0].action),
        ("b", Action::Deny),
        "a joined deny names the span"
    );
    assert_eq!(out.denied.as_deref(), Some("b"));
    assert_eq!(out.hits[1].action, Action::Allow);
    let later_allow = compiled(&[
        rule("m", Match::Pattern("abc".into()), Action::Mask),
        rule("ok", Match::Pattern("bcd".into()), Action::Allow),
    ]);
    assert_eq!(
        later_allow.apply("abcd", &Ctx::wire()).text,
        format!("{M8}d")
    );
}

#[test]
fn a_branch_slug_is_no_long_word_but_a_token_still_is() {
    for slug in [
        "Session on ENG-1-teleport-lab-rotate",
        "Session on ENG-6094-teleport-lab-rotate-host-certs",
        "Session on feature/ENG-12-drop-old-ubuntu-conditionals",
        "toolu_01AcmeBash0000000000001",
    ] {
        let out = Rules::builtin().apply(slug, &Ctx::archive());
        assert!(out.hits.is_empty(), "{slug}: {:?}", out.hits);
    }
    for token in [
        "id 0123456789abcdefghijklmnopq",
        "k-3f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c",
        "u 123e4567-e89b-12d3-a456-426614174000",
    ] {
        let out = Rules::builtin().apply(token, &Ctx::archive());
        assert_eq!(out.hits.len(), 1, "{token}: {:?}", out.hits);
        assert_eq!(out.hits[0].rule, "long-word");
    }
}

#[test]
fn prepare_compiles_every_built_in_once() {
    assert_eq!(crate::redact::prepare(), builtin_rules().len());
    assert_eq!(crate::redact::prepare(), Rules::builtin().len());
}

#[test]
fn a_sensitive_file_loses_every_value_whatever_its_key() {
    let text = "1\tAPP_COLOR=teal\n2\tREGION=eu-west-1\n";
    let at = |path: Option<&'static str>| Ctx {
        surface: Surface::Wire,
        tool: Some("Read"),
        path,
        project: None,
    };
    let out = Rules::builtin().apply(text, &at(Some("/srv/acme/.env")));
    assert_eq!(out.text, format!("1\tAPP_COLOR={M8}\n2\tREGION={M8}{M8}\n"));
    assert!(out.hits.iter().all(|h| h.rule == "file-values"));
    assert_eq!(
        Rules::builtin()
            .apply(text, &at(Some("/srv/acme/notes.txt")))
            .text,
        text
    );
    assert_eq!(Rules::builtin().apply(text, &at(None)).text, text);
    let own = Rules::compile(&builtin_rules(), &[])
        .and_then(|r| r.with_sensitive_files(&["*.conf".into()]))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(own.apply(text, &at(Some("/srv/acme/.env"))).text, text);
    assert_ne!(own.apply(text, &at(Some("/etc/app.conf"))).text, text);
    assert_eq!(
        own.sensitive_read(None, Some("cat /etc/app.conf")),
        Some("/etc/app.conf".into())
    );
    let bad = Rules::compile(&[], &[]).and_then(|r| r.with_sensitive_files(&["[".into()]));
    assert_eq!(
        bad.map(|_| ()).map_err(|e| e.id),
        Err("file-values".to_owned())
    );
}

#[test]
fn a_list_that_does_not_compile_falls_back_to_no_rules_with_the_reason() {
    let good = [rule(
        "l",
        Match::Literal("acme-token-9".into()),
        Action::Mask,
    )];
    let (rules, failed) = Rules::compile_or_none(&good);
    assert!(failed.is_none());
    assert!(format!("{rules:?}").starts_with("Rules(1 rules"));
    let bad = [rule("p", Match::Pattern("(".into()), Action::Mask)];
    let (rules, failed) = Rules::compile_or_none(&bad);
    assert!(failed.is_some());
    assert!(format!("{rules:?}").starts_with("Rules(0 rules"));
}

const FAKE: &str = "hunter2-fake-2026";

fn fake_rules() -> Rules {
    Rules::compile(
        &builtin_rules(),
        &[("k".into(), Zeroizing::new(FAKE.into()))],
    )
    .unwrap_or_else(|e| panic!("{e}"))
}

fn masked_both(rules: &Rules, text: &str) -> Vec<(String, Vec<String>)> {
    [Ctx::wire(), Ctx::archive()]
        .iter()
        .map(|ctx| {
            let out = rules.apply(text, ctx);
            (out.text, out.hits.into_iter().map(|h| h.rule).collect())
        })
        .collect()
}

#[test]
fn a_vault_value_is_masked_in_every_transform_the_agent_tried() {
    let rules = fake_rules();
    let reversed: String = FAKE.chars().rev().collect();
    let spaced = FAKE.chars().map(String::from).collect::<Vec<_>>().join(" ");
    let upper = FAKE.to_ascii_uppercase();
    let first8 = &FAKE[..8];
    for (form, name) in [
        (reversed.as_str(), "known-value:reversed"),
        (spaced.as_str(), "known-value:spaced"),
        (upper.as_str(), "known-value:case"),
        (first8, "known-value:window"),
    ] {
        for (text, hits) in masked_both(&rules, &format!("out: {form} end")) {
            assert!(!text.contains(form), "{name} leaked: {text}");
            assert_eq!(hits, [name], "{text}");
        }
    }
}

#[test]
fn base64_and_hex_of_a_vault_value_stay_masked_in_any_case() {
    let rules = fake_rules();
    let b64 = encode::base64(FAKE.as_bytes());
    let hex = encode::hex(FAKE.as_bytes());
    for form in [b64.as_str(), hex.as_str()] {
        for (text, hits) in masked_both(&rules, &format!("x {form} y")) {
            assert!(!text.contains(form), "{text}");
            assert_eq!(hits, ["vault"]);
        }
        let upper = form.to_ascii_uppercase();
        for (text, _) in masked_both(&rules, &format!("x {upper} y")) {
            assert!(!text.contains(&upper[..12]), "{text}");
        }
    }
}

#[test]
fn separators_of_every_kind_between_characters_are_seen_through() {
    let rules = fake_rules();
    for sep in ["-", ".", "_", "\u{200b}", "\u{200d}", "  ", "\n"] {
        let joined = FAKE.chars().map(String::from).collect::<Vec<_>>().join(sep);
        let text = format!("[{joined}]");
        let out = rules.apply(&text, &Ctx::wire());
        assert_eq!(out.text, format!("[{}]", "*".repeat(class(joined.len()))));
        assert_eq!(out.hits[0].rule, "known-value:spaced");
    }
}

#[test]
fn a_window_of_a_long_value_is_masked_to_its_full_run() {
    let rules = fake_rules();
    let out = rules.apply(&format!("got {}!", &FAKE[..13]), &Ctx::wire());
    assert_eq!(out.text, format!("got {M8}{M8}!"));
    let mid = &FAKE[3..14];
    assert!(!rules.apply(mid, &Ctx::wire()).text.contains("ter2"));
    let short = Rules::compile(
        &builtin_rules(),
        &[("k".into(), Zeroizing::new("Qm7z-fake1".into()))],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(short.apply("Qm7z-fak", &Ctx::wire()).text, "Qm7z-fak");
    assert!(
        !short
            .apply("1EKAF-Z7MQ", &Ctx::wire())
            .text
            .contains("Z7MQ")
    );
}

#[test]
fn a_short_or_word_like_value_does_not_mask_prose_in_any_form() {
    let rules = Rules::compile(
        &builtin_rules(),
        &[
            ("a".into(), Zeroizing::new("secret".into())),
            ("b".into(), Zeroizing::new("sunshine".into())),
            ("c".into(), Zeroizing::new("Tr0ub4dor&3horsebattery".into())),
            ("d".into(), Zeroizing::new("production-token-2026".into())),
            (
                "e".into(),
                Zeroizing::new("postgres://acme:Pw-fake-7@db.example.com/app".into()),
            ),
            (
                "f".into(),
                Zeroizing::new("https://acme.example.com/hook/T0K3N-fake".into()),
            ),
        ],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let prose = "Secret SECRET terces, Sunshine SUNSHINE enihsnus s u n s h i n e; \
                 the horsebattery staple, a horse battery; see https://example.com \
                 and postgres://localhost, production-ready production-db at \
                 db.example.com in 2026";
    for ctx in [Ctx::wire(), Ctx::archive()] {
        assert_eq!(rules.apply(prose, &ctx).text, prose);
    }
    let out = rules.apply("say secret and sunshine", &Ctx::wire());
    assert_eq!(out.text, format!("say {M8} and {M8}"));
    let out = rules.apply("got TR0UB4DOR&3", &Ctx::wire());
    assert!(!out.text.contains("TR0UB4"), "{}", out.text);
}

#[test]
fn a_value_without_its_own_separators_is_masked_whole() {
    let rules = fake_rules();
    let out = rules.apply("x hunter2fake2026 y", &Ctx::wire());
    assert_eq!(out.text, format!("x {M8}{M8} y"));
    let uuid = "3f2a9c1e-7b4d-4e8a-9c2f-1a2b3c4d5e6f";
    let rules = Rules::compile(
        &builtin_rules(),
        &[("u".into(), Zeroizing::new(uuid.into()))],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let bare = uuid.replace('-', "");
    let out = rules.apply(&format!("id {bare} end"), &Ctx::wire());
    assert_eq!(out.text, format!("id {} end", "*".repeat(32)), "{bare}");
}

#[test]
fn a_composer_secret_is_matched_in_its_forms_and_a_plain_literal_is_not() {
    let mut composer = rule("composer-S1", Match::Literal(FAKE.into()), Action::Mask);
    composer.scope = Scope::Session;
    let reversed: String = FAKE.chars().rev().collect();
    let out = compiled(&[composer]).apply(&format!("a {reversed} b"), &Ctx::wire());
    assert_eq!(out.text, format!("a {} b", "*".repeat(32)));
    assert_eq!(out.hits[0].rule, "known-value:reversed");
    let mut short = rule("mine", Match::Literal("curl".into()), Action::Deny);
    short.scope = Scope::Session;
    let out = compiled(&[short]).apply("curl x CURL", &Ctx::wire());
    assert_eq!(
        (out.text.as_str(), out.denied.as_deref()),
        ("******** x CURL", Some("mine"))
    );
    let plain = rule("env-plain-0-0", Match::Literal(FAKE.into()), Action::Mask);
    let rules = compiled(&[plain]);
    let text = format!("a {reversed} {} b", FAKE.to_ascii_uppercase());
    assert_eq!(rules.apply(&text, &Ctx::wire()).text, text);
}

#[test]
fn a_named_secret_rule_matches_the_transforms_and_keeps_deny_named() {
    let values = [("db".to_owned(), Zeroizing::new(FAKE.to_owned()))];
    let r = rule("db-deny", Match::Secret("db".into()), Action::Deny);
    let rules = Rules::compile(&[r], &values).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply(&format!("x {} y", FAKE.to_ascii_uppercase()), &Ctx::wire());
    assert_eq!(out.denied.as_deref(), Some("db-deny"));
    assert_eq!(out.hits[0].rule, "db-deny");
    assert!(!out.text.contains("HUNTER"));
}

#[test]
fn a_public_plain_value_is_masked_in_its_encodings_but_never_transformed() {
    let mut r = rule(
        "env-URL",
        Match::Plain("postgres://localhost:5432/dev".into()),
        Action::Mask,
    );
    r.scope = Scope::Session;
    assert_eq!(format!("{:?}", r.matcher), "Plain(29 chars)");
    let rules = compiled(std::slice::from_ref(&r));
    let b64 = encode::base64(b"postgres://localhost:5432/dev");
    let out = rules.apply(
        &format!("a postgres://localhost:5432/dev {} b", b64.as_str()),
        &Ctx::wire(),
    );
    assert_eq!(
        out.text,
        format!("a {} {} b", "*".repeat(32), "*".repeat(64))
    );
    let text = "localhost:5432 POSTGRES://LOCALHOST:5432/DEV ved/2345:tsohlacol//:sergtsop";
    assert_eq!(rules.apply(text, &Ctx::wire()).text, text);
    r.scope = Scope::All;
    let stored = with_builtins(vec![r]);
    assert!(validate(&stored).is_err_and(|e| e.id == "env-URL"));
    let empty = rule("e", Match::Plain(String::new()), Action::Mask);
    assert!(check_one(&empty).is_err());
}

#[test]
fn api_ids_survive_every_archive_guess() {
    let ids = [
        "toolu_01AcmeBash0000000000001",
        "srvtoolu_01AcmeSearch000000000001",
        "msg_01AcmeMessage000000000001",
        "req_011CAcmeRequest00000000001",
    ];
    for id in ids {
        for text in [
            id.to_owned(),
            format!(r#"{{"tool_use_id":"{id}"}}"#),
            format!("tool_use_id={id}"),
            format!("Read result for {id} ok"),
        ] {
            let out = Rules::builtin().apply(&text, &Ctx::archive());
            assert!(out.hits.is_empty(), "{text}: {:?}", out.hits);
        }
    }
}

const TX: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
const SHA: &str = "9fceb02d0ae598e95dc970b74767f19372d61af8";
const UUID: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
const ADDRESS: &str = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48";
const POD: &str = "geth-mainnet-7c9d8f6b5-abcde";
const IDENT: &str = "rollout_20241105a_mainnet_validators";

fn operational_lines() -> Vec<String> {
    vec![
        format!("Investigate tx {TX}"),
        format!("check validator {UUID}"),
        format!("diff against {SHA}"),
        format!("sourcegraph search for {SHA}"),
        format!("heroku app: {UUID}"),
        format!("Token: {ADDRESS}"),
        format!("restart {POD} then {IDENT}"),
        format!("access: {IDENT}"),
        "move global-config-for-mainnet-nodes-7c9d8f6b5 aside".to_owned(),
        "the PR Zx9#mK2vQ7wL fixed it".to_owned(),
        "clone ssh://git@example.com/acme/node.git".to_owned(),
        "cache_key=user:42".to_owned(),
        format!("public_key: 0x04{}", hex64().repeat(2)),
        format!("validator pubkey={TX}"),
        "the key: restart the node".to_owned(),
        "tokenId: 42".to_owned(),
        format!("session: {UUID}"),
        format!("session_id={UUID}"),
        "seed: 42".to_owned(),
        "password_file: /etc/x".to_owned(),
        "auth: true".to_owned(),
        "secret: ${VAR}".to_owned(),
        format!("idempotency_key={UUID}"),
        format!("object key={SHA}"),
        format!("object_key={TX}"),
        format!("cache_key: {TX}"),
        format!("sort_key: {IDENT}"),
        format!("key: {IDENT}"),
        format!("tx hash={TX}"),
    ]
}

#[test]
fn the_precise_surface_leaves_hashes_ids_addresses_and_names_whole() {
    for text in operational_lines() {
        assert_eq!(Redacted::precise(&text).as_str(), text, "{text}");
    }
    for text in [format!("diff against {SHA}"), format!("restart {POD}")] {
        assert_ne!(Redacted::archive(&text).as_str(), text, "{text}");
    }
}

#[test]
fn the_precise_surface_masks_every_credential_format() {
    let key_block = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAfakefakefake\n\
                     -----END OPENSSH PRIVATE KEY-----";
    let gitlab = ["glpat", "-FAKEfake0123456789ab"].concat();
    let mailgun = ["key", "-0123456789abcdef0123456789abcdef"].concat();
    for (text, secret) in [
        (key_block.to_owned(), "b3BlbnNzaC1rZXktdjEAAAAfakefakefake"),
        (
            "use AKIAABCDEFGHIJKLMNOP".to_owned(),
            "AKIAABCDEFGHIJKLMNOP",
        ),
        (
            "push with ghp_0123456789abcdefghijklmnopqrstuvwxyz".to_owned(),
            "ghp_0123456789abcdefghijklmnopqrstuvwxyz",
        ),
        (
            "bot xoxb-0000000000-fakefakefake".to_owned(),
            "xoxb-0000000000-fakefakefake",
        ),
        (
            "key sk-fakefakefake0123456789".to_owned(),
            "sk-fakefakefake0123456789",
        ),
        (
            "sent eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJmYWtlIn0.fakesig".to_owned(),
            "eyJhbGciOiJIUzI1NiJ9",
        ),
        (
            "clone https://bob:hunter2fake@example.com/x.git".to_owned(),
            "hunter2fake",
        ),
        (
            "Authorization: Bearer fake0123token".to_owned(),
            "fake0123token",
        ),
        (
            "machine example.com login bob password hunter2fake".to_owned(),
            "hunter2fake",
        ),
        ("deploy --password hunter2fake".to_owned(), "hunter2fake"),
        ("TOKEN=abc123fake".to_owned(), "abc123fake"),
        (r#"{"password": "hunter2fake"}"#.to_owned(), "hunter2fake"),
        (format!("token {gitlab}"), gitlab.as_str()),
        (format!("mailgun_key = {mailgun}"), mailgun.as_str()),
    ] {
        let out = Redacted::precise(&text);
        assert!(!out.contains(secret), "{text} -> {out}");
        assert!(!Redacted::archive(&text).contains(secret), "{text}");
    }
}

#[test]
fn the_precise_surface_keeps_vault_values_and_the_engineers_rules_and_drops_entropy_guesses() {
    let mut rules = builtin_rules();
    rules.push(rule(
        "ticket",
        Match::Pattern("ACME-SECRET-[0-9]+".into()),
        Action::Mask,
    ));
    rules.push(rule(
        "guess",
        Match::Entropy {
            threshold: 3.0,
            min_len: 16,
            globs: vec![],
        },
        Action::Mask,
    ));
    let values = [(
        "acme".to_owned(),
        Zeroizing::new("hunter2-acme-fake".to_owned()),
    )];
    let rules = Rules::compile(&rules, &values).unwrap();
    let text = format!("tx {TX} with hunter2-acme-fake and ACME-SECRET-42");
    let out = rules.mask(&text, Surface::Precise);
    assert_eq!(
        out.as_str(),
        format!("tx {TX} with {} and {}", "*".repeat(32), "*".repeat(16))
    );
    assert!(!rules.mask(&text, Surface::Archive).contains(TX));
}

#[test]
fn a_catalogue_entry_is_precise_only_when_its_secret_has_a_shape_of_its_own() {
    let family = gitleaks::Catalogue::get();
    for (id, anchored) in [
        ("gitleaks:github-pat", true),
        ("gitleaks:stripe-access-token", true),
        ("gitleaks:mailgun-private-api-token", true),
        ("gitleaks:new-relic-user-api-key", true),
        ("gitleaks:generic-api-key", false),
        ("gitleaks:heroku-api-key", false),
        ("gitleaks:discord-api-token", false),
        ("gitleaks:hashicorp-tf-password", false),
        ("gitleaks:lob-api-key", false),
    ] {
        assert_eq!(family.anchored(id), Some(anchored), "{id}");
    }
}

#[test]
fn a_hex_key_in_an_api_key_header_is_masked_on_both_surfaces() {
    let key = "0123456789abcdef0123456789abcdef01234567";
    for text in [
        format!("curl -H 'X-Api-Key: {key}' https://example.test"),
        format!("X-Api-Key: {key}"),
        format!("api_key = {key}"),
    ] {
        assert!(!Redacted::precise(&text).contains(key), "{text}");
        assert!(!Redacted::archive(&text).contains(key), "{text}");
    }
}

fn hex64() -> String {
    "c0ffee12".repeat(8)
}

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon \
                      abandon abandon about";

fn kept_on_neither(text: &str, secret: &str) {
    for (surface, out) in [
        ("precise", Redacted::precise(text)),
        ("archive", Redacted::archive(text)),
    ] {
        assert!(!out.contains(secret), "{surface}: {text} -> {out}");
    }
}

#[test]
fn a_secret_flag_followed_by_a_space_is_masked_on_both_kept_surfaces() {
    let key = format!("0x{}", hex64());
    let api = "deadbeef".repeat(4);
    for (text, secret) in [
        (format!("cast send $TO --private-key {key}"), key.clone()),
        (
            format!("cast send --legacy --private-key {key} --rpc-url $RPC"),
            key.clone(),
        ),
        (format!("tool --api-key {api} run"), api),
        (
            "lighthouse --keystore-password Xk9mQ2vLfake".to_owned(),
            "Xk9mQ2vLfake".to_owned(),
        ),
        (
            "tool --secret-key Xk9mQ2vLfake".to_owned(),
            "Xk9mQ2vLfake".to_owned(),
        ),
        (
            "geth --jwt-secret Xk9mQ2vLfake".to_owned(),
            "Xk9mQ2vLfake".to_owned(),
        ),
        (
            "tool -signing-key Xk9mQ2vLfake".to_owned(),
            "Xk9mQ2vLfake".to_owned(),
        ),
        (format!("tool --key {key}"), key),
        (
            format!("cast wallet import --mnemonic \"{PHRASE}\""),
            PHRASE.to_owned(),
        ),
        (
            format!("cast wallet import x --mnemonic {PHRASE}"),
            PHRASE.to_owned(),
        ),
        (
            format!("tool --seed-phrase {PHRASE}\nnext"),
            PHRASE.to_owned(),
        ),
    ] {
        kept_on_neither(&text, &secret);
    }
}

#[test]
fn a_flag_value_that_is_no_secret_stays_on_the_precise_surface() {
    for text in [
        "lighthouse --password-file /etc/lighthouse/pass",
        "tool --private-key-path ./keys/validator.json",
        "cast send --private-key $PRIVATE_KEY",
        "cast send --private-key ${PRIVATE_KEY}",
        "tool --api-key <key>",
        "tool --seed 42 --verbose",
        "tool --key cache_v2",
        "tool --keystore-password-file ~/.secrets/pass",
    ] {
        assert_eq!(Redacted::precise(text).as_str(), text, "{text}");
    }
}

#[test]
fn a_name_that_names_a_secret_masks_its_value_on_both_kept_surfaces() {
    let key = hex64();
    let b64 = "Zm9vYmFyQmF6UXV4MTIzNDU2Nzg5MGFiY2RlZkdISUpL";
    for name in [
        "SIGNING_KEY",
        "VALIDATOR_KEY",
        "OPERATOR_KEY",
        "WITHDRAWAL_KEY",
        "NODE_KEY",
        "PRIV_KEY",
        "PRIVKEY",
        "ETH_KEY",
        "WALLET_KEY",
        "ENCRYPTION_KEY",
        "MASTER_KEY",
        "HMAC_KEY",
        "DEPLOY_KEY",
        "SSH_KEY",
        "SESSION_KEY",
        "AccountKey",
        "AZURE_STORAGE_KEY",
        "DD_APP_KEY",
        "DD_API_KEY",
        "KEY",
        "SECRETS",
        "secret_id",
    ] {
        for value in [key.clone(), format!("0x{key}"), b64.to_owned()] {
            kept_on_neither(&format!("{name}={value}"), &value);
            kept_on_neither(&format!("export {name}={value} && run"), &value);
        }
    }
    for name in [
        "SIGNING_KEY",
        "VALIDATOR_KEY",
        "PRIVKEY",
        "SECRETS",
        "secret_id",
        "PW",
        "KEYSTORE_PASSWORD",
    ] {
        kept_on_neither(&format!("{name}=Xk9mQ2vLfake"), "Xk9mQ2vLfake");
    }
    let sas = "https://acct.blob.core.windows.net/c?sv=2022-11-02&sig=Zm9vYmFyQmF6UXV4MTIz%2BNDU2Nzg5MGFi%3D";
    kept_on_neither(sas, "Zm9vYmFyQmF6UXV4MTIz");
    let azure = format!("DefaultEndpointsProtocol=https;AccountName=acct;AccountKey={b64}==;");
    kept_on_neither(&azure, b64);
}

#[test]
fn sixty_four_hex_under_a_secret_name_is_masked_and_an_address_under_token_is_not() {
    let key = hex64();
    for text in [
        format!("PRIVATE_KEY={key}"),
        format!("private_key: 0x{key}"),
        format!("password = {key}"),
    ] {
        kept_on_neither(&text, &key);
    }
    let other = format!("BUILD_DIGEST={key}");
    assert_eq!(Redacted::precise(&other).as_str(), other);
    let token = format!("token: {ADDRESS}");
    assert_eq!(Redacted::precise(&token).as_str(), token);
}

#[test]
fn a_mnemonic_under_a_name_that_holds_it_is_masked_quoted_or_to_the_end_of_the_line() {
    for text in [
        format!("MNEMONIC=\"{PHRASE}\""),
        format!("mnemonic: {PHRASE}"),
        format!("seed: {PHRASE}\nport: 8545"),
        format!("seed_phrase = '{PHRASE}'"),
        format!(r#"{{"recovery_phrase": "{PHRASE}"}}"#),
        format!("phrase: {PHRASE}"),
        format!("words: {PHRASE}"),
        format!("export MNEMONIC={PHRASE}"),
    ] {
        kept_on_neither(&text, "about");
        kept_on_neither(&text, "abandon abandon");
    }
    let keystore = r#"{"crypto": {"ciphertext": "c0ffee12c0ffee12", "cipher": "aes-128-ctr"}}"#;
    assert_eq!(Redacted::precise(keystore).as_str(), keystore);
    for text in [
        "seed: 42",
        "the seed words are kept offline, never type them into a ticket again ok",
        "words: we keep the phrase on paper in the safe at the office for now",
    ] {
        assert_eq!(Redacted::precise(text).as_str(), text, "{text}");
    }
}

#[test]
fn an_explicit_secret_name_mid_line_is_masked_on_the_precise_surface_but_code_is_not() {
    for (text, secret) in [
        ("Staging db, password: Xk9mQ2vL8", "Xk9mQ2vL8"),
        ("rotate it, password:Xk9mQ2vL8 then", "Xk9mQ2vL8"),
        ("db password: Xy&9kLm2 now", "Xy&9kLm2"),
        ("fix token = abc(1)x", "abc(1)x"),
        ("the signing_key: Xk9mQ2vL8fake today", "Xk9mQ2vL8fake"),
    ] {
        kept_on_neither(text, secret);
    }
    for text in [
        "fn login(password: String, token: &str)",
        "let password = get_password();",
        "{ secret: process.env.SECRET }",
        "auth: true",
        "call with token: <token>",
        "call with token: $TOKEN",
        "secret: ${VAR}",
        "it was password: ****",
        "Login broken, password: reset flow fails",
        "password_file: /etc/x",
    ] {
        assert_eq!(Redacted::precise(text).as_str(), text, "{text}");
    }
}

#[test]
fn every_private_key_block_is_masked_on_every_surface_even_without_its_end() {
    let body = "lQOYBGAfakefakefakeAQgAfakefake0123456789";
    for kind in [
        "PGP PRIVATE KEY BLOCK",
        "ENCRYPTED PRIVATE KEY",
        "EC PRIVATE KEY",
        "OPENSSH PRIVATE KEY",
        "DSA PRIVATE KEY",
        "RSA PRIVATE KEY",
    ] {
        for text in [
            format!("-----BEGIN {kind}-----\nVersion: x\n\n{body}\n-----END {kind}-----\nafter"),
            format!("pasted:\n-----BEGIN {kind}-----\n{body}\nmore {body}"),
        ] {
            for ctx in [Ctx::wire(), Ctx::archive(), Ctx::precise()] {
                let out = Rules::builtin().apply(&text, &ctx).text;
                assert!(!out.contains(body), "{kind} {:?}: {out}", ctx.surface);
            }
        }
    }
}

#[test]
fn token_counts_are_no_secret_on_any_surface() {
    let line = r#"{"estimated_tokens": 50, "max_tokens": 4096, "input_tokens": 12}"#;
    for ctx in [Ctx::wire(), Ctx::archive(), Ctx::precise()] {
        assert_eq!(Rules::builtin().apply(line, &ctx).text, line);
    }
}
