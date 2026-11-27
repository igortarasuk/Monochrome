use super::{ParseError, Result, text};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stash {
    pub index: u32,
    pub oid: String,
    pub time: i64,
    pub message: String,
}

pub fn stash_ref(index: u32) -> String {
    format!("stash@{{{index}}}")
}

pub fn parse_stash_list(input: &[u8]) -> Result<Vec<Stash>> {
    input
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|line| {
            let f: Vec<&[u8]> = line.split(|b| *b == 0).collect();
            let [name, oid, time, message] = f[..] else {
                return Err(ParseError::Truncated {
                    what: "stash entry",
                });
            };
            Ok(Stash {
                index: index_of(&text(name))?,
                oid: text(oid),
                time: number(&text(time))?,
                message: text(message),
            })
        })
        .collect()
}

fn index_of(name: &str) -> Result<u32> {
    name.strip_prefix("stash@{")
        .and_then(|r| r.strip_suffix('}'))
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| ParseError::Invalid {
            what: "stash name",
            value: name.to_owned(),
        })
}

fn number(s: &str) -> Result<i64> {
    s.parse().map_err(|_| ParseError::Invalid {
        what: "stash time",
        value: s.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    #[test]
    fn empty_input_is_empty() {
        assert!(parse_stash_list(b"").unwrap().is_empty());
    }

    #[test]
    fn fixture_has_two_entries_newest_first() {
        let v = parse_stash_list(&fixture("stash-list.txt")).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].index, 0);
        assert_eq!(v[0].oid, "e3c76610d85dd3b1d243296d5f8bfc3aa2e677fb");
        assert_eq!(v[0].time, 1_792_162_990);
        assert_eq!(v[0].message, "On main: second stash");
        assert_eq!(v[1].index, 1);
        assert_eq!(v[1].oid, "3717fd93437ccc5e5cee5bdcc35a97b506d47b6c");
        assert_eq!(v[1].message, "On main: wip: widget");
    }

    #[test]
    fn a_record_with_missing_fields_is_truncated() {
        let r = parse_stash_list(b"stash@{0}\0abc\n");
        assert!(matches!(r, Err(ParseError::Truncated { .. })));
    }

    #[test]
    fn a_bad_name_or_time_is_invalid() {
        for raw in [
            &b"head\0a\x001\0m\n"[..],
            b"stash@{x}\0a\x001\0m\n",
            b"stash@{0}\0a\0now\0m\n",
        ] {
            let r = parse_stash_list(raw);
            assert!(matches!(r, Err(ParseError::Invalid { .. })), "{raw:?}");
        }
    }

    #[test]
    fn the_ref_of_an_index_is_the_reflog_name() {
        assert_eq!(stash_ref(0), "stash@{0}");
        assert_eq!(stash_ref(12), "stash@{12}");
    }

    #[test]
    fn every_parsed_name_round_trips_through_the_ref() {
        for s in parse_stash_list(&fixture("stash-list.txt")).unwrap() {
            assert_eq!(index_of(&stash_ref(s.index)).unwrap(), s.index);
        }
    }
}
