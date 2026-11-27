use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 4;
const MAX_DIRS: usize = 5000;
const MAX_MODULES: usize = 20;
const PLAYBOOK_PEEK: u64 = 64 * 1024;
const SKIPPED: [&str; 3] = ["vendor", "node_modules", "target"];

pub(crate) struct Dir {
    pub rel: PathBuf,
    pub files: Vec<String>,
}

pub(crate) fn walk(root: &Path) -> Vec<Dir> {
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::from([(PathBuf::new(), 0usize)]);
    while let Some((rel, depth)) = queue.pop_front() {
        if out.len() >= MAX_DIRS {
            break;
        }
        let Ok(entries) = std::fs::read_dir(root.join(&rel)) else {
            continue;
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_file() {
                files.push(name);
            } else if kind.is_dir()
                && depth < MAX_DEPTH
                && !name.starts_with('.')
                && !SKIPPED.contains(&name.as_str())
            {
                queue.push_back((rel.join(&name), depth + 1));
            }
        }
        files.sort();
        out.push(Dir { rel, files });
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

pub fn go_modules(root: &Path) -> Vec<PathBuf> {
    modules_in(&walk(root))
}

pub(crate) fn modules_in(dirs: &[Dir]) -> Vec<PathBuf> {
    dirs.iter()
        .filter(|d| d.files.iter().any(|f| f == "go.mod"))
        .map(|d| d.rel.clone())
        .take(MAX_MODULES)
        .collect()
}

pub(crate) fn is_playbook(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::new();
    if file.take(PLAYBOOK_PEEK).read_to_end(&mut head).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.lines().filter(|l| {
        let t = l.trim();
        !t.is_empty() && !t.starts_with('#') && t != "---"
    });
    if !lines.next().is_some_and(|first| first.starts_with("- ")) {
        return false;
    }
    text.lines()
        .any(|l| l.starts_with("- hosts:") || l.starts_with("  hosts:"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn rels(found: &[PathBuf]) -> Vec<&str> {
        found.iter().map(|p| p.to_str().unwrap()).collect()
    }

    #[test]
    fn modules_are_found_sorted_with_the_root_first() {
        let dir = tempfile::tempdir().unwrap();
        for m in ["go.mod", "svc/b/go.mod", "svc/a/go.mod", "tools/go.mod"] {
            touch(dir.path(), m, "module x\n");
        }
        touch(dir.path(), "docs/readme.md", "");
        let found = go_modules(dir.path());
        assert_eq!(rels(&found), ["", "svc/a", "svc/b", "tools"]);
    }

    #[test]
    fn vendor_node_modules_target_and_hidden_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["vendor/x", "node_modules/y", "target/z", ".hidden/w", "ok"] {
            touch(dir.path(), &format!("{d}/go.mod"), "");
        }
        assert_eq!(rels(&go_modules(dir.path())), ["ok"]);
    }

    #[test]
    fn depth_is_limited_to_four_levels() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a/b/c/d/go.mod", "");
        touch(dir.path(), "a/b/c/d/e/go.mod", "");
        assert_eq!(rels(&go_modules(dir.path())), ["a/b/c/d"]);
    }

    #[test]
    fn at_most_twenty_modules_are_returned_in_sorted_order() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..30 {
            touch(dir.path(), &format!("m{i:02}/go.mod"), "");
        }
        let found = go_modules(dir.path());
        assert_eq!(found.len(), 20);
        assert_eq!(found[0], Path::new("m00"));
        assert_eq!(found[19], Path::new("m19"));
    }

    #[test]
    fn a_missing_root_and_a_repo_without_modules_give_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(go_modules(&dir.path().join("absent")).is_empty());
        touch(dir.path(), "main.tf", "");
        assert!(go_modules(dir.path()).is_empty());
    }

    #[test]
    fn linked_directories_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "real/go.mod", "");
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
        assert_eq!(rels(&go_modules(dir.path())), ["real"]);
    }

    #[test]
    fn walk_lists_files_per_directory() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "main.tf", "");
        touch(dir.path(), "mod/x.tf", "");
        let dirs = walk(dir.path());
        assert_eq!(dirs.len(), 2);
        assert_eq!(dirs[0].files, ["main.tf"]);
        assert_eq!(dirs[1].rel, Path::new("mod"));
    }

    #[test]
    fn a_play_is_recognised_by_its_hosts_line() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "site.yml", "---\n- name: x\n  hosts: all\n");
        touch(dir.path(), "top.yml", "- hosts: web\n  tasks: []\n");
        touch(dir.path(), "compose.yml", "services:\n  db: {}\n");
        assert!(is_playbook(&dir.path().join("site.yml")));
        assert!(is_playbook(&dir.path().join("top.yml")));
        assert!(!is_playbook(&dir.path().join("compose.yml")));
        touch(
            dir.path(),
            "ingress.yml",
            "spec:\n  tls:\n  - hosts:\n    - a.example.com\n",
        );
        touch(
            dir.path(),
            "inventory.yml",
            "all:\n  hosts:\n    web1: {}\n",
        );
        touch(
            dir.path(),
            "list.yml",
            "- name: x\n  tls:\n    hosts: [a]\n",
        );
        touch(
            dir.path(),
            "commented.yml",
            "# note\n---\n- name: p\n  hosts: all\n",
        );
        assert!(!is_playbook(&dir.path().join("ingress.yml")));
        assert!(!is_playbook(&dir.path().join("inventory.yml")));
        assert!(!is_playbook(&dir.path().join("list.yml")));
        assert!(is_playbook(&dir.path().join("commented.yml")));
        assert!(!is_playbook(&dir.path().join("absent.yml")));
    }
}
