use super::*;

const SESSION: &str = include_str!("../../../../tests/fixtures/claude/session.jsonl");
const ASKED: &str = include_str!("../../../../tests/fixtures/claude/permission-ask.jsonl");

fn info() -> Value {
    let line = SESSION
        .lines()
        .find(|l| l.contains("\"rate_limit_event\""))
        .unwrap();
    let v: Value = serde_json::from_str(line).unwrap();
    v["rate_limit_info"].clone()
}

#[test]
fn an_event_gives_both_windows_in_percent() {
    let limits = from_event(&info()).unwrap();
    assert!(!limits.limited);
    let got: Vec<(&str, String, Option<i64>)> = limits
        .windows
        .iter()
        .map(|w| (w.name.as_str(), format!("{:?}", w.used), w.resets_at))
        .collect();
    assert_eq!(
        got,
        [
            ("five_hour", "Some(47.0)".into(), Some(1_792_411_200)),
            ("seven_day", "Some(8.0)".into(), Some(1_792_987_200)),
        ]
    );
    assert_eq!(limits.summary(), "5h 47% · 7d 8%");
}

#[test]
fn a_rejected_event_is_limited() {
    let mut v = info();
    v["status"] = "rejected".into();
    assert!(from_event(&v).unwrap().limited);
}

#[test]
fn without_unified_windows_the_named_window_has_no_share() {
    let mut v = info();
    v.as_object_mut().unwrap().remove("unifiedWindows");
    let limits = from_event(&v).unwrap();
    assert_eq!(
        limits.windows,
        [Window {
            name: "five_hour".into(),
            used: None,
            resets_at: Some(1_792_411_200),
        }]
    );
    assert_eq!(limits.summary(), "5h");
}

#[test]
fn an_event_without_windows_or_an_object_is_none() {
    let mut v = info();
    let o = v.as_object_mut().unwrap();
    o.remove("unifiedWindows");
    o.remove("rateLimitType");
    assert_eq!(from_event(&v), None);
    assert_eq!(from_event(&Value::Null), None);
}

#[test]
fn labels_shorten_known_names_and_keep_others() {
    let w = |name: &str| Window {
        name: name.into(),
        used: None,
        resets_at: None,
    };
    assert_eq!(w("five_hour").label(), "5h");
    assert_eq!(w("seven_day_opus").label(), "7d opus");
    assert_eq!(w("monthly_spend").label(), "monthly spend");
}

#[test]
fn windows_are_ordered_five_hours_then_seven_days_then_by_name() {
    let w = |name: &str| Window {
        name: name.into(),
        used: None,
        resets_at: None,
    };
    let names: Vec<String> = ordered(vec![w("zeta"), w("seven_day"), w("alpha"), w("five_hour")])
        .into_iter()
        .map(|w| w.name)
        .collect();
    assert_eq!(names, ["five_hour", "seven_day", "alpha", "zeta"]);
}

fn win(name: &str, used: Option<f64>) -> Window {
    Window {
        name: name.into(),
        used,
        resets_at: None,
    }
}

#[test]
fn a_title_names_the_window_in_words() {
    let got: Vec<String> = [
        "five_hour",
        "seven_day",
        "seven_day_opus",
        "overage",
        "extra_usage_pool",
    ]
    .iter()
    .map(|n| win(n, None).title())
    .collect();
    assert_eq!(
        got,
        [
            "5-hour limit",
            "Weekly limit",
            "Weekly opus limit",
            "Overage limit",
            "Extra usage pool limit",
        ]
    );
}

#[test]
fn percent_used_and_remaining_are_whole_numbers_that_add_to_100() {
    let table = [
        (Some(0.0), Some(0), Some(100)),
        (Some(11.4), Some(11), Some(89)),
        (Some(11.5), Some(12), Some(88)),
        (Some(99.6), Some(100), Some(0)),
        (Some(120.0), Some(100), Some(0)),
        (Some(-3.0), Some(0), Some(100)),
        (None, None, None),
    ];
    for (used, percent, left) in table {
        let w = win("five_hour", used);
        assert_eq!((w.percent(), w.remaining()), (percent, left), "{used:?}");
    }
}

