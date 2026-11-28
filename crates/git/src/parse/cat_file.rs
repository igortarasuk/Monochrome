#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Found { id: String, kind: String },
    Missing,
}

fn parse_line(line: &str) -> Option<(&str, &str, u64)> {
    let mut w = line.split(' ');
    match (w.next(), w.next(), w.next(), w.next()) {
        (Some(id), Some(kind), Some(size), None)
            if size.bytes().all(|b| b.is_ascii_digit()) && !size.is_empty() =>
        {
            Some((id, kind, size.parse().ok()?))
        }
        _ => None,
    }
}

pub fn parse_batch_check(output: &str) -> Vec<Entry> {
    output
        .lines()
        .map(|line| match parse_line(line) {
            Some((id, kind, _)) => Entry::Found {
                id: id.to_owned(),
                kind: kind.to_owned(),
            },
            None => Entry::Missing,
        })
        .collect()
}

/// The size of each blob in the reply, `None` for a line that is not a blob.
pub fn parse_blob_sizes(output: &str) -> Vec<Option<u64>> {
    output
        .lines()
        .map(|line| parse_line(line).and_then(|(_, kind, size)| (kind == "blob").then_some(size)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    fn found(id: &str, kind: &str) -> Entry {
        Entry::Found {
            id: id.into(),
            kind: kind.into(),
        }
    }

    #[test]
    fn parses_the_captured_batch_check_output() {
        let e = parse_batch_check(&String::from_utf8(fixture("cat-file-batch-check.txt")).unwrap());
        assert_eq!(e.len(), 5);
        assert_eq!(
            e[0],
            found("dde9005121695441b4b584bedf2c87317e3128d7", "blob")
        );
        assert_eq!(e[3], Entry::Missing);
        assert_eq!(
            e[4],
            found("6e07f2bf3b9a40e1f2b7cd691a8ae33e37d9bb37", "tree")
        );
    }

    #[test]
    fn blob_sizes_skip_everything_that_is_not_a_blob() {
        let got = parse_blob_sizes("a blob 12\nb tree 3\nc missing\nd blob x\n");
        assert_eq!(got, [Some(12), None, None, None]);
    }

    #[test]
    fn odd_and_empty_output_parse_safely() {
        assert!(parse_batch_check("").is_empty());
        let e = parse_batch_check("HEAD:x ambiguous\nnonsense\nabc blob 1x\n");
        assert_eq!(e, vec![Entry::Missing; 3]);
    }
}
