use super::*;
use crate::vault::identity::{VaultKey, mock};

fn key() -> VaultKey {
    VaultKey::load(&mock(), "u", true).unwrap().unwrap()
}

fn entries(pairs: &[(&str, &str)]) -> Entries {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), Zeroizing::new((*v).to_owned())))
        .collect()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_symlinked_vault_is_refused_before_any_read_or_chmod() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let target = dir.path().join("elsewhere");
    fs::write(&target, b"target-content").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let err = read(&path, &key()).unwrap_err();
    assert!(matches!(err, Error::Symlink { .. }), "{err:?}");
    let shown = format!("{err} {err:?}");
    assert!(shown.contains(FILE_NAME) && !shown.contains("target-content"));
    assert_eq!(mode(&target), 0o644, "the link target is not touched");
}

#[test]
fn a_missing_file_reads_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    let got = read(&dir.path().join(FILE_NAME), &key()).unwrap();
    assert!(got.is_empty());
    assert!(read_raw(&dir.path().join(FILE_NAME)).unwrap().is_none());
}

#[test]
fn written_entries_read_back_from_an_owner_only_file_that_hides_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let k = key();
    let e = entries(&[("a", "va\"lue\n"), ("b", "ünï")]);
    write(&path, &e, &k).unwrap();
    assert_eq!(mode(&path), 0o600);
    assert!(!temp_path(&path).exists());
    let raw = fs::read(&path).unwrap();
    assert!(raw.starts_with(MAGIC));
    assert!(!raw.windows(3).any(|w| w == b"\xc3\xbcn"));
    assert!(!raw.windows(6).any(|w| w == b"va\"lue"));
    assert_eq!(read(&path, &k).unwrap(), e);
    write(&path, &e, &k).unwrap();
    assert_ne!(fs::read(&path).unwrap(), raw, "a fresh nonce every write");
}

#[test]
fn reading_tightens_a_loosened_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let k = key();
    write(&path, &entries(&[("a", "1")]), &k).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    read(&path, &k).unwrap();
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn the_temp_file_is_owner_only_from_creation() {
    let dir = tempfile::tempdir().unwrap();
    let temp = temp_path(&dir.path().join(FILE_NAME));
    fs::write(&temp, b"stale").unwrap();
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o644)).unwrap();
    let f = create_temp(&temp).unwrap();
    assert_eq!(f.metadata().unwrap().len(), 0);
    assert_eq!(mode(&temp), 0o600);
}

#[test]
fn a_crash_before_the_rename_keeps_the_old_file_and_heals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let k = key();
    write(&path, &entries(&[("a", "old")]), &k).unwrap();
    fs::write(temp_path(&path), b"monochrome-vault/1\ntrunc").unwrap();
    assert_eq!(read(&path, &k).unwrap(), entries(&[("a", "old")]));
    write(&path, &entries(&[("a", "new")]), &k).unwrap();
    assert!(!temp_path(&path).exists());
    assert_eq!(read(&path, &k).unwrap(), entries(&[("a", "new")]));
}

#[test]
fn a_file_that_is_not_a_vault_is_corrupt_and_named_without_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let k = key();
    let mut short_id = MAGIC.to_vec();
    short_id.extend_from_slice(b"abc");
    let mut short_nonce = MAGIC.to_vec();
    short_nonce.extend_from_slice(&k.id());
    short_nonce.extend_from_slice(b"plain-secret-text");
    for bytes in [&b"plain-secret-text"[..], &short_id, &short_nonce] {
        fs::write(&path, bytes).unwrap();
        let err = read(&path, &k).unwrap_err();
        assert!(matches!(err, Error::Corrupt { .. }), "{err:?}");
        let shown = format!("{err} {err:?}");
        assert!(shown.contains(path.to_str().unwrap()), "{shown}");
        assert!(!shown.contains("plain-secret-text"));
    }
}

