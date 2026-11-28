use super::assign::{ENTROPY_BITS, ENTROPY_MIN, random, tier};
use super::named::Tier;
use super::*;
use crate::redact::{Ctx, Rules, builtin_rules, class, with_builtins};

const DOTENV: &str = include_str!("../../../../../tests/fixtures/redact/dotenv.env");
const NETRC: &str = include_str!("../../../../../tests/fixtures/redact/netrc");
const YAML: &str = include_str!("../../../../../tests/fixtures/redact/config.yml");
const PEM: &str = include_str!("../../../../../tests/fixtures/redact/key.pem.txt");
const CURL: &str = include_str!("../../../../../tests/fixtures/redact/curl-v.txt");
const ANSIBLE: &str =
    include_str!("../../../../../tests/fixtures/redact/ansible-vault-view-error.txt");

fn stars(n: usize) -> String {
    "*".repeat(class(n))
}

fn swapped(src: &str, swaps: &[(&str, String)]) -> String {
    swaps.iter().fold(src.to_owned(), |acc, (from, to)| {
        assert!(acc.contains(from), "{from} not in sample");
        acc.replacen(from, to, 1)
    })
}

fn wire(text: &str) -> crate::redact::Outcome {
    Rules::builtin().apply(text, &Ctx::wire())
}

fn rule_ids(out: &crate::redact::Outcome) -> Vec<&str> {
    out.hits.iter().map(|h| h.rule.as_str()).collect()
}

#[test]
fn a_dotenv_file_keeps_its_keys_and_loses_every_secret_value() {
    let out = wire(DOTENV);
    let want = swapped(
        DOTENV,
        &[
            ("DB_PASSWORD=hunter", format!("DB_PASSWORD={}", stars(6))),
            ("API_TOKEN=abcdefghij", format!("API_TOKEN={}", stars(10))),
            ("SMTP_PASS=letmein", format!("SMTP_PASS={}", stars(7))),
            ("'topsecretvalue'", format!("'{}'", stars(14))),
            ("q8Zr2LmX0vB7nT4wPa9s", stars(20)),
            ("app:hunter@", format!("app:{}@", stars(6))),
        ],
    );
    assert_eq!(out.text, want);
    assert!(out.text.contains("PRIVATE_KEY_PATH=/srv/acme/key.pem"));
    assert_eq!(
        rule_ids(&out),
        [
            "assign",
            "assign",
            "assign",
            "assign",
            "assign",
            "url-userinfo"
        ]
    );
}

#[test]
fn a_netrc_masks_each_password_token() {
    let out = wire(NETRC);
    let want = swapped(
        NETRC,
        &[
            ("password hunter", format!("password {}", stars(6))),
            ("password letmein", format!("password {}", stars(7))),
            ("password guest", format!("password {}", stars(5))),
        ],
    );
    assert_eq!(out.text, want);
    assert_eq!(rule_ids(&out), ["netrc", "netrc", "netrc"]);
}

#[test]
fn a_yaml_config_masks_secret_keys_and_keeps_paths_and_references() {
    let out = wire(YAML);
    let want = swapped(
        YAML,
        &[
            ("password: hunter", format!("password: {}", stars(6))),
            ("secret: topsecretvalue", format!("secret: {}", stars(14))),
            ("\"abcdefghij\"", format!("\"{}\"", stars(10))),
        ],
    );
    assert_eq!(out.text, want);
    assert_eq!(rule_ids(&out), ["assign", "assign", "assign"]);
}

#[test]
fn a_private_key_body_is_masked_and_its_armour_and_certificates_stay() {
    let pem = PEM.replace("ACME TEST KEY", "OPENSSH PRIVATE KEY");
    let head = "-----BEGIN OPENSSH PRIVATE KEY-----\n";
    let from = pem.find(head).map_or(0, |i| i + head.len());
    let to = pem.find("\n-----END OPENSSH").unwrap_or(0);
    let body = &pem[from..to];
    let out = wire(&pem);
    assert_eq!(out.text, pem.replacen(body, &stars(body.len()), 1));
    assert!(
        out.text
            .contains("MIIBszCCAVmgAwIBAgIUZmFrZWNlcnRpZmljYXRlLW5vdC1yZWFs")
    );
    assert_eq!(rule_ids(&out), ["pk-block"]);
    let cut = &pem[..from + 20];
    assert_eq!(wire(cut).text, format!("{}{}", &pem[..from], stars(20)));
}

