use std::path::{Path, PathBuf};

use mono_sync::cert::CertInfo;

use super::host_of;

pub(super) fn refused_info(why: &str) -> CertInfo {
    CertInfo {
        subject: String::new(),
        dns: Vec::new(),
        ips: Vec::new(),
        not_before: None,
        not_after: None,
        is_ca: false,
        constrained: false,
        permitted_dns: Vec::new(),
        permitted_ips: Vec::new(),
        fingerprint_sha256: String::new(),
        problems: vec![why.to_owned()],
    }
}

pub(super) fn import_ca(dir: &Path, src: &Path) -> Result<(PathBuf, CertInfo), Box<CertInfo>> {
    let now = time::OffsetDateTime::now_utc();
    let info = mono_sync::cert::inspect_file(src, now);
    if !info.usable() {
        return Err(Box::new(info));
    }
    mono_sync::cert::import(dir, src, now).map_err(|e| {
        Box::new(CertInfo {
            problems: vec![e.to_string()],
            ..info
        })
    })
}

pub(super) fn subject_of(info: &CertInfo) -> String {
    match info.subject.strip_prefix("CN=") {
        Some(cn) if !cn.contains(", ") => cn.to_owned(),
        _ => info.subject.clone(),
    }
}

pub(super) fn names_of(info: &CertInfo, server: &str) -> (Vec<(&'static str, String)>, bool) {
    if !info.is_ca {
        let mut out = Vec::new();
        if !info.dns.is_empty() {
            out.push(("Domains", info.dns.join(", ")));
        }
        if !info.ips.is_empty() {
            out.push(("IPs", info.ips.join(", ")));
        }
        return (out, false);
    }
    if info.constrained {
        let mut out = Vec::new();
        if !info.permitted_dns.is_empty() {
            out.push(("Domains", info.permitted_dns.join(", ")));
        }
        if !info.permitted_ips.is_empty() {
            out.push(("IPs", info.permitted_ips.join(", ")));
        }
        return (out, false);
    }
    let host = host_of(server.trim());
    if server.trim().is_empty() || host.is_empty() {
        return (Vec::new(), true);
    }
    let key = if host.parse::<std::net::IpAddr>().is_ok() {
        "IPs"
    } else {
        "Domains"
    };
    (vec![(key, host)], true)
}

pub(super) fn valid_line(info: &CertInfo) -> String {
    let day = |t: Option<time::OffsetDateTime>| {
        t.map_or_else(
            || "?".to_owned(),
            |t| format!("{:04}-{:02}-{:02}", t.year(), u8::from(t.month()), t.day()),
        )
    };
    format!("{} → {}", day(info.not_before), day(info.not_after))
}

pub(super) fn pick_ca() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Import the server's CA")
        .add_filter("PEM certificate", &["pem", "crt"])
        .pick_file()
}
