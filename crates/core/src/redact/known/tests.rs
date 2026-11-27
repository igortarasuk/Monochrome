use super::*;

const FAKE: &str = "hunter2-fake-2026";

fn forms(k: &Known, text: &str) -> Vec<(String, Form)> {
    k.find(text)
        .into_iter()
        .map(|(s, e, f)| (text[s..e].to_owned(), f))
        .collect()
}

#[test]
fn each_form_is_found_and_named() {
    let k = Known::new([FAKE]);
    let reversed: String = FAKE.chars().rev().collect();
    let b64 = encode::base64(FAKE.as_bytes());
    let text = format!(
        "{FAKE} {} {reversed} h u n t e r 2 - f a k e - 2 0 2 6 hunter2-f {} x",
        FAKE.to_uppercase(),
        b64.to_lowercase()
    );
    let got: Vec<Form> = forms(&k, &text).into_iter().map(|(_, f)| f).collect();
    assert_eq!(
        got,
        [
            Form::Exact,
            Form::Case,
            Form::Reversed,
            Form::Spaced,
            Form::Window,
            Form::Case
        ]
    );
    let names: Vec<_> = [
        Form::Exact,
        Form::Case,
        Form::Reversed,
        Form::Spaced,
        Form::Window,
    ]
    .into_iter()
    .map(Form::name)
    .collect();
    assert_eq!(
        names,
        [
            None,
            Some("case"),
            Some("reversed"),
            Some("spaced"),
            Some("window")
        ]
    );
    assert!(k.len() > 10);
}

#[test]
fn a_window_grows_to_the_run_and_stops_on_a_char_boundary() {
    let k = Known::new(["Qm7z-fake-2026é9"]);
    assert_eq!(forms(&k, "[qm7z-fake-20x]")[0].0, "qm7z-fake-20");
    let got = forms(&k, "fake-2026éé");
    assert_eq!(got, [("fake-2026é".to_owned(), Form::Window)]);
    let w = Known::new(["Tr0ub4dor&3horsebattery"]);
    assert_eq!(forms(&w, "horsebattery"), Vec::new());
}

#[test]
fn stripped_spans_map_back_over_multibyte_separators() {
    let k = Known::new([FAKE]);
    let joined: String = FAKE
        .chars()
        .flat_map(|c| [c, '\u{200b}', '\u{00ad}'])
        .collect();
    let text = format!("é {joined}é");
    let got = k.find(&text);
    assert_eq!(got.len(), 1);
    let (s, e, f) = got[0];
    assert_eq!(f, Form::Spaced);
    assert_eq!(
        &text[s..e],
        joined.trim_end_matches(['\u{200b}', '\u{00ad}'])
    );
    assert_eq!(forms(&k, FAKE), [(FAKE.to_owned(), Form::Exact)]);
    assert_eq!(forms(&k, "no separators at all here"), Vec::new());
}

#[test]
fn short_and_plain_values_keep_their_exact_case_only() {
    assert!(!transformable("secret"));
    assert!(!transformable("sunshine"));
    assert!(transformable("sunshine2"));
    assert!(transformable("correcthorsebattery"));
    assert_eq!(classes("ab1-"), 3);
    let k = Known::new(["secret", "sunshine", "secret"]);
    assert_eq!(forms(&k, "secret Secret enihsnus sunshine").len(), 2);
    assert_eq!(Known::default().find("anything"), Vec::new());
    assert_eq!(Known::default().len(), 0);
}

#[test]
fn separators_and_trailing_breaks() {
    for c in [' ', '\n', '\t', '-', '.', '_', '\u{200d}', '\u{feff}'] {
        assert!(separator(c), "{c:?}");
    }
    assert!(!separator('/') && !separator('a'));
    assert_eq!(trimmed("abc\r\n"), "abc");
    assert_eq!(trimmed("abc\n"), "abc");
    assert_eq!(trimmed("abc"), "abc");
    let k = Known::new(["Zq9-fake-value\n"]);
    assert_eq!(forms(&k, "eulav-ekaf-9qZ")[0].1, Form::Reversed);
}

#[test]
fn folded_patterns_keep_the_first_form_and_every_exact_spelling() {
    let mut f = Folded::default();
    f.add(Zeroizing::new("abcdef12".into()), Form::Exact, None);
    f.add(Zeroizing::new("ABCDEF12".into()), Form::Exact, None);
    f.add(
        Zeroizing::new("abcdeF12".into()),
        Form::Window,
        Some((0, 0)),
    );
    assert_eq!(f.needles.len(), 1);
    assert_eq!(f.patterns[0].exact.len(), 2);
    assert_eq!(f.patterns[0].form, Form::Exact);
    assert_eq!(f.index.len(), 1);
    assert_eq!(folded_key("AbC-1"), folded_key("abc-1"));
    assert_ne!(folded_key("abc-1"), folded_key("abc-2"));
    assert!(finder(&[], true).is_none());
    assert!(finder(&f.needles, true).is_some());
}

#[test]
fn find_stripped_needs_a_separator_inside_the_span() {
    let bare = Zeroizing::new("hunter2fake2026".to_owned());
    let f = finder(&[bare], true).unwrap_or_else(|| panic!("finder"));
    assert_eq!(
        find_stripped(&f, "hunter2fake2026", &[]),
        [(0, 15, Form::Spaced)]
    );
    let got = find_stripped(&f, "x hunter2 fake2026", &[]);
    assert_eq!(got, [(2, 18, Form::Spaced)]);
    assert_eq!(
        find_stripped(&f, "x hunter2 fake2026", &[(0, 18, Form::Exact)]),
        Vec::new()
    );
}

#[test]
fn a_window_needs_a_letter_and_a_digit_not_punctuation() {
    let k = Known::new(["production-token-2026"]);
    let text = "production-ready production-db 2026 tokens x";
    assert_eq!(forms(&k, text), Vec::new());
    let url = Known::new(["postgres://acme:Pw-fake-7@db.example.com/app"]);
    assert_eq!(
        forms(&url, "see postgres://localhost at @db.example.com"),
        Vec::new()
    );
    assert_eq!(
        forms(&k, "a ken-2026x"),
        [("ken-2026".to_owned(), Form::Window)]
    );
    assert!(window_like("hunter2-") && !window_like("duction-") && !window_like("12345678"));
}

#[test]
fn a_value_stripped_of_its_own_separators_is_one_span() {
    let k = Known::new([FAKE]);
    let got = k.find("x hunter2fake2026 y");
    assert_eq!(got, [(2, 17, Form::Spaced)]);
    let id = "3f2a9c1e-7b4d-4e8a-9c2f-1a2b3c4d5e6f";
    let u = Known::new([id]);
    let bare = id.replace('-', "");
    let spans = u.find(&bare);
    assert!(
        spans.iter().any(|(s, e, _)| (*s, *e) == (0, 32)),
        "{spans:?}"
    );
}

#[test]
fn exact_known_values_keep_case_and_skip_every_transform() {
    let k = Known::exact([FAKE]);
    let reversed: String = FAKE.chars().rev().collect();
    let text = format!(
        "{FAKE} {} {reversed} hunter2fake2026 hunter2-f",
        FAKE.to_uppercase()
    );
    assert_eq!(forms(&k, &text), [(FAKE.to_owned(), Form::Exact)]);
}
