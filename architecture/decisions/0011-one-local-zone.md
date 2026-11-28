# 11. One local zone

## Context

Local time was one `time::UtcOffset`, read once at boot and carried to the log file, the Linear
tools, the calendar, audit, secrets, memory, notes, skills, monos and repo views (the usage clock
and the blame cards). Two things were wrong. Every instant on the other side of a DST change was
shown with today's offset: a Kyiv user in winter saw a summer audit event at 14:00 that happened at
15:00, and "today", "7 days" and the day a calendar issue lands on were off by an hour near
midnight. A process that ran across a switch kept the old offset until restart, so "today" and the
log file's day were wrong for hours. The offset was fixed because `time` (0.3, Unix) refuses
`local_offset_at` once the process has threads (`localtime_r` reads the environment), so it could
only be asked at boot.

There was a second implementation: "mute until tomorrow" ran the `date` program for the next local
midnight, and `agents::ops::local_offset` did the same for an offset (unused outside its test).

## Decision

`mono_core::zone::LocalZone` answers "what is the UTC offset in the user's zone at this instant".
It is built once at boot (`LocalZone::system()`, in the binary's `main`) and passed down in place
of the offset. Its interface is `offset_at`, `to_local`, `date_at`, `start_of_day` and
`midnight_after`; call sites never do calendar or DST arithmetic. `LocalZone::utc()`,
`fixed(offset)` and `posix(rule)` build deterministic zones, so tests never read the host zone.

The rules come from `jiff` 1.x (`TimeZone::try_system`: `TZ`, then `/etc/localtime` as a TZif file
or a symlink into the zoneinfo database). Options weighed:

- Probe `time`'s local offset at boot for a range of instants: no dependency, but a bounded
  horizon (a process older than the range is wrong again), a boot cost, and it still depends on
  the unsound call being made before any thread starts.
- A small TZif crate (`tz-rs`): one more crate in the lock, and a second maintained TZif reader
  next to the one already built for `rmcp`.
- `jiff` as a direct dependency of `mono-core` with `default-features = false` and
  `std`, `tz-system`, `tzdb-zoneinfo`: already in `Cargo.lock` through `rmcp` (the only lock
  change is the new edge), MSRV 1.85 against the workspace's 1.90, licence `Unlicense OR MIT`
  (MIT is on the `deny.toml` allow list), no new crate, no unsafe in our code. Chosen.

If the zone cannot be told, the zone is UTC and the boot logs a warning (the old behaviour). The
`local-offset` feature of `time` is dropped, so the unsound call is not compiled in.

The architecture test `local_time_comes_only_from_the_zone` fails when production code outside
`zone.rs` reads a host local offset or names `UtcOffset` (the constant `UtcOffset::UTC` is
allowed, for normalising to UTC). The `date` subprocess for midnight and the unused
`ops::local_offset` are deleted.

## Consequences

- A timestamp is shown with the offset of its own instant, in every view, and "today", "7 days"
  and a mute until tomorrow follow the zone's rules, including the 23 and 25 hour days.
- A process running across a switch needs no restart; it asks the zone per instant. The zone's
  rules are read at boot, so a change of the system zone itself (travel) still needs a restart.
- The 7-day audit bound is now exactly 168 hours back, written with the offset of that instant.
- `LocalZone` is `Clone` (a shared pointer inside), not `Copy`: views keep one and clone it into
  jobs.
- Mute until tomorrow no longer needs `date` on `PATH`.
- Stored instants stay UTC text; only display and day boundaries use the zone.
