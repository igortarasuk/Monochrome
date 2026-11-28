use super::*;

const SAMPLES: &str = include_str!("../../../../../tests/fixtures/redact/gitleaks/samples.jsonl");

fn unbase64(s: &str) -> Vec<u8> {
    let val = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("not base64: {c}"),
        }
    };
    let mut out = Vec::new();
    for chunk in s.as_bytes().chunks(4) {
        let n = chunk.iter().take_while(|c| **c != b'=').count();
        let mut acc = 0u32;
        for (i, c) in chunk.iter().take(n).enumerate() {
            acc |= val(*c) << (18 - 6 * i);
        }
        let bytes = acc.to_be_bytes();
        out.extend_from_slice(&bytes[1..n.max(1)]);
    }
    out
}

#[derive(serde::Deserialize)]
struct Sample {
    id: String,
    tps: Vec<String>,
    fps: Vec<String>,
    #[serde(default)]
    tp_paths: Vec<String>,
    #[serde(default)]
    fp_paths: Vec<String>,
}

fn samples() -> Vec<Sample> {
    SAMPLES
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

fn text(b64: &str) -> String {
    String::from_utf8(unbase64(b64)).unwrap_or_else(|e| panic!("{e}"))
}

fn hits(c: &Catalogue, ix: usize, t: &str, path: Option<&str>) -> bool {
    c.active(t)[ix] && !c.find(ix, t, path, Surface::Archive).is_empty()
}

#[test]
fn base64_of_the_samples_decodes() {
    assert_eq!(unbase64("aGk="), b"hi");
    assert_eq!(unbase64("aGkh"), b"hi!");
    assert_eq!(unbase64("aA=="), b"h");
}

#[test]
fn the_vendored_file_compiles_but_for_the_pinned_skips() {
    let c = Catalogue::get();
    let skipped: Vec<String> = c
        .skipped()
        .iter()
        .map(|(id, why)| format!("{id}: {why}"))
        .collect();
    assert_eq!(skipped, ["pkcs12-file: path only"], "{skipped:#?}");
    assert_eq!(c.total, 222);
    assert_eq!(c.ids().len(), c.total - skipped.len());
    assert!(c.ids().iter().all(|id| id.starts_with(PREFIX)));
    assert_eq!(
        c.index("gitleaks:github-pat"),
        c.ids().iter().position(|i| i == "gitleaks:github-pat")
    );
}

#[test]
fn every_rule_finds_upstreams_true_positives_and_spares_its_false_positives() {
    let c = Catalogue::get();
    let mut missed = Vec::new();
    let mut flagged = Vec::new();
    let mut checked = 0;
    for s in samples() {
        let Some(ix) = c.index(&format!("{PREFIX}{}", s.id)) else {
            assert!(
                c.skipped().iter().any(|(id, _)| *id == s.id),
                "{} unknown",
                s.id
            );
            continue;
        };
        for (k, tp) in s.tps.iter().enumerate() {
            let t = text(tp);
            checked += 1;
            if !hits(c, ix, &t, s.tp_paths.get(k).map(String::as_str)) {
                missed.push(format!("{} tp #{k}", s.id));
            }
        }
        for (k, fp) in s.fps.iter().enumerate() {
            let t = text(fp);
            checked += 1;
            if hits(c, ix, &t, s.fp_paths.get(k).map(String::as_str)) {
                flagged.push(format!("{} fp #{k}", s.id));
            }
        }
    }
    assert!(checked > 1500, "{checked}");
    assert!(missed.is_empty(), "{} missed: {missed:#?}", missed.len());
    assert!(
        flagged.is_empty(),
        "{} flagged: {flagged:#?}",
        flagged.len()
    );
}

#[test]
fn a_rule_runs_only_near_its_keyword() {
    let c = Catalogue::get();
    let ix = c.index("gitleaks:github-pat").unwrap_or(usize::MAX);
    let token = format!("ghp_{}", "aB3dE5gH7jK9mN1pQ3sT5vX7zA9cD1fG2hJ4");
    assert!(c.active(&token)[ix]);
    assert!(!c.active("nothing here")[ix]);
    assert_eq!(
        c.find(ix, &token, None, Surface::Archive),
        [(0, token.len())]
    );
}

#[test]
fn the_secret_group_and_first_group_give_the_span() {
    let c = Catalogue::get();
    let ix = c.index("gitleaks:generic-api-key").unwrap_or(usize::MAX);
    let src = "api_key = \"Zx81Kq0Lm7Rt4Vw2Ny6Pb3\"";
    let spans = c.find(ix, src, None, Surface::Archive);
    let at = src.find("Zx81").unwrap_or(0);
    assert_eq!(spans, [(at, at + 22)]);
}

#[test]
fn allowlists_and_entropy_drop_findings() {
    let c = Catalogue::get();
    let ix = c.index("gitleaks:generic-api-key").unwrap_or(usize::MAX);
    assert!(
        c.find(
            ix,
            "api_key = \"exampleexampleexample\"",
            None,
            Surface::Archive
        )
        .is_empty()
    );
    assert!(
        c.find(
            ix,
            "api_key = \"aaaaaaaaaaaaaaaaaaaa\"",
            None,
            Surface::Archive
        )
        .is_empty()
    );
    let src = "api_key = \"Zx81Kq0Lm7Rt4Vw2Ny6Pb3\"";
    assert!(
        c.find(ix, src, Some("web/package-lock.json"), Surface::Archive)
            .is_empty()
    );
}

#[test]
fn spans_snap_to_character_boundaries_and_trim_newlines() {
    let t = "aé";
    assert_eq!(snap(t, 2, 2), (1, 3));
    assert_eq!(trim_newlines(b"\nab\n", 0, 4), (1, 3));
    assert!((entropy(b"ab") - 1.0).abs() < 1e-9);
    assert!(entropy(b"").abs() < f64::EPSILON);
}

#[test]
fn a_file_that_does_not_parse_is_one_skip() {
    let c = Catalogue::parse("not = [toml");
    assert!(c.ids().is_empty());
    assert_eq!(c.skipped().len(), 1);
    let c = Catalogue::parse(
        "[[rules]]\nid = \"bad\"\nregex = '''(?<=x)y'''\n[[rules]]\nid = \"ok\"\nregex = '''z'''\n",
    );
    assert_eq!(c.ids(), ["gitleaks:ok"]);
    assert_eq!(
        c.skipped(),
        [("bad".to_owned(), "unsupported syntax".to_owned())]
    );
}

#[test]
fn and_allowlists_need_every_check() {
    let c = Catalogue::parse(concat!(
        "[[rules]]\nid = \"r\"\nregex = '''k=(\\w+)'''\n",
        "[[rules.allowlists]]\ncondition = \"AND\"\nregexTarget = \"line\"\n",
        "regexes = ['''skip''']\nstopwords = [\"zz\"]\n",
    ));
    assert_eq!(c.find(0, "k=abzz skip", None, Surface::Archive).len(), 0);
    assert_eq!(c.find(0, "k=abzz", None, Surface::Archive).len(), 1);
    assert_eq!(c.find(0, "k=ab skip", None, Surface::Archive).len(), 1);
}

#[test]
fn a_brace_that_is_no_repetition_is_a_literal_as_in_go() {
    assert_eq!(go_syntax(r"^\$(?:\d+|{\d+})$"), r"^\$(?:\d+|\{\d+})$");
    assert_eq!(go_syntax(r"^\${(?:[A-Z_]+)}$"), r"^\$\{(?:[A-Z_]+)}$");
    assert_eq!(go_syntax(r"a{2}b{1,}c{1,3}[{]\{"), r"a{2}b{1,}c{1,3}[{]\{");
    assert!(compile(r"^\${(?:[A-Z_]+|[a-z_]+)}$").is_ok());
}
