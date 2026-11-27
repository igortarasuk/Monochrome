use std::fs;

use mono_core::domain::{RepoId, SkillSource};
use mono_core::store::{skill_review, skills};

use mono_core::store::skill_review::Answer;

use super::*;
use crate::skills::materialise;
use crate::skills::tests::{commit_all, fixture};

#[test]
fn pin_moves_sources_to_head_and_drops_gone_and_keeps_foreign_ones() {
    let f = fixture();
    let mut k = f.add_skill("deploy", "b", &["ci.yml", "my file.md"]);
    let foreign = SkillSource {
        repo: RepoId::new(),
        path: "ci.yml".into(),
        blob: "abc".into(),
    };
    k.sources.push(foreign.clone());
    fs::write(f.dir.path().join("ci.yml"), "stages: [test]\n").unwrap();
    fs::remove_file(f.dir.path().join("my file.md")).unwrap();
    commit_all(&f.git, f.dir.path());
    let pinned = pin(&f.git, &f.repo, &k).unwrap();
    assert_eq!(pinned.sources.len(), 2);
    assert_eq!(pinned.sources[0].blob, f.blob("ci.yml"));
    assert_eq!(pinned.sources[1], foreign);
}

#[test]
fn mark_reviewed_freshens_a_stale_skill_at_head() {
    let f = fixture();
    let k = f.add_skill("deploy", "b", &["ci.yml"]);
    skills::set_stale(f.store.conn(), k.id, true).unwrap();
    fs::write(f.dir.path().join("ci.yml"), "stages: [test]\n").unwrap();
    commit_all(&f.git, f.dir.path());
    let changed = mark_reviewed(&f.git, &f.store, &f.repo, k.id, "edited").unwrap();
    assert_eq!(changed, Answer::Changed);
    assert_eq!(
        mark_reviewed(&f.git, &f.store, &f.repo, k.id, "b").unwrap(),
        Answer::Done
    );
    let now = skills::get(f.store.conn(), k.id).unwrap().unwrap();
    assert!(!now.stale);
    assert_eq!(now.sources[0].blob, f.blob("ci.yml"));
    let review = skill_review::get(f.store.conn(), k.id).unwrap();
    assert!(review.reviewed_at.is_some());
    let gone = mark_reviewed(&f.git, &f.store, &f.repo, SkillId::new(), "b").unwrap();
    assert_eq!(gone, Answer::Gone);
}

#[test]
fn materialised_compares_the_file_and_delete_leaves_files_to_the_next_export() {
    let f = fixture();
    let k = f.add_skill("deploy", "b", &["ci.yml"]);
    assert!(!is_materialised(f.dir.path(), &k));
    materialise(&f.git, &f.store, f.dir.path(), f.repo.id).unwrap();
    assert!(is_materialised(f.dir.path(), &k));
    let mut edited = k.clone();
    edited.body = "other".into();
    assert!(!is_materialised(f.dir.path(), &edited));
    assert!(delete(&f.store, k.id).unwrap());
    assert!(f.skill_file("deploy").exists(), "a delete writes no file");
    assert!(!delete(&f.store, k.id).unwrap());
    materialise(&f.git, &f.store, f.dir.path(), f.repo.id).unwrap();
    assert!(
        !f.skill_file("deploy").exists(),
        "the next export by hand drops it"
    );
}

#[test]
fn head_blobs_name_each_path_once_and_gone_ones_as_none() {
    let f = fixture();
    let a = f.add_skill("a", "b", &["ci.yml"]);
    let mut b = f.add_skill("b", "b", &["ci.yml"]);
    b.sources.push(SkillSource {
        repo: f.repo.id,
        path: "gone.txt".into(),
        blob: "abc".into(),
    });
    let at = head_blobs(&f.git, &f.repo, &[a, b]).unwrap();
    assert_eq!(at.len(), 2);
    assert_eq!(at["ci.yml"], Some(f.blob("ci.yml")));
    assert_eq!(at["gone.txt"], None);
    assert!(head_blobs(&f.git, &f.repo, &[]).unwrap().is_empty());
}

#[test]
fn a_proposal_survives_the_stale_check_and_stays_out_of_the_cache() {
    let f = fixture();
    let mut k = f.add_skill("deploy", "b", &["ci.yml"]);
    skills::delete(f.store.conn(), k.id).unwrap();
    k.id = SkillId::new();
    skill_review::insert_draft(f.store.conn(), &k, None).unwrap();
    skills::set_stale(f.store.conn(), k.id, true).unwrap();
    let bus = mono_core::events::Bus::new();
    crate::skills::check(&f.git, &f.store, &bus, &f.repo, 1).unwrap();
    assert!(!skills::get(f.store.conn(), k.id).unwrap().unwrap().stale);
    assert!(skill_review::get(f.store.conn(), k.id).unwrap().proposed);
    materialise(&f.git, &f.store, f.dir.path(), f.repo.id).unwrap();
    assert!(!f.skill_file("deploy").exists(), "a proposal is not cached");
    mark_reviewed(&f.git, &f.store, &f.repo, k.id, "b").unwrap();
    materialise(&f.git, &f.store, f.dir.path(), f.repo.id).unwrap();
    assert!(f.skill_file("deploy").exists(), "accepted, then cached");
}

#[test]
fn an_unsafe_name_is_never_materialised() {
    let f = fixture();
    let mut k = f.add_skill("deploy", "b", &["ci.yml"]);
    k.name = "../deploy".into();
    assert!(!is_materialised(f.dir.path(), &k));
}
