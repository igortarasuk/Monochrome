use super::{ParseError, Result, text};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const FORMAT: &str = "%(refname)%00%(objectname)%00%(upstream:short)%00%(upstream:track)%00%(committerdate:iso-strict)%00%(contents:subject)%00%(HEAD)";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub oid: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub upstream_gone: bool,
    pub committed: OffsetDateTime,
    pub subject: String,
    pub head: bool,
}

pub fn parse_branches(input: &[u8]) -> Result<Vec<Branch>> {
    input
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|line| {
            let f: Vec<&[u8]> = line.split(|b| *b == 0).collect();
            if f.len() != 7 {
                return Err(ParseError::Truncated {
                    what: "branch record",
                });
            }
            let refname = text(f[0]);
            let name = refname
                .strip_prefix("refs/heads/")
                .unwrap_or(&refname)
                .to_owned();
            let when = text(f[4]);
            let committed =
                OffsetDateTime::parse(&when, &Rfc3339).map_err(|_| ParseError::Invalid {
                    what: "committer date",
                    value: when.clone(),
                })?;
            let (ahead, behind, upstream_gone) = parse_track(&text(f[3]))?;
            let upstream = Some(text(f[2])).filter(|u| !u.is_empty());
            Ok(Branch {
                name,
                oid: text(f[1]),
                upstream,
                ahead,
                behind,
                upstream_gone,
                committed,
                subject: text(f[5]),
                head: f[6] == b"*",
            })
        })
        .collect()
}

pub fn parse_origin_head(out: &str, remote: &str) -> Option<String> {
    let name = out.trim().strip_prefix(remote)?.strip_prefix('/')?;
    (!name.is_empty()).then(|| name.to_owned())
}

fn parse_track(t: &str) -> Result<(u32, u32, bool)> {
    let bad = || ParseError::Invalid {
        what: "upstream track",
        value: t.to_owned(),
    };
    let t = t.trim();
    if t.is_empty() {
        return Ok((0, 0, false));
    }
    let inner = t
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(bad)?;
    if inner == "gone" {
        return Ok((0, 0, true));
    }
    let (mut ahead, mut behind) = (0, 0);
    for part in inner.split(", ") {
        let (word, n) = part.split_once(' ').ok_or_else(bad)?;
        let n: u32 = n.parse().map_err(|_| bad())?;
        match word {
            "ahead" => ahead = n,
            "behind" => behind = n,
            _ => return Err(bad()),
        }
    }
    Ok((ahead, behind, false))
}

pub fn parse_names(input: &[u8]) -> Vec<String> {
    input
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| {
            let n = text(l);
            n.strip_prefix("refs/heads/")
                .map(str::to_owned)
                .unwrap_or(n)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_date_or_count_is_an_error_with_the_value() {
        let rec = |date: &str, track: &str| {
            format!("refs/heads/x\0c0ffee\0origin/x\0{track}\0{date}\0s\0*\n")
        };
        let bad_date = parse_branches(rec("yesterday", "").as_bytes()).unwrap_err();
        assert!(bad_date.to_string().contains("yesterday"), "{bad_date}");
        let bad_n = parse_branches(rec("2026-09-06T11:00:00+03:00", "[ahead x]").as_bytes());
        assert!(bad_n.is_err());
    }

    #[test]
    fn track_forms() {
        assert_eq!(parse_track("").unwrap(), (0, 0, false));
        assert_eq!(parse_track("[gone]").unwrap(), (0, 0, true));
        assert_eq!(parse_track("[ahead 2]").unwrap(), (2, 0, false));
        assert_eq!(parse_track("[behind 3]").unwrap(), (0, 3, false));
        assert_eq!(parse_track("[ahead 1, behind 4]").unwrap(), (1, 4, false));
        assert!(parse_track("[sideways 1]").is_err());
    }

    #[test]
    fn origin_head_names_the_default_branch() {
        let head = |out, remote| parse_origin_head(out, remote);
        assert_eq!(head("origin/main\n", "origin"), Some("main".into()));
        assert_eq!(
            head("origin/release/1.x", "origin"),
            Some("release/1.x".into())
        );
        assert_eq!(head("upstream/main", "origin"), None);
        assert_eq!(head("origin/", "origin"), None);
        assert_eq!(head("up/dev\n", "up"), Some("dev".into()));
        assert_eq!(head("upstream/dev", "up"), None, "whole name");
        assert_eq!(head("", "origin"), None);
    }

    #[test]
    fn short_record_is_truncated() {
        assert!(matches!(
            parse_branches(b"refs/heads/x\0abc\n"),
            Err(ParseError::Truncated { .. })
        ));
        assert!(parse_branches(b"").unwrap().is_empty());
    }
}
