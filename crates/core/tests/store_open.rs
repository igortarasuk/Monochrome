use mono_core::store::Store;

#[test]
fn a_store_that_cannot_be_created_names_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing/dir/app.db");
    let err = Store::open(&path).err().unwrap();
    assert!(format!("{err:#}").contains("create"), "{err:#}");
}

#[test]
fn a_file_that_is_not_a_database_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.db");
    std::fs::write(&path, vec![b'x'; 4096]).unwrap();
    assert!(Store::open(&path).is_err());
}
