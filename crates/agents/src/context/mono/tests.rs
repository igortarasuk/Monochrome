use super::*;

fn brief(files: usize) -> Brief {
    Brief {
        name: "Laya".into(),
        soul: "# Who\nReviews every change twice.".into(),
        memory_dir: Some("/home/acme/.monos/laya".into()),
        files: (0..files).map(|i| format!("note-{i:03}.md")).collect(),
    }
}

#[test]
fn the_block_names_the_mono_its_soul_and_its_memory_files() {
    let text = block(&brief(2));
    let want = "## Mono: Laya\n\\# Who\nReviews every change twice.\n\n\
                ## Memory\n- directory: /home/acme/.monos/laya\n\
                - note-000.md\n- note-001.md";
    assert_eq!(text, want);
}

#[test]
fn an_empty_mono_says_none_and_the_base_follows_it() {
    let b = Brief {
        name: "Ops".into(),
        ..Brief::default()
    };
    let text = prepend(&b, Some("## Task\nx".into()));
    assert_eq!(
        text,
        "## Mono: Ops\nnone\n\n## Memory\n- directory: none\n\n## Task\nx"
    );
    assert_eq!(prepend(&b, None), block(&b));
}

#[test]
fn a_long_soul_is_clipped_and_many_files_shorten_within_the_cap() {
    let mut b = brief(500);
    b.soul = "word ".repeat(1_000);
    let text = block(&b);
    assert!(text.chars().count() <= CAP, "{}", text.chars().count());
    assert!(text.contains('…'), "the soul is clipped");
    assert!(text.contains("- directory: /home/acme/.monos/laya"));
    assert!(text.contains("more"), "the list says what it dropped");
}

#[test]
fn a_secret_in_the_soul_is_masked() {
    let mut b = brief(0);
    b.soul = format!("deploy with token={}", "hunter2".repeat(2));
    assert!(!block(&b).contains("hunter2"));
}

#[test]
fn memory_files_are_sorted_files_and_a_missing_dir_says_so() {
    let dir = tempfile::tempdir().unwrap();
    for f in ["b.md", "a.md"] {
        std::fs::write(dir.path().join(f), "x").unwrap();
    }
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    assert_eq!(memory_files(dir.path()).unwrap(), ["a.md", "b.md"]);
    let missing = dir.path().join("none");
    assert!(memory_files(&missing).unwrap_err().contains("none"));
}
