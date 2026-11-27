use std::ops::Range;

fn prefix(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or_else(|| a.len().min(b.len()), |((i, _), _)| i)
}

fn suffix(a: &str, b: &str, skip: usize) -> usize {
    a[skip..]
        .chars()
        .rev()
        .zip(b[skip..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum()
}

fn in_token(line: &str, i: usize) -> bool {
    let Some(c) = line[i..].chars().next() else {
        return false;
    };
    if c.is_alphanumeric() {
        return true;
    }
    let before = line[..i].chars().next_back();
    let after = line[i + c.len_utf8()..].chars().next();
    matches!(c, '.' | '_' | '-')
        && before.is_some_and(char::is_alphanumeric)
        && after.is_some_and(char::is_alphanumeric)
}

fn to_tokens(line: &str, r: Range<usize>) -> Range<usize> {
    let (mut start, mut end) = (r.start, r.end);
    while let Some(c) = line[..start].chars().next_back() {
        let prev = start - c.len_utf8();
        if !(in_token(line, prev) && in_token(line, start)) {
            break;
        }
        start = prev;
    }
    while let Some(c) = line[end..].chars().next() {
        let last = line[..end].chars().next_back().map_or(0, char::len_utf8);
        if !(in_token(line, end) && in_token(line, end - last)) {
            break;
        }
        end += c.len_utf8();
    }
    start..end
}

const SHARED_MIN: usize = 3;

fn word_span(old: &str, new: &str) -> (Option<Range<usize>>, Option<Range<usize>>) {
    if old == new {
        return (None, None);
    }
    let p = prefix(old, new);
    let s = suffix(old, new, p);
    let shared = old[..p].trim_start().chars().count() + old[old.len() - s..].chars().count();
    let longer = old
        .trim_start()
        .chars()
        .count()
        .max(new.trim_start().chars().count());
    if shared == 0 || shared * SHARED_MIN < longer {
        return (None, None);
    }
    let (o, n) = (p..old.len() - s, p..new.len() - s);
    let grow = |line: &str, r: &Range<usize>| {
        let t = to_tokens(line, r.clone());
        (r.start - t.start, t.end - r.end)
    };
    let sides = [(old, &o), (new, &n)];
    let (left, right) = sides
        .iter()
        .filter(|(_, r)| !r.is_empty())
        .map(|(line, r)| grow(line, r))
        .fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
    let span = |r: Range<usize>| (!r.is_empty()).then(|| r.start - left..r.end + right);
    (span(o), span(n))
}

fn tokens(line: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut it = line.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let mut end = i + c.len_utf8();
        let token = in_token(line, i);
        if token || c.is_whitespace() {
            while let Some(&(j, d)) = it.peek() {
                let same = if token {
                    in_token(line, j)
                } else {
                    d.is_whitespace()
                };
                if !same {
                    break;
                }
                end = j + d.len_utf8();
                it.next();
            }
        }
        out.push(i..end);
    }
    out
}

const WORK_MAX: usize = 200_000;

fn common(a: &[&str], b: &[&str]) -> Option<(Vec<bool>, Vec<bool>)> {
    let (mut ka, mut kb) = (vec![false; a.len()], vec![false; b.len()]);
    let (n, m) = (a.len().cast_signed(), b.len().cast_signed());
    let off = n + m + 1;
    let at = |k: isize| (k + off).cast_unsigned();
    let mut v = vec![0isize; at(off) + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut work = 0;
    let mut end = None;
    'outer: for d in 0..=n + m {
        trace.push(v[at(-d)..=at(d)].to_vec());
        for k in (-d..=d).step_by(2) {
            let down = k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]);
            let mut x = if down { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x.cast_unsigned()] == b[y.cast_unsigned()] {
                (x, y) = (x + 1, y + 1);
                work += 1;
            }
            v[at(k)] = x;
            work += 1;
            if work > WORK_MAX {
                return None;
            }
            if x >= n && y >= m {
                end = Some(d);
                break 'outer;
            }
        }
    }
    let (mut x, mut y) = (n, m);
    for d in (1..=end?).rev() {
        let prev = &trace[d.cast_unsigned()];
        let w = |k: isize| prev[(k + d).cast_unsigned()];
        let k = x - y;
        let down = k == -d || (k != d && w(k - 1) < w(k + 1));
        let pk = if down { k + 1 } else { k - 1 };
        let (px, py) = (w(pk), w(pk) - pk);
        let (sx, sy) = if down { (px, py + 1) } else { (px + 1, py) };
        while x > sx && y > sy {
            (x, y) = (x - 1, y - 1);
            (ka[x.cast_unsigned()], kb[y.cast_unsigned()]) = (true, true);
        }
        (x, y) = (px, py);
    }
    while x > 0 && y > 0 {
        (x, y) = (x - 1, y - 1);
        (ka[x.cast_unsigned()], kb[y.cast_unsigned()]) = (true, true);
    }
    Some((ka, kb))
}

