use super::{ParseError, Result, text};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub time: OffsetDateTime,
    pub subject: String,
    pub refs: Vec<String>,
}

pub fn parse_log(input: &[u8]) -> Result<Vec<Commit>> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let body = input
        .strip_suffix(&[0])
        .ok_or(ParseError::Truncated { what: "log record" })?;
    let fields: Vec<&[u8]> = body.split(|b| *b == 0).collect();
    if !fields.len().is_multiple_of(6) {
        return Err(ParseError::Truncated { what: "log record" });
    }
    fields
        .chunks(6)
        .map(|f| {
            let when = text(f[3]);
            let time = OffsetDateTime::parse(&when, &Rfc3339).map_err(|_| ParseError::Invalid {
                what: "commit date",
                value: when,
            })?;
            let list = |b: &[u8], sep: &str| -> Vec<String> {
                text(b)
                    .split(sep)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            Ok(Commit {
                id: text(f[0]),
                parents: list(f[1], " "),
                author: text(f[2]),
                time,
                subject: text(f[4]),
                refs: list(f[5], ", "),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    #[test]
    fn empty_input_is_empty() {
        assert!(parse_log(b"").unwrap().is_empty());
    }

    #[test]
    fn fixture_parses() {
        let v = parse_log(&fixture("log.txt")).unwrap();
        assert_eq!(v.len(), 50);
        assert_eq!(v[0].subject, "ahead of origin");
        assert_eq!(v[0].refs, ["HEAD -> main"]);
        assert_eq!(v[0].parents.len(), 1);
        assert_eq!(v[1].refs, ["origin/main"]);
        assert_eq!(v[0].time.offset().whole_hours(), 3);
        assert_eq!(v[0].author, "Acme Dev");
        assert!(v[2].refs.is_empty());
        assert_eq!(v[2].parents.len(), 2);
        assert_eq!(v.last().unwrap().subject, "ENG-1 add f1");
        assert!(v.last().unwrap().parents.is_empty());
    }

    #[test]
    fn fixture_has_octopus_tags_non_ascii_and_pipes() {
        let v = parse_log(&fixture("log.txt")).unwrap();
        let octopus = v
            .iter()
            .find(|c| c.subject.starts_with("Merge branches"))
            .unwrap();
        assert_eq!(octopus.parents.len(), 4);
        assert!(
            v.iter()
                .any(|c| c.refs.iter().any(|r| r.starts_with("tag: ")))
        );
        assert!(v.iter().any(|c| !c.subject.is_ascii()));
        assert!(v.iter().any(|c| c.subject.contains('|')));
        assert!(v.iter().any(|c| c.subject.contains('"')));
    }

    #[test]
    fn truncated_record() {
        let raw = fixture("log.txt");
        let cut = raw.iter().position(|b| *b == 0).unwrap() + 1;
        assert!(matches!(
            parse_log(&raw[..cut]),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn missing_final_terminator() {
        let raw = fixture("log.txt");
        assert!(matches!(
            parse_log(&raw[..raw.len() - 1]),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn bad_date() {
        assert!(matches!(
            parse_log(b"a\0\0n\0yesterday\0s\0\0"),
            Err(ParseError::Invalid { .. })
        ));
    }
}
