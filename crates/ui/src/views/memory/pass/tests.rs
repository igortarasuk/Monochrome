use super::*;

fn pass() -> PassRow {
    PassRow {
        share: Vec::new(),
        id: 7,
        when: "14:02".into(),
        added: vec![(Kind::Convention, "Run cargo test before a commit.".into())],
        replaced: vec![(
            Kind::Decision,
            "Limits reader takes resetsAt.".into(),
            "Limits reader accepts both resets_at and resetsAt.".into(),
        )],
        removed: vec![(Kind::Gotcha, "CLI sends thinking empty.".into())],
    }
}

#[test]
fn the_word_diff_keeps_common_words_and_marks_the_rest() {
    let d = word_diff(
        "Limits reader takes resetsAt.",
        "Limits reader accepts resetsAt.",
    );
    assert_eq!(
        d,
        [
            Word::Same("Limits".into()),
            Word::Same("reader".into()),
            Word::Del("takes".into()),
            Word::Ins("accepts".into()),
            Word::Same("resetsAt.".into()),
        ]
    );
    assert_eq!(
        word_diff("", "a b"),
        [Word::Ins("a".into()), Word::Ins("b".into())]
    );
    assert_eq!(word_diff("a", ""), [Word::Del("a".into())]);
}

#[test]
fn a_pass_reads_as_one_line_of_counts() {
    assert_eq!(summary(&pass()), "◇ memory pass 14:02 · +1 ~1 −1");
    let mut p = pass();
    p.when.clear();
    assert_eq!(summary(&p), "◇ memory pass · +1 ~1 −1");
}

#[test]
fn its_lines_are_added_then_replaced_with_a_diff_then_dropped() {
    let l = lines(&pass());
    assert_eq!(l.iter().map(|x| x.sign).collect::<String>(), "+~−");
    assert!(l[0].words.iter().all(|w| matches!(w, Word::Same(_))));
    assert!(l[1].words.contains(&Word::Ins("accepts".into())));
    assert!(l[1].words.contains(&Word::Del("takes".into())));
    assert!(l[2].words.iter().all(|w| matches!(w, Word::Del(_))));
    assert_eq!(l[2].kind, Kind::Gotcha);
}
