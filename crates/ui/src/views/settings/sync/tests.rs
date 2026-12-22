use super::cert::*;
use super::view::*;
use super::*;
use crate::theme::{self, Look};
use mono_sync::control::KeyView;
use mono_sync::queue::Live;

fn status(running: bool) -> Status {
    Status {
        running,
        pid: Some(41822),
        heartbeat_at: None,
        queued: 0,
        last_push_at: Some("2026-11-14T14:02:11Z".into()),
        last_error: None,
        log: Some("ready".into()),
        leases: vec![Live {
            tenant: "personal:dev".into(),
            session: "7c1e4a2b-0000".into(),
            owner_pid: 1,
            fencing: Some(2),
            expires_at: Some("2026-11-14T14:05:00Z".into()),
            ended: false,
            problem: None,
        }],
    }
}

fn title(s: &str) -> String {
    if s.starts_with("7c1e") {
        "Fix limits window".into()
    } else {
        s.into()
    }
}

#[test]
fn the_service_line_names_pid_queue_and_last_push() {
    assert_eq!(
        service_line(&status(true)),
        "pid 41822 · queue 0 · last push 14:02"
    );
    assert_eq!(service_line(&status(false)), "queue 0 · last push 14:02");
    let (t, tone) = lease_line(Look::DEFAULT, &status(true).leases[0], &title);
    assert_eq!(t, "Fix limits window · live here · until 14:05");
    assert_eq!(tone, theme::TEXT);
}

#[test]
fn trouble_shows_only_when_something_is_wrong() {
    assert_eq!(
        trouble(&status(true), &title),
        None,
        "AY1: healthy says nothing"
    );
    assert_eq!(
        trouble(&status(false), &title).as_deref(),
        Some("sync service not running")
    );
    let mut lost = status(true);
    lost.leases[0].problem = Some("the session is live on device desktop-19c2 until 15:00".into());
    assert_eq!(
        trouble(&lost, &title).as_deref(),
        Some("lease lost: Fix limits window")
    );
    let (t, tone) = lease_line(Look::DEFAULT, &lost.leases[0], &title);
    assert!(t.starts_with("Fix limits window · lost: the session is live"));
    assert_eq!(tone, theme::WARNING);
    let mut stuck = status(true);
    stuck.queued = 14;
    stuck.last_error = Some("connection refused".into());
    assert_eq!(
        trouble(&stuck, &title).as_deref(),
        Some("sync queue 14 · stuck")
    );
}

#[test]
fn the_log_state_reads_ready_locked_with_reasons_or_not_set_up() {
    assert_eq!(log_of(None), Log::NotSetUp);
    assert_eq!(log_of(Some(&status(true))), Log::Ready);
    let mut s = status(true);
    s.log = Some("locked: id_ecdsa: a randomised signature never repeats; sk-ssh-ed25519: a hardware key signs with a counter".into());
    assert_eq!(
        log_of(Some(&s)),
        Log::Locked(vec![
            "id_ecdsa: a randomised signature never repeats".into(),
            "sk-ssh-ed25519: a hardware key signs with a counter".into()
        ])
    );
}

fn view_of(snap: Snap) -> SyncView {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = SyncView::new(Pool::new(rt.handle().clone()));
    std::mem::forget(rt);
    v.profile = Some("Work".into());
    v.snap = Some(Ok(Arc::new(snap)));
    v
}

#[test]
fn an_unenrolled_profile_asks_for_server_ca_and_code_and_enrolls() {
    let mut v = view_of(Snap::default());
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for want in [
        PROFILE,
        "Work",
        PROFILE_NOTE,
        SERVER,
        THIS_DEVICE,
        NOT_ENROLLED,
        ENROLL,
        CA_NOTE,
        NOT_SET_UP,
    ] {
        assert!(ui.find(want).is_ok(), "{want}");
    }
    assert!(ui.find(SERVICE).is_err() && ui.find(TENANTS).is_err());
    let _ = ui.click(ENROLL);
    assert!(ui.into_messages().next().is_none(), "no code yet");
    v.server = "https://sync.local:8443".into();
    v.ca = "/tmp/ca.pem".into();
    v.ca_info = Some(ca_info(&["sync.local".into()], 0));
    v.code = "MONO-7Q4K".into();
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click(ENROLL).unwrap();
    assert!(matches!(ui.into_messages().next(), Some(Msg::Join)));
    assert_eq!(host_of("https://sync.local:8443/x"), "sync.local");
}

