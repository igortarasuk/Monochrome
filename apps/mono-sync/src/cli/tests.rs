use super::*;

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn commands_parse_their_flags_and_name_what_is_missing() {
    let serve = parse(&args(&[
        "serve",
        "--data",
        "/d",
        "--listen",
        "127.0.0.1:8443",
        "--host",
        "sync.example.com",
        "--host",
        "127.0.0.1",
    ]))
    .unwrap();
    let Command::Serve(c) = serve else {
        panic!("not serve");
    };
    assert_eq!(c.hosts, ["sync.example.com", "127.0.0.1"]);
    assert_eq!(c.listen.port(), 8443);
    let invite = parse(&args(&["invite", "--data", "/d", "--user", "bob/work"])).unwrap();
    assert_eq!(
        invite,
        Command::Invite {
            data: "/d".into(),
            user: "bob/work".into(),
            tenant: None,
            hours: INVITE_HOURS,
        }
    );
    assert!(parse(&args(&["serve", "--data", "/d", "--listen", "x"])).is_err());
    assert!(
        parse(&args(&["invite", "--data", "/d"]))
            .unwrap_err()
            .contains("--user")
    );
    assert!(parse(&args(&["fly"])).is_err());
    assert!(parse(&[]).is_err());
}

#[test]
fn admin_commands_invite_list_and_revoke() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_owned();
    let now = OffsetDateTime::now_utc();
    let code = admin(
        &Command::Invite {
            data: data.clone(),
            user: "alice/work".into(),
            tenant: None,
            hours: 1,
        },
        now,
    )
    .unwrap();
    assert_eq!(code.len(), 64);
    let state = State::open(&data, now).unwrap();
    let dev = state
        .directory()
        .enroll(&code, ("actor-a", "work"), now)
        .unwrap();
    let listed = admin(&Command::Devices { data: data.clone() }, now).unwrap();
    assert_eq!(listed, format!("{} alice/work actor-a live", dev.id));
    let revoke = Command::Revoke {
        data: data.clone(),
        device: dev.id,
    };
    assert!(admin(&revoke, now).unwrap().ends_with("revoked"));
    assert!(admin(&revoke, now).is_err());
    assert!(
        admin(&Command::Ca { data }, now)
            .unwrap()
            .contains("BEGIN CERTIFICATE")
    );
}

#[test]
fn tenant_commands_parse_and_a_revoke_names_one_target() {
    assert_eq!(
        parse(&args(&[
            "tenant-invite",
            "--dir",
            "/s",
            "--tenant",
            "team:acme",
            "--user",
            "bob/work",
        ]))
        .unwrap(),
        Command::TenantInvite {
            dir: "/s".into(),
            tenant: "team:acme".into(),
            user: "bob/work".into(),
            hours: 0,
        }
    );
    assert_eq!(
        parse(&args(&["members", "--dir", "/s", "--tenant", "team:acme"])).unwrap(),
        Command::Members {
            dir: "/s".into(),
            tenant: "team:acme".into(),
        }
    );
    assert_eq!(
        parse(&args(&["tenant-join", "--dir", "/s", "--code", "c"])).unwrap(),
        Command::TenantJoin {
            dir: "/s".into(),
            code: "c".into(),
        }
    );
    let by_device = parse(&args(&[
        "tenant-revoke",
        "--dir",
        "/s",
        "--tenant",
        "t",
        "--device",
        "d",
    ]))
    .unwrap();
    assert!(
        matches!(&by_device, Command::TenantRevoke { target: Target::Device(d), .. } if d == "d")
    );
    let by_user = parse(&args(&[
        "tenant-revoke",
        "--dir",
        "/s",
        "--tenant",
        "t",
        "--user",
        "u",
    ]))
    .unwrap();
    assert!(matches!(&by_user, Command::TenantRevoke { target: Target::User(u), .. } if u == "u"));
    for bad in [
        &["tenant-revoke", "--dir", "/s", "--tenant", "t"][..],
        &[
            "tenant-revoke",
            "--dir",
            "/s",
            "--tenant",
            "t",
            "--user",
            "u",
            "--device",
            "d",
        ],
        &[
            "tenant-invite",
            "--dir",
            "/s",
            "--tenant",
            "t",
            "--user",
            "u",
            "--hours",
            "x",
        ],
    ] {
        assert!(parse(&args(bad)).is_err(), "{bad:?}");
    }
    let now = OffsetDateTime::now_utc();
    assert!(
        admin(&by_user, now).is_err(),
        "a tenant command is not an admin one"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
async fn a_tenant_command_without_a_joined_profile_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = Command::Members {
        dir: dir.path().to_owned(),
        tenant: "team:acme".into(),
    };
    let e = tenant(&cmd).await.unwrap_err().to_string();
    assert!(e.contains("not joined"), "{e}");
    assert!(
        tenant(&Command::Ca {
            data: dir.path().to_owned()
        })
        .await
        .is_err()
    );
}

#[test]
fn the_allow_command_adds_removes_and_lists_networks_and_refuses_a_bad_one() {
    let data = tempfile::tempdir().unwrap();
    let d = data.path().display().to_string();
    let run = |argv: &[&str]| {
        let owned: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
        admin(&parse(&owned).unwrap(), OffsetDateTime::now_utc())
    };
    assert_eq!(
        run(&["allow", "--data", &d]).unwrap(),
        "no IP allow list: every address may connect"
    );
    let listed = run(&["allow", "--data", &d, "--add", "10.0.0.7/8", "--add", "::1"]).unwrap();
    assert_eq!(listed, "10.0.0.0/8\n::1/128");
    assert_eq!(
        run(&["allow", "--data", &d, "--remove", "10.0.0.0/8"]).unwrap(),
        "::1/128"
    );
    let bad = run(&["allow", "--data", &d, "--add", "10.0.0.0/40"]).unwrap_err();
    assert!(bad.to_string().contains("prefix is 0 to 32"), "{bad}");
}
