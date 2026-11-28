use time::macros::datetime;

use super::*;

const KYIV: &str = "EET-2EEST,M3.5.0/3,M10.5.0/4";

fn kyiv() -> LocalZone {
    LocalZone::posix(KYIV).unwrap()
}

#[test]
fn winter_is_plus_two_and_summer_plus_three() {
    let z = kyiv();
    let winter = datetime!(2026-01-15 12:00 UTC);
    let summer = datetime!(2026-07-15 12:00 UTC);
    assert_eq!(z.offset_at(winter), UtcOffset::from_hms(2, 0, 0).unwrap());
    assert_eq!(z.offset_at(summer), UtcOffset::from_hms(3, 0, 0).unwrap());
    assert_eq!(z.to_local(summer).hour(), 15);
    assert_eq!(z.to_local(winter).hour(), 14);
}

#[test]
fn the_switch_happens_at_the_rule_instant() {
    let z = kyiv();
    let plus3 = UtcOffset::from_hms(3, 0, 0).unwrap();
    let plus2 = UtcOffset::from_hms(2, 0, 0).unwrap();
    assert_eq!(z.offset_at(datetime!(2026-03-29 00:59:59 UTC)), plus2);
    assert_eq!(z.offset_at(datetime!(2026-03-29 01:00 UTC)), plus3);
    assert_eq!(z.offset_at(datetime!(2026-10-25 00:59:59 UTC)), plus3);
    assert_eq!(z.offset_at(datetime!(2026-10-25 01:00 UTC)), plus2);
}

#[test]
fn the_day_with_the_switch_is_23_or_25_hours_long() {
    let z = kyiv();
    let spring = datetime!(2026-03-29 12:00 UTC);
    let span = z.midnight_after(spring) - z.start_of_day(spring);
    assert_eq!(span, time::Duration::hours(23));
    let autumn = datetime!(2026-10-25 12:00 UTC);
    let span = z.midnight_after(autumn) - z.start_of_day(autumn);
    assert_eq!(span, time::Duration::hours(25));
}

#[test]
fn today_flips_at_local_midnight_on_both_sides() {
    let z = kyiv();
    let day = |at| z.date_at(at).to_string();
    // winter, +02:00: local midnight is 22:00 UTC
    assert_eq!(day(datetime!(2026-01-15 21:59:59 UTC)), "2026-01-15");
    assert_eq!(day(datetime!(2026-01-15 22:00 UTC)), "2026-01-16");
    // summer, +03:00: local midnight is 21:00 UTC
    assert_eq!(day(datetime!(2026-07-15 20:59:59 UTC)), "2026-07-15");
    assert_eq!(day(datetime!(2026-07-15 21:00 UTC)), "2026-07-16");
}

#[test]
fn midnights_carry_their_own_offset() {
    let z = kyiv();
    let after = z.midnight_after(datetime!(2026-03-28 12:00 UTC));
    assert_eq!(after, datetime!(2026-03-28 22:00 UTC));
    assert_eq!(after.offset(), UtcOffset::from_hms(2, 0, 0).unwrap());
    let next = z.midnight_after(after);
    assert_eq!(next, datetime!(2026-03-29 21:00 UTC), "after the switch");
    assert_eq!(next.offset(), UtcOffset::from_hms(3, 0, 0).unwrap());
    assert_eq!(z.start_of_day(datetime!(2026-07-15 12:00 UTC)).hour(), 0);
}

#[test]
fn fixed_and_utc_never_move() {
    let plus5 = UtcOffset::from_hms(5, 30, 0).unwrap();
    let z = LocalZone::fixed(plus5);
    for at in [
        datetime!(2026-01-01 0:00 UTC),
        datetime!(2026-07-01 0:00 UTC),
    ] {
        assert_eq!(z.offset_at(at), plus5);
    }
    assert_eq!(
        LocalZone::utc().offset_at(datetime!(2026-07-01 0:00 UTC)),
        UtcOffset::UTC
    );
    assert_eq!(
        LocalZone::utc().midnight_after(datetime!(2026-07-01 10:00 UTC)),
        datetime!(2026-07-02 0:00 UTC)
    );
}

#[test]
fn a_bad_rule_is_refused() {
    assert!(LocalZone::posix("not a zone").is_err());
}