#[test]
fn an_enrolled_profile_shows_service_server_device_log_and_tenants() {
    let snap = Snap {
        dir: "/tmp/x".into(),
        enrolled: true,
        addr: Some("https://sync.local:8443".into()),
        device: Some("laptop-7f3a".into()),
        user: Some("dev".into()),
        tenants: vec!["personal:dev".into(), "team:monochrome".into()],
        status: Some(status(false)),
        keys: None,
        ca: None,
    };
    let mut v = view_of(snap);
    let members = |tenant: &str, admin: bool| Members {
        tenant: tenant.into(),
        kind: "team".into(),
        members: vec![mono_sync::proto::Member {
            user: "dev".into(),
            admin,
            devices: vec![
                mono_sync::proto::MemberDevice {
                    id: "laptop-7f3a".into(),
                    actor: "a".into(),
                    revoked: false,
                    banned: false,
                },
                mono_sync::proto::MemberDevice {
                    id: "desktop-19c2".into(),
                    actor: "b".into(),
                    revoked: false,
                    banned: false,
                },
            ],
        }],
    };
    let _ = v.update(Msg::Members(
        "personal:dev".into(),
        Ok(members("personal:dev", true)),
    ));
    let _ = v.update(Msg::Members(
        "team:monochrome".into(),
        Ok(members("team:monochrome", true)),
    ));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for want in [
        NOT_RUNNING,
        WAIT_NOTE,
        START,
        "https://sync.local:8443",
        ENROLLED,
        "laptop-7f3a · dev",
        JOIN,
        UNLOCKED,
        TENANTS,
        "team:monochrome",
        INVITE,
        THIS,
    ] {
        assert!(ui.find(want).is_ok(), "{want}");
    }
    ui.click(START).unwrap();
    assert!(matches!(ui.into_messages().next(), Some(Msg::Start)));
    let _ = v.update(Msg::Revoke("team:monochrome".into(), "desktop-19c2".into()));
    assert!(v.confirm.is_some(), "Revoke asks again first");
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find(REVOKE_AGAIN).is_ok());
    }
    let _ = v.update(Msg::InviteOpen("team:monochrome".into()));
    let _ = v.update(Msg::InviteUser("alex".into()));
    let _ = v.update(Msg::Invited(Ok((
        "MONO-7Q4K-2XRD".into(),
        "2026-11-15T14:02:00Z".into(),
    ))));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("MONO-7Q4K-2XRD").is_ok() && ui.find(COPY).is_ok());
    assert_eq!(v.lost(), Vec::<(String, String)>::new());
}

fn linked(queued: usize) -> SyncView {
    view_of(Snap {
        enrolled: true,
        addr: Some("https://sync.example:8443".into()),
        device: Some("laptop-7f3a".into()),
        user: Some("dev/work".into()),
        status: Some(Status {
            queued,
            ..status(true)
        }),
        ..Snap::default()
    })
}

fn pressed(v: &SyncView, label: &str) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    let _ = ui.click(label).unwrap();
    ui.into_messages().collect()
}

#[test]
fn unlinking_asks_first_names_the_server_and_what_is_lost_and_can_be_cancelled() {
    let mut v = linked(3);
    assert!(matches!(
        pressed(&v, UNLINK_ASK)[..],
        [Msg::UnlinkAsk(true)]
    ));
    let _ = v.update(Msg::UnlinkAsk(true));
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for want in [
            "Unlink this device from sync.example?",
            "Sync stops for the Work profile and the server revokes this device.",
            UNLINK_KEEPS,
            UNLINK_AGAIN,
            waiting_line(3).as_str(),
        ] {
            assert!(ui.find(want).is_ok(), "{want}");
        }
        assert!(ui.find(UNLINK_ASK).is_err(), "asked once");
    }
    assert!(matches!(pressed(&v, UNLINK)[..], [Msg::Unlink]));
    let _ = v.update(pressed(&v, CANCEL).remove(0));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(UNLINK_KEEPS).is_err() && ui.find(UNLINK_ASK).is_ok());
}