#[test]
fn the_tone_follows_the_share_used() {
    let table = [
        (Some(0.0), Level::Calm),
        (Some(69.4), Level::Calm),
        (Some(70.0), Level::Warn),
        (Some(90.0), Level::Warn),
        (Some(90.4), Level::Warn),
        (Some(91.0), Level::Alert),
        (Some(100.0), Level::Alert),
        (None, Level::Calm),
    ];
    for (used, level) in table {
        assert_eq!(win("five_hour", used).level(), level, "{used:?}");
    }
}

#[test]
fn the_reset_reads_in_the_two_largest_units() {
    let table = [
        (0, "now"),
        (-500, "now"),
        (30, "under 1m"),
        (60, "1m"),
        (37 * 60 + 59, "37m"),
        (59 * 60 + 59, "59m"),
        (3600, "1h"),
        (4 * 3600 + 37 * 60, "4h 37m"),
        (4 * 3600 + 37 * 60 + 59, "4h 37m"),
        (23 * 3600 + 59 * 60, "23h 59m"),
        (24 * 3600, "1d"),
        (2 * 86_400 + 9 * 3600 + 30 * 60, "2d 9h"),
        (6 * 86_400 + 23 * 3600 + 59 * 60, "6d 23h"),
    ];
    for (secs, text) in table {
        assert_eq!(resets_in(1_000 + secs, 1_000), text, "{secs}");
    }
}

#[test]
fn a_window_says_when_it_resets_or_that_it_is_unknown() {
    let mut w = win("five_hour", Some(10.0));
    assert_eq!(w.resets_text(1_000), None);
    w.resets_at = Some(1_000 + 4 * 3600 + 37 * 60);
    assert_eq!(w.resets_text(1_000).as_deref(), Some("Resets in 4h 37m"));
    w.resets_at = Some(900);
    assert_eq!(w.resets_text(1_000).as_deref(), Some("Resets now"));
}

#[test]
fn the_worst_window_is_the_one_with_the_largest_share() {
    let l = Limits {
        windows: vec![
            win("five_hour", Some(11.0)),
            win("seven_day", Some(65.0)),
            win("seven_day_opus", None),
        ],
        limited: false,
        refused: None,
    };
    assert_eq!(l.worst().unwrap().name, "seven_day");
    let none = Limits {
        windows: vec![win("five_hour", None)],
        limited: false,
        refused: None,
    };
    assert!(none.worst().is_none());
    assert!(Limits::default().worst().is_none());
}

#[test]
fn an_age_reads_in_the_largest_unit() {
    let table = [
        (0, "just now"),
        (9, "just now"),
        (10, "10s ago"),
        (59, "59s ago"),
        (60, "1m ago"),
        (3599, "59m ago"),
        (3600, "1h ago"),
        (86_399, "23h ago"),
        (86_400, "1d ago"),
    ];
    for (secs, text) in table {
        assert_eq!(ago(secs), text, "{secs}");
    }
}

fn edited(lines: &str, edit: impl Fn(&mut Value)) -> Option<Limits> {
    let line = lines
        .lines()
        .find(|l| l.contains("\"rate_limit_event\""))
        .unwrap();
    let mut v: Value = serde_json::from_str(line).unwrap();
    edit(&mut v["rate_limit_info"]);
    from_event(&v["rate_limit_info"])
}

#[test]
fn the_refused_window_is_named_by_the_event_in_captured_lines() {
    let table: [(&str, &str, Option<&str>); 6] = [
        (SESSION, "as captured", None),
        (ASKED, "as captured", None),
        (SESSION, "top rejected", Some("five_hour")),
        (ASKED, "top rejected", Some("five_hour")),
        (SESSION, "weekly rejected", Some("seven_day")),
        (ASKED, "weekly rejected", Some("seven_day")),
    ];
    for (lines, how, want) in table {
        let l = edited(lines, |i| match how {
            "top rejected" => i["status"] = "rejected".into(),
            "weekly rejected" => i["unifiedWindows"]["seven_day"]["status"] = "rejected".into(),
            _ => {}
        })
        .unwrap();
        assert_eq!(l.refused.as_deref(), want, "{how}");
        assert_eq!(l.limited, want.is_some(), "{how}");
    }
}

#[test]
fn a_refusal_for_a_type_without_a_window_names_none() {
    let l = edited(SESSION, |i| {
        i["status"] = "rejected".into();
        i["rateLimitType"] = "seven_day_sonnet".into();
    })
    .unwrap();
    assert!(l.limited && l.refused.is_none());
}

const TWO_TURNS: &str = include_str!("../../../../tests/fixtures/claude/two-turns.jsonl");

