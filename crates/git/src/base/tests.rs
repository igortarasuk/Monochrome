use time::macros::{datetime, offset};

use super::*;

#[test]
fn a_remote_is_backed_off_for_ten_minutes_after_its_failure() {
    let failed = datetime!(2026-11-01 21:00 UTC);
    let memo = Memo {
        failed: BTreeMap::from([("origin".to_owned(), failed.unix_timestamp())]),
        no_remote_noted: false,
    };
    let at = |m: i64| failed + time::Duration::minutes(m);
    for (now, want) in [
        (at(0), Some(failed)),
        (at(9), Some(failed)),
        (at(10), None),
        (at(-1), None),
    ] {
        assert_eq!(memo.backed_off("origin", now), want, "{now}");
    }
    assert_eq!(memo.backed_off("upstream", at(1)), None, "another remote");
    let local = at(1).to_offset(offset!(+2));
    let got = memo.backed_off("origin", local).unwrap();
    assert_eq!(
        (got.hour(), got.offset()),
        (23, offset!(+2)),
        "in now's offset"
    );
}

#[test]
fn the_skip_note_names_the_remote_and_the_time() {
    let utc = datetime!(2026-11-01 21:05 UTC);
    assert_eq!(
        not_fetched("origin", utc),
        "not fetched: origin failed at 21:05 UTC"
    );
    let local = utc.to_offset(offset!(+2));
    assert_eq!(
        not_fetched("origin", local),
        "not fetched: origin failed at 23:05"
    );
}