fn runs(line: &str, toks: &[Range<usize>], kept: &[bool], blank: bool) -> Vec<Range<usize>> {
    let is_blank = |r: &Range<usize>| line[r.clone()].trim().is_empty();
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if kept[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < toks.len() && !kept[i] {
            i += 1;
        }
        let mut run = &toks[start..i];
        if !blank {
            while let [first, rest @ ..] = run
                && is_blank(first)
            {
                run = rest;
            }
            while let [rest @ .., last] = run
                && is_blank(last)
            {
                run = rest;
            }
        }
        let Some((f, l)) = run.first().zip(run.last()) else {
            continue;
        };
        match out.last_mut() {
            Some(prev) if line[prev.end..f.start].trim().is_empty() => prev.end = l.end,
            _ => out.push(f.start..l.end),
        }
    }
    out
}

const REWRITTEN: (usize, usize) = (4, 5);

fn solid(line: &str, rs: &[Range<usize>]) -> usize {
    rs.iter()
        .map(|r| {
            line[r.clone()]
                .chars()
                .filter(|c| !c.is_whitespace())
                .count()
        })
        .sum()
}

pub(crate) fn word_runs(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if old == new {
        return (Vec::new(), Vec::new());
    }
    let (to, tn) = (tokens(old), tokens(new));
    let wo: Vec<&str> = to.iter().map(|r| &old[r.clone()]).collect();
    let wn: Vec<&str> = tn.iter().map(|r| &new[r.clone()]).collect();
    let head = wo.iter().zip(&wn).take_while(|(x, y)| x == y).count();
    let tail = wo[head..]
        .iter()
        .rev()
        .zip(wn[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let Some((mo, mn)) = common(&wo[head..wo.len() - tail], &wn[head..wn.len() - tail]) else {
        let (a, b) = word_span(old, new);
        return (a.into_iter().collect(), b.into_iter().collect());
    };
    let kept = |len: usize, mid: Vec<bool>| {
        let mut k = vec![true; head];
        k.extend(mid);
        k.resize(len, true);
        k
    };
    let (ko, kn) = (kept(wo.len(), mo), kept(wn.len(), mn));
    let (mut ro, mut rn) = (runs(old, &to, &ko, false), runs(new, &tn, &kn, false));
    if ro.is_empty() && rn.is_empty() {
        (ro, rn) = (runs(old, &to, &ko, true), runs(new, &tn, &kn, true));
    }
    let ink = |line: &str| line.chars().filter(|c| !c.is_whitespace()).count();
    let all = ink(old) + ink(new);
    let tinted = solid(old, &ro) + solid(new, &rn);
    if tinted * REWRITTEN.1 > all * REWRITTEN.0 {
        return (Vec::new(), Vec::new());
    }
    (ro, rn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_middle_is_the_span_on_both_sides() {
        let table: [(&str, &str, Option<&str>, Option<&str>); 8] = [
            ("let x = 1;", "let x = 2;", Some("1"), Some("2")),
            (
                "println!(\"hi\");",
                "println!(\"ðřýŵíť\");",
                Some("hi"),
                Some("ðřýŵíť"),
            ),
            ("abc", "abXc", None, Some("abXc")),
            ("abXc", "abc", Some("abXc"), None),
            ("same", "same", None, None),
            ("abc", "xyz", None, None),
            ("aaa", "aa", Some("aaa"), None),
            ("ab", "a XY b", None, Some(" XY ")),
        ];
        for (old, new, want_old, want_new) in table {
            let (a, b) = word_span(old, new);
            assert_eq!(a.map(|r| &old[r]), want_old, "{old} -> {new}");
            assert_eq!(b.map(|r| &new[r]), want_new, "{old} -> {new}");
        }
    }

    #[test]
    fn unrelated_lines_get_no_tint_whatever_they_share_at_the_edges() {
        let table = [
            (
                "  font-family: \"Iowan Old Style\", \"Palatino Linotype\", \"Noto Serif\",",
                "  --zen-thought: #e5c07b;",
            ),
            (
                "    \"DejaVu Serif\", Georgia, serif;",
                "    color: color-mix(in srgb, var(--zen-thought) 88%, transparent);",
            ),
        ];
        for (old, new) in table {
            assert_eq!(word_span(old, new), (None, None), "{old} -> {new}");
        }
    }

    #[test]
    fn a_span_grows_to_whole_tokens_but_not_past_punctuation() {
        let table = [
            (
                "# Supported OS: Ubuntu 22.04, Ubuntu 24.04",
                "# Supported OS: Ubuntu 24.04, Ubuntu 26.04",
                Some("22.04, Ubuntu 24.04"),
                Some("24.04, Ubuntu 26.04"),
            ),
            (
                "  - is version('22.04', '>=')",
                "  - is version('24.04', '>=')",
                Some("22.04"),
                Some("24.04"),
            ),
            (
                "    cases := []T{{in: \"ðářóľłķéĵ\", want: \"hidden, 9 characters\"}}",
                "    cases := []T{{in: \"ðářóľł\", want: \"hidden, 6 characters\"}}",
                Some("ðářóľłķéĵ\", want: \"hidden, 9"),
                Some("ðářóľł\", want: \"hidden, 6"),
            ),
            (
                "tag v1.2.3 here",
                "tag v1.2.4 here",
                Some("v1.2.3"),
                Some("v1.2.4"),
            ),
            ("x = my_var;", "x = my_val;", Some("my_var"), Some("my_val")),
            ("a -b", "a -c", Some("b"), Some("c")),
            ("call(a)", "call(a, b)", None, Some(", b")),
        ];
        for (old, new, want_old, want_new) in table {
            let (a, b) = word_span(old, new);
            assert_eq!(a.map(|r| &old[r]), want_old, "{old} -> {new}");
            assert_eq!(b.map(|r| &new[r]), want_new, "{old} -> {new}");
        }
    }

    #[test]
    fn spans_stay_on_char_boundaries() {
        let (a, b) = word_span("çä", "çů");
        assert_eq!((a, b), (Some(0..4), Some(0..4)), "one token");
        assert_eq!(to_tokens("ä, ů", 0..2), 0..2);
        assert!(!in_token("", 0) && !in_token("-a", 0) && in_token("a-b", 1));
        assert_eq!(prefix("", "x"), 0);
        assert_eq!(suffix("xa", "ya", 0), 1);
    }

    fn texts<'a>(old: &'a str, new: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
        let (a, b) = word_runs(old, new);
        let pick =
            |line: &'a str, rs: Vec<Range<usize>>| rs.into_iter().map(|r| &line[r]).collect();
        (pick(old, a), pick(new, b))
    }

    #[test]
    fn only_the_changed_tokens_are_tinted_of_the_owner_pair() {
        let old = "/// Tints are not span backgrounds: [`code`] draws them from measurement.";
        let new = "/// Tints are not span backgrounds: [`drawn_text`] measures them.";
        let (a, b) = texts(old, new);
        assert_eq!(a, ["code", "draws", "from measurement"]);
        assert_eq!(b, ["drawn_text", "measures"]);
    }

    #[test]
    fn the_token_runs_of_earlier_cases_are_whole_tokens() {
        type Case<'a> = (&'a str, &'a str, &'a [&'a str], &'a [&'a str]);
        let table: [Case<'_>; 10] = [
            (
                "# Supported OS: Ubuntu 22.04, Ubuntu 24.04",
                "# Supported OS: Ubuntu 24.04, Ubuntu 26.04",
                &["22.04", "24.04"],
                &["24.04", "26.04"],
            ),
            (
                "  - is version('22.04', '>=')",
                "  - is version('24.04', '>=')",
                &["22.04"],
                &["24.04"],
            ),
            (
                "    cases := []T{{in: \"ðářóľłķéĵ\", want: \"hidden, 9 characters\"}}",
                "    cases := []T{{in: \"ðářóľł\", want: \"hidden, 6 characters\"}}",
                &["ðářóľłķéĵ", "9"],
                &["ðářóľł", "6"],
            ),
            (
                "tag v1.2.3 here",
                "tag v1.2.4 here",
                &["v1.2.3"],
                &["v1.2.4"],
            ),
            ("x = my_var;", "x = my_val;", &["my_var"], &["my_val"]),
            ("a -b", "a -c", &["b"], &["c"]),
            ("call(a)", "call(a, b)", &[], &[", b"]),
            ("let x = 1;", "let x = 2;", &["1"], &["2"]),
            ("a  b", "a b", &["  "], &[" "]),
            (
                "/// Spans: syntax colours, then the end-of-file marker.",
                "/// Spans: syntax colours, then its faint tail.",
                &["the end-of-file marker"],
                &["its faint tail"],
            ),
        ];
        for (old, new, want_old, want_new) in table {
            let (a, b) = texts(old, new);
            assert_eq!(
                (a.as_slice(), b.as_slice()),
                (want_old, want_new),
                "{old} -> {new}"
            );
        }
    }

    #[test]
    fn a_rewritten_pair_gets_no_word_tint() {
        let table = [
            ("abc", "xyz"),
            ("çä", "çů"),
            ("same", "same"),
            (
                "  font-family: \"Iowan Old Style\", \"Palatino Linotype\", \"Noto Serif\",",
                "  --zen-thought: #e5c07b;",
            ),
            (
                "    \"DejaVu Serif\", Georgia, serif;",
                "    color: color-mix(in srgb, var(--zen-thought) 88%, transparent);",
            ),
        ];
        for (old, new) in table {
            assert_eq!(word_runs(old, new), (vec![], vec![]), "{old} -> {new}");
        }
    }

    #[test]
    fn past_the_work_budget_the_one_span_comes_back() {
        let same = "same ".repeat(3000);
        let mid = |p: &str| (0..4000).fold(String::new(), |s, i| s + &format!("{p}{i} "));
        let (old, new) = (
            format!("{same}{}{same}", mid("o")),
            format!("{same}{}{same}", mid("n")),
        );
        let (a, b) = word_span(&old, &new);
        assert!(a.is_some() && b.is_some());
        let one = |r: Option<Range<usize>>| r.into_iter().collect::<Vec<_>>();
        assert_eq!(word_runs(&old, &new), (one(a), one(b)));
    }

    #[test]
    fn tokens_split_words_blanks_and_punctuation() {
        let line = "a.b, c  d-";
        let t: Vec<&str> = tokens(line).into_iter().map(|r| &line[r]).collect();
        assert_eq!(t, ["a.b", ",", " ", "c", "  ", "d", "-"]);
    }

    fn lcs(a: &[&str], b: &[&str]) -> usize {
        let mut t = vec![vec![0; b.len() + 1]; a.len() + 1];
        for i in 0..a.len() {
            for j in 0..b.len() {
                t[i + 1][j + 1] = if a[i] == b[j] {
                    t[i][j] + 1
                } else {
                    t[i][j + 1].max(t[i + 1][j])
                };
            }
        }
        t[a.len()][b.len()]
    }

    #[test]
    fn common_keeps_a_longest_common_subsequence_in_order() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            ["a", "b", "c", " "][(seed >> 16) as usize % 4]
        };
        for len in 0..40 {
            let a: Vec<&str> = (0..len).map(|_| next()).collect();
            let b: Vec<&str> = (0..len / 2 + 3).map(|_| next()).collect();
            let (ka, kb) = common(&a, &b).unwrap();
            let pick = |s: &[&str], k: &[bool]| -> Vec<String> {
                s.iter()
                    .zip(k)
                    .filter(|p| *p.1)
                    .map(|p| (*p.0).to_owned())
                    .collect()
            };
            let (sa, sb) = (pick(&a, &ka), pick(&b, &kb));
            assert_eq!(sa, sb, "{a:?} {b:?}");
            assert_eq!(sa.len(), lcs(&a, &b), "{a:?} {b:?}");
        }
    }
}