fn stamp_before_event(lines: &str) -> i64 {
    let mut stamp = None;
    for line in lines.lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        if v["type"] == "assistant" && v["parent_tool_use_id"].is_null() {
            stamp = v["timestamp"].as_str().map(str::to_owned);
        }
        if v["type"] == "rate_limit_event" {
            break;
        }
    }
    let text = stamp.unwrap();
    let at =
        time::OffsetDateTime::parse(&text, &time::format_description::well_known::Rfc3339).unwrap();
    at.unix_timestamp()
}

fn sessions_dir(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let sessions = dir.path().join("sessions");
    std::fs::create_dir(&sessions).unwrap();
    for (name, body) in files {
        std::fs::write(sessions.join(name), body).unwrap();
    }
    dir
}

fn set_mtime(dir: &tempfile::TempDir, name: &str, secs: u64) {
    let path = dir.path().join("sessions").join(name);
    let f = std::fs::File::options().write(true).open(path).unwrap();
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    f.set_modified(at).unwrap();
}

#[test]
fn the_last_event_of_a_transcript_carries_the_time_of_its_request() {
    let dir = sessions_dir(&[("a.jsonl", SESSION)]);
    let path = dir.path().join("sessions/a.jsonl");
    let (limits, at) = last_in(&path, 1 << 20).unwrap().unwrap();
    assert_eq!(limits, from_event(&info()).unwrap());
    assert_eq!(at, Some(stamp_before_event(SESSION)));
    assert_eq!(at, Some(1_792_407_346), "2026-10-19 10:55:46 UTC");
}

#[test]
fn a_transcript_without_an_event_gives_none() {
    let body = SESSION
        .lines()
        .filter(|l| !l.contains("rate_limit_event"))
        .collect::<Vec<_>>()
        .join("\n");
    let dir = sessions_dir(&[("a.jsonl", &body)]);
    assert_eq!(
        last_in(&dir.path().join("sessions/a.jsonl"), 1 << 20).unwrap(),
        None
    );
}

#[test]
fn the_newest_event_wins_whatever_the_file_order() {
    let dir = sessions_dir(&[("old.jsonl", SESSION), ("new.jsonl", TWO_TURNS)]);
    set_mtime(&dir, "old.jsonl", 1_900_000_000);
    set_mtime(&dir, "new.jsonl", 1_800_000_000);
    let found = newest(dir.path(), 1 << 20).unwrap().unwrap();
    assert_eq!(found.session, "new");
    assert_eq!(found.at, Some(stamp_before_event(TWO_TURNS)));
    assert!(found.at > Some(stamp_before_event(SESSION)));
}

#[test]
fn files_older_than_the_best_event_are_not_read() {
    let dir = sessions_dir(&[("seen.jsonl", SESSION), ("skipped.jsonl", TWO_TURNS)]);
    set_mtime(&dir, "seen.jsonl", 1_900_000_000);
    set_mtime(&dir, "skipped.jsonl", 1_792_000_000);
    let found = newest(dir.path(), 1 << 20).unwrap().unwrap();
    assert_eq!(
        found.session, "seen",
        "mtime before the event: no newer event inside"
    );
}

#[test]
fn no_sessions_dir_or_no_transcripts_is_none() {
    let none = tempfile::tempdir().unwrap();
    assert_eq!(newest(none.path(), 1 << 20).unwrap(), None);
    let other = sessions_dir(&[("notes.txt", SESSION), (".x.jsonl.remask", SESSION)]);
    assert_eq!(newest(other.path(), 1 << 20).unwrap(), None);
}

const CACHED: &str = include_str!("../../../../tests/fixtures/claude/cached-usage.json");

fn cached_edited(edit: impl Fn(&mut Value)) -> String {
    let mut v: Value = serde_json::from_str(CACHED).unwrap();
    edit(&mut v);
    v.to_string()
}

fn config_with(cached: &str) -> tempfile::NamedTempFile {
    let body = format!(
        r#"{{"numStartups": 3, "oauthAccount": {{"emailAddress": "x"}}, "cachedUsageUtilization": {cached}, "projects": {{}}}}"#
    );
    let f = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(f.path(), body).unwrap();
    f
}