#[test]
fn a_curl_header_dump_masks_bearer_and_basic_tokens_only() {
    let out = wire(CURL);
    let want = swapped(
        CURL,
        &[
            ("Bearer abcdefghij", format!("Bearer {}", stars(10))),
            ("Basic Ym9iOmh1bnRlcg==", format!("Basic {}", stars(16))),
        ],
    );
    assert_eq!(out.text, want);
    assert_eq!(rule_ids(&out), ["auth-header", "auth-header"]);
}

#[test]
fn the_archive_masks_the_same_samples() {
    let pem = PEM.replace("ACME TEST KEY", "OPENSSH PRIVATE KEY");
    for (sample, secrets) in [
        (
            DOTENV,
            &["hunter", "abcdefghij", "letmein", "topsecretvalue"][..],
        ),
        (NETRC, &["hunter", "letmein", "guest"][..]),
        (YAML, &["hunter", "topsecretvalue", "abcdefghij"][..]),
        (pem.as_str(), &["QyNTUxOQAAACBhY21l"][..]),
        (CURL, &["abcdefghij", "Ym9iOmh1bnRlcg"][..]),
    ] {
        let out = crate::redact::redact_text(sample);
        for s in secrets {
            assert!(!out.contains(s), "{s} left in {out}");
        }
    }
}

#[test]
fn code_prose_and_short_ids_sent_to_the_model_stay_as_written() {
    for src in [
        r#"let name = "value";"#,
        r#"name = "value""#,
        r#"{"name": "value", "id": 1234}"#,
        "fn connect(token: &str, password: Option<String>) -> Result<()>",
        "struct Config {\n    token: String,\n    password: SecretString,\n}",
        "    def login(self, password: str) -> None:",
        "interface A {\n  token: string;\n}",
        "if token == expected:",
        "token = get_token()",
        "self.password = password",
        "f(token=token)",
        "password = config.db.password",
        "Rotate the API token and the DB password every 90 days.",
        "Set PASSWORD and TOKEN in your shell before running deploy.",
        "Before the deploy, check the token: it expires hourly.",
        "Password reset links expire after one hour.",
        "user_id=42 PORT=5432 TOKEN_ID=12345 issue ENG-1",
        "TOKEN_TTL=3600\nAUTH_ENABLED=true\nPASSWORD_MIN_LENGTH=12",
        "secrets: none",
        "token: ${{ secrets.DEPLOY_TOKEN }}",
        "version=1.2.3 image=ubuntu-22.04-amd64",
        "sha=3f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a",
        "uuid=123e4567-e89b-12d3-a456-426614174000",
        "model: claude-opus-4-1-20250805",
        r#"headers = {"Authorization": f"Bearer {token}"}"#,
        "Authorization: Bearer",
        "url = \"https://example.com/a\"",
    ] {
        let out = wire(src);
        assert_eq!(out.text, src, "{src}: {:?}", out.hits);
    }
}