#[test]
fn sealed_plaintext_that_is_not_json_is_corrupt_without_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let k = key();
    let bytes = seal(b"{\"a\": 5, \"hidden-value\"", &k).unwrap();
    fs::write(&path, bytes).unwrap();
    let err = read(&path, &k).unwrap_err();
    assert!(matches!(err, Error::Corrupt { .. }), "{err:?}");
    assert!(!format!("{err} {err:?}").contains("hidden-value"));
}

#[test]
fn a_file_for_another_key_is_foreign() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    write(&path, &entries(&[("a", "1")]), &key()).unwrap();
    let err = read(&path, &key()).unwrap_err();
    assert!(matches!(err, Error::Foreign { .. }), "{err:?}");
    assert!(err.to_string().contains(path.to_str().unwrap()));
}

#[test]
fn a_key_id_swapped_in_from_another_key_still_fails_the_tag() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let (mine, theirs) = (key(), key());
    write(&path, &entries(&[("a", "1")]), &theirs).unwrap();
    let mut raw = fs::read(&path).unwrap();
    raw[MAGIC.len()..MAGIC.len() + KEY_ID].copy_from_slice(&mine.id());
    fs::write(&path, &raw).unwrap();
    let err = read(&path, &mine).unwrap_err();
    assert!(matches!(err, Error::Corrupt { .. }), "{err:?}");
}

#[test]
fn an_unreadable_path_is_an_io_error_naming_it() {
    let dir = tempfile::tempdir().unwrap();
    let err = read(dir.path(), &key()).unwrap_err();
    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    let blocked = dir.path().join("missing-dir").join(FILE_NAME);
    let err = write(&blocked, &Entries::new(), &key()).unwrap_err();
    assert!(err.to_string().contains("missing-dir"), "{err}");
    assert!(sync_dir(&blocked).is_err());
    assert!(sync_dir(Path::new("/")).is_ok());
}

#[test]
fn encoding_fits_its_buffer_and_is_zeroized_on_drop() {
    fn zeroes_on_drop<T: zeroize::ZeroizeOnDrop>(_: &T) {}
    let e = entries(&[("k", "\u{1}\u{2}\u{3}"), ("q", "\"\"")]);
    let cap = 2 + (6 * (1 + 3) + 6) + (6 * (1 + 2) + 6);
    let buf = encode(&e);
    assert_eq!(buf.capacity(), cap);
    zeroes_on_drop(&buf);
    zeroes_on_drop(e.get("k").unwrap());
    let parsed: BTreeMap<String, String> = serde_json::from_slice(&buf).unwrap();
    assert_eq!(parsed["q"], "\"\"");
    assert_eq!(encode(&Entries::new()).as_slice(), b"{}");
}

#[test]
fn a_file_that_cannot_be_opened_is_an_io_error_naming_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    fs::write(&path, b"x").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let err = read(&path, &key()).unwrap_err();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(err, Error::Io { .. }), "{err:?}");
}

#[test]
fn a_tampered_payload_is_corrupt_without_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let k = key();
    write(&path, &entries(&[("a", "va-lue-0123")]), &k).unwrap();
    let mut raw = fs::read(&path).unwrap();
    let last = raw.len() - 1;
    raw[last] ^= 0xff;
    fs::write(&path, &raw).unwrap();
    let err = read(&path, &k).unwrap_err();
    assert!(matches!(err, Error::Corrupt { .. }), "{err:?}");
    assert!(!format!("{err} {err:?}").contains("va-lue-0123"));
}

#[test]
fn decode_reads_a_json_map_and_refuses_anything_else_without_content() {
    let p = Path::new("/x/secrets.vault");
    assert_eq!(decode(p, br#"{"a":"1"}"#).unwrap(), entries(&[("a", "1")]));
    let err = decode(p, br#"{"a": 5, "leak-me"}"#).unwrap_err();
    assert!(!format!("{err} {err:?}").contains("leak-me"));
}
