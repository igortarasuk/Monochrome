use super::*;

#[test]
fn a_name_ranks_the_same_for_a_key_and_a_flag_off_the_wire() {
    for (name, want) in [
        ("private-key", Tier::Name),
        ("api-key", Tier::Name),
        ("keystore-password", Tier::Name),
        ("jwt-secret", Tier::Name),
        ("SIGNING_KEY", Tier::Name),
        ("validatorKey", Tier::Name),
        ("PRIVKEY", Tier::Name),
        ("MNEMONIC", Tier::Name),
        ("secret_id", Tier::Name),
        ("PW", Tier::Name),
        ("KEY", Tier::Key),
        ("license_key", Tier::Key),
        ("seed", Tier::Key),
        ("SALT", Tier::Key),
        ("cookie", Tier::Key),
        ("sig", Tier::Key),
        ("public_key", Tier::Other),
        ("cache_key", Tier::Other),
        ("idempotency-key", Tier::Other),
        ("PRIVATE_KEY_PATH", Tier::Other),
        ("password-file", Tier::Other),
        ("key_id", Tier::Other),
        ("tokenId", Tier::Other),
        ("session", Tier::Other),
        ("estimated_tokens", Tier::Other),
        ("max_tokens", Tier::Other),
        ("seeds", Tier::Other),
        ("PWD", Tier::Other),
    ] {
        for flag in [false, true] {
            assert_eq!(rank(name, Surface::Precise, flag), want, "{name} {flag}");
            assert_eq!(rank(name, Surface::Archive, flag), want, "{name} {flag}");
        }
    }
    assert_eq!(rank("password-stdin", Surface::Precise, true), Tier::Other);
    assert_eq!(rank("password_stdin", Surface::Archive, false), Tier::Name);
}

#[test]
fn the_wire_reads_only_the_names_it_always_read() {
    for name in [
        "SIGNING_KEY",
        "PRIVKEY",
        "MNEMONIC",
        "KEY",
        "secret_id",
        "seed",
    ] {
        assert!(
            matches!(rank(name, Surface::Wire, false), Tier::Other | Tier::Ending),
            "{name}"
        );
    }
    for name in ["private-key", "api-key", "mnemonic"] {
        assert_eq!(rank(name, Surface::Wire, true), Tier::Other, "{name}");
    }
    assert_eq!(rank("db-pass", Surface::Wire, true), Tier::Name);
    assert_eq!(rank("DB_PASSWORD", Surface::Wire, false), Tier::Name);
    assert!(!holds_words("mnemonic", Tier::Other, Surface::Wire));
    assert!(holds_words("seed", Tier::Key, Surface::Precise));
}

#[test]
fn key_material_has_the_length_and_alphabet_of_a_key() {
    let hex = "c0ffee12".repeat(8);
    for (v, quoted) in [
        (hex.as_str(), false),
        (&format!("0x{hex}"), false),
        ("deadbeefdeadbeefdeadbeefdeadbeef", false),
        ("Zm9vYmFyQmF6UXV4MTIzNDU2Nzg5MGFiY2RlZkdISUpL", false),
        ("4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi", false),
        ("k9mQ2vL8x7Rt5pWz", true),
    ] {
        assert!(key_material(v, quoted), "{v}");
    }
    for (v, quoted) in [
        ("9fceb02d0ae598e95dc970b74767f19372d61af8", false),
        ("0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48", false),
        ("7c9e6679-7425-40de-944b-e07fc1f90ae7", false),
        ("rollout_20241105a_mainnet_validators", false),
        ("user:42", false),
        ("42", false),
        ("k9mQ2vL8x7Rt5pWz", false),
        ("/etc/keys/validator01.json", true),
        ("settings_title_label", true),
    ] {
        assert!(!key_material(v, quoted), "{v}");
    }
}
