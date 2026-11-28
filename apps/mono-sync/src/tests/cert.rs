use std::os::unix::fs::PermissionsExt as _;

use base64::Engine as _;
use mono_sync::cert::*;
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;

use crate::ca::Ca;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn der_of(pem: &str) -> Vec<u8> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .unwrap()
}

fn ca_with_names(names: &[&str], from: OffsetDateTime, days: i64) -> String {
    let mut p =
        CertificateParams::new(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>()).unwrap();
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.distinguished_name
        .push(DnType::CommonName, "Acme sync CA");
    p.not_before = from;
    p.not_after = from + time::Duration::days(days);
    p.self_signed(&KeyPair::generate().unwrap()).unwrap().pem()
}

#[test]
fn the_servers_own_ca_reads_as_a_usable_ca_with_its_dates_and_fingerprint() {
    let t = now();
    let ca = Ca::generate("mono-sync", t).unwrap();
    let info = inspect(ca.pem(), t);
    assert!(info.usable(), "{:?}", info.problems);
    assert!(info.is_ca);
    assert!(info.subject.contains("CN=mono-sync"), "{}", info.subject);
    assert!(
        info.dns.is_empty() && info.ips.is_empty(),
        "the server's CA names no host"
    );
    let (from, until) = (info.not_before.unwrap(), info.not_after.unwrap());
    assert!(from <= t && until > t + time::Duration::days(365 * 19));
    let digest = Sha256::digest(der_of(ca.pem()));
    let want: Vec<String> = digest.iter().map(|b| format!("{b:02X}")).collect();
    assert_eq!(
        info.fingerprint_sha256,
        format!("SHA256:{}", want.join(":"))
    );
}

#[test]
fn names_and_addresses_in_a_ca_are_shown() {
    let t = now();
    let pem = ca_with_names(
        &["sync.home.lan", "192.168.1.10", "fd00::10"],
        t - time::Duration::days(1),
        30,
    );
    let info = inspect(&pem, t);
    assert!(info.usable(), "{:?}", info.problems);
    assert_eq!(info.dns, ["sync.home.lan"]);
    assert_eq!(info.ips, ["192.168.1.10", "fd00::10"]);
}

#[test]
fn each_problem_is_named() {
    let t = now();
    let ca = Ca::generate("mono-sync", t).unwrap();
    let leaf = ca
        .server(&["sync.home.lan".into(), "10.0.0.5".into()], t)
        .unwrap();
    let server = inspect(&leaf.cert_pem, t);
    assert_eq!(server.problems, [NOT_CA]);
    assert_eq!(server.dns, ["sync.home.lan"]);
    assert_eq!(server.ips, ["10.0.0.5"]);
    assert_eq!(inspect(&leaf.key_pem, t).problems, [A_KEY]);
    let both = format!("{}{}", ca.pem(), leaf.cert_pem);
    assert_eq!(inspect(&both, t).problems, [SEVERAL]);
    assert_eq!(inspect("hello", t).problems, [NOT_PEM]);
    assert_eq!(inspect("", t).problems, [NOT_PEM]);
    let old = ca_with_names(&[], t - time::Duration::days(400), 30);
    assert_eq!(inspect(&old, t).problems, [EXPIRED]);
    let early = ca_with_names(&[], t + time::Duration::days(3), 30);
    assert_eq!(inspect(&early, t).problems, [NOT_YET]);
    let broken = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    assert_eq!(inspect(broken, t).problems, [UNREADABLE]);
}

#[test]
fn import_copies_a_usable_ca_into_the_sync_folder_and_refuses_the_rest() {
    let t = now();
    let home = tempfile::tempdir().unwrap();
    let downloads = home.path().join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let ca = Ca::generate("mono-sync", t).unwrap();
    let src = downloads.join("ca.pem");
    std::fs::write(&src, ca.pem()).unwrap();
    let sync = home.path().join("sync").join("work");
    let (dest, info) = import(&sync, &src, t).unwrap();
    assert_eq!(dest, sync.join(CA_FILE));
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), ca.pem());
    assert_eq!(
        std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(info.is_ca);
    std::fs::remove_file(&src).unwrap();
    assert!(dest.exists(), "a copy, not a path to the user's file");
    let key = downloads.join("key.pem");
    let leaf = ca.server(&["sync.home.lan".into()], t).unwrap();
    std::fs::write(&key, &leaf.key_pem).unwrap();
    let refused = import(&sync, &key, t).unwrap_err();
    assert!(refused.to_string().contains("private key"), "{refused}");
    assert_eq!(
        std::fs::read_to_string(&dest).unwrap(),
        ca.pem(),
        "the old CA stays"
    );
    let gone = inspect_file(&downloads.join("missing.pem"), t);
    assert_eq!(gone.problems, [UNREADABLE]);
}

#[test]
fn a_ca_says_which_names_it_may_sign_for_and_an_old_one_says_it_has_no_limits() {
    let t = now();
    let hosts = [
        "sync.home.lan".to_owned(),
        "10.0.0.5".to_owned(),
        "fd00::5".to_owned(),
    ];
    let limited = inspect(Ca::generate_for("mono-sync", &hosts, t).unwrap().pem(), t);
    assert!(limited.usable() && limited.constrained);
    assert_eq!(limited.permitted_dns, ["sync.home.lan"]);
    assert_eq!(limited.permitted_ips, ["10.0.0.5/32", "fd00::5/128"]);
    let old = inspect(Ca::generate("mono-sync", t).unwrap().pem(), t);
    assert!(old.usable() && !old.constrained, "an old CA still imports");
    assert!(old.permitted_dns.is_empty() && old.permitted_ips.is_empty());
}
