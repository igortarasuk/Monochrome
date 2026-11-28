use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::{KeyInit, OsRng};
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;
use zeroize::Zeroizing;

use super::CALL_BUDGET;
use crate::ops::wrap::{Wrap, value_of};
use crate::rpc::client::Client;

pub const ENV: &str = "MONOCHROME_SESSION_TOKEN";

const LABEL: &[u8] = b"monochrome session proof v1\0";

static KEY: OnceLock<Zeroizing<[u8; 32]>> = OnceLock::new();

fn key() -> &'static [u8; 32] {
    KEY.get_or_init(|| {
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(&XChaCha20Poly1305::generate_key(&mut OsRng));
        key
    })
}

fn mac_of(session: &str) -> Option<Hmac<Sha256>> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key()).ok()?;
    mac.update(LABEL);
    mac.update(session.as_bytes());
    Some(mac)
}

#[derive(Clone, PartialEq, Eq)]
pub struct Proof(Zeroizing<String>);

impl Proof {
    pub fn new(token: String) -> Self {
        Self(Zeroizing::new(token))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Proof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Proof([redacted])")
    }
}

pub fn mint(session: &str) -> Option<Proof> {
    let tag = Zeroizing::new(mac_of(session)?.finalize().into_bytes().to_vec());
    Some(Proof::new(B64.encode(&*tag)))
}

pub fn tool_reveal(
    socket: &Path,
    w: &Wrap,
    proof: Option<&Proof>,
) -> Result<Vec<(String, Zeroizing<String>)>, String> {
    let mut out = Vec::new();
    for (var, name) in &w.pairs {
        let into =
            format!("{var} in an MCP tool's environment, readable by this session's commands");
        let mut params = json!({"name": name, "session": w.session, "into": into});
        if let Some(p) = proof {
            params["token"] = json!(p.expose());
        }
        let line = Client::connect(socket, CALL_BUDGET)
            .and_then(|mut c| c.call_secret("secret.reveal", &params))
            .map_err(|e| format!("{name}: {e}"))?;
        let value = value_of(&line).ok_or_else(|| format!("{name}: no value in the reply"))?;
        out.push((var.clone(), value));
    }
    Ok(out)
}

pub(crate) fn holds(session: &str, token: &str) -> bool {
    let Ok(tag) = B64.decode(token).map(Zeroizing::new) else {
        return false;
    };
    mac_of(session).is_some_and(|mac| mac.verify_slice(&tag).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0192f0a0-0000-7000-8000-000000000001";
    const OTHER: &str = "0192f0a0-0000-7000-8000-000000000002";

    #[test]
    fn a_minted_proof_holds_for_its_session_only() {
        let proof = mint(ID).unwrap();
        assert!(holds(ID, proof.expose()));
        assert!(!holds(OTHER, proof.expose()));
        assert_eq!(mint(ID), Some(proof.clone()), "stable within the process");
        assert_ne!(mint(OTHER), Some(proof.clone()));
        for bad in ["", "not base64!", "AAAA", &proof.expose()[1..]] {
            assert!(!holds(ID, bad), "{bad:?}");
        }
    }

    #[test]
    fn a_proof_never_shows_in_debug_or_redacted_text() {
        let proof = mint(ID).unwrap();
        assert_eq!(format!("{proof:?}"), "Proof([redacted])");
        let line = format!("{ENV}={}", proof.expose());
        assert!(!mono_core::redact::redact_text(&line).contains(proof.expose()));
    }
}
