use std::net::IpAddr;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use x509_parser::extensions::GeneralName;
use x509_parser::pem::Pem;

pub const CA_FILE: &str = "server-ca.pem";

pub const NOT_PEM: &str = "the file is not a PEM certificate";
pub const A_KEY: &str = "the file holds a private key, not a certificate";
pub const SEVERAL: &str = "the file holds more than one certificate";
pub const NOT_CA: &str = "the certificate is not a certificate authority";
pub const EXPIRED: &str = "the certificate has expired";
pub const NOT_YET: &str = "the certificate is not valid yet";
pub const UNREADABLE: &str = "the certificate could not be read";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertInfo {
    pub subject: String,
    pub dns: Vec<String>,
    pub ips: Vec<String>,
    pub not_before: Option<OffsetDateTime>,
    pub not_after: Option<OffsetDateTime>,
    pub is_ca: bool,
    pub constrained: bool,
    pub permitted_dns: Vec<String>,
    pub permitted_ips: Vec<String>,
    pub fingerprint_sha256: String,
    pub problems: Vec<String>,
}

impl CertInfo {
    fn refused(why: &str) -> Self {
        Self {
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

    pub fn usable(&self) -> bool {
        self.problems.is_empty()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub fn fingerprint(der: &[u8]) -> String {
    let d = Sha256::digest(der);
    let hex: Vec<String> = d.iter().map(|b| format!("{b:02X}")).collect();
    format!("SHA256:{}", hex.join(":"))
}

fn ip_text(b: &[u8]) -> Option<String> {
    let ip: IpAddr = match b.len() {
        4 => <[u8; 4]>::try_from(b).ok().map(IpAddr::from)?,
        16 => <[u8; 16]>::try_from(b).ok().map(IpAddr::from)?,
        _ => return None,
    };
    Some(ip.to_string())
}

fn net_text(b: &[u8]) -> Option<String> {
    let half = b.len() / 2;
    let addr = ip_text(b.get(..half)?)?;
    let bits: u32 = b.get(half..)?.iter().map(|m| m.count_ones()).sum();
    Some(format!("{addr}/{bits}"))
}

fn blocks(text: &str) -> Result<Vec<Pem>, &'static str> {
    let mut out = Vec::new();
    for p in Pem::iter_from_buffer(text.as_bytes()) {
        out.push(p.map_err(|_| NOT_PEM)?);
    }
    if out.is_empty() {
        return Err(NOT_PEM);
    }
    Ok(out)
}

pub fn inspect(text: &str, now: OffsetDateTime) -> CertInfo {
    let all = match blocks(text) {
        Ok(b) => b,
        Err(why) => return CertInfo::refused(why),
    };
    if all.iter().any(|p| p.label.contains("PRIVATE KEY")) {
        return CertInfo::refused(A_KEY);
    }
    let certs: Vec<&Pem> = all.iter().filter(|p| p.label == "CERTIFICATE").collect();
    let Some(first) = certs.first() else {
        return CertInfo::refused(NOT_PEM);
    };
    let Ok(cert) = first.parse_x509() else {
        return CertInfo::refused(UNREADABLE);
    };
    let mut problems = Vec::new();
    if certs.len() > 1 {
        problems.push(SEVERAL.to_owned());
    }
    let is_ca = cert
        .basic_constraints()
        .ok()
        .flatten()
        .is_some_and(|b| b.value.ca);
    if !is_ca {
        problems.push(NOT_CA.to_owned());
    }
    let at = |t: i64| OffsetDateTime::from_unix_timestamp(t).ok();
    let not_before = at(cert.validity().not_before.timestamp());
    let not_after = at(cert.validity().not_after.timestamp());
    if not_after.is_some_and(|t| now > t) {
        problems.push(EXPIRED.to_owned());
    }
    if not_before.is_some_and(|t| now < t) {
        problems.push(NOT_YET.to_owned());
    }
    let (mut dns, mut ips) = (Vec::new(), Vec::new());
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for n in &san.value.general_names {
            match n {
                GeneralName::DNSName(d) => dns.push((*d).to_owned()),
                GeneralName::IPAddress(b) => ips.extend(ip_text(b)),
                _ => {}
            }
        }
    }
    let (mut permitted_dns, mut permitted_ips) = (Vec::new(), Vec::new());
    let limits = cert.name_constraints().ok().flatten();
    let constrained = limits.is_some();
    for s in limits
        .and_then(|n| n.value.permitted_subtrees.as_ref())
        .into_iter()
        .flatten()
    {
        match &s.base {
            GeneralName::DNSName(d) => permitted_dns.push((*d).to_owned()),
            GeneralName::IPAddress(b) => permitted_ips.extend(net_text(b)),
            _ => {}
        }
    }
    CertInfo {
        subject: cert.subject().to_string(),
        dns,
        ips,
        not_before,
        not_after,
        is_ca,
        constrained,
        permitted_dns,
        permitted_ips,
        fingerprint_sha256: fingerprint(&first.contents),
        problems,
    }
}

pub fn inspect_file(path: &Path, now: OffsetDateTime) -> CertInfo {
    match std::fs::read(path) {
        Ok(b) => inspect(&String::from_utf8_lossy(&b), now),
        Err(_) => CertInfo::refused(UNREADABLE),
    }
}

pub fn import(
    dir: &Path,
    src: &Path,
    now: OffsetDateTime,
) -> Result<(PathBuf, CertInfo), ImportError> {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    let text = std::fs::read_to_string(src)?;
    let info = inspect(&text, now);
    if !info.usable() {
        return Err(ImportError::Refused(info.problems.join("; ")));
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let dest = dir.join(CA_FILE);
    let tmp = dir.join(format!(".{CA_FILE}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, &dest)?;
    Ok((dest, info))
}

#[cfg(test)]
mod tests;
