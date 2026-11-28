use super::*;

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
async fn a_tenant_command_without_a_joined_profile_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = Command::Members {
        dir: dir.path().to_owned(),
        tenant: "team:acme".into(),
    };
    let e = tenant(&cmd).await.unwrap_err().to_string();
    assert!(e.contains("not joined"), "{e}");
    assert!(
        tenant(&Command::Status {
            dir: dir.path().to_owned()
        })
        .await
        .is_err()
    );
}