#[test]
fn every_assignment_shape_masks_a_secret_name_value() {
    for (src, want) in [
        ("export DB_PASS=letters", "export DB_PASS=********"),
        ("--password=letters ok", "--password=******** ok"),
        ("-H 'X-Api-Key: letters'", "-H 'X-Api-Key: ********'"),
        (
            "GET /a?token=letters&page=2",
            "GET /a?token=********&page=2",
        ),
        ("PASSWORD := letters", "PASSWORD := ********"),
        (r#"{"api_key": "letters"}"#, r#"{"api_key": "********"}"#),
        ("  - auth: letters", "  - auth: ********"),
        ("3\tclientSecret: letters", "3\tclientSecret: ********"),
        ("dbPassword=letters", "dbPassword=********"),
        ("mytoken = \"abc\"", "mytoken = \"********\""),
        ("conn.dsn = letters", "conn.dsn = ********"),
    ] {
        assert_eq!(wire(src).text, want, "{src}");
    }
}

#[test]
fn key_names_rank_by_their_parts() {
    for (key, want) in [
        ("DB_PASSWORD", Tier::Name),
        ("dbPassword", Tier::Name),
        ("X-Api-Key", Tier::Name),
        ("APIKey", Tier::Name),
        ("SMTP_PASS", Tier::Name),
        ("connection.string", Tier::Name),
        ("PRIVATE_KEY_PATH", Tier::Other),
        ("TOKEN_URL", Tier::Other),
        ("AUTHOR", Tier::Other),
        ("tokenizer", Tier::Other),
        ("passenger", Tier::Other),
        ("mytoken", Tier::Ending),
        ("Authorization", Tier::Ending),
    ] {
        assert_eq!(tier(key), want, "{key}");
    }
}

#[test]
fn only_random_values_pass_the_entropy_check() {
    assert_eq!(ENTROPY_MIN, 16);
    assert!((ENTROPY_BITS - 3.5).abs() < f64::EPSILON);
    for w in [
        "q8Zr2LmX0vB7nT4wPa9s",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLE",
    ] {
        assert!(random(w), "{w}");
    }
    for w in [
        "abc123",
        "ubuntu-22.04-amd64",
        "claude-opus-4-1-20250805",
        "3f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a",
        "123e4567-e89b-12d3-a456-426614174000",
        "user1234user1234",
        "/srv/acme/key.pem",
        "postgres://app:x@db.example.com:5432/w",
    ] {
        assert!(!random(w), "{w}");
    }
}

#[test]
fn url_credentials_lose_only_the_password() {
    for (src, want) in [
        (
            "https://bob:pw@example.com/x",
            "https://bob:********@example.com/x",
        ),
        (
            "https://tokenonly@example.com",
            "https://****************@example.com",
        ),
        ("https://bob:@example.com", "https://bob:@example.com"),
    ] {
        assert_eq!(wire(src).text, want, "{src}");
    }
}

#[test]
fn a_netrc_password_needs_a_machine_line_nearby() {
    let far = "machine a.example.com\nx\nx\nx\nx\npassword hunter";
    assert_eq!(wire(far).text, far);
    let near = "1\tmachine a.example.com\n2\t  password hunter";
    assert_eq!(
        wire(near).text,
        "1\tmachine a.example.com\n2\t  password ********"
    );
}

#[test]
fn multibyte_text_around_a_value_survives() {
    let src = "ðářóľł: ťáķ\nTOKEN=źńáčéńńä ✓\nSECRET=a✓b";
    let out = wire(src);
    assert_eq!(
        out.text,
        format!("ðářóľł: ťáķ\nTOKEN={} ✓\nSECRET={}", stars(14), stars(5))
    );
}

#[test]
fn a_stored_list_gets_new_built_ins_in_their_default_place() {
    let old: Vec<_> = builtin_rules()
        .into_iter()
        .filter(|r| r.id != "auth-header" && r.id != "netrc")
        .collect();
    let ids: Vec<String> = with_builtins(old).into_iter().map(|r| r.id).collect();
    let want = all_ids();
    assert_eq!(ids, want);
    let mine = crate::redact::Rule::new("mine", crate::redact::Match::Secret("x".into()));
    let ids: Vec<String> = with_builtins(vec![mine])
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids.first().map(String::as_str), Some("mine"));
    assert_eq!(ids[1..], want[..]);
}

const PASSWORDISH: &str = "qmzr&*Kxtwplo4ve;u31%*";

#[test]
fn a_key_after_a_backtick_masks_its_whole_value() {
    let src = format!("- `TOKEN={PASSWORDISH}`, ťóþťó");
    let want = format!("- `TOKEN={}`, ťóþťó", stars(PASSWORDISH.len()));
    assert_eq!(wire(&src).text, want);
    assert_eq!(crate::redact::redact_text(&src), want);
    for open in ["(", "[", "\"", "'"] {
        let src = format!("{open}password={PASSWORDISH}");
        let out = crate::redact::redact_text(&src);
        assert!(!out.contains("u31"), "{src} -> {out}");
    }
}

