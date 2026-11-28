use super::{ParseError, Result, text};
use crate::state::{Change, ChangeKind, Conflict, ConflictKind};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchHeader {
    pub oid: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub upstream_gone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rename {
    pub from: String,
    pub to: String,
    pub copy: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub branch: BranchHeader,
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
    pub untracked: Vec<String>,
    pub conflicted: Vec<Conflict>,
    pub renames: Vec<Rename>,
}

fn kind(c: u8) -> Result<Option<ChangeKind>> {
    Ok(Some(match c {
        b'.' => return Ok(None),
        b'M' => ChangeKind::Modified,
        b'A' | b'C' => ChangeKind::Added,
        b'D' => ChangeKind::Deleted,
        b'R' => ChangeKind::Renamed,
        b'T' => ChangeKind::TypeChanged,
        _ => {
            return Err(ParseError::Unknown {
                what: "status letter",
                value: (c as char).to_string(),
            });
        }
    }))
}

fn num(s: &str) -> Result<u32> {
    s.parse().map_err(|_| ParseError::Invalid {
        what: "ahead/behind",
        value: s.to_owned(),
    })
}

fn header(st: &mut Status, line: &str) -> Result<()> {
    let b = &mut st.branch;
    if let Some(v) = line.strip_prefix("branch.oid ") {
        b.oid = (v != "(initial)").then(|| v.to_owned());
    } else if let Some(v) = line.strip_prefix("branch.head ") {
        b.head = (v != "(detached)").then(|| v.to_owned());
    } else if let Some(v) = line.strip_prefix("branch.upstream ") {
        b.upstream = Some(v.to_owned());
        b.upstream_gone = true;
    } else if let Some(v) = line.strip_prefix("branch.ab ") {
        let (a, d) = v
            .split_once(' ')
            .ok_or(ParseError::Truncated { what: "branch.ab" })?;
        b.upstream_gone = false;
        b.ahead = num(a.strip_prefix('+').unwrap_or(a))?;
        b.behind = num(d.strip_prefix('-').unwrap_or(d))?;
    }
    Ok(())
}

fn xy(s: &str) -> Result<(u8, u8)> {
    match s.as_bytes() {
        [x, y] => Ok((*x, *y)),
        _ => Err(ParseError::Truncated { what: "XY field" }),
    }
}

pub fn parse_status_v2(input: &[u8]) -> Result<Status> {
    let mut st = Status::default();
    let mut toks = input.split(|b| *b == 0);
    while let Some(tok) = toks.next() {
        if tok.is_empty() {
            continue;
        }
        let line = text(tok);
        let (tag, rest) = line.split_once(' ').ok_or(ParseError::Truncated {
            what: "status record",
        })?;
        match tag {
            "#" => header(&mut st, rest)?,
            "?" => st.untracked.push(rest.to_owned()),
            "!" => {}
            "1" | "2" => {
                let n = if tag == "1" { 8 } else { 9 };
                let f: Vec<&str> = rest.splitn(n, ' ').collect();
                if f.len() < n {
                    return Err(ParseError::Truncated {
                        what: "status entry",
                    });
                }
                let (x, y) = xy(f[0])?;
                let path = f[n - 1].to_owned();
                let mut from = None;
                if tag == "2" {
                    let orig =
                        toks.next()
                            .filter(|t| !t.is_empty())
                            .ok_or(ParseError::Truncated {
                                what: "rename origin path",
                            })?;
                    let copy = f[7].starts_with('C');
                    if !copy {
                        from = Some(text(orig));
                    }
                    st.renames.push(Rename {
                        from: text(orig),
                        to: path.clone(),
                        copy,
                    });
                }
                if let Some(k) = kind(x)? {
                    st.staged.push(Change {
                        path: path.clone(),
                        kind: k,
                        from: from.clone(),
                    });
                }
                if let Some(k) = kind(y)? {
                    st.unstaged.push(Change {
                        path,
                        kind: k,
                        from,
                    });
                }
            }
            "u" => {
                let f: Vec<&str> = rest.splitn(10, ' ').collect();
                if f.len() < 10 {
                    return Err(ParseError::Truncated {
                        what: "unmerged entry",
                    });
                }
                let kind = match f[0] {
                    "DD" => ConflictKind::BothDeleted,
                    "AU" => ConflictKind::AddedByUs,
                    "UD" => ConflictKind::DeletedByThem,
                    "UA" => ConflictKind::AddedByThem,
                    "DU" => ConflictKind::DeletedByUs,
                    "AA" => ConflictKind::AddedByBoth,
                    "UU" => ConflictKind::BothModified,
                    other => {
                        return Err(ParseError::Unknown {
                            what: "unmerged code",
                            value: other.to_owned(),
                        });
                    }
                };
                st.conflicted.push(Conflict {
                    path: f[9].to_owned(),
                    kind,
                });
            }
            other => {
                return Err(ParseError::Unknown {
                    what: "record type",
                    value: other.to_owned(),
                });
            }
        }
    }
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    #[test]
    fn a_damaged_ahead_behind_count_is_an_error() {
        let raw = String::from_utf8(fixture("status-v2.txt")).unwrap();
        let bad = raw.replacen("# branch.ab +1 -0", "# branch.ab +x -0", 1);
        assert_ne!(raw, bad, "the fixture has the header");
        assert!(parse_status_v2(bad.as_bytes()).is_err());
    }

    fn ch(p: &str, k: ChangeKind) -> Change {
        Change {
            path: p.into(),
            kind: k,
            from: None,
        }
    }

    #[test]
    fn empty_input_is_clean() {
        assert_eq!(parse_status_v2(b"").unwrap(), Status::default());
    }

    #[test]
    fn fixture_round_trips() {
        use ChangeKind::*;
        let s = parse_status_v2(&fixture("status-v2.txt")).unwrap();
        assert_eq!(
            s.branch,
            BranchHeader {
                oid: Some("5f72b25e6b4af5f51ef80eb0a2016f1625ebb3be".into()),
                head: Some("main".into()),
                upstream: Some("origin/main".into()),
                ahead: 1,
                behind: 0,
                upstream_gone: false
            }
        );
        assert_eq!(
            s.staged,
            [
                ch("a.txt", Modified),
                ch("f4.txt", Modified),
                Change {
                    from: Some("f3.txt".into()),
                    ..ch("renamed f3.txt", Renamed)
                }
            ]
        );
        assert_eq!(
            s.unstaged,
            [
                ch("a.txt", Modified),
                ch("b.txt", Deleted),
                ch("f5.txt", Modified),
                ch("l.txt", Modified)
            ]
        );
        let c = |p: &str, kind| Conflict {
            path: p.into(),
            kind,
        };
        assert_eq!(
            s.conflicted,
            [
                c("both-added.txt", ConflictKind::AddedByBoth),
                c("f1.txt", ConflictKind::BothModified),
                c("f2.txt", ConflictKind::DeletedByThem)
            ]
        );
        assert_eq!(s.untracked.len(), 2);
        assert!(s.untracked[0].starts_with("dir with space/"));
        assert!(!s.untracked[0].is_ascii());
        assert_eq!(s.untracked[1], "untracked.txt");
        assert_eq!(
            s.renames,
            [Rename {
                from: "f3.txt".into(),
                to: "renamed f3.txt".into(),
                copy: false
            }]
        );
    }

    #[test]
    fn detached_and_unborn_headers() {
        let s = parse_status_v2(b"# branch.oid (initial)\0# branch.head (detached)\0").unwrap();
        assert_eq!(s.branch.oid, None);
        assert_eq!(s.branch.head, None);
        assert_eq!(s.branch.upstream, None);
    }

    #[test]
    fn gone_upstream_is_not_in_sync() {
        let s = parse_status_v2(&fixture("status-v2-gone-upstream.txt")).unwrap();
        assert_eq!(s.branch.head.as_deref(), Some("gonebr"));
        assert_eq!(s.branch.upstream.as_deref(), Some("origin/gonebr"));
        assert!(s.branch.upstream_gone);
        assert!(
            !parse_status_v2(&fixture("status-v2.txt"))
                .unwrap()
                .branch
                .upstream_gone
        );
    }

    #[test]
    fn detached_fixture() {
        let s = parse_status_v2(&fixture("status-v2-detached.txt")).unwrap();
        assert_eq!(s.branch.head, None);
        assert!(s.branch.oid.is_some());
        assert!(!s.branch.upstream_gone);
        assert_eq!(s.untracked, ["new.txt"]);
    }

    #[test]
    fn copy_is_marked() {
        let raw = b"2 C. N... 100644 100644 100644 a b C75 new\0old\0";
        let s = parse_status_v2(raw).unwrap();
        assert!(s.renames[0].copy);
        assert_eq!(s.staged[0].kind, ChangeKind::Added);
    }

    #[test]
    fn truncated_entry() {
        assert!(matches!(
            parse_status_v2(b"1 MM N... 100644 100644\0"),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn truncated_rename_missing_origin() {
        let raw = b"2 R. N... 100644 100644 100644 a b R100 new\0";
        assert!(matches!(
            parse_status_v2(raw),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn unknown_status_letter() {
        let raw = b"1 XM N... 100644 100644 100644 a b path\0";
        assert!(matches!(
            parse_status_v2(raw),
            Err(ParseError::Unknown { .. })
        ));
    }

    #[test]
    fn unknown_unmerged_code() {
        let raw = b"u XX N... 1 2 3 4 a b c path\0";
        assert!(matches!(
            parse_status_v2(raw),
            Err(ParseError::Unknown { .. })
        ));
    }

    #[test]
    fn unknown_record_type() {
        assert!(matches!(
            parse_status_v2(b"9 whatever\0"),
            Err(ParseError::Unknown { .. })
        ));
    }
}
