use super::*;
use crate::transcript::fixture;
use serde_json::Value;
use std::collections::HashSet;

const PROJECT: &str = "/home/alice/acme";

fn index(files: &Value) -> Vec<String> {
    files
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| !f["isDir"].as_bool().unwrap())
        .map(|f| f["relative"].as_str().unwrap().to_string())
        .collect()
}

fn project_case(case: &Value) -> bool {
    let input = &case["input"];
    let mocks = &input["mocks"];
    let files = if input["files"].is_null() {
        &mocks["projectIndex"]
    } else {
        &input["files"]
    };
    let cwd = Path::new(input["cwd"].as_str().unwrap());
    let path = Path::new(input["path"].as_str().unwrap());
    in_project_index(index(files), cwd, path)
}

#[test]
fn fixture_cases() {
    let cases = fixture::cases("file_refs");
    let mut covered = 0;
    let skipped = [
        "project index is listed once for two checks within the cache window",
        "outside the project: asks the disk probe",
        "index listing fails: result is unknown",
    ];
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("present.txt");
    std::fs::write(&file, "x").unwrap();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        if skipped.contains(&name) {
            continue;
        }
        let input = &case["input"];
        let want = &case["expected"];
        match input["fn"].as_str().unwrap() {
            "projectHasFile" | "fileReferenceExists" => {
                assert_eq!(project_case(case), want.as_bool().unwrap(), "{name}");
            }
            "renderInlineCode" => render_case(input, want, name),
            "path_is_file" => {
                let target = match input["target"].as_str().unwrap() {
                    "existing file, absolute" => file.clone(),
                    "existing directory, absolute" => dir.path().to_path_buf(),
                    "absolute path to a missing file" => dir.path().join("missing.txt"),
                    other => PathBuf::from(other),
                };
                assert_eq!(is_file(&target), want.as_bool().unwrap(), "{name}");
            }
            other => panic!("unknown fn {other}"),
        }
        covered += 1;
    }
    assert_eq!(covered + skipped.len(), cases.len());
}

fn render_case(input: &Value, want: &Value, name: &str) {
    let cwd = Path::new(input["cwd"].as_str().unwrap());
    let missing = input["missingSuffix"].as_str().unwrap();
    let cands = candidates(input["text"].as_str().unwrap());
    let links = resolve(&cands, cwd, |p| !p.to_string_lossy().ends_with(missing));
    for (shown, result) in want.as_object().unwrap() {
        let link = links
            .iter()
            .find(|l| input["text"].as_str().unwrap()[l.start..l.end] == **shown);
        assert_eq!(
            link.is_some(),
            result["link"].as_bool().unwrap(),
            "{name} {shown}"
        );
        if let Some(link) = link {
            let opens = result["clickOpens"].as_array().unwrap();
            assert_eq!(link.path.to_str().unwrap(), opens[0].as_str().unwrap());
            assert_eq!(link.line, None);
        }
    }
}

#[test]
fn skipped_cache_and_ipc_cases_are_named_in_the_fixture() {
    let names: Vec<String> = fixture::cases("file_refs")
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("project index is listed once"))
    );
    assert!(names.contains(&"index listing fails: result is unknown".to_string()));
}

#[test]
fn candidates_only_from_inline_code_with_offsets() {
    let text = "See src/a.rs and `src/b.rs:12:3` or `x y.rs`.";
    let got = candidates(text);
    assert_eq!(got.len(), 1);
    let c = &got[0];
    assert_eq!(&text[c.start..c.end], "src/b.rs:12:3");
    assert_eq!(
        (c.path.as_str(), c.line, c.column),
        ("src/b.rs", Some(12), Some(3))
    );
}

#[test]
fn fenced_code_is_not_a_candidate() {
    assert!(candidates("```\n`a.rs`\n```\n").is_empty());
    assert!(candidates("").is_empty());
}

