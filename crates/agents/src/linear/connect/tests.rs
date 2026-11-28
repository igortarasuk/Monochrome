use std::io::Write as _;

use mono_core::settings::{Scope, Setting};
use mono_core::store::Store;

use super::*;

fn put(path: &Path, text: impl AsRef<[u8]>) {
    std::fs::File::create(path)
        .unwrap()
        .write_all(text.as_ref())
        .unwrap();
}

fn db() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("m.db");
    (d, p)
}

fn set(db: &Path, setting: Setting, value: &str) {
    let s = Settings::open_at(db).unwrap();
    s.write(&Scope::Global, setting, &setting.parse(value).unwrap())
        .unwrap();
}

#[test]
fn the_key_file_is_read_with_care() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(read_key(Path::new("")).unwrap_err(), NO_KEY);
    assert!(
        read_key(Path::new("key"))
            .unwrap_err()
            .contains("not an absolute path")
    );
    let missing = d.path().join("missing");
    assert!(read_key(&missing).unwrap_err().contains("missing"));
    let empty = d.path().join("empty");
    put(&empty, "  \n");
    assert!(read_key(&empty).unwrap_err().ends_with("empty"));
    let big = d.path().join("big");
    put(&big, "k".repeat(5000));
    assert!(read_key(&big).unwrap_err().contains("larger than"));
    let good = d.path().join("good");
    put(&good, "lin_api_secret\n");
    let key = read_key(&good).unwrap();
    assert!(!format!("{key:?}").contains("lin_api_secret"));
}

#[test]
fn the_endpoint_defaults_to_linear_and_the_key_file_to_none() {
    let (_d, db) = db();
    let cfg = config(&Settings::open_at(&db).unwrap()).unwrap();
    assert_eq!(cfg.endpoint, DEFAULT_ENDPOINT);
    assert!(cfg.key_file.as_os_str().is_empty());
    set(&db, Setting::LinearEndpoint, "https://example.com/graphql");
    set(&db, Setting::LinearKeyFile, "/keys/linear");
    let cfg = config(&Settings::open_at(&db).unwrap()).unwrap();
    assert_eq!(cfg.endpoint, "https://example.com/graphql");
    assert_eq!(cfg.key_file, PathBuf::from("/keys/linear"));
    let store = Store::open(&db).unwrap();
    mono_core::settings::Setting::LinearEndpoint
        .plant(store.conn(), "5")
        .unwrap();
    assert!(
        config(&Settings::open_at(&db).unwrap()).is_err(),
        "a corrupt row"
    );
}

#[test]
fn a_client_needs_a_key() {
    let (_d, db) = db();
    assert_eq!(client_with(&db).err().unwrap(), NO_KEY);
    let key = db.with_file_name("key");
    put(&key, "lin_api_test\n");
    set(&db, Setting::LinearKeyFile, key.to_str().unwrap());
    let (_, linear) = client_with(&db).unwrap();
    assert_eq!(linear.key_file, key.to_str().unwrap());
}