#[test]
fn an_empty_queue_has_no_warning_and_an_unlinked_profile_no_button() {
    let mut v = linked(0);
    let _ = v.update(Msg::UnlinkAsk(true));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(UNLINK_KEEPS).is_ok() && ui.find(waiting_line(0).as_str()).is_err());
    drop(ui);
    let v = view_of(Snap::default());
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(UNLINK_ASK).is_err());
}

#[test]
fn the_outcome_says_what_stayed_on_the_server_and_what_was_not_sent() {
    let left = |unsent, kept: Option<&str>| {
        let mut v = linked(0);
        v.busy = true;
        let _ = v.update(Msg::Unlinked(Ok(Left {
            device: "laptop-7f3a".into(),
            unsent,
            kept_on_server: kept.map(str::to_owned),
        })));
        assert!(!v.busy);
        v.notice.unwrap()
    };
    assert_eq!(left(0, None), (UNLINKED.to_owned(), false));
    assert_eq!(
        left(1, None).0,
        format!("{UNLINKED}; 1 record was not sent")
    );
    let (text, error) = left(0, Some("connection refused"));
    assert!(
        error && text.contains("laptop-7f3a stays in its list"),
        "{text}"
    );
    let mut v = linked(0);
    let _ = v.update(Msg::Unlinked(Err("the sync service did not stop".into())));
    assert_eq!(
        v.notice,
        Some(("the sync service did not stop".to_owned(), true))
    );
}

fn key(name: &str, agent: bool, phrase: bool, refused: Option<&str>) -> KeyView {
    KeyView {
        name: name.into(),
        fingerprint: format!("SHA256:3f9aQx{name}Lm0c21e"),
        algorithm: if refused.is_some() {
            "ecdsa-sha2-nistp256".into()
        } else {
            "ssh-ed25519".into()
        },
        agent,
        passphrase: phrase,
        unlocked: false,
        refused: refused.map(str::to_owned),
    }
}

fn enrolled(log: &str, keys: Result<Keys, ControlError>) -> Snap {
    let mut st = status(true);
    st.log = Some(log.into());
    Snap {
        dir: "/tmp/x".into(),
        enrolled: true,
        addr: Some("https://sync.local:8443".into()),
        device: Some("laptop-7f3a".into()),
        user: Some("dev".into()),
        tenants: vec!["personal:dev".into()],
        status: Some(st),
        keys: Some(keys),
        ca: None,
    }
}

#[test]
fn a_key_reads_as_its_source_type_and_short_fingerprint() {
    let agent = key("dev@laptop", true, false, None);
    assert_eq!(key_line(&agent), "ssh-agent · ED25519 SHA256:3f9a…c21e");
    let file = key("~/.ssh/id_ed25519", false, true, None);
    assert_eq!(
        key_line(&file),
        "~/.ssh/id_ed25519 · ED25519 SHA256:3f9a…c21e"
    );
    let bad = key(
        "~/.ssh/id_ecdsa",
        false,
        false,
        Some("an ECDSA signature is randomised"),
    );
    let mut k = Keys {
        keys: vec![bad, file.clone()],
        log: Some("locked: no key".into()),
    };
    assert_eq!(asks_phrase(&k), Some(&file));
    assert_eq!(in_use(&k), None, "a locked file key is not in use");
    assert_eq!(
        refused_lines(&k),
        ["~/.ssh/id_ecdsa · an ECDSA signature is randomised"]
    );
    k.keys[1].unlocked = true;
    assert_eq!(asks_phrase(&k), None);
    assert_eq!(
        in_use(&k).map(|x| x.name.as_str()),
        Some("~/.ssh/id_ed25519")
    );
    k.keys.push(agent);
    assert!(in_use(&k).unwrap().unlocked, "the unlocked key first");
}

