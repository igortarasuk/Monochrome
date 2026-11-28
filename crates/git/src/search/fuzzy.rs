use std::path::PathBuf;

const BASE: i32 = 16;
const CONSECUTIVE: i32 = 30;
const AFTER_SEPARATOR: i32 = 32;
const AFTER_DELIMITER: i32 = 24;
const CAMEL_HUMP: i32 = 20;
const IN_FILE_NAME: i32 = 8;
const EXACT_CASE: i32 = 2;
const GAP: i32 = 4;
const LEAD_CAP: usize = 8;
const NONE: i32 = i32::MIN / 2;

pub fn fuzzy_rank(query: &str, files: &[PathBuf]) -> Vec<(usize, i32)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return (0..files.len()).map(|i| (i, 0)).collect();
    }
    let mut ranked: Vec<(usize, i32, usize)> = files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let path: Vec<char> = f.to_string_lossy().chars().collect();
            score(&q, &path).map(|s| (i, s, path.len()))
        })
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)).then(a.0.cmp(&b.0)));
    ranked.into_iter().map(|(i, s, _)| (i, s)).collect()
}

fn score(q: &[char], path: &[char]) -> Option<i32> {
    if q.is_empty() {
        return Some(0);
    }
    if !is_subsequence(q, path) {
        return None;
    }
    let bonus = bonuses(path);
    let mut prev = vec![NONE; path.len()];
    for (i, qc) in q.iter().enumerate() {
        let mut cur = vec![NONE; path.len()];
        let mut gapped = NONE;
        for (j, pc) in path.iter().enumerate() {
            let reach = match (i, j) {
                (0, _) => -i32::try_from(j.min(LEAD_CAP)).unwrap_or(i32::MAX),
                (_, 0) => NONE,
                _ => gapped.max(prev[j - 1].saturating_add(CONSECUTIVE)),
            };
            if same(*qc, *pc) && reach > NONE / 2 {
                let exact = if qc == pc { EXACT_CASE } else { 0 };
                cur[j] = reach + BASE + bonus[j] + exact;
            }
            if i > 0 && j > 0 {
                gapped = gapped.max(prev[j - 1]);
            }
            gapped -= GAP;
        }
        prev = cur;
    }
    prev.into_iter().max().filter(|s| *s > NONE / 2)
}

fn same(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn is_subsequence(q: &[char], path: &[char]) -> bool {
    let mut it = path.iter();
    q.iter().all(|qc| it.any(|pc| same(*qc, *pc)))
}

fn bonuses(path: &[char]) -> Vec<i32> {
    let name_start = path.iter().rposition(|c| *c == '/').map_or(0, |i| i + 1);
    (0..path.len())
        .map(|j| {
            let before = if j == 0 { None } else { Some(path[j - 1]) };
            let here = path[j];
            let edge = match before {
                None | Some('/') => AFTER_SEPARATOR,
                Some('_' | '-' | '.' | ' ') => AFTER_DELIMITER,
                Some(b) if b.is_lowercase() && here.is_uppercase() => CAMEL_HUMP,
                Some(_) => 0,
            };
            edge + if j >= name_start { IN_FILE_NAME } else { 0 }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn order(query: &str, names: &[&str]) -> Vec<String> {
        let f = files(names);
        fuzzy_rank(query, &f)
            .into_iter()
            .map(|(i, _)| names[i].to_owned())
            .collect()
    }

    #[test]
    fn only_subsequences_match() {
        let names = ["src/main.rs", "README.md", "mail.txt"];
        assert_eq!(order("mnr", &names), ["src/main.rs"]);
        assert!(order("zzz", &names).is_empty());
        assert!(order("sm", &names).contains(&"src/main.rs".to_owned()));
    }

    #[test]
    fn case_and_spaces_do_not_matter_but_exact_case_edges_ahead() {
        assert_eq!(order("MAIN", &["main.rs"]), ["main.rs"]);
        assert_eq!(order("ma in", &["main.rs"]), ["main.rs"]);
        assert_eq!(
            order("Main", &["main.rs", "Main.rs"]),
            ["Main.rs", "main.rs"]
        );
    }

    #[test]
    fn an_empty_query_keeps_input_order_whatever_the_lengths() {
        let f = files(&["long/path/b", "a"]);
        assert_eq!(fuzzy_rank("", &f), [(0, 0), (1, 0)]);
        assert_eq!(fuzzy_rank("  ", &f), [(0, 0), (1, 0)]);
        assert!(fuzzy_rank("a", &[]).is_empty());
    }

    #[test]
    fn consecutive_characters_beat_scattered_ones() {
        let got = order("main", &["m_a_i_n.rs", "main.rs", "mxaxixn.rs"]);
        assert_eq!(got[0], "main.rs");
    }

    #[test]
    fn a_file_name_hit_beats_a_directory_hit() {
        let got = order(
            "net",
            &["network/mod.rs", "src/net.rs", "src/other/net/x.rs"],
        );
        assert_eq!(got[0], "src/net.rs");
    }

    #[test]
    fn a_match_after_a_separator_beats_one_mid_word() {
        let got = order("bar", &["foobar.rs", "foo/bar.rs"]);
        assert_eq!(got, ["foo/bar.rs", "foobar.rs"]);
    }

    #[test]
    fn word_starts_and_camel_humps_get_a_bonus() {
        assert_eq!(order("fb", &["fxb.rs", "foo_bar.rs"])[0], "foo_bar.rs");
        assert_eq!(order("fb", &["fxb.rs", "fooBar.rs"])[0], "fooBar.rs");
    }

    #[test]
    fn equal_scores_prefer_the_shorter_path_then_the_earlier_index() {
        let f = files(&["a/x.rs", "b/x.rs", "x.rs"]);
        let got: Vec<usize> = fuzzy_rank("x.rs", &f).into_iter().map(|(i, _)| i).collect();
        assert_eq!(got[0], 2);
        assert_eq!(&got[1..], [0, 1]);
    }

    #[test]
    fn a_longer_gap_costs_more() {
        let near = score(&['a', 'b'], &"a_b".chars().collect::<Vec<_>>()).unwrap();
        let far = score(&['a', 'b'], &"a_____b".chars().collect::<Vec<_>>()).unwrap();
        assert!(near > far, "{near} {far}");
    }

    #[test]
    fn the_query_can_name_a_directory_and_a_file() {
        assert_eq!(
            order("src/ma", &["lib/main.rs", "src/main.rs"])[0],
            "src/main.rs"
        );
    }

    #[test]
    fn subsequence_check_is_case_insensitive_and_ordered() {
        let p: Vec<char> = "Abc".chars().collect();
        assert!(is_subsequence(&['a', 'c'], &p));
        assert!(!is_subsequence(&['c', 'a'], &p));
    }

    #[test]
    fn bonuses_mark_starts_separators_and_the_file_name() {
        let p: Vec<char> = "a/b_cD".chars().collect();
        let b = bonuses(&p);
        assert_eq!(b[0], AFTER_SEPARATOR);
        assert_eq!(b[2], AFTER_SEPARATOR + IN_FILE_NAME);
        assert_eq!(b[4], AFTER_DELIMITER + IN_FILE_NAME);
        assert_eq!(b[5], CAMEL_HUMP + IN_FILE_NAME);
        assert_eq!(b[1], 0);
    }
}
