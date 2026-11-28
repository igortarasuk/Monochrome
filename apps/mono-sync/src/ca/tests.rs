use std::os::unix::fs::PermissionsExt as _;

use mono_sync::pki::{certs, device_request, key};

use super::*;

#[test]
fn the_authority_is_made_once_with_a_private_key_and_read_back_after() {
    let dir = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let first = Ca::open_or_create(dir.path(), "test CA", now).unwrap();
    let mode = std::fs::metadata(dir.path().join(CA_KEY))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let again = Ca::open_or_create(dir.path(), "test CA", now).unwrap();
    assert_eq!(first.pem(), again.pem());
    let cert = certs(first.pem()).unwrap();
    assert_eq!(common_name(&cert[0]).as_deref(), Some("test CA"));
}

#[test]
fn a_device_certificate_names_the_device_the_server_chose_not_the_request() {
    let now = OffsetDateTime::now_utc();
    let ca = Ca::generate("test CA", now).unwrap();
    let req = device_request().unwrap();
    assert!(
        !req.csr_pem.contains("PRIVATE KEY"),
        "the key stays with the device"
    );
    check_request(&req.csr_pem).unwrap();
    let pem = ca.sign_device(&req.csr_pem, "dev-1", now).unwrap();
    assert_eq!(
        common_name(&certs(&pem).unwrap()[0]).as_deref(),
        Some("dev-1")
    );
    assert!(check_request("junk").is_err());
    assert!(ca.sign_device("junk", "dev-2", now).is_err());
    key(&req.key_pem).unwrap();
    assert!(certs("no pem here").is_err());
}
