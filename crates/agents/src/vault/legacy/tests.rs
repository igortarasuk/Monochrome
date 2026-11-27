use super::*;

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/vault-age/"
);

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{DIR}{name}")).unwrap()
}

fn identity() -> Identity {
    Identity::parse(&String::from_utf8(fixture("identity.txt")).unwrap()).unwrap()
}

fn json(bytes: &[u8]) -> serde_json::Map<String, serde_json::Value> {
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn a_small_file_written_by_age_reads_back_with_its_grease_stanza_skipped() {
    let bytes = fixture("small.age");
    assert!(
        header(&bytes).unwrap().stanzas.len() >= 2,
        "an X25519 stanza and grease"
    );
    let plain = decrypt(&bytes, &identity()).unwrap();
    let map = json(&plain);
    assert_eq!(map["acme-token"], "s3cr3t-value-ENG-1");
    assert_eq!(map["deploy"], "päss \"q\" \\ end");
}

#[test]
fn a_file_of_several_chunks_and_one_of_exactly_one_chunk_read_back() {
    let big = decrypt(&fixture("big.age"), &identity()).unwrap();
    let value = json(&big)["big"].as_str().unwrap().to_owned();
    assert_eq!(value.len(), 150_000);
    assert!(value.starts_with("abcdefghijklmnopqrstuvwxyzab"));
    let exact = decrypt(&fixture("exact.age"), &identity()).unwrap();
    assert_eq!(exact.len(), CHUNK, "the plaintext is one full chunk");
    assert_eq!(json(&exact)["x"].as_str().unwrap().len(), CHUNK - 8);
}

#[test]
fn an_empty_vault_reads_back_as_an_empty_map() {
    let plain = decrypt(&fixture("empty.age"), &identity()).unwrap();
    assert!(json(&plain).is_empty());
}

#[test]
fn another_identity_is_foreign() {
    let other = Identity(StaticSecret::from([7u8; 32]));
    assert_eq!(
        decrypt(&fixture("small.age"), &other).unwrap_err(),
        LegacyError::Foreign
    );
}

#[test]
fn a_tampered_header_payload_or_cut_file_is_corrupt() {
    let bytes = fixture("small.age");
    let id = identity();
    let mac_at = bytes.windows(4).position(|w| w == b"--- ").unwrap();
    let grease = bytes.windows(3).position(|w| w == b"-> ").unwrap() + 3;
    let second = grease
        + bytes[grease..]
            .windows(3)
            .position(|w| w == b"-> ")
            .unwrap()
        + 3;
    let mut header_cut = bytes.clone();
    header_cut[second] ^= 0x01;
    assert_eq!(decrypt(&header_cut, &id).unwrap_err(), LegacyError::Corrupt);
    let mut payload = bytes.clone();
    let last = payload.len() - 1;
    payload[last] ^= 0x01;
    assert_eq!(decrypt(&payload, &id).unwrap_err(), LegacyError::Corrupt);
    let cut = &bytes[..bytes.len() - 20];
    assert_eq!(decrypt(cut, &id).unwrap_err(), LegacyError::Corrupt);
    assert_eq!(
        decrypt(&bytes[..mac_at + 10], &id).unwrap_err(),
        LegacyError::Corrupt,
        "no payload line end"
    );
    let big = fixture("big.age");
    let dropped = &big[..big.len() - (CHUNK / 2)];
    assert_eq!(
        decrypt(dropped, &id).unwrap_err(),
        LegacyError::Corrupt,
        "a cut that ends on a chunk boundary still fails the final flag"
    );
}

#[test]
fn files_that_are_not_age_v1_are_corrupt() {
    let id = identity();
    for bytes in [
        &b"not age"[..],
        b"age-encryption.org/v1\n",
        b"age-encryption.org/v1\nnot a stanza\n",
        b"age-encryption.org/v1\n-> \n\n--- AAAA\n",
        b"age-encryption.org/v1\n-> X25519 AAAA\n",
        b"age-encryption.org/v1\n-> X25519\n\n--- !!\n",
        b"age-encryption.org/v1\n-> scrypt abc 10\nAAAA\n--- AAAA\nxx",
        b"age-encryption.org/v1\n-> X25519 AAAA\n!!\n",
        b"age-encryption.org/v1\n-> X25519 AAAA\n\xff\n",
    ] {
        assert_eq!(decrypt(bytes, &id).unwrap_err(), LegacyError::Corrupt);
    }
    let long = format!(
        "age-encryption.org/v1\n-> X25519 AAAA\n{}\n",
        "A".repeat(65)
    );
    assert_eq!(
        decrypt(long.as_bytes(), &id).unwrap_err(),
        LegacyError::Corrupt
    );
}

#[test]
fn an_x25519_stanza_with_a_bad_share_or_body_does_not_open() {
    let id = identity();
    assert!(id.unwrap(&[1, 2, 3], &[0; 32]).is_none(), "share length");
    assert!(id.unwrap(&[0; 32], &[0; 32]).is_none(), "low-order share");
    let small = fixture("small.age");
    let real = header(&small).unwrap();
    let s = real.stanzas.iter().find(|s| s.kind == "X25519").unwrap();
    let share = B64.decode(s.args[0]).unwrap();
    assert!(id.unwrap(&share, &s.body).is_some());
    assert!(id.unwrap(&share, &s.body[..20]).is_none(), "cut body");
    let mut bytes = fixture("small.age");
    let at = bytes.windows(8).position(|w| w == b"-> X2551").unwrap();
    let end = at + bytes[at..].iter().position(|b| *b == b'\n').unwrap();
    bytes.splice(end..end, *b" extra");
    assert_eq!(decrypt(&bytes, &id).unwrap_err(), LegacyError::Foreign);
}

#[test]
fn an_identity_parses_in_either_case_and_bad_text_is_refused_without_it() {
    let text = String::from_utf8(fixture("identity.txt")).unwrap();
    let lower = Identity::parse(&text.to_lowercase()).unwrap();
    assert!(decrypt(&fixture("empty.age"), &lower).is_ok());
    for bad in ["", "AGE-SECRET-KEY-1", "not bech32 at all", "a12uel5l"] {
        assert_eq!(Identity::parse(bad).unwrap_err(), LegacyError::BadIdentity);
    }
    let short =
        bech32::encode::<bech32::Bech32>(bech32::Hrp::parse("age-secret-key-").unwrap(), &[1, 2])
            .unwrap();
    assert_eq!(
        Identity::parse(&short).unwrap_err(),
        LegacyError::BadIdentity
    );
    let shown = format!("{lower:?}");
    assert_eq!(shown, "Identity([redacted])");
}

#[test]
fn derive_gives_hkdf_sha256_output() {
    let ikm = [0x0b; 22];
    let salt: Vec<u8> = (0x00..=0x0c).collect();
    let info: Vec<u8> = (0xf0..=0xf9).collect();
    let okm = derive(&ikm, &salt, &info);
    assert_eq!(okm[..8], [0x3c, 0xb2, 0x5f, 0x25, 0xfa, 0xac, 0xd5, 0x7a]);
}
