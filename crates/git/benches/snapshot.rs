#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
#[path = "../tests/common/mod.rs"]
mod common;

use criterion::{Criterion, criterion_group, criterion_main};
use mono_git::snapshot::snapshot;

fn bench(c: &mut Criterion) {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let git = common::isolated_git(home.path());
    common::init(&git, repo.path());
    for d in 0..100 {
        let dir = repo.path().join(format!("d{d}"));
        std::fs::create_dir(&dir).unwrap();
        for f in 0..100 {
            std::fs::write(dir.join(format!("f{f}.txt")), format!("{d} {f}\n")).unwrap();
        }
    }
    common::commit_all(&git, repo.path(), "init");
    for i in 0..40 {
        let p = repo.path().join(format!("d{i}/f{i}.txt"));
        std::fs::write(p, "changed\n").unwrap();
    }
    for i in 0..10 {
        std::fs::write(repo.path().join(format!("untracked{i}.txt")), "u\n").unwrap();
    }
    snapshot(&git, repo.path(), 1).unwrap();

    c.bench_function("snapshot 10k files 50 changes", |b| {
        b.iter(|| snapshot(&git, repo.path(), 1).unwrap());
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
