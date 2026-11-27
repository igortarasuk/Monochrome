use std::ops::Range;

use ropey::Rope;

use super::layout::is_word;

pub(crate) const MATCH_CAP: usize = 100_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
}

fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

pub(crate) fn find_all(text: &Rope, q: &Query) -> Vec<Range<usize>> {
    if q.text.is_empty() {
        return Vec::new();
    }
    let prepare = |s: &str| -> String {
        if q.case {
            s.to_owned()
        } else {
            s.chars().map(fold).collect()
        }
    };
    let hay = prepare(&text.to_string());
    let needle = prepare(&q.text);
    let needle_chars = needle.chars().count();
    let mut out = Vec::new();
    let (mut at_byte, mut at_char) = (0usize, 0usize);
    let mut from = 0;
    while let Some(i) = hay[from..].find(&needle) {
        let b = from + i;
        at_char += hay[at_byte..b].chars().count();
        at_byte = b;
        let start = at_char;
        let end = start + needle_chars;
        let whole = !q.word
            || (hay[..b].chars().next_back().is_none_or(|c| !is_word(c))
                && hay[b + needle.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !is_word(c)));
        if whole {
            out.push(start..end);
            if out.len() == MATCH_CAP {
                break;
            }
            from = b + needle.len();
        } else {
            from = b + hay[b..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

pub fn current(matches: &[Range<usize>], sel: &Range<usize>) -> Option<usize> {
    let i = matches.partition_point(|m| m.start < sel.start);
    (matches.get(i) == Some(sel)).then_some(i)
}

pub fn step(matches: &[Range<usize>], sel: &Range<usize>, back: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if back {
        let i = matches.partition_point(|m| m.end <= sel.start);
        Some(i.checked_sub(1).unwrap_or(matches.len() - 1))
    } else {
        let i = matches.partition_point(|m| m.start < sel.end);
        Some(if i == matches.len() { 0 } else { i })
    }
}

pub fn count_text(current: Option<usize>, total: usize) -> String {
    let n = if total >= MATCH_CAP {
        format!("{total}+")
    } else {
        total.to_string()
    };
    match (current, total) {
        (_, 0) => "No results".into(),
        (Some(i), _) => format!("{} of {n}", i + 1),
        (None, 1) => "1 match".into(),
        (None, _) => format!("{n} matches"),
    }
}

#[derive(Clone, Debug)]
pub struct FindJob {
    pub(crate) text: Rope,
    pub(crate) query: Query,
    pub(crate) version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub version: u64,
    pub query: Query,
    pub matches: Vec<Range<usize>>,
}

impl FindJob {
    pub fn run(self) -> Found {
        Found {
            matches: find_all(&self.text, &self.query),
            version: self.version,
            query: self.query,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str, case: bool, word: bool) -> Query {
        Query {
            text: text.into(),
            case,
            word,
        }
    }

    fn found(text: &str, query: &Query) -> Vec<String> {
        let rope = Rope::from_str(text);
        find_all(&rope, query)
            .into_iter()
            .map(|r| rope.slice(r).to_string())
            .collect()
    }

    #[test]
    fn matches_follow_case_and_whole_word() {
        let text = "Bus bus BUS busy omnibus bus_x řäďóķ Řäďóķ";
        assert_eq!(found(text, &q("bus", false, false)).len(), 6);
        assert_eq!(
            found(text, &q("bus", true, false)),
            ["bus", "bus", "bus", "bus"]
        );
        assert_eq!(found(text, &q("bus", false, true)), ["Bus", "bus", "BUS"]);
        assert_eq!(found(text, &q("bus", true, true)), ["bus"]);
        assert_eq!(found(text, &q("řäďóķ", false, true)), ["řäďóķ", "Řäďóķ"]);
        assert!(found(text, &q("", false, false)).is_empty());
        assert!(found(text, &q("nowhere", false, false)).is_empty());
    }

    #[test]
    fn ranges_are_chars_and_never_overlap() {
        let rope = Rope::from_str("ž aaa\naaaa");
        let m = find_all(&rope, &q("aa", true, false));
        assert_eq!(m, [2..4, 6..8, 8..10]);
        let rope = Rope::from_str("xab ab");
        let whole = find_all(&rope, &q("ab", true, true));
        assert_eq!((whole.len(), whole[0].clone()), (1, 4..6));
        let rope = Rope::from_str("a\nb a\nb");
        assert_eq!(find_all(&rope, &q("a\nb", true, false)), [0..3, 4..7]);
    }

    #[test]
    fn folding_keeps_one_char_per_char() {
        assert_eq!(fold('Ž'), 'ž');
        assert_eq!(fold('a'), 'a');
        assert_eq!(fold('İ'), 'İ');
        let rope = Rope::from_str("İx ix");
        assert_eq!(find_all(&rope, &q("x", false, false)), [1..2, 4..5]);
    }

    #[test]
    fn the_cap_stops_the_search() {
        let rope = Rope::from_str(&"a".repeat(MATCH_CAP + 10));
        assert_eq!(find_all(&rope, &q("a", true, false)).len(), MATCH_CAP);
    }

    #[test]
    fn steps_wrap_and_the_current_match_is_the_selection() {
        let m = [2..4, 6..8, 10..12];
        assert_eq!(current(&m, &(6..8)), Some(1));
        assert_eq!(current(&m, &(6..7)), None);
        assert_eq!(current(&m, &(0..0)), None);
        assert_eq!(step(&m, &(0..0), false), Some(0));
        assert_eq!(step(&m, &(2..4), false), Some(1));
        assert_eq!(step(&m, &(10..12), false), Some(0), "wraps");
        assert_eq!(step(&m, &(5..5), false), Some(1));
        assert_eq!(step(&m, &(6..8), true), Some(0));
        assert_eq!(step(&m, &(2..4), true), Some(2), "wraps");
        assert_eq!(step(&m, &(9..9), true), Some(1));
        assert_eq!(step(&[], &(0..0), false), None);
    }

    #[test]
    fn the_count_says_where_and_how_many() {
        assert_eq!(count_text(Some(2), 17), "3 of 17");
        assert_eq!(count_text(None, 17), "17 matches");
        assert_eq!(count_text(None, 1), "1 match");
        assert_eq!(count_text(None, 0), "No results");
        assert_eq!(count_text(Some(0), MATCH_CAP), format!("1 of {MATCH_CAP}+"));
    }

    #[test]
    fn slow_find_in_a_50k_line_file() {
        let mut text = String::new();
        for n in 0..50_000 {
            use std::fmt::Write as _;
            let _ = writeln!(text, "    let item_{n} = Bus::new(); // řäď {n}");
        }
        let rope = Rope::from_str(&text);
        for query in [
            q("bus", false, false),
            q("Bus", true, true),
            q("řäď", false, false),
        ] {
            let t = std::time::Instant::now();
            let n = find_all(&rope, &query).len();
            let took = t.elapsed();
            println!("{:?}: {n} matches in {took:?}", query.text);
            assert_eq!(n, 50_000);
            assert!(took.as_secs() < 5, "{took:?}");
        }
    }

    #[test]
    fn a_job_reports_its_version_and_query() {
        let job = FindJob {
            text: Rope::from_str("a b a"),
            query: q("a", true, false),
            version: 7,
        };
        let f = job.run();
        assert_eq!((f.version, f.matches.len()), (7, 2));
        assert_eq!(f.query.text, "a");
    }
}