#[test]
fn the_cached_account_usage_gives_its_windows_and_fetch_time() {
    let f = config_with(CACHED);
    let (limits, at) = cached(f.path()).unwrap();
    assert_eq!(at, 1_794_757_500);
    let got: Vec<(&str, Option<f64>, Option<i64>)> = limits
        .windows
        .iter()
        .map(|w| (w.name.as_str(), w.used, w.resets_at))
        .collect();
    assert_eq!(
        got,
        [
            ("five_hour", Some(59.0), Some(1_794_760_199)),
            ("seven_day", Some(76.0), Some(1_794_801_599)),
            ("seven_day_Fable", Some(33.0), Some(1_794_801_599)),
        ]
    );
    assert_eq!(limits.windows[2].title(), "Weekly Fable limit");
    assert_eq!(limits.windows[2].label(), "7d Fable");
    assert!(!limits.limited);
}

#[test]
fn a_config_without_the_cache_or_of_another_shape_is_none() {
    assert_eq!(cached(config_with("null").path()), None);
    let odd = cached_edited(|v| v["fetchedAtMs"] = Value::from("soon"));
    assert_eq!(cached(config_with(&odd).path()), None);
    let empty = cached_edited(|v| {
        let u = v["utilization"].as_object_mut().unwrap();
        u.retain(|k, _| k == "seven_day_opus");
    });
    assert_eq!(cached(config_with(&empty).path()), None);
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(cached(&dir.path().join("missing.json")), None);
    std::fs::write(dir.path().join("broken.json"), "{").unwrap();
    assert_eq!(cached(&dir.path().join("broken.json")), None);
}

#[test]
fn the_config_file_sits_only_in_the_profiles_config_dir() {
    use crate::harness::profiles::{Home, Profile};
    let home = Home(Some(std::path::PathBuf::from("/home/u")));
    let work = Profile {
        name: "work".into(),
        config_dir: "~/.claude-work".into(),
        git: None,
    };
    assert_eq!(
        cache_path(&home, &work),
        Some(std::path::PathBuf::from(
            "/home/u/.claude-work/.claude.json"
        ))
    );
    let abs = Profile {
        name: "srv".into(),
        config_dir: "/srv/cfg".into(),
        git: None,
    };
    assert_eq!(
        cache_path(&Home::default(), &abs),
        Some(std::path::PathBuf::from("/srv/cfg/.claude.json")),
        "never the home .claude.json"
    );
}

#[test]
fn the_captured_account_usage_reads_as_windows() {
    let cached_text = CACHED;
    assert!(!cached_text.contains("accountUuid"));
    let (limits, at) = cached(config_with(cached_text).path()).unwrap();
    let v: Value = serde_json::from_str(cached_text).unwrap();
    assert_eq!(at, v["fetchedAtMs"].as_i64().unwrap() / 1000);
    let scoped = v["utilization"]["limits"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for w in &limits.windows {
        let raw = &v["utilization"][w.name.as_str()];
        let (used, resets) = if raw.is_object() {
            (raw["utilization"].as_f64(), raw["resets_at"].clone())
        } else {
            let model = w.name.trim_start_matches("seven_day_");
            let l = scoped
                .iter()
                .find(|l| l["scope"]["model"]["display_name"] == model)
                .unwrap();
            (l["percent"].as_f64(), l["resets_at"].clone())
        };
        assert_eq!(w.used, used, "{}", w.name);
        assert!(w.resets_at.is_some() || resets.is_null(), "{}", w.name);
    }
    assert!(limits.windows.iter().any(|w| w.name == "five_hour"));
    assert!(limits.windows.iter().any(|w| w.name == "seven_day"));
}

#[test]
fn a_model_limit_already_named_in_the_cache_is_not_shown_twice() {
    let text = cached_edited(|v| {
        let five = v["utilization"]["five_hour"].clone();
        v["utilization"]["seven_day_fable"] = five;
    });
    let (limits, _) = cached(config_with(&text).path()).unwrap();
    let names: Vec<&str> = limits.windows.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["five_hour", "seven_day", "seven_day_fable"]);
}

#[test]
fn a_model_limit_without_a_model_name_is_not_shown() {
    let text = cached_edited(|v| {
        let limits = v["utilization"]["limits"].as_array_mut().unwrap();
        for l in limits.iter_mut() {
            if l["scope"]["model"].is_object() {
                l["scope"]["model"]["display_name"] = Value::Null;
            }
        }
    });
    let (limits, _) = cached(config_with(&text).path()).unwrap();
    let names: Vec<&str> = limits.windows.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["five_hour", "seven_day"]);
}
