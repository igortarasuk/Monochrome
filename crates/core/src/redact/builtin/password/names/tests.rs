use super::*;
use crate::redact::builtin::password::{find, password_like};

const SYMBOLS: &str = include_str!("../../../../../../../tests/fixtures/redact/rust-symbols.txt");
const MR_FIXTURES: [&str; 3] = [
    include_str!("../../../../../../../tests/fixtures/ci/glab_ci_get_branch.json"),
    include_str!("../../../../../../../tests/fixtures/forge/glab_mr_list_branch_merged.json"),
    include_str!("../../../../../../../tests/fixtures/forge/glab_mr_view_merged.json"),
];

#[test]
fn captured_rust_symbols_are_names_not_passwords() {
    assert!(SYMBOLS.lines().count() >= 6);
    for w in SYMBOLS.lines() {
        assert!(mangled(w), "{w}");
        assert!(!password_like(w), "{w}");
    }
    assert!(!mangled("Qmzr8241kxtwplv307ab9"));
    assert!(!mangled("qmzr&*Kxtwplo4ve;u31%*"));
}

#[test]
fn captured_merge_request_references_are_not_passwords() {
    for text in MR_FIXTURES {
        assert!(text.contains("acme/widget!2"));
        assert!(find(text).is_empty());
    }
    assert!(reference("acme/widget!2"));
    assert!(reference("acme/widget#41"));
    assert!(!reference("acme/widget!x2"));
    assert!(!reference("a/b/widgetxx!2"), "paths are another rule");
}

#[test]
fn pins_versions_addresses_and_revisions_are_names() {
    for w in [
        "acme-tool@2.0.0-rc.1+Build5",
        "typescript-lib@^5.4.5",
        "arboard@=3.7.0",
        "foo-pkg@npm:bar-pkg@1.2.3",
        "=0.104.0-alpha.8",
        "^1.2.3-Beta.1",
        "acme/cc-skills-golang@golang-viper-x2",
        "w1-plan@session-0badcafe",
        "T1-subagents@session-0badcafe",
        "aS6a-mask-0badcafe0badcafe",
        "agent-sweep-0000000000000000",
        "+0123456789abcdef0123456789abcdef01234567",
        "HEAD~1:deny.toml",
        "HEAD~1:scripts/check.sh",
        "projects?membership=true&per_page=20",
        "projects?simple=true&per_page=8&order_by=last_activity_at",
    ] {
        assert!(named(w), "{w}");
        assert!(!password_like(w), "{w}");
    }
}

#[test]
fn passwords_near_the_name_shapes_stay_found() {
    for w in [
        "qmzr&*Kxtwplo4ve;u31%*",
        "Hunter2-Admin!x",
        "Qx7mKp2@pLw9zzAbc",
        "hunter2@fake-2026!",
        "pw@1.2!Kx9Zq-fake",
        "acme?token=Qx7mKp2pLw9z!A",
        "Kx9mQ2zLp4Wt-a1b2c3d4",
        "Summer-2026@Welcome-Home-1a2b3c4d",
        "Hello3world5apple7bananas",
        "callback?code=4f9a8b7c6d5e4f3a2b1c",
        "callback?sid=Ab12Cd34Ef56Gh78",
    ] {
        assert!(!named(w), "{w}");
        assert!(password_like(w), "{w}");
    }
}