#[test]
fn a_locked_log_asks_the_passphrase_of_its_key_file_and_never_shows_or_keeps_it() {
    let file = key("~/.ssh/id_ed25519", false, true, None);
    let bad = key(
        "~/.ssh/id_ecdsa",
        false,
        false,
        Some("an ECDSA signature is randomised"),
    );
    let keys = Keys {
        keys: vec![file.clone(), bad],
        log: Some("locked: ~/.ssh/id_ed25519 needs its passphrase".into()),
    };
    let mut v = view_of(enrolled(
        "locked: ~/.ssh/id_ed25519 needs its passphrase",
        Ok(keys),
    ));
    let l = Look::DEFAULT;
    {
        let mut ui = crate::testing::simulator(v.view(l));
        for want in [LOCKED, PHRASE_NOTE, UNLOCK, NOT_USABLE] {
            assert!(ui.find(want).is_ok(), "{want}");
        }
        assert!(
            ui.find("~/.ssh/id_ecdsa · an ECDSA signature is randomised")
                .is_ok()
        );
        let _ = ui.click(UNLOCK);
        assert!(ui.into_messages().next().is_none(), "no phrase yet");
    }
    let phrase = "correct horse battery";
    let _ = v.update(Msg::Phrase(Masked::new(phrase)));
    assert!(!format!("{:?}", Msg::Phrase(Masked::new(phrase))).contains(phrase));
    assert!(
        !format!("{v:?}").contains(phrase),
        "the view's Debug hides it"
    );
    let mut ui = crate::testing::simulator(v.view(l));
    assert!(ui.find(phrase).is_err(), "a secure field draws no text");
    ui.click(UNLOCK).unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(sent.as_slice(), [Msg::Unlock(fp)] if *fp == file.fingerprint),
        "{sent:?}"
    );
    let _ = v.update(Msg::Unlocked(Err(
        "the passphrase does not open ~/.ssh/id_ed25519".into(),
    )));
    assert_eq!(
        v.notice,
        Some((
            "the passphrase does not open ~/.ssh/id_ed25519".into(),
            true
        ))
    );
}

#[test]
fn an_unlock_with_no_sync_client_running_comes_back_as_its_reason_and_the_field_empties() {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut v = SyncView::new(Pool::new(rt.handle().clone()));
    v.db = Some(dir.path().join("monochrome.db"));
    v.snap = Some(Ok(Arc::new(enrolled("locked: x", Ok(Keys::default())))));
    let _ = v.update(Msg::Phrase(Masked::new("pw")));
    let task = v.update(Msg::Unlock("SHA256:none".into()));
    assert!(
        v.phrase.is_empty() && v.busy,
        "taken from the model at once"
    );
    assert!(
        v.update(Msg::Unlock("SHA256:none".into())).units() == 0,
        "busy"
    );
    let out = crate::testing::drain(task);
    let [Msg::Unlocked(Err(e))] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!(*e, ControlError::NotRunning.to_string());
}

#[test]
fn an_open_log_names_the_key_in_use_and_no_key_says_so() {
    let agent = key("dev@laptop", true, false, None);
    let open = Keys {
        keys: vec![agent],
        log: Some("ready".into()),
    };
    let v = view_of(enrolled("ready", Ok(open)));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("ssh-agent · ED25519 SHA256:3f9a…c21e").is_ok());
    assert!(ui.find(UNLOCK).is_err() && ui.find(NOT_USABLE).is_err());
    let none = view_of(enrolled("locked: no key", Ok(Keys::default())));
    let mut ui = crate::testing::simulator(none.view(Look::DEFAULT));
    assert!(ui.find(NO_KEY).is_ok());
    let down = view_of(enrolled("locked: x", Err(ControlError::NotRunning)));
    let mut ui = crate::testing::simulator(down.view(Look::DEFAULT));
    assert!(ui.find(&*ControlError::NotRunning.to_string()).is_ok());
}

