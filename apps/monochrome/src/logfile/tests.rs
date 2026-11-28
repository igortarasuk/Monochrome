use std::sync::atomic::{AtomicI64, Ordering};

use mono_core::redact::Masked;
use time::macros::{date, datetime};

use super::*;

static CLOCK: AtomicI64 = AtomicI64::new(0);

fn fake_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(CLOCK.load(Ordering::SeqCst)).unwrap()
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[test]
fn the_directory_follows_xdg_state_then_home() {
    let os = |s: &str| Some(OsString::from(s));
    assert_eq!(
        dir(os("/tmp/acme-state"), os("/home/acme")),
        Some(PathBuf::from("/tmp/acme-state/monochrome"))
    );
    assert_eq!(
        dir(os("relative"), os("/home/acme")),
        Some(PathBuf::from("/home/acme/.local/state/monochrome")),
        "a relative XDG value is ignored"
    );
    assert_eq!(
        dir(None, os("/home/acme")),
        Some(PathBuf::from("/home/acme/.local/state/monochrome"))
    );
    assert_eq!(dir(None, None), None);
    assert_eq!(dir(None, os("home")), None);
}

#[test]
fn the_level_comes_from_the_setting_unless_rust_log_is_set() {
    let f = file_filter(LogLevel::Debug, None).to_string();
    assert!(f.ends_with(",warn") && f.contains("mono_ui=debug"), "{f}");
    assert!(!f.contains("wgpu"), "other crates stay at warn: {f}");
    assert!(directives(LogLevel::Error).starts_with("error,"));
    assert!(directives(LogLevel::Info).contains("monochrome=info"));
    assert_eq!(
        file_filter(LogLevel::Warn, Some("mono_ui=trace")).to_string(),
        "mono_ui=trace"
    );
}

