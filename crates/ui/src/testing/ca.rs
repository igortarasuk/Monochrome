//! A sync server's CA and its server certificate, built the way the server builds them, without
//! linking the server.

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DnType, ExtendedKeyUsagePurpose,
    GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints,
};
use time::{Duration, OffsetDateTime};

pub(crate) struct Ca {
    issuer: Issuer<'static, KeyPair>,
    pem: String,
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
    pub(crate) fn generate(name: &str, now: OffsetDateTime) -> Self {
        Self::generate_for(name, &[], now)
    }

    pub(crate) fn generate_for(name: &str, hosts: &[String], now: OffsetDateTime) -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        if !hosts.is_empty() {
            params.name_constraints = Some(NameConstraints {
                permitted_subtrees: hosts.iter().map(|h| subtree(h)).collect(),
                excluded_subtrees: Vec::new(),
            });
        }
        params.distinguished_name.push(DnType::CommonName, name);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.not_before = now - Duration::hours(1);
        params.not_after = now + Duration::days(365 * 20);
        let key = KeyPair::generate().unwrap();
        let pem = params.self_signed(&key).unwrap().pem();
        Self {
            issuer: Issuer::new(params, key),
            pem,
        }
    }

    pub(crate) fn pem(&self) -> &str {
        &self.pem
    }

    pub(crate) fn server_pem(&self, hosts: &[String], now: OffsetDateTime) -> String {
        let mut params = CertificateParams::new(hosts.to_vec()).unwrap();
        params.distinguished_name.push(
            DnType::CommonName,
            hosts.first().map_or("mono-sync", String::as_str),
        );
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        params.not_before = now - Duration::hours(1);
        params.not_after = now + Duration::days(825);
        let key = KeyPair::generate().unwrap();
        params.signed_by(&key, &self.issuer).unwrap().pem()
    }
}
