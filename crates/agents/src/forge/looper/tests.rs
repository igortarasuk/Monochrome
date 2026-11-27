#![allow(
    clippy::disallowed_methods,
    reason = "tokio::test blocks on its runtime"
)]

use std::sync::mpsc;

use super::*;

const WAIT: Duration = Duration::from_secs(20);

fn spawned(bus: &Bus, repo: RepoId) -> (Handle, mpsc::Receiver<bool>) {
    let (tx, rx) = mpsc::channel();
    let run = move |(): &mut (), _: RepoId, forced: bool| {
        let _ = tx.send(forced);
    };
    let hour = Duration::from_secs(3600);
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = spawn_loop(bus, vec![repo], hour, hour, cancel, (), run);
    (handle, rx)
}

#[tokio::test(flavor = "current_thread")]
async fn a_change_seen_before_the_first_tick_is_covered_by_the_forced_run() {
    for round in 0..64 {
        let bus = Bus::new();
        let repo = RepoId::new();
        let (handle, rx) = spawned(&bus, repo);
        bus.publish(Event::RepoChanged {
            repo,
            generation: 1,
        });
        let first = tokio::task::spawn_blocking(move || rx.recv_timeout(WAIT));
        let first = first.await.unwrap().unwrap();
        assert!(first, "round {round}: the first run was not the forced one");
        handle.stop();
        handle.join().await;
    }
}
