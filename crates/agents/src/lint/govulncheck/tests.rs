use super::super::fixtures::{GOVULNCHECK_CLEAN, GOVULNCHECK_FINDINGS};
use super::*;

fn module(go_mod: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("go.mod"), go_mod).unwrap();
    dir
}

const WIDGET: &str = "module example.com/acme/widget\n\ngo 1.26.0\n";

#[test]
fn each_called_vulnerability_is_one_row_per_call_site_in_own_code() {
    let dir = module(WIDGET);
    let found = parse(GOVULNCHECK_FINDINGS, dir.path(), Path::new("")).unwrap();
    let mut rows: Vec<(&str, u32, Option<u32>)> = found
        .iter()
        .map(|d| (d.code.as_str(), d.line, d.col))
        .collect();
    rows.sort_unstable();
    assert_eq!(
        rows,
        [
            ("GO-2026-6089", 11, Some(31)),
            ("GO-2026-6611", 5, Some(2)),
            ("GO-2026-6611", 11, Some(31)),
            ("GO-2026-6611", 23, Some(13)),
        ]
    );
    assert!(
        found
            .iter()
            .all(|d| d.path == Path::new("cmd/widget/main.go")
                && d.severity == Severity::Error
                && d.tool == Tool::Govulncheck)
    );
}

#[test]
fn a_vulnerability_the_code_never_calls_is_not_shown() {
    let dir = module(WIDGET);
    let found = parse(GOVULNCHECK_FINDINGS, dir.path(), Path::new("")).unwrap();
    let text = String::from_utf8_lossy(GOVULNCHECK_FINDINGS);
    assert!(
        text.contains("\"osv\": \"GO-2022-1059\""),
        "the capture has it"
    );
    assert!(!found.iter().any(|d| d.code == "GO-2022-1059"));
}

#[test]
fn a_row_carries_the_summary_the_fix_and_the_link() {
    let dir = module(WIDGET);
    let found = parse(GOVULNCHECK_FINDINGS, dir.path(), Path::new("")).unwrap();
    let row = found.iter().find(|d| d.code == "GO-2026-6089").unwrap();
    assert_eq!(
        row.message,
        "Apply ReadHeaderTimeout when doing unencrypted HTTP/2 check in net/http; fixed in v1.26.6"
    );
    assert_eq!(
        row.url.as_deref(),
        Some("https://pkg.go.dev/vuln/GO-2026-6089")
    );
}

#[test]
fn a_nested_module_puts_its_rows_under_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("svc")).unwrap();
    std::fs::write(dir.path().join("svc/go.mod"), WIDGET).unwrap();
    let found = parse(GOVULNCHECK_FINDINGS, dir.path(), Path::new("svc")).unwrap();
    assert_eq!(found.len(), 4);
    assert!(
        found
            .iter()
            .all(|d| d.path == Path::new("svc/cmd/widget/main.go"))
    );
}

#[test]
fn a_module_checked_with_another_go_says_so_on_its_go_line() {
    let dir = module("module example.com/acme/gadget\n\ngo 1.25.5\n");
    let found = parse(GOVULNCHECK_CLEAN, dir.path(), Path::new("")).unwrap();
    assert_eq!(found.len(), 1);
    let note = &found[0];
    assert_eq!(
        (note.path.as_path(), note.line, note.severity),
        (Path::new("go.mod"), 3, Severity::Info)
    );
    assert_eq!(
        note.message,
        "the standard library was checked as go1.26.12, not go1.25.5; its findings for go1.25.5 may differ"
    );
}

#[test]
fn a_matching_go_or_toolchain_line_adds_no_note() {
    for go_mod in [
        "module example.com/acme/gadget\n\ngo 1.26.12\n",
        "module example.com/acme/gadget\n\ngo 1.25.0\n\ntoolchain go1.26.12\n",
    ] {
        let dir = module(go_mod);
        let found = parse(GOVULNCHECK_CLEAN, dir.path(), Path::new("")).unwrap();
        assert!(found.is_empty(), "{go_mod}: {found:?}");
    }
}

#[test]
fn no_output_is_an_error_not_a_clean_scan() {
    let dir = module(WIDGET);
    assert!(parse(b"", dir.path(), Path::new("")).is_err());
    assert!(parse(b"{\"config\": ", dir.path(), Path::new("")).is_err());
}
