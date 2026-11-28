#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
use criterion::{Criterion, criterion_group, criterion_main};
use mono_git::graph::layout;
use mono_git::parse::log::Commit;
use std::hint::black_box;
use time::OffsetDateTime;

fn commit(id: String, parents: Vec<String>) -> Commit {
    Commit {
        id,
        parents,
        author: "a".into(),
        time: OffsetDateTime::UNIX_EPOCH,
        subject: String::new(),
        refs: Vec::new(),
    }
}

fn synthetic(n: usize) -> Vec<Commit> {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = move |m: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % u64::try_from(m).unwrap()).unwrap()
    };
    let name = |i: usize| format!("c{i}");
    let mut out = vec![commit(name(0), vec![])];
    let mut heads = vec![0usize];
    for i in 1..n {
        let k = rnd(heads.len());
        let roll = rnd(10);
        if roll == 0 {
            out.push(commit(name(i), vec![name(heads[k])]));
            heads.push(i);
        } else if roll == 1 && heads.len() > 1 {
            let j = (k + 1 + rnd(heads.len() - 1)) % heads.len();
            out.push(commit(name(i), vec![name(heads[k]), name(heads[j])]));
            heads[k] = i;
            heads.swap_remove(j);
        } else {
            out.push(commit(name(i), vec![name(heads[k])]));
            heads[k] = i;
        }
    }
    out.reverse();
    out
}

fn bench(c: &mut Criterion) {
    let commits = synthetic(5_000);
    c.bench_function("layout_5k", |b| b.iter(|| layout(black_box(&commits))));
}

criterion_group!(benches, bench);
criterion_main!(benches);
