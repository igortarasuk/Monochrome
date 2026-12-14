use time::Duration;
use time::macros::datetime;

use super::*;

const AT: OffsetDateTime = datetime!(2026-11-14 12:00 UTC);

fn state(ttl: Option<Ttl>, last: OffsetDateTime) -> CacheState {
    CacheState {
        ttl,
        last_response_at: last,
        expires_at: ttl.map(|t| last + t.duration()),
        model: Some("claude-sonnet-5-5".into()),
        input: 2,
        cache_read: 16_569,
        cache_write: 18_556,
        rewrite_tokens: 35_127,
    }
}

#[test]
fn the_countdown_counts_down_then_turns_to_expired() {
    let c = state(Some(Ttl::FiveMinutes), AT);
    let now = AT + Duration::seconds(79);
    assert_eq!(left(&c, now), Some(Left::Counting(221)));
    assert_eq!(
        bar_word(Look::DEFAULT, &c, now),
        Some(("cache 3:41".into(), theme::TEXT_MUTED))
    );
    assert_eq!(
        card_value(Look::DEFAULT, &c, now),
        [("5 min (cache_control) · 3:41 left".into(), theme::TEXT)]
    );
    let late = AT + Duration::hours(2) + Duration::minutes(5);
    assert_eq!(
        bar_word(Look::DEFAULT, &c, late),
        Some((EXPIRED.into(), theme::WARNING))
    );
    assert_eq!(
        card_value(Look::DEFAULT, &c, late),
        [
            ("5 min · ".into(), theme::TEXT),
            ("expired 2h ago".into(), theme::WARNING)
        ]
    );
    assert_eq!(expired_at(&c, late), c.expires_at);
    assert_eq!(expired_at(&c, now), None, "still alive");
    assert_eq!(
        expired_at(&c, AT + Duration::minutes(5)),
        c.expires_at,
        "the edge counts as expired, as CacheState::expired"
    );
    assert_eq!(expired_title(&c, late), "Cache expired 2h ago");
}

#[test]
fn an_hour_ttl_reads_as_an_hour_and_without_ttl_nothing_counts() {
    let hour = state(Some(Ttl::OneHour), AT);
    assert_eq!(
        bar_word(Look::DEFAULT, &hour, AT + Duration::seconds(1)),
        Some(("cache 59:59".into(), theme::TEXT_MUTED))
    );
    assert_eq!(ttl_name(Ttl::OneHour), "1 hour");
    let none = state(None, AT);
    assert_eq!(
        bar_word(Look::DEFAULT, &none, AT),
        None,
        "no word in the status bar"
    );
    assert_eq!(
        card_value(Look::DEFAULT, &none, AT),
        [(NOT_IN_REQUEST.into(), theme::TEXT_FAINT)]
    );
    assert_eq!(expired_at(&none, AT + Duration::days(1)), None);
    assert!(bar_item::<()>(Look::DEFAULT, &none).is_none());
    assert!(bar_item::<()>(Look::DEFAULT, &hour).is_some());
}

#[test]
fn ago_and_clock_read_in_the_largest_whole_unit() {
    assert_eq!(clock(0), "0:00");
    assert_eq!(clock(3600), "60:00");
    assert_eq!(ago(40), "40s ago");
    assert_eq!(ago(300), "5m ago");
    assert_eq!(ago(7300), "2h ago");
    assert_eq!(ago(3 * 86_400 + 5), "3d ago");
}

#[test]
fn the_popover_row_says_not_in_the_request_when_no_ttl_was_sent() {
    let l = Look::DEFAULT;
    let mut ui = crate::testing::simulator(card_row::<()>(l, &state(None, AT), 80.0));
    assert!(ui.find(KEY).is_ok() && ui.find(NOT_IN_REQUEST).is_ok());
    let mut ui =
        crate::testing::simulator(card_row::<()>(l, &state(Some(Ttl::FiveMinutes), AT), 80.0));
    assert!(ui.find(KEY).is_ok() && ui.find(NOT_IN_REQUEST).is_err());
}

#[test]
fn the_expired_card_names_the_tokens_says_the_price_is_unknown_and_offers_two_ways() {
    let c = state(Some(Ttl::FiveMinutes), AT);
    let late = AT + Duration::hours(2) + Duration::minutes(5);
    let body = expired_body(&c);
    assert!(body.contains("35 127 tokens"), "{body}");
    assert!(body.contains(PRICE_UNKNOWN), "{body}");
    assert!(!body.contains('$'), "no invented price");
    let card = || expired_card(Look::DEFAULT, &c, late, (1u8, 2u8));
    let mut ui = crate::testing::simulator(card());
    assert!(ui.find("Cache expired 2h ago").is_ok());
    ui.click(RESUME).unwrap();
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1]);
    let mut ui = crate::testing::simulator(card());
    ui.click(FRESH).unwrap();
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [2]);
}

#[test]
fn the_expired_card_keeps_its_height_and_wears_the_line_inside_its_left_edge() {
    let c = state(Some(Ttl::FiveMinutes), AT);
    let late = AT + Duration::hours(2) + Duration::minutes(5);
    let l = Look::DEFAULT;
    let page = iced::widget::column![
        expired_card(l, &c, late, (1u8, 2u8)),
        l.text("below the card"),
    ];
    let size = iced::Size::new(900.0, 800.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, page);
    let fresh = ui.find(FRESH).unwrap().bounds();
    let below = ui.find("below the card").unwrap().bounds();
    assert!(
        below.y < fresh.y + fresh.height + 2.0 * kit::card::PAD + 4.0,
        "{below:?}"
    );
    let title = ui.find("Cache expired 2h ago").unwrap().bounds();
    assert!(
        title.x >= kit::line::ACCENT_LINE + kit::card::PAD,
        "{title:?}"
    );
}
