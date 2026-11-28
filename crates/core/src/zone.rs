use jiff::Timestamp;
use jiff::civil;
use jiff::tz::{Offset, TimeZone};
use time::{Date, OffsetDateTime, UtcOffset};

/// The user's time zone: what the UTC offset is at any instant, DST included.
/// Created once at boot and passed down; no one else reads the host clock zone.
#[derive(Clone)]
pub struct LocalZone(TimeZone);

impl std::fmt::Debug for LocalZone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("LocalZone")
            .field(&self.0.iana_name().unwrap_or("fixed"))
            .finish()
    }
}

impl LocalZone {
    pub fn utc() -> Self {
        Self(TimeZone::UTC)
    }

    pub fn fixed(offset: UtcOffset) -> Self {
        Offset::from_seconds(offset.whole_seconds())
            .map_or_else(|_| Self::utc(), |o| Self(TimeZone::fixed(o)))
    }

    /// A zone from a POSIX TZ rule such as `EET-2EEST,M3.5.0/3,M10.5.0/4`.
    pub fn posix(rule: &str) -> Result<Self, String> {
        TimeZone::posix(rule)
            .map(Self)
            .map_err(|e| format!("time zone rule {rule:?}: {e}"))
    }

    /// The system zone (`TZ`, then `/etc/localtime`), read once at boot. When it
    /// cannot be told the zone is UTC and the second value says why.
    pub fn system() -> (Self, Option<String>) {
        match TimeZone::try_system() {
            Ok(zone) => (Self(zone), None),
            Err(e) => (
                Self::utc(),
                Some(format!("local time zone unknown, using UTC: {e}")),
            ),
        }
    }

    pub fn offset_at(&self, at: OffsetDateTime) -> UtcOffset {
        stamp(at)
            .and_then(|ts| UtcOffset::from_whole_seconds(self.0.to_offset(ts).seconds()).ok())
            .unwrap_or(UtcOffset::UTC)
    }

    pub fn to_local(&self, at: OffsetDateTime) -> OffsetDateTime {
        at.to_offset(self.offset_at(at))
    }

    pub fn date_at(&self, at: OffsetDateTime) -> Date {
        self.to_local(at).date()
    }

    /// The local midnight that starts the day `at` falls in.
    pub fn start_of_day(&self, at: OffsetDateTime) -> OffsetDateTime {
        self.midnight_of(self.date_at(at))
    }

    /// The local midnight that ends the day `at` falls in.
    pub fn midnight_after(&self, at: OffsetDateTime) -> OffsetDateTime {
        let day = self.date_at(at);
        self.midnight_of(day.next_day().unwrap_or(day))
    }

    fn midnight_of(&self, day: Date) -> OffsetDateTime {
        let civil_day = civil::date(
            i16::try_from(day.year()).unwrap_or(0),
            u8::from(day.month()).cast_signed(),
            day.day().cast_signed(),
        );
        self.0
            .to_timestamp(civil_day.at(0, 0, 0, 0))
            .ok()
            .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts.as_second()).ok())
            .map_or_else(|| day.midnight().assume_utc(), |at| self.to_local(at))
    }
}

fn stamp(at: OffsetDateTime) -> Option<Timestamp> {
    Timestamp::new(at.unix_timestamp(), i32::try_from(at.nanosecond()).ok()?).ok()
}

#[cfg(test)]
mod tests;
