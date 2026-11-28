//! A BIP-39 mnemonic given as a value: 12, 15, 18, 21 or 24 lowercase words of three to eight
//! letters, quoted or running to the end of the line. Only read after a name that holds one, never
//! in running prose.

const COUNTS: [usize; 5] = [12, 15, 18, 21, 24];

fn blank(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

/// The words after `from` (past blanks and one `=`), if they are a mnemonic.
pub(crate) fn after(text: &str, from: usize) -> Option<(usize, usize)> {
    let b = text.as_bytes();
    let mut i = blank(b, from);
    if b.get(i) == Some(&b'=') {
        i = blank(b, i + 1);
    }
    let quote = b.get(i).copied().filter(|c| matches!(c, b'"' | b'\''));
    if quote.is_some() {
        i += 1;
    }
    let start = i;
    let mut words = 0;
    let end = loop {
        let w = i;
        while i < b.len() && b[i].is_ascii_lowercase() {
            i += 1;
        }
        if !(3..=8).contains(&(i - w)) || words == COUNTS[COUNTS.len() - 1] {
            return None;
        }
        words += 1;
        let next = blank(b, i);
        if next == i || !b.get(next).is_some_and(u8::is_ascii_lowercase) {
            break i;
        }
        i = next;
    };
    if !COUNTS.contains(&words) {
        return None;
    }
    let closed = match quote {
        Some(q) => b.get(end) == Some(&q),
        None => b[end..]
            .iter()
            .take_while(|c| **c != b'\n')
            .all(u8::is_ascii_whitespace),
    };
    closed.then_some((start, end))
}

#[cfg(test)]
mod tests;
