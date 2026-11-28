use super::*;

fn phrase(n: usize) -> String {
    vec!["abandon"; n - 1].join(" ") + " about"
}

#[test]
fn twelve_to_twenty_four_words_quoted_or_to_the_line_end_are_a_mnemonic() {
    for n in COUNTS {
        let p = phrase(n);
        for text in [
            format!(": {p}"),
            format!(": {p}  \r\nnext: 1"),
            format!("=\"{p}\" && run"),
            format!(" '{p}'"),
        ] {
            let (s, e) = after(&text, 1).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(&text[s..e], p, "{text}");
        }
    }
}

#[test]
fn other_counts_short_words_capitals_and_trailing_text_are_not() {
    for text in [
        format!(": {}", phrase(11)),
        format!(": {}", phrase(13)),
        format!(": {} about", phrase(24)),
        format!(": {} then more", phrase(12)),
        format!(": \"{}", phrase(12)),
        format!(": {}.", phrase(12)),
        ": we keep the words on paper at the office in a safe box ok".to_owned(),
        format!(": Abandon {}", phrase(11)),
        ": 42".to_owned(),
    ] {
        assert_eq!(after(&text, 1), None, "{text}");
    }
}