fn ca_pem(hosts: &[String], years_ago: i64) -> String {
    let now = time::OffsetDateTime::now_utc() - time::Duration::days(365 * years_ago);
    crate::testing::ca::Ca::generate_for("mono-sync CA", hosts, now)
        .pem()
        .to_owned()
}

fn ca_info(hosts: &[String], years_ago: i64) -> CertInfo {
    mono_sync::cert::inspect(&ca_pem(hosts, years_ago), time::OffsetDateTime::now_utc())
}

fn importing(v: &mut SyncView, file: &Path) {
    let t = v.update(Msg::Picked(Some(file.to_owned())));
    for m in crate::testing::drain(t) {
        let _ = v.update(m);
    }
}

fn importer() -> (tempfile::TempDir, SyncView, tokio::runtime::Runtime) {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut v = SyncView::new(Pool::new(rt.handle().clone()));
    v.db = Some(dir.path().join("monochrome.db"));
    v.snap = Some(Ok(Arc::new(Snap::default())));
    (dir, v, rt)
}

#[test]
fn the_server_ca_is_imported_from_a_file_not_typed_and_enroll_waits_for_it() {
    let (dir, mut v, _rt) = importer();
    let l = Look::DEFAULT;
    {
        let mut ui = crate::testing::simulator(v.view(l));
        assert!(ui.find(CA_NOTE).is_ok() && ui.find(IMPORT_AGAIN).is_err());
        ui.click(IMPORT).unwrap();
        assert!(matches!(ui.into_messages().next(), Some(Msg::Import)));
    }
    v.server = "https://sync.local:8443".into();
    v.code = "MONO-7Q4K".into();
    assert!(v.update(Msg::Picked(None)).units() == 0, "a closed dialog");
    let src = dir.path().join("Downloads-ca.pem");
    crate::testing::put(&src, ca_pem(&["sync.local".into(), "10.0.0.5".into()], 0));
    importing(&mut v, &src);
    let copied = v.dir().unwrap().join(mono_sync::cert::CA_FILE);
    assert_eq!(
        v.ca,
        copied.display().to_string(),
        "the copy, not the user's path"
    );
    assert!(copied.is_file());
    let mut ui = crate::testing::simulator(v.view(l));
    for want in [CA_OK, "sync.local", IMPORT_AGAIN] {
        assert!(ui.find(want).is_ok(), "{want}");
    }
    assert!(
        ui.find(UNCONSTRAINED).is_err(),
        "a constrained CA names its hosts"
    );
    let info = v.ca_info.clone().unwrap();
    assert!(
        info.permitted_ips.iter().any(|i| i.starts_with("10.0.0.5")),
        "{info:?}"
    );
    assert!(ui.find(valid_line(&info).as_str()).is_ok());
    ui.click(ENROLL).unwrap();
    assert!(matches!(ui.into_messages().next(), Some(Msg::Join)));
}

#[test]
fn a_server_certificate_or_an_expired_ca_is_shown_in_red_and_enroll_stays_off() {
    let (dir, mut v, _rt) = importer();
    v.server = "https://sync.local:8443".into();
    v.code = "MONO-7Q4K".into();
    let good = dir.path().join("good.pem");
    crate::testing::put(&good, ca_pem(&["sync.local".into()], 0));
    importing(&mut v, &good);
    let kept = v.ca.clone();
    let ca = crate::testing::ca::Ca::generate("mono-sync CA", time::OffsetDateTime::now_utc());
    let leaf = ca.server_pem(&["sync.local".into()], time::OffsetDateTime::now_utc());
    let server = dir.path().join("server.pem");
    crate::testing::put(&server, &leaf);
    importing(&mut v, &server);
    assert_eq!(v.ca, kept, "the earlier CA stays");
    assert!(!v.ca_ready());
    let l = Look::DEFAULT;
    {
        let mut ui = crate::testing::simulator(v.view(l));
        assert!(ui.find(CA_BAD).is_ok() && ui.find(mono_sync::cert::NOT_CA).is_ok());
        let _ = ui.click(ENROLL);
        assert!(ui.into_messages().next().is_none(), "Enroll is off");
    }
    let old = dir.path().join("old.pem");
    crate::testing::put(&old, ca_pem(&["sync.local".into()], 30));
    importing(&mut v, &old);
    let mut ui = crate::testing::simulator(v.view(l));
    assert!(ui.find(mono_sync::cert::EXPIRED).is_ok());
}

