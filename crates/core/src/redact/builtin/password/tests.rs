use super::*;

const PW: &str = "qmzr&*Kxtwplo4ve;u31%*";

#[test]
fn a_bare_password_in_prose_markdown_or_a_command_is_found() {
    for (text, want) in [
        (format!("- `{PW}`"), PW),
        (format!("printf '%s' '{PW}' > $d/p1"), PW),
        (format!("the password is {PW}."), PW),
        ("try Hunter2-Admin!x now".to_owned(), "Hunter2-Admin!x"),
    ] {
        let spans = find(&text);
        let got: Vec<&str> = spans.iter().map(|(s, e)| &text[*s..*e]).collect();
        assert_eq!(got, [want], "{text}");
    }
}

#[test]
fn paths_urls_code_digests_and_templates_are_not_passwords() {
    for w in [
        "/home/user/Work/.monochrome-worktrees/5e748311",
        "https://Example.com/a1",
        "dev@example.com",
        "Dev1@example.com",
        "&run(Abc123x)",
        "parseHTTPResponse2",
        "std::collections::HashMap",
        "claude-opus-4-1-20250805",
        "mono_core::redact::Rules",
        "Vec<String>",
        "--output=Build123",
        "TOKEN=Abc123!xyz",
        "f(Abc123!xyz)",
        "{{.Values.image2}}",
        "${HOME}/Bin2x",
        "3f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a",
        "123e4567-e89b-12d3-a456-426614174000",
        "password=****************",
        "Short1!",
        "alllowercaseletters",
        "ubuntu-22.04-AMD64",
        "README.Md2-x",
        "#Section-2-Intro",
        "**Bold-heading",
        "Hello-World.Again",
        "&StoreHandle2",
        "!list.isEmpty2",
        "mcp__claude_ai_Linear__*",
        "user?.profileName2",
        "0..=MAX_LEN_2",
        "src/main.rs:12:##",
        "+%Y-%m-%dT%H:%M",
        "4f3a2b1c0d9e8f7a@v4",
        "12:**Heading2**",
        "^Start.*End9",
        "Tom&amp;Jerry2x",
        "a.isSet2!=done&&ok",
        "pkg.name:~1234X",
        "Spec:mode=12/34",
        "build-2026-10-2*.Log",
        "HEAD^Main2x_ref",
        "v1.2Ab..main~3x",
        "$ANSIBLE_VAULT;1.1;AES256",
        "x-upstreamTime;dur=123",
    ] {
        assert!(!password_like(w), "{w}");
        assert!(find(w).is_empty(), "{w}");
    }
    assert!(password_like(PW));
    assert!(!password_like(&"Ab1!".repeat(40)), "data, not a password");
    assert!(!password_like("ðářóľł-Ab1!xyz"), "ASCII only");
}

#[test]
fn prose_punctuation_around_a_word_is_not_part_of_it() {
    let text = format!("({PW}), then");
    let spans = find(&text);
    assert_eq!(spans.len(), 1);
    assert_eq!(&text[spans[0].0..spans[0].1], PW);
    assert_eq!(trimmed("f(a)", 0, 4), Some((0, 4)), "a call keeps its pair");
    assert_eq!(trimmed("(a)", 0, 3), Some((1, 2)), "a pair around goes");
    assert_eq!(trimmed("((", 0, 2), None);
}

#[test]
fn a_password_of_letters_and_digits_only_is_found_but_ids_and_names_are_not() {
    let pw = "Qmzr8241kxtwplv307ab9";
    let text = format!("printf '%s' '{pw}'");
    let got: Vec<&str> = find(&text).iter().map(|(s, e)| &text[*s..*e]).collect();
    assert_eq!(got, [pw]);
    for w in [
        "req_011CgNtmzf361HQP5un6aMxm",
        "toolu_01StkEmQMXcSDxxrsZvMPFRA",
        "parseHTTPResponse2",
        "sha256sumChecker",
        "Utf8Decoder16Bit",
        "claude-opus-4-1-20250805",
    ] {
        assert!(!password_like(w), "{w}");
    }
}

const GIT_LOG: &str = include_str!("../../../../../../tests/fixtures/git/log.txt");

#[test]
fn nul_separates_words_but_escape_does_not() {
    assert!(GIT_LOG.contains('\0'));
    assert!(find(GIT_LOG).is_empty());
    let text = format!("2026-09-06T11:00:00+03:00\0{PW}\0Acme");
    let spans = find(&text);
    assert_eq!(spans.len(), 1);
    assert_eq!(&text[spans[0].0..spans[0].1], PW);
    assert!(find("\x1b[1;32mAbc1!xyzQwerty\x1b[0m").is_empty());
}

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");

fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
    match v {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        serde_json::Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn measure() -> Vec<(String, usize)> {
    let root = std::path::Path::new(FIXTURES);
    let mut all = Vec::new();
    files(root, &mut all);
    all.sort();
    let mut table = Vec::new();
    for f in all {
        let rel = f.strip_prefix(root).unwrap().to_string_lossy().into_owned();
        if rel.starts_with("redact/gitleaks") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&f) else {
            continue;
        };
        let mut texts = Vec::new();
        if f.extension().is_some_and(|e| e == "jsonl") {
            for l in raw.lines() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
                    strings(&v, &mut texts);
                }
            }
        } else {
            texts.push(raw);
        }
        let n: usize = texts.iter().map(|t| find(t).len()).sum();
        if n > 0 {
            table.push((rel, n));
        }
    }
    table
}

#[test]
fn captured_fixtures_hold_no_false_positive() {
    assert_eq!(measure(), [("redact/key.pem.txt".to_owned(), 2)]);
}
