//! `git diff --raw -z --no-abbrev`: one record per changed path, with blob ids and no content.

use super::{ParseError, Result};
use crate::parse::diff::FileStatus;

const SUBMODULE: &str = "160000";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    pub mode: String,
    pub id: String,
}

impl Side {
    /// The blob this side names, or `None` when there is no file, the id was not computed
    /// (a work tree file) or it is a submodule commit.
    pub fn blob(&self) -> Option<&str> {
        let named = !self.id.is_empty() && self.id.bytes().any(|b| b != b'0');
        (named && self.mode != SUBMODULE).then_some(&self.id)
    }

    pub fn is_file(&self) -> bool {
        self.mode != "000000" && self.mode != SUBMODULE
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub status: FileStatus,
    pub old: Side,
    pub new: Side,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
}

/// The records of a raw listing. Anything git can print that a diff shows differently from one
/// record (a type change, an unmerged path) is an error, so a caller cannot pair records with
/// diff entries by position.
pub fn parse_raw(input: &[u8]) -> Result<Vec<Change>> {
    let invalid = |value: &[u8]| ParseError::Invalid {
        what: "raw diff record",
        value: String::from_utf8_lossy(value).chars().take(40).collect(),
    };
    let mut fields = input
        .split(|b| *b == 0)
        .skip_while(|f| f.is_empty() || *f == b"\n")
        .peekable();
    let mut out = Vec::new();
    while let Some(meta) = fields.next() {
        if meta.is_empty() && fields.peek().is_none() {
            break;
        }
        let meta = std::str::from_utf8(meta).map_err(|_| invalid(meta))?;
        let meta = meta.trim_start_matches('\n');
        let meta = meta
            .strip_prefix(':')
            .ok_or_else(|| invalid(meta.as_bytes()))?;
        let mut w = meta.split(' ');
        let (Some(old_mode), Some(new_mode), Some(old_id), Some(new_id), Some(code), None) =
            (w.next(), w.next(), w.next(), w.next(), w.next(), w.next())
        else {
            return Err(invalid(meta.as_bytes()));
        };
        let mut path = || {
            let raw = fields.next().ok_or(ParseError::Truncated {
                what: "raw diff record",
            })?;
            match String::from_utf8(raw.to_vec()) {
                Ok(p) if !p.is_empty() => Ok(p),
                _ => Err(invalid(raw)),
            }
        };
        let similarity = code.get(1..).and_then(|n| n.parse().ok());
        let (status, old_path, new_path) = match code.as_bytes().first() {
            Some(b'A') => (FileStatus::Added, None, Some(path()?)),
            Some(b'D') => (FileStatus::Deleted, Some(path()?), None),
            Some(b'M') => {
                let p = path()?;
                (FileStatus::Modified, Some(p.clone()), Some(p))
            }
            Some(b'R') => (
                FileStatus::Renamed { similarity },
                Some(path()?),
                Some(path()?),
            ),
            Some(b'C') => (
                FileStatus::Copied { similarity },
                Some(path()?),
                Some(path()?),
            ),
            _ => return Err(invalid(code.as_bytes())),
        };
        let side = |mode: &str, id: &str| Side {
            mode: mode.to_owned(),
            id: id.to_owned(),
        };
        out.push(Change {
            status,
            old: side(old_mode, old_id),
            new: side(new_mode, new_id),
            old_path,
            new_path,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "dde9005121695441b4b584bedf2c87317e3128d7";
    const ZERO: &str = "0000000000000000000000000000000000000000";

    fn record(old: &str, new: &str, code: &str, paths: &[&str]) -> Vec<u8> {
        let mut out = format!(":100644 100644 {old} {new} {code}").into_bytes();
        for p in paths {
            out.push(0);
            out.extend_from_slice(p.as_bytes());
        }
        out.push(0);
        out
    }

    #[test]
    fn every_status_that_a_diff_shows_as_one_entry_parses() {
        let mut input = Vec::new();
        input.extend(record(ZERO, ID, "A", &["new"]));
        input.extend(record(ID, ZERO, "D", &["gone"]));
        input.extend(record(ID, ID, "M", &["sp ace é"]));
        input.extend(record(ID, ID, "R087", &["old", "new name"]));
        let got = parse_raw(&input).unwrap();
        assert_eq!(got.len(), 4);
        assert_eq!(got[0].status, FileStatus::Added);
        assert_eq!(
            (&got[0].old_path, &got[0].new_path),
            (&None, &Some("new".into()))
        );
        assert_eq!(got[1].new_path, None);
        assert_eq!(got[2].old_path.as_deref(), Some("sp ace é"));
        assert_eq!(got[2].new_path, got[2].old_path);
        assert_eq!(
            got[3].status,
            FileStatus::Renamed {
                similarity: Some(87)
            }
        );
        assert_eq!(got[3].new_path.as_deref(), Some("new name"));
        assert_eq!(got[0].old.blob(), None);
        assert_eq!(got[0].new.blob(), Some(ID));
    }

    #[test]
    fn a_leading_separator_from_the_show_header_is_skipped() {
        let mut input = b"\0\n".to_vec();
        input.extend(record(ID, ID, "M", &["a"]));
        assert_eq!(parse_raw(&input).unwrap().len(), 1);
        assert!(parse_raw(b"").unwrap().is_empty());
    }

    #[test]
    fn a_type_change_a_cut_record_and_text_that_is_no_record_are_errors() {
        assert!(parse_raw(&record(ID, ID, "T", &["a"])).is_err());
        assert!(parse_raw(&record(ID, ID, "R100", &["only-one"])).is_err());
        assert!(parse_raw(b"commit abc\0").is_err());
        assert!(parse_raw(b":100644 100644 a b\0").is_err());
    }

    #[test]
    fn submodules_and_missing_sides_name_no_blob() {
        let sub = Side {
            mode: SUBMODULE.into(),
            id: ID.into(),
        };
        assert_eq!(sub.blob(), None);
        assert!(!sub.is_file());
    }
}
