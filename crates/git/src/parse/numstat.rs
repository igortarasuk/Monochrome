use super::{ParseError, Result, text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub path: String,
    pub old_path: Option<String>,
    pub added: Option<u32>,
    pub deleted: Option<u32>,
}

fn count(b: &str, what: &'static str) -> Result<Option<u32>> {
    if b == "-" {
        return Ok(None);
    }
    b.parse().map(Some).map_err(|_| ParseError::Invalid {
        what,
        value: b.to_owned(),
    })
}

pub fn parse_numstat(input: &[u8]) -> Result<Vec<FileStat>> {
    let mut out = Vec::new();
    let mut toks = input.split(|b| *b == 0);
    while let Some(tok) = toks.next() {
        if tok.is_empty() {
            continue;
        }
        let tok = text(tok);
        let mut p = tok.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (p.next(), p.next(), p.next()) else {
            return Err(ParseError::Truncated {
                what: "numstat record",
            });
        };
        let added = count(a, "added count")?;
        let deleted = count(d, "deleted count")?;
        if path.is_empty() {
            let (Some(old), Some(new)) = (toks.next(), toks.next()) else {
                return Err(ParseError::Truncated {
                    what: "numstat rename",
                });
            };
            if new.is_empty() {
                return Err(ParseError::Truncated {
                    what: "numstat rename",
                });
            }
            out.push(FileStat {
                path: text(new),
                old_path: Some(text(old)),
                added,
                deleted,
            });
        } else {
            out.push(FileStat {
                path: path.to_owned(),
                old_path: None,
                added,
                deleted,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    #[test]
    fn empty_input_is_empty() {
        assert!(parse_numstat(b"").unwrap().is_empty());
    }

    #[test]
    fn worktree_fixture() {
        let v = parse_numstat(&fixture("numstat.txt")).unwrap();
        assert_eq!(v.len(), 10);
        assert_eq!(
            v[0],
            FileStat {
                path: "a.txt".into(),
                old_path: None,
                added: Some(1),
                deleted: Some(0)
            }
        );
        let bin = v.iter().find(|s| s.path == "bin.dat").unwrap();
        assert_eq!((bin.added, bin.deleted), (None, None));
        assert_eq!(v.iter().filter(|s| s.path == "f1.txt").count(), 2);
        assert_eq!(v.iter().filter(|s| s.path == "both-added.txt").count(), 2);
    }

    #[test]
    fn cached_fixture_has_rename() {
        let v = parse_numstat(&fixture("numstat-cached.txt")).unwrap();
        assert_eq!(v.len(), 7);
        let last = v.last().unwrap();
        assert_eq!(last.path, "renamed f3.txt");
        assert_eq!(last.old_path.as_deref(), Some("f3.txt"));
        assert_eq!((last.added, last.deleted), (Some(0), Some(0)));
        assert!(v[1].added.is_none());
    }

    #[test]
    fn truncated_record() {
        assert!(matches!(
            parse_numstat(b"1\t0\0"),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn truncated_rename() {
        assert!(matches!(
            parse_numstat(b"0\t0\t\0old\0"),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn bad_count() {
        assert!(matches!(
            parse_numstat(b"x\t0\ta\0"),
            Err(ParseError::Invalid { .. })
        ));
    }
}
