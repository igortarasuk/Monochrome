use std::collections::HashMap;

use super::{ParseError, Result, text};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameLine {
    pub oid: Option<String>,
    pub author: String,
    pub author_mail: String,
    pub author_time: i64,
    pub summary: String,
    pub previous: Option<String>,
    pub line: u32,
}

#[derive(Clone, Default)]
struct Fields {
    author: Option<String>,
    mail: String,
    time: Option<i64>,
    summary: String,
    previous: Option<String>,
}

pub fn parse_blame(input: &[u8]) -> Result<Vec<BlameLine>> {
    let mut out = Vec::new();
    let mut seen: HashMap<String, Fields> = HashMap::new();
    let mut head: Option<(String, u32)> = None;
    let mut fields = Fields::default();
    let mut lines = input.split(|b| *b == b'\n').peekable();
    while let Some(raw) = lines.next() {
        if raw.is_empty() && lines.peek().is_none() {
            break;
        }
        let Some((oid, line)) = head.as_ref() else {
            head = Some(header(raw)?);
            fields = Fields::default();
            continue;
        };
        if raw.first() != Some(&b'\t') {
            key_line(raw, &mut fields);
            continue;
        }
        if fields.author.is_some() {
            seen.insert(oid.clone(), fields.clone());
        }
        let known = seen.get(oid).ok_or(ParseError::Truncated {
            what: "blame entry",
        })?;
        out.push(entry(oid, *line, known)?);
        head = None;
    }
    if head.is_some() {
        return Err(ParseError::Truncated {
            what: "blame entry",
        });
    }
    Ok(out)
}

fn entry(oid: &str, line: u32, f: &Fields) -> Result<BlameLine> {
    let time = f.time.ok_or(ParseError::Truncated {
        what: "blame entry",
    })?;
    let uncommitted = oid.bytes().all(|b| b == b'0');
    Ok(BlameLine {
        oid: (!uncommitted).then(|| oid.to_owned()),
        author: f.author.clone().unwrap_or_default(),
        author_mail: f.mail.clone(),
        author_time: time,
        summary: f.summary.clone(),
        previous: f.previous.clone(),
        line,
    })
}

fn header(raw: &[u8]) -> Result<(String, u32)> {
    let s = text(raw);
    let bad = || ParseError::Invalid {
        what: "blame header",
        value: s.clone(),
    };
    let mut it = s.split(' ');
    let oid = it.next().unwrap_or_default();
    let hex = matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex {
        return Err(bad());
    }
    let _orig = it.next().ok_or_else(bad)?;
    let line = it.next().and_then(|n| n.parse().ok()).ok_or_else(bad)?;
    Ok((oid.to_owned(), line))
}

fn key_line(raw: &[u8], f: &mut Fields) {
    let s = text(raw);
    let (key, value) = s.split_once(' ').unwrap_or((&s, ""));
    match key {
        "author" => f.author = Some(value.to_owned()),
        "author-mail" => {
            let v = value.strip_prefix('<').unwrap_or(value);
            v.strip_suffix('>').unwrap_or(v).clone_into(&mut f.mail);
        }
        "author-time" => f.time = value.parse().ok(),
        "summary" => value.clone_into(&mut f.summary),
        "previous" => f.previous = value.split(' ').next().map(str::to_owned),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    const ADA: &str = "a1945d9feee3be31b74dd4e51382fac89b53d288";
    const GRACE: &str = "6ba79a7d65ed823feb3534ab15037f445d404b50";

    #[test]
    fn empty_input_is_empty() {
        assert!(parse_blame(b"").unwrap().is_empty());
    }

    #[test]
    fn fixture_has_five_lines_in_order() {
        let v = parse_blame(&fixture("blame-line-porcelain.txt")).unwrap();
        let lines: Vec<u32> = v.iter().map(|l| l.line).collect();
        assert_eq!(lines, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn fixture_has_both_authors() {
        let v = parse_blame(&fixture("blame-line-porcelain.txt")).unwrap();
        assert_eq!(v[1].author, "Ada Lovelace");
        assert_eq!(v[1].author_mail, "ada@example.com");
        assert_eq!(v[1].oid.as_deref(), Some(ADA));
        assert_eq!(v[1].summary, "Add notes");
        assert_eq!(v[1].author_time, 1_788_246_000);
        assert_eq!(v[2].author, "Grace Hopper");
        assert_eq!(v[2].author_mail, "grace@example.com");
        assert_eq!(v[2].oid.as_deref(), Some(GRACE));
        assert_eq!(v[2].summary, "Change line two, add line four");
        assert_eq!(v[4].author, "Grace Hopper");
    }

    #[test]
    fn fixture_uncommitted_line_has_no_oid() {
        let v = parse_blame(&fixture("blame-line-porcelain.txt")).unwrap();
        assert_eq!(v[0].oid, None);
        assert_eq!(v[0].author, "Not Committed Yet");
        assert_eq!(v[0].author_mail, "not.committed.yet");
        assert_eq!(v[0].author_time, 1_792_163_014);
    }

    #[test]
    fn fixture_previous_is_the_parent_commit_or_none() {
        let v = parse_blame(&fixture("blame-line-porcelain.txt")).unwrap();
        assert_eq!(v[0].previous.as_deref(), Some(GRACE));
        assert_eq!(v[1].previous, None);
        assert_eq!(v[2].previous.as_deref(), Some(ADA));
        assert_eq!(v[3].previous, None);
    }

    #[test]
    fn a_repeated_commit_with_only_the_oid_line_reuses_its_fields() {
        let text = String::from_utf8(fixture("blame-line-porcelain.txt")).unwrap();
        let marker = format!("{ADA} 3 4 1\n");
        let at = text.find(&marker).unwrap() + marker.len();
        let tab = at + text[at..].find("\tline three").unwrap();
        let cut = format!("{}{}", &text[..at], &text[tab..]);
        let v = parse_blame(cut.as_bytes()).unwrap();
        assert_eq!(v.len(), 5);
        assert_eq!(v[3].author, "Ada Lovelace");
        assert_eq!(v[3].summary, "Add notes");
        assert_eq!(v[3].line, 4);
    }

    #[test]
    fn a_commit_never_described_is_truncated() {
        let raw = format!("{ADA} 1 1 1\n\tline\n");
        assert!(matches!(
            parse_blame(raw.as_bytes()),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn input_cut_before_the_last_file_line_is_truncated() {
        let raw = fixture("blame-line-porcelain.txt");
        let cut = &raw[..raw.len() - "\tline four\n".len()];
        assert!(matches!(
            parse_blame(cut),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn a_bad_header_is_invalid() {
        let cases = [
            "nothex 1 1 1\n".to_owned(),
            format!("{ADA} 1\n"),
            format!("{ADA} 1 x\n"),
        ];
        for bad in cases {
            let r = parse_blame(bad.as_bytes());
            assert!(matches!(r, Err(ParseError::Invalid { .. })), "{bad:?}");
        }
    }

    #[test]
    fn a_missing_author_time_is_truncated() {
        let raw = format!("{ADA} 1 1 1\nauthor A\nsummary s\nfilename f\n\tline\n");
        assert!(matches!(
            parse_blame(raw.as_bytes()),
            Err(ParseError::Truncated { .. })
        ));
    }
}