#[test]
fn location_suffixes() {
    assert_eq!(split_location("a.rs"), ("a.rs", None, None));
    assert_eq!(split_location("a.rs:7"), ("a.rs", Some(7), None));
    assert_eq!(split_location("a.rs:7:9"), ("a.rs", Some(7), Some(9)));
    assert_eq!(split_location("a.rs#L12"), ("a.rs", Some(12), None));
    assert_eq!(split_location("a.rs#Lx"), ("a.rs#Lx", None, None));
    assert_eq!(split_location("a.rs:1:2:3"), ("a.rs:1", Some(2), Some(3)));
    assert_eq!(split_location("a.rs:"), ("a.rs:", None, None));
}

#[test]
fn reference_shapes() {
    let ok = |s: &str| parse_reference(s).is_some();
    assert!(ok("Makefile"));
    assert!(ok(".gitignore"));
    assert!(ok("a/b/c.tsx"));
    assert!(ok("~/notes.md"));
    assert!(ok("C:\\x\\y.txt"));
    assert!(ok("C:/x/y.txt"));
    assert!(ok("src/lib.rs#L10"));
    assert!(!ok(""));
    assert!(!ok("noext"));
    assert!(!ok("v1.2.3"));
    assert!(!ok("a b.rs"));
    assert!(!ok("https://example.com/a.html"));
    assert!(!ok("mailto:a@example.com"));
    assert!(!ok("std::fmt"));
    assert!(!ok("a.verylongextension"));
    assert!(!ok("dir/"));
    assert!(!ok(&format!("{}.rs", "a".repeat(241))));
    assert!(ok(&format!("{}.rs", "a".repeat(230))));
}

#[test]
fn file_name_rules() {
    assert!(is_file_name("a.b"));
    assert!(is_file_name("a_b-c+d@e.json"));
    assert!(is_file_name("Dockerfile"));
    assert!(!is_file_name(".hidden"));
    assert!(!is_file_name("a."));
    assert!(!is_file_name("a.b1"));
    assert!(!is_file_name("a*.rs"));
    assert!(!is_file_name(""));
}

#[test]
fn rooted_paths_stay_as_written() {
    assert!(is_rooted("/etc/a.yml"));
    assert!(is_rooted("~/a.yml"));
    assert!(is_rooted("D:\\a.yml"));
    assert!(!is_rooted("a/b.yml"));
    assert!(!is_rooted("~a.yml"));
    assert!(!is_rooted("D:a"));
    assert_eq!(
        resolve_path("/etc/a", Path::new(PROJECT)),
        PathBuf::from("/etc/a")
    );
    assert_eq!(
        resolve_path("a/b", Path::new(PROJECT)),
        Path::new(PROJECT).join("a/b")
    );
}

#[test]
fn only_existing_paths_link() {
    let text = "`a.rs` `b.rs:4` `~/c.rs` `https://x.test/d.rs`";
    let known: HashSet<PathBuf> = [Path::new(PROJECT).join("b.rs"), PathBuf::from("~/c.rs")].into();
    let links = resolve(&candidates(text), Path::new(PROJECT), |p| known.contains(p));
    let got: Vec<(&Path, Option<u32>)> = links.iter().map(|l| (l.path.as_path(), l.line)).collect();
    assert_eq!(
        got,
        [
            (known_path("b.rs").as_path(), Some(4)),
            (Path::new("~/c.rs"), None)
        ]
    );
}

fn known_path(rel: &str) -> PathBuf {
    Path::new(PROJECT).join(rel)
}

#[test]
fn index_match_needs_a_segment_boundary_and_the_project() {
    let files = ["roles/db/vars/vault.yml", "x/ovault.yml"];
    let p = Path::new(PROJECT);
    assert!(in_project_index(files, p, &p.join("vault.yml")));
    assert!(in_project_index(files, p, &p.join("db/vars/vault.yml")));
    assert!(!in_project_index(files, p, &p.join("ault.yml")));
    assert!(!in_project_index(files, p, Path::new("/etc/vault.yml")));
    assert!(!in_project_index(Vec::<String>::new(), p, &p.join("a")));
}

#[test]
fn is_file_rejects_probe_edge_cases() {
    assert!(!is_file(Path::new("")));
    assert!(!is_file(Path::new("relative.txt")));
    assert!(!is_file(&PathBuf::from(format!("/{}", "a".repeat(5000)))));
}
