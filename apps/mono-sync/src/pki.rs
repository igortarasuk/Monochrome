use std::path::Path;

use rcgen::{
    BasicConstraints, CertificateParams, CertificateSigningRequestParams, CidrSubnet, DnType,
    ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    NameConstraints,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use time::{Duration, OffsetDateTime};

pub const CA_CERT: &str = "ca.pem";
pub const CA_KEY: &str = "ca.key";
const CA_YEARS: i64 = 20;
const LEAF_DAYS: i64 = 825;

#[derive(Debug, thiserror::Error)]
pub enum PkiError {
    #[error("certificate: {0}")]
    Cert(#[from] rcgen::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Bad(&'static str),
}

pub struct Ca {
    issuer: Issuer<'static, KeyPair>,
    pem: String,
}

impl std::fmt::Debug for Ca {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ca")
    }
}

fn span(now: OffsetDateTime, length: Duration) -> (OffsetDateTime, OffsetDateTime) {
    (now - Duration::hours(1), now + length)
}

fn private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())
}

fn subtree(host: &str) -> GeneralSubtree {
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => {
            let bits = if ip.is_ipv4() { 32 } else { 128 };
            GeneralSubtree::IpAddress(CidrSubnet::from_addr_prefix(ip, bits))
        }
        Err(_) => GeneralSubtree::DnsName(host.to_owned()),
    }
}

impl Ca {
    pub fn generate(name: &str, now: OffsetDateTime) -> Result<Self, PkiError> {
        Self::generate_for(name, &[], now)
    }

    pub fn generate_for(
        name: &str,
        hosts: &[String],
        now: OffsetDateTime,
    ) -> Result<Self, PkiError> {
        let mut params = CertificateParams::new(Vec::<String>::new())?;
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        if !hosts.is_empty() {
            params.name_constraints = Some(NameConstraints {
                permitted_subtrees: hosts.iter().map(|h| subtree(h)).collect(),
                excluded_subtrees: Vec::new(),
            });
        }
        params.distinguished_name.push(DnType::CommonName, name);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        (params.not_before, params.not_after) = span(now, Duration::days(365 * CA_YEARS));
        let key = KeyPair::generate()?;
        let pem = params.self_signed(&key)?.pem();
        Ok(Self {
            issuer: Issuer::new(params, key),
            pem,
        })
    }

    pub fn open_or_create(dir: &Path, name: &str, now: OffsetDateTime) -> Result<Self, PkiError> {
        Self::open_or_create_for(dir, (name, &[]), now)
    }

    pub fn open_or_create_for(
        dir: &Path,
        (name, hosts): (&str, &[String]),
        now: OffsetDateTime,
    ) -> Result<Self, PkiError> {
        let (cert, key) = (dir.join(CA_CERT), dir.join(CA_KEY));
        if cert.exists() && key.exists() {
            let pem = std::fs::read_to_string(&cert)?;
            let key = KeyPair::from_pem(&std::fs::read_to_string(&key)?)?;
            let issuer = Issuer::from_ca_cert_pem(&pem, key)?;
            return Ok(Self { issuer, pem });
        }
        std::fs::create_dir_all(dir)?;
        let ca = Self::generate_for(name, hosts, now)?;
        private(&key, &ca.issuer.key().serialize_pem())?;
        std::fs::write(&cert, &ca.pem)?;
        Ok(ca)
    }

    pub fn pem(&self) -> &str {
        &self.pem
    }

    pub fn server(&self, hosts: &[String], now: OffsetDateTime) -> Result<Leaf, PkiError> {
        let mut params = CertificateParams::new(hosts.to_vec())?;
        params.distinguished_name.push(
            DnType::CommonName,
            hosts.first().map_or("mono-sync", String::as_str),
        );
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        (params.not_before, params.not_after) = span(now, Duration::days(LEAF_DAYS));
        let key = KeyPair::generate()?;
        let cert = params.signed_by(&key, &self.issuer)?;
        Ok(Leaf {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        })
    }

    pub fn sign_device(
        &self,
        csr_pem: &str,
        device: &str,
        now: OffsetDateTime,
    ) -> Result<String, PkiError> {
        let csr = CertificateSigningRequestParams::from_pem(csr_pem)?;
        let mut params = CertificateParams::new(Vec::<String>::new())?;
        params.distinguished_name.push(DnType::CommonName, device);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        params.use_authority_key_identifier_extension = true;
        (params.not_before, params.not_after) = span(now, Duration::days(LEAF_DAYS));
        Ok(params.signed_by(&csr.public_key, &self.issuer)?.pem())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaf {
    pub cert_pem: String,
    pub key_pem: String,
}

pub struct Request {
    pub key_pem: String,
    pub csr_pem: String,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Request")
    }
}

pub fn device_request() -> Result<Request, PkiError> {
    let key = KeyPair::generate()?;
    let mut params = CertificateParams::new(Vec::<String>::new())?;
    params
        .distinguished_name
        .push(DnType::CommonName, "mono-sync device");
    let csr = params.serialize_request(&key)?;
    Ok(Request {
        key_pem: key.serialize_pem(),
        csr_pem: csr.pem()?,
    })
}

pub fn certs(pem: &str) -> Result<Vec<CertificateDer<'static>>, PkiError> {
    use rustls::pki_types::pem::PemObject as _;
    let all: Result<Vec<_>, _> = CertificateDer::pem_slice_iter(pem.as_bytes()).collect();
    let all = all.map_err(|_| PkiError::Bad("not a PEM certificate"))?;
    if all.is_empty() {
        return Err(PkiError::Bad("no certificate in the PEM text"));
    }
    Ok(all)
}

pub fn key(pem: &str) -> Result<PrivateKeyDer<'static>, PkiError> {
    let pair = KeyPair::from_pem(pem)?;
    Ok(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        pair.serialize_der(),
    )))
}

pub fn common_name(cert: &CertificateDer<'_>) -> Option<String> {
    use x509_parser::prelude::FromDer as _;
    let (_, parsed) = x509_parser::certificate::X509Certificate::from_der(cert).ok()?;
    let cn = parsed.subject().iter_common_name().next()?;
    cn.as_str().ok().map(str::to_owned)
}

pub fn check_request(csr_pem: &str) -> Result<(), PkiError> {
    CertificateSigningRequestParams::from_pem(csr_pem)?;
    Ok(())
}

#[cfg(test)]
mod tests;