#[test]
fn a_logged_secret_never_reaches_the_file() {
    let state = tempfile::tempdir().unwrap();
    let logs = dir(Some(state.path().as_os_str().to_owned()), None).unwrap();
    CLOCK.store(
        datetime!(2026-10-20 09:00 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    let daily = Arc::new(Daily::new(&logs, LocalZone::utc(), fake_now));
    let sub = subscriber(Some(daily), LogLevel::Info, None, &LiveMask::default());
    tracing::subscriber::with_default(sub, || {
        let typed = Masked::new("lin_api_0123456789abcdef");
        tracing::info!(value = ?typed, "token typed");
        tracing::warn!(token = "lin_api_fedcba9876543210", "a raw field");
        tracing::info!("header was Authorization: Bearer abcdefghijklmnop123");
        tracing::debug!("below the level");
        let raw = "password=hunter2-plain-text";
        tracing::info!(config = %raw, "a displayed field");
    });
    let got = text(&logs.join(FILE));
    assert!(
        got.contains("token typed") && got.contains("Masked(..)"),
        "{got}"
    );
    assert!(!got.contains("lin_api_0123456789abcdef"), "{got}");
    assert!(!got.contains("lin_api_fedcba9876543210"), "{got}");
    assert!(!got.contains("abcdefghijklmnop123"), "{got}");
    assert!(got.contains("********"), "{got}");
    assert!(!got.contains("below the level"), "{got}");
    assert!(
        got.contains("a displayed field") && !got.contains("hunter2"),
        "{got}"
    );
}

#[test]
fn a_new_day_rotates_and_five_files_are_kept() {
    let state = tempfile::tempdir().unwrap();
    let logs = state.path().join("monochrome");
    std::fs::create_dir_all(&logs).unwrap();
    for d in [
        "2026-10-10",
        "2026-10-11",
        "2026-10-12",
        "2026-10-13",
        "2026-10-14",
    ] {
        std::fs::write(logs.join(format!("{FILE}.{d}")), d).unwrap();
    }
    let old = File::create(logs.join(FILE)).unwrap();
    let yesterday = datetime!(2026-10-19 23:00 UTC);
    old.set_modified(yesterday.into()).unwrap();
    drop(old);
    std::fs::write(logs.join("other.txt"), "kept").unwrap();
    CLOCK.store(
        datetime!(2026-10-20 08:00 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    let daily = Daily::new(&logs, LocalZone::utc(), fake_now);
    daily.put(b"first line\n");
    assert_eq!(
        names(&logs),
        [
            "monochrome.log",
            "monochrome.log.2026-10-12",
            "monochrome.log.2026-10-13",
            "monochrome.log.2026-10-14",
            "monochrome.log.2026-10-19",
            "other.txt",
        ]
    );
    daily.put(b"second line\n");
    assert_eq!(text(&logs.join(FILE)), "first line\nsecond line\n");
    assert_eq!(daily.today(), date!(2026 - 10 - 20));
}

#[test]
fn a_running_log_moves_to_a_new_file_at_midnight() {
    let state = tempfile::tempdir().unwrap();
    let logs = state.path().join("monochrome");
    let kyiv = LocalZone::fixed(time::UtcOffset::from_hms(3, 0, 0).unwrap());
    let daily = Daily::new(&logs, kyiv, || {
        OffsetDateTime::from_unix_timestamp(MIDNIGHT.load(Ordering::SeqCst)).unwrap()
    });
    MIDNIGHT.store(
        datetime!(2026-10-20 20:59 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    daily.put(b"late\n");
    MIDNIGHT.store(
        datetime!(2026-10-20 21:01 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    daily.put(b"early\n");
    assert_eq!(text(&logs.join(FILE)), "early\n");
    assert_eq!(text(&logs.join(format!("{FILE}.2026-10-20"))), "late\n");
}

static MIDNIGHT: AtomicI64 = AtomicI64::new(0);

#[test]
fn the_log_day_follows_the_zone_through_a_dst_switch() {
    let state = tempfile::tempdir().unwrap();
    let logs = state.path().join("monochrome");
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    let daily = Daily::new(&logs, kyiv, || {
        OffsetDateTime::from_unix_timestamp(MIDNIGHT.load(Ordering::SeqCst)).unwrap()
    });
    let at = |t: OffsetDateTime| MIDNIGHT.store(t.unix_timestamp(), Ordering::SeqCst);
    at(datetime!(2026-10-25 12:00 UTC));
    daily.put(b"noon\n");
    // 21:30 UTC is 23:30 in winter time: still the 25th. A fixed +03:00 read in
    // summer would call it 00:30 on the 26th and rotate an hour and a half early.
    at(datetime!(2026-10-25 21:30 UTC));
    daily.put(b"late\n");
    assert_eq!(daily.today(), date!(2026 - 10 - 25));
    assert_eq!(names(&logs), ["monochrome.log"]);
    at(datetime!(2026-10-25 22:01 UTC));
    daily.put(b"next\n");
    assert_eq!(daily.today(), date!(2026 - 10 - 26));
    assert_eq!(text(&logs.join(FILE)), "next\n");
    assert_eq!(
        text(&logs.join(format!("{FILE}.2026-10-25"))),
        "noon\nlate\n"
    );
}

#[test]
fn the_directory_and_the_file_are_the_owners_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let state = tempfile::tempdir().unwrap();
    let logs = state.path().join("monochrome");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(logs.join(FILE), "old\n").unwrap();
    std::fs::set_permissions(logs.join(FILE), std::fs::Permissions::from_mode(0o644)).unwrap();
    CLOCK.store(
        datetime!(2026-10-20 09:00 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    Daily::new(&logs, LocalZone::utc(), fake_now).put(b"x\n");
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&logs), 0o700);
    assert_eq!(
        mode(&logs.join(FILE)),
        0o600,
        "an existing file is narrowed"
    );
    let fresh = state.path().join("new/monochrome");
    Daily::new(&fresh, LocalZone::utc(), fake_now).put(b"x\n");
    assert_eq!((mode(&fresh), mode(&fresh.join(FILE))), (0o700, 0o600));
}

#[test]
fn a_day_past_its_cap_keeps_one_notice_and_drops_the_rest() {
    let state = tempfile::tempdir().unwrap();
    let logs = state.path().join("monochrome");
    CLOCK.store(
        datetime!(2026-10-20 09:00 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    let daily = Daily::new(&logs, LocalZone::utc(), fake_now).with_cap(20);
    daily.put(b"0123456789\n");
    daily.put(b"0123456789\n");
    daily.put(b"more\n");
    let got = text(&logs.join(FILE));
    assert!(
        got.starts_with("0123456789\nlog cap of 20 bytes reached"),
        "{got}"
    );
    assert_eq!(got.matches("log cap").count(), 1);
    assert!(!got.contains("more"));
}

#[test]
fn a_rotation_onto_an_existing_dated_file_appends() {
    let state = tempfile::tempdir().unwrap();
    let logs = state.path().join("monochrome");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join(format!("{FILE}.2026-10-19")), "earlier\n").unwrap();
    let old = File::create(logs.join(FILE)).unwrap();
    old.set_modified(datetime!(2026-10-19 22:00 UTC).into())
        .unwrap();
    drop(old);
    std::fs::write(logs.join(FILE), "later\n").unwrap();
    let f = File::options().append(true).open(logs.join(FILE)).unwrap();
    f.set_modified(datetime!(2026-10-19 22:00 UTC).into())
        .unwrap();
    drop(f);
    CLOCK.store(
        datetime!(2026-10-20 08:00 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    Daily::new(&logs, LocalZone::utc(), fake_now).put(b"today\n");
    assert_eq!(
        text(&logs.join(format!("{FILE}.2026-10-19"))),
        "earlier\nlater\n"
    );
    assert_eq!(text(&logs.join(FILE)), "today\n");
}

#[test]
fn the_app_subscriber_installs_once_for_the_process() {
    init_app(None, LogLevel::Info, None, &LiveMask::default());
    tracing::info!("the installed subscriber takes events");
}

#[test]
fn the_file_shows_the_session_of_a_line_even_at_the_error_level_and_masks_a_vault_value() {
    let state = tempfile::tempdir().unwrap();
    let logs = dir(Some(state.path().as_os_str().to_owned()), None).unwrap();
    CLOCK.store(
        datetime!(2026-10-20 09:00 UTC).unix_timestamp(),
        Ordering::SeqCst,
    );
    let daily = Arc::new(Daily::new(&logs, LocalZone::utc(), fake_now));
    let mask = LiveMask::default();
    let value = zeroize::Zeroizing::new("acme-token-s3cr3t/x".to_owned());
    let rules = mono_core::redact::Rules::compile(
        &mono_core::redact::builtin_rules(),
        &[("deploy".to_owned(), value.clone())],
    )
    .unwrap();
    let rules = Arc::new(rules);
    mask.install(move || Some(rules.clone()));
    let sub = subscriber(Some(daily), LogLevel::Error, None, &mask);
    let id = "0b9e1c4a-7f3d-4e2b-9a61-5c8d2f7e3b10";
    tracing::subscriber::with_default(sub, || {
        mono_core::logging::session_span(id, Some("repo-7")).in_scope(|| {
            tracing::error!("the agent printed {}", value.as_str());
            tracing::warn!("below the level");
        });
    });
    let got = text(&logs.join(FILE));
    assert!(
        got.contains(&format!("ERROR session={id} repo=repo-7 ")),
        "{got}"
    );
    assert!(!got.contains(value.as_str()), "{got}");
    assert!(!got.contains("below the level"), "{got}");
}
