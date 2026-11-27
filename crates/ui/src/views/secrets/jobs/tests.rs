use mono_agents::secrets::{Edit, Key, Use, VaultState};
use mono_core::domain::{SecretAction, SecretApproval};
use mono_core::redact::Masked;

use super::*;
use crate::views::secrets::tests::{VALUE, rig};

#[test]
fn the_jobs_read_the_catalog_reveal_with_an_audit_row_and_apply_edits() {
    let r = rig();
    r.secret("acme-token");
    let env = r.env();
    let c = env.read().unwrap();
    assert_eq!(c.vault, VaultState::Open);
    assert_eq!(c.records.len(), 1);
    let key = c.records[0].key.clone();
    assert!(env.history(&key).unwrap().is_empty());
    let v = env.reveal(&key, Use::Reveal).unwrap();
    assert_eq!(v.expose(), VALUE);
    let c = env.reveal(&key, Use::Copy).unwrap();
    assert_eq!(c.expose(), VALUE);
    let rows = env.history(&key).unwrap();
    let actions: Vec<_> = rows.iter().map(|a| a.action).collect();
    assert!(actions.contains(&SecretAction::Reveal) && actions.contains(&SecretAction::Copy));
    let said = env
        .apply(Edit::SetApproval {
            key: key.clone(),
            approval: SecretApproval::Allow,
        })
        .unwrap();
    assert_eq!(said, "acme-token: Allow");
    let err = env
        .apply(Edit::SetValue {
            key,
            value: Masked::new(""),
        })
        .unwrap_err();
    assert!(!err.contains(VALUE));
}

#[test]
fn without_the_vault_the_catalog_says_why_and_a_reveal_is_refused() {
    let r = rig();
    r.secret("acme-token");
    let env = Env {
        gate: None,
        ..r.env()
    };
    let c = env.read().unwrap();
    assert_eq!(
        c.vault,
        VaultState::Shut(mono_agents::secrets::VAULT_SHUT.to_owned())
    );
    let key = c.records[0].key.clone();
    assert_eq!(
        env.reveal(&key, Use::Reveal).unwrap_err(),
        mono_agents::secrets::VAULT_SHUT
    );
    assert!(env.apply(Edit::Delete { key }).is_err());
}

#[test]
fn without_settings_every_job_says_so() {
    let env = Env::default();
    let no = "the settings are not open".to_owned();
    assert_eq!(env.read().unwrap_err(), no);
    assert_eq!(env.history(&Key::Entry("x".into())).unwrap_err(), no);
    assert_eq!(
        env.reveal(&Key::Entry("x".into()), Use::Reveal)
            .unwrap_err(),
        no
    );
    assert_eq!(
        env.apply(Edit::Delete {
            key: Key::Entry("x".into())
        })
        .unwrap_err(),
        no
    );
    assert_eq!(format!("{env:?}"), "Env");
}