#[test]
fn a_secret_name_value_runs_through_punctuation_to_the_end_of_the_word() {
    for surface in [wire, |t: &str| Rules::builtin().apply(t, &Ctx::archive())] {
        for src in [
            format!("password: {PASSWORDISH}"),
            format!("DB_PASSWORD={PASSWORDISH} next"),
            format!("export TOKEN={PASSWORDISH}"),
        ] {
            let out = surface(&src).text;
            assert!(!out.contains("u31"), "{src} -> {out}");
            assert!(!out.contains("Kxtw"), "{src} -> {out}");
        }
    }
    assert_eq!(
        wire(&format!("password: {PASSWORDISH}")).text,
        format!("password: {}", stars(PASSWORDISH.len()))
    );
}

#[test]
fn paths_and_digests_under_plain_keys_stay() {
    for src in [
        ANSIBLE,
        concat!(
            r#"{"device_id":"3c4f0b1e9a7d2c5b8e6f4a3d2c1b0a9f8e7d6c5b4a39281706f5e4d3c2b1a090","#,
            r#""account_uuid":"123e4567-e89b-12d3-a456-426614174000"}"#
        ),
    ] {
        assert_eq!(wire(src).text, src, "{src}");
        let archive = Rules::builtin().apply(src, &Ctx::archive());
        assert!(!rule_ids(&archive).contains(&"assign"), "{src}");
    }
}

#[test]
fn a_bare_password_is_masked_on_the_wire_and_in_the_archive() {
    let src = format!("- `{PASSWORDISH}`");
    let sent = wire(&src);
    assert_eq!(sent.text, format!("- `{}`", stars(PASSWORDISH.len())));
    assert_eq!(rule_ids(&sent), ["password-like"]);
    let archive = Rules::builtin().apply(&src, &Ctx::archive());
    assert_eq!(archive.text, format!("- `{}`", stars(PASSWORDISH.len())));
    assert_eq!(rule_ids(&archive), ["password-like"]);
}

#[test]
fn a_macos_temp_root_is_no_secret_on_either_surface() {
    let root = "/var/folders/ph/y3_skffx0pj_m6p704gj4kbw0000gn/T/.tmpEsZpLD";
    for text in [
        format!("{root}/check-token.sh"),
        format!("/private{root}/x"),
        format!("TMPDIR={root}"),
        format!("cd {root} && ls"),
    ] {
        for ctx in [Ctx::wire(), Ctx::archive()] {
            let out = Rules::builtin().apply(&text, &ctx);
            assert_eq!(out.text, text, "{:?}: {:?}", ctx.surface, rule_ids(&out));
        }
    }
    let leaked = format!("{root}/sk_{}_9f8a7b6c5d4e3f2a1b0c9d8e", "live");
    assert!(
        !Rules::builtin()
            .apply(&leaked, &Ctx::archive())
            .hits
            .is_empty()
    );
}

#[test]
fn the_shells_working_directory_is_no_password() {
    for key in ["PWD", "OLDPWD"] {
        assert_eq!(tier(key), Tier::Other, "{key}");
        for root in [
            "/home/acme/src/app",
            "/var/folders/ph/y3_skffx0pj_m6p704gj4kbw0000gn/T/x",
        ] {
            let text = format!("{key}={root}");
            for ctx in [Ctx::wire(), Ctx::archive()] {
                let out = Rules::builtin().apply(&text, &ctx);
                assert_eq!(out.text, text, "{:?}: {:?}", ctx.surface, rule_ids(&out));
            }
        }
    }
    assert_eq!(tier("DB_PWD"), Tier::Name, "a password still is");
    let out = Rules::builtin().apply("DB_PWD=hunter2hunter2", &Ctx::archive());
    assert!(!out.text.contains("hunter2"), "{}", out.text);
}
