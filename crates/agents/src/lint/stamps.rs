use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Tool;
use super::modules;
use super::scan::concerns;

type Stamp = (u64, Option<SystemTime>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stamps(BTreeMap<PathBuf, Stamp>);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    Some((meta.len(), meta.modified().ok()))
}

impl Stamps {
    pub fn take(root: &Path) -> Self {
        let mut out = BTreeMap::new();
        for dir in modules::walk(root) {
            for name in &dir.files {
                let rel = dir.rel.join(name);
                if !Tool::ALL.into_iter().any(|t| concerns(t, &rel)) {
                    continue;
                }
                if let Some(s) = stamp(&root.join(&rel)) {
                    out.insert(rel, s);
                }
            }
        }
        Self(out)
    }

    pub fn changed(&self, now: &Stamps) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = now
            .0
            .iter()
            .filter(|(p, s)| self.0.get(*p) != Some(*s))
            .map(|(p, _)| p.clone())
            .chain(self.0.keys().filter(|p| !now.0.contains_key(*p)).cloned())
            .collect();
        out.sort();
        out
    }

    pub fn refresh(&mut self, root: &Path, files: &[PathBuf]) {
        for rel in files {
            match stamp(&root.join(rel)) {
                Some(s) => self.0.insert(rel.clone(), s),
                None => self.0.remove(rel),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn only_lint_files_are_stamped_and_changes_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        put(root, "site.yml", "- hosts: all\n");
        put(root, "main.tf", "");
        put(root, "README.md", "x");
        put(root, "svc/a.go", "package a\n");
        let before = Stamps::take(root);
        assert_eq!(before.0.len(), 3, "README.md is no lint file");
        assert!(before.changed(&Stamps::take(root)).is_empty());
        put(root, "site.yml", "- hosts: web\n  gather_facts: false\n");
        std::fs::remove_file(root.join("main.tf")).unwrap();
        put(root, "svc/b.go", "package a\n");
        let now = Stamps::take(root);
        let want: Vec<PathBuf> = ["main.tf", "site.yml", "svc/b.go"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(before.changed(&now), want);
    }

    #[test]
    fn refresh_records_a_file_as_it_is_and_drops_a_gone_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        put(root, "a.yml", "a: 1\n");
        put(root, "b.yml", "b: 1\n");
        let mut held = Stamps::take(root);
        put(root, "a.yml", "a: 22\n");
        std::fs::remove_file(root.join("b.yml")).unwrap();
        held.refresh(root, &["a.yml".into(), "b.yml".into()]);
        assert!(held.changed(&Stamps::take(root)).is_empty());
        assert_eq!(held, Stamps::take(root));
    }
}
