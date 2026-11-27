use std::ops::Range;

pub(crate) fn to_chars(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    if text.is_ascii() {
        return ranges.to_vec();
    }
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let char_of = |b: usize| starts.partition_point(|&s| s < b);
    ranges
        .iter()
        .map(|r| char_of(r.start)..char_of(r.end))
        .collect()
}

#[derive(Debug)]
pub(crate) struct Prefix<'a> {
    pub(crate) text: &'a str,
    from: usize,
    starts: Vec<usize>,
}

impl<'a> Prefix<'a> {
    pub(crate) fn new(text: &'a str, cols: usize) -> Self {
        Self::window(text, 0, cols)
    }

    pub(crate) fn window(text: &'a str, from: usize, cols: usize) -> Self {
        let end = from.saturating_add(cols).min(text.len());
        if text.as_bytes()[..end].is_ascii() {
            return Self {
                text: &text[from.min(end)..end],
                from,
                starts: Vec::new(),
            };
        }
        let mut chars = text.char_indices().skip(from);
        let all: Vec<usize> = chars.by_ref().take(cols).map(|(i, _)| i).collect();
        let stop = chars.next().map_or(text.len(), |(i, _)| i);
        let head = all.first().copied().unwrap_or(stop);
        Self {
            text: &text[head..stop],
            from,
            starts: all.iter().map(|i| i - head).collect(),
        }
    }

    fn byte(&self, c: usize) -> usize {
        if self.starts.is_empty() {
            c.min(self.text.len())
        } else {
            self.starts.get(c).copied().unwrap_or(self.text.len())
        }
    }

    pub(crate) fn bytes(&self, r: &Range<usize>) -> Option<Range<usize>> {
        let at = |c: usize| self.byte(c.saturating_sub(self.from));
        let (a, b) = (at(r.start), at(r.end));
        (a < b).then_some(a..b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_ranges_become_char_ranges() {
        let text = "çä x";
        assert_eq!(to_chars(text, &[0..2, 2..4, 5..6]), [0..1, 1..2, 3..4]);
        let one = |text: &str, r: Range<usize>| to_chars(text, std::slice::from_ref(&r))[0].clone();
        assert_eq!(one("abc", 1..3), 1..3, "ASCII is itself");
        assert_eq!(one("é", 0..2), 0..1);
    }

    #[test]
    fn a_prefix_keeps_whole_chars_and_maps_back_to_bytes() {
        let p = Prefix::new("abcdef", 4);
        assert_eq!(p.text, "abcd");
        assert_eq!(p.bytes(&(1..3)), Some(1..3));
        assert_eq!(p.bytes(&(2..9)), Some(2..4), "clipped at the cut");
        assert_eq!(p.bytes(&(5..6)), None, "past the cut");
        let p = Prefix::new("çäx", 2);
        assert_eq!(p.text, "çä");
        assert_eq!(p.bytes(&(1..2)), Some(2..4));
        assert_eq!(p.bytes(&(2..3)), None);
        let whole = Prefix::new("çä", 9);
        assert_eq!(whole.text, "çä");
        assert_eq!(whole.bytes(&(0..5)), Some(0..4));
        assert_eq!(Prefix::new("", 3).text, "");
        assert_eq!(Prefix::new("ä", 0).text, "");
    }

    #[test]
    fn a_window_maps_line_chars_to_its_own_bytes() {
        let w = Prefix::window("abcdefgh", 3, 3);
        assert_eq!(w.text, "def");
        assert_eq!(w.bytes(&(1..5)), Some(0..2), "starts before the window");
        assert_eq!(w.bytes(&(4..9)), Some(1..3), "ends after it");
        assert_eq!(w.bytes(&(0..3)), None, "wholly before");
        assert_eq!(w.bytes(&(6..8)), None, "wholly after");
        let w = Prefix::window("çä xä", 2, 2);
        assert_eq!(w.text, " x");
        assert_eq!(w.bytes(&(3..5)), Some(1..2));
        let w = Prefix::window("aþŵĝď", 2, 2);
        assert_eq!(w.text, "ŵĝ");
        assert_eq!(w.bytes(&(0..3)), Some(0..2));
        assert_eq!(Prefix::window("ab", 5, 2).text, "");
        assert_eq!(Prefix::window("aþ", 5, 2).text, "");
    }
}