#[test]
fn a_ca_without_name_constraints_shows_the_typed_host_and_says_it_is_checked_later() {
    let info = ca_info(&[], 0);
    assert!(!info.constrained);
    let (names, open) = names_of(&info, "https://10.0.0.5:8443");
    assert_eq!(names, [("IPs", "10.0.0.5".to_owned())]);
    assert!(open);
    let (names, _) = names_of(&info, "https://sync.local:8443");
    assert_eq!(names, [("Domains", "sync.local".to_owned())]);
    assert_eq!(names_of(&info, "").0, Vec::new());
    assert_eq!(subject_of(&info), "mono-sync CA");
    let ca = crate::testing::ca::Ca::generate("mono-sync CA", time::OffsetDateTime::now_utc());
    let leaf = ca.server_pem(&["sync.local".into()], time::OffsetDateTime::now_utc());
    let not_ca = mono_sync::cert::inspect(&leaf, time::OffsetDateTime::now_utc());
    assert_eq!(
        names_of(&not_ca, "https://other.host:8443"),
        (vec![("Domains", "sync.local".to_owned())], false),
        "a non-CA shows its own names, no note"
    );
    let mut v = view_of(Snap::default());
    v.server = "https://sync.local:8443".into();
    v.ca = "/x/server-ca.pem".into();
    v.ca_info = Some(info);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(UNCONSTRAINED).is_ok() && ui.find("sync.local").is_ok());
}

#[test]
fn a_ca_imported_before_is_read_back_on_load() {
    let dir = tempfile::tempdir().unwrap();
    let held = dir.path().join(mono_sync::cert::CA_FILE);
    crate::testing::put(&held, ca_pem(&["sync.local".into()], 0));
    let snap = load(dir.path()).unwrap();
    let (path, info) = snap.ca.clone().unwrap();
    assert_eq!(path, held);
    assert!(info.usable());
    let mut v = view_of(Snap::default());
    let _ = v.update(Msg::Loaded(Ok(snap)));
    assert_eq!(v.ca, held.display().to_string());
    assert!(v.ca_ready());
}

#[test]
fn the_server_url_is_typed_in_the_mono_field() {
    let v = view_of(Snap::default());
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    let field = ui.find(iced::widget::Id::new(SERVER_ID)).unwrap().bounds();
    assert!(
        (field.height - Look::DEFAULT.ctrl()).abs() < 1.5,
        "{field:?}"
    );
    ui.click("https://sync.example:8443").unwrap();
    let _ = ui.typewrite("h");
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(sent.as_slice(), [Msg::Server(t)] if t == "h"),
        "{sent:?}"
    );
}

#[test]
fn a_join_code_for_another_profile_names_this_window_by_its_reason_not_its_text() {
    let refused = |why: &str, reason| {
        anyhow::Error::from(ClientError::Refused {
            status: 403,
            why: why.into(),
            reason,
        })
    };
    let other = refused("worded differently", Some(Reason::OtherProfile));
    assert_eq!(
        join_failure(other, "work"),
        "the server refused (403): worded differently; this window is work"
    );
    let text_only = refused(Reason::OtherProfile.text(), None);
    assert_eq!(
        join_failure(text_only, "work"),
        "the server refused (403): the join code is for another profile",
        "the typed reason decides; the old text alone is recognised at the client edge"
    );
    let spent = refused("the join code was used already", None);
    assert!(!join_failure(spent, "work").contains("this window"));
}
