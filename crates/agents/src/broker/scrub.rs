use std::fmt;

use mono_core::redact::redact_text;
use zeroize::Zeroizing;

const MASK: &[u8] = b"[redacted]";

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64(bytes: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(3) * 4));
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub(crate) fn json_escaped(v: &str) -> Zeroizing<String> {
    let quoted = Zeroizing::new(serde_json::to_string(v).unwrap_or_default());
    let inner = quoted
        .get(1..quoted.len().saturating_sub(1))
        .unwrap_or_default();
    Zeroizing::new(inner.to_owned())
}

pub(crate) struct Patterns(Vec<Zeroizing<Vec<u8>>>);

impl fmt::Debug for Patterns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Patterns({} redacted)", self.0.len())
    }
}

impl Patterns {
    pub(crate) fn of(value: &str) -> Self {
        let trimmed = value
            .strip_suffix("\r\n")
            .or_else(|| value.strip_suffix('\n'))
            .unwrap_or(value);
        let mut all: Vec<Zeroizing<Vec<u8>>> = Vec::new();
        for v in [value, trimmed] {
            let encoded = base64(v.as_bytes());
            let bare = encoded.trim_end_matches('=');
            let escaped = json_escaped(v);
            let forms = [
                v.as_bytes(),
                encoded.as_bytes(),
                bare.as_bytes(),
                escaped.as_bytes(),
            ];
            for p in forms {
                if !p.is_empty() && !all.iter().any(|q| q.as_slice() == p) {
                    all.push(Zeroizing::new(p.to_vec()));
                }
            }
        }
        all.sort_by_key(|p| std::cmp::Reverse(p.len()));
        Self(all)
    }

    pub(crate) fn of_many<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        let mut all: Vec<Zeroizing<Vec<u8>>> = Vec::new();
        for v in values {
            for p in Self::of(v).0 {
                if !all.contains(&p) {
                    all.push(p);
                }
            }
        }
        all.sort_by_key(|p| std::cmp::Reverse(p.len()));
        Self(all)
    }

    pub(crate) fn longest(&self) -> usize {
        self.0.first().map_or(0, |p| p.len())
    }

    pub(crate) fn scrub(&self, bytes: &[u8]) -> String {
        let mut text = Zeroizing::new(bytes.to_vec());
        for p in &self.0 {
            text = Zeroizing::new(replace(&text, p));
        }
        redact_text(&String::from_utf8_lossy(&text))
    }

    pub(crate) fn scrub_str(&self, text: &str) -> String {
        self.scrub(text.as_bytes())
    }
}

fn replace(hay: &[u8], needle: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while i < hay.len() {
        if hay[i..].starts_with(needle) {
            out.extend_from_slice(MASK);
            i += needle.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

pub(crate) fn finish(raw: &[u8], cut: bool, patterns: &Patterns, cap: usize) -> (String, bool) {
    let keep = if cut {
        raw.len().saturating_sub(patterns.longest())
    } else {
        raw.len()
    };
    let mut text = patterns.scrub(&raw[..keep]);
    if text.len() <= cap {
        return (text, cut);
    }
    let mut end = cap;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALUE: &str = "tok-0123456789-value";

    #[test]
    fn a_value_inside_a_json_string_is_masked_too() {
        let value = "{\n  \"refresh_token\": \"fake-refresh-0123\"\n}";
        let printed = serde_json::to_string(&serde_json::json!({ "adc": value })).unwrap();
        let p = Patterns::of(value);
        let out = p.scrub(printed.as_bytes());
        assert!(!out.contains("fake-refresh-0123"), "{out}");
        assert_eq!(json_escaped("a\"b").as_str(), "a\\\"b");
    }

    #[test]
    fn many_values_mask_each_whatever_the_order() {
        let p = Patterns::of_many(["abc-123-secret", "zz-other-9", "abc-123-secret"]);
        assert_eq!(p.longest(), 20);
        let text = p.scrub_str("x abc-123-secret y zz-other-9 z");
        assert_eq!(text, "x [redacted] y [redacted] z");
        assert_eq!(Patterns::of_many([]).longest(), 0);
    }

    #[test]
    fn base64_matches_the_rfc_4648_vectors() {
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, want) in cases {
            assert_eq!(base64(plain.as_bytes()).as_str(), want, "{plain}");
        }
        assert_eq!(base64(&[0xfb, 0xff]).as_str(), "+/8=");
    }

    #[test]
    fn patterns_cover_the_value_its_trimmed_form_and_their_base64() {
        let p = Patterns::of("ab\n");
        let mut got: Vec<String> =
            p.0.iter()
                .map(|b| String::from_utf8(b.to_vec()).unwrap())
                .collect();
        got.sort();
        assert_eq!(got, vec!["YWI", "YWI=", "YWIK", "ab", "ab\n", "ab\\n"]);
        assert_eq!(p.longest(), 4);
        assert_eq!(Patterns::of("").longest(), 0);
    }

    #[test]
    fn scrub_masks_raw_base64_and_keyed_values() {
        let p = Patterns::of(VALUE);
        let b64 = base64(VALUE.as_bytes());
        let text = format!(
            "v={VALUE} b={} t={}x token=hunter2",
            *b64,
            b64.trim_end_matches('=')
        );
        let out = p.scrub(text.as_bytes());
        assert!(!out.contains(VALUE), "{out}");
        assert!(!out.contains(b64.trim_end_matches('=')), "{out}");
        assert!(!out.contains("hunter2"), "{out}");
        assert!(out.starts_with("v=[redacted] b=[redacted]"), "{out}");
        assert_eq!(p.scrub_str("plain words"), "plain words");
    }

    #[test]
    fn replace_masks_each_occurrence_and_leaves_the_rest() {
        assert_eq!(
            replace(b"xabyab", b"ab"),
            b"x[redacted]y[redacted]".to_vec()
        );
        assert_eq!(replace(b"a", b"ab"), b"a".to_vec());
    }

    #[test]
    fn finish_caps_on_a_boundary_and_drops_a_split_value() {
        let p = Patterns::of(VALUE);
        assert_eq!(finish(b"short", false, &p, 64), ("short".into(), false));
        let (cut, more) = finish("ééé".as_bytes(), false, &p, 3);
        assert_eq!((cut.as_str(), more), ("é", true));
        let raw = format!("ok {}", &VALUE[..6]);
        let (tail, more) = finish(raw.as_bytes(), true, &p, 64);
        assert!(more && !tail.contains("tok-01"), "{tail}");
    }

    #[test]
    fn debug_of_patterns_holds_no_value() {
        let shown = format!("{:?}", Patterns::of(VALUE));
        assert!(
            !shown.contains(VALUE) && shown.contains("redacted"),
            "{shown}"
        );
    }
}
