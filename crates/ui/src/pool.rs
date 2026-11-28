use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use iced::Task;
use tokio::runtime::Handle;

/// The one way the UI runs work off its thread: blocking jobs on the runtime's blocking pool.
/// The second field counts jobs in flight; the test harness sets it, production leaves it empty.
#[derive(Clone)]
pub(crate) struct Pool(pub Handle, Option<Arc<AtomicUsize>>);

/// Requests of one kind, keyed by a number that only grows (a repository generation). Entering a
/// newer key makes every older job of the lane that has not started yet skip its work.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lane(Arc<AtomicU64>);

impl Lane {
    pub(crate) fn enter(&self, key: u64) {
        self.0.fetch_max(key, Ordering::Relaxed);
    }

    pub(crate) fn token(&self, key: u64) -> Stale {
        Stale(self.clone(), key)
    }
}

/// What a running job asks between its steps: has its lane been given a newer key since the job
/// was issued? One atomic load. A job that sees `now` returns `None`, which sends no message, like
/// a job skipped before it started; a step already running is not interrupted.
#[derive(Clone, Debug)]
pub(crate) struct Stale(Lane, u64);

impl Stale {
    pub(crate) fn now(&self) -> bool {
        (self.0).0.load(Ordering::Relaxed) > self.1
    }
}

struct InFlight(Arc<AtomicUsize>);

impl InFlight {
    fn enter(count: Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Pool {
    pub(crate) fn new(handle: Handle) -> Self {
        Self(handle, None)
    }

    #[cfg(test)]
    pub(crate) fn counting(self, in_flight: Arc<AtomicUsize>) -> Self {
        Self(self.0, Some(in_flight))
    }

    /// `None` when the job panicked or the runtime is gone.
    pub(crate) fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> impl Future<Output = Option<T>> + Send + 'static {
        let counted = self.1.clone().map(InFlight::enter);
        let job = self.0.spawn_blocking(f);
        async move {
            let result = job.await.ok();
            drop(counted);
            result
        }
    }

    /// A job nobody waits for. It still counts as in flight while it runs.
    pub(crate) fn detach(&self, f: impl FnOnce() + Send + 'static) {
        self.0.spawn(self.run(f));
    }

    pub(crate) fn sleep(
        &self,
        d: std::time::Duration,
    ) -> impl Future<Output = ()> + Send + 'static {
        let timer = self.0.spawn(async move { tokio::time::sleep(d).await });
        async move {
            let _ = timer.await;
        }
    }

    pub(crate) fn task<T: Send + 'static, M: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(Option<T>) -> M + Send + 'static,
    ) -> Task<M> {
        Task::perform(self.run(f), done)
    }

    /// Like `task`, for a request that a newer one of the same lane replaces. A job whose key is
    /// already superseded when its turn comes does not run and sends no message. A running job
    /// gets a `Stale` token; one that loops or shells out more than once checks it between steps
    /// and returns `None` to stop, which also sends no message. A job that finished is not
    /// touched: the model's own generation check decides what a late result is worth.
    pub(crate) fn task_in<T: Send + 'static, M: Send + 'static>(
        &self,
        lane: &Lane,
        key: u64,
        f: impl FnOnce(&Stale) -> Option<T> + Send + 'static,
        done: impl FnOnce(Option<T>) -> M + Send + 'static,
    ) -> Task<M> {
        lane.enter(key);
        let stale = lane.token(key);
        let job = self.run(move || if stale.now() { None } else { f(&stale) });
        Task::perform(job, move |ran| match ran {
            Some(None) => None,
            other => Some(done(other.flatten())),
        })
        .and_then(Task::done)
    }
}

impl fmt::Debug for Pool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pool")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::testing::drain;

    fn runtime() -> tokio::runtime::Runtime {
        runtime_of(512)
    }

    fn runtime_of(blocking: usize) -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(blocking)
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn a_pool_runs_jobs_off_the_caller() {
        let rt = runtime();
        let pool = Pool::new(rt.handle().clone());
        assert_eq!(format!("{pool:?}"), "Pool");
        let job = pool.run(|| 41 + 1);
        let (tx, rx) = mpsc::channel();
        rt.spawn(async move { tx.send(job.await).unwrap() });
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Some(42));
    }

    #[test]
    fn a_panicking_job_is_none() {
        let rt = runtime();
        let pool = Pool::new(rt.handle().clone());
        let got = drain(pool.task(|| -> u8 { panic!("job") }, |r| r));
        assert_eq!(got, [None]);
    }

    #[test]
    fn a_pool_sleep_resolves_when_polled_outside_tokio() {
        let rt = runtime();
        let wait = Pool::new(rt.handle().clone()).sleep(Duration::from_millis(5));
        let done = std::thread::spawn(move || iced::futures::executor::block_on(wait));
        assert!(
            done.join().is_ok(),
            "the wait resolved without a reactor here"
        );
    }

    #[test]
    fn the_injected_counter_is_up_while_a_job_is_in_flight() {
        let rt = runtime();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let pool = Pool::new(rt.handle().clone()).counting(in_flight.clone());
        let task = pool.task(|| 1, |r| r);
        assert_eq!(in_flight.load(Ordering::SeqCst), 1);
        assert_eq!(drain(task), [Some(1)]);
        assert_eq!(in_flight.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_job_superseded_before_it_starts_does_not_run() {
        let rt = runtime_of(1);
        let pool = Pool::new(rt.handle().clone());
        let lane = Lane::default();
        let (hold, release) = mpsc::channel::<()>();
        let blocker = pool.run(move || release.recv().ok());
        let ran = Arc::new(AtomicUsize::new(0));
        let r = ran.clone();
        let old = pool.task_in(
            &lane,
            1,
            move |_| Some(r.fetch_add(1, Ordering::SeqCst)),
            |r| r.is_some(),
        );
        let r = ran.clone();
        let new = pool.task_in(
            &lane,
            2,
            move |_| Some(r.fetch_add(1, Ordering::SeqCst)),
            |r| r.is_some(),
        );
        drop((hold, blocker));
        assert_eq!(drain(old), Vec::<bool>::new());
        assert_eq!(drain(new), [true]);
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_job_of_the_same_or_a_later_key_runs() {
        let rt = runtime();
        let pool = Pool::new(rt.handle().clone());
        let lane = Lane::default();
        assert_eq!(
            drain(pool.task_in(&lane, 3, |_| Some('a'), |r| r)),
            [Some('a')]
        );
        assert_eq!(
            drain(pool.task_in(&lane, 3, |_| Some('b'), |r| r)),
            [Some('b')]
        );
        assert_eq!(
            drain(pool.task_in(&lane, 2, |_| Some('c'), |r| r)),
            Vec::<Option<char>>::new()
        );
    }

    #[test]
    fn the_token_flips_when_a_newer_key_is_issued() {
        let lane = Lane::default();
        lane.enter(4);
        let token = lane.token(4);
        assert!(!token.now(), "the newest key is not stale");
        lane.enter(4);
        assert!(!token.now(), "the same key again is not newer");
        lane.enter(5);
        assert!(token.now());
        lane.enter(2);
        assert!(token.now(), "a lane never goes back");
        assert!(!lane.token(5).now());
    }

    #[test]
    fn a_job_that_sees_a_newer_key_stops_and_sends_nothing() {
        let rt = runtime();
        let pool = Pool::new(rt.handle().clone());
        let lane = Lane::default();
        let (started, running) = mpsc::channel::<()>();
        let (go, wait) = mpsc::channel::<()>();
        let steps = Arc::new(AtomicUsize::new(0));
        let counted = steps.clone();
        let old = pool.task_in(
            &lane,
            1,
            move |stale| {
                counted.fetch_add(1, Ordering::SeqCst);
                started.send(()).ok()?;
                wait.recv().ok()?;
                if stale.now() {
                    return None;
                }
                counted.fetch_add(1, Ordering::SeqCst);
                Some(1)
            },
            |r| r,
        );
        let handle = std::thread::spawn(move || drain(old));
        running.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(drain(pool.task_in(&lane, 2, |_| Some(2), |r| r)), [Some(2)]);
        go.send(()).unwrap();
        assert_eq!(handle.join().unwrap(), Vec::<Option<i32>>::new());
        assert_eq!(steps.load(Ordering::SeqCst), 1, "the second step never ran");
    }

    #[test]
    fn a_job_that_checks_while_it_is_the_newest_finishes() {
        let rt = runtime();
        let pool = Pool::new(rt.handle().clone());
        let lane = Lane::default();
        let task = pool.task_in(&lane, 1, |s| (!s.now()).then_some('x'), |r| r);
        assert_eq!(drain(task), [Some('x')]);
    }

    #[test]
    fn a_panic_in_a_lane_is_still_a_message() {
        let rt = runtime();
        let pool = Pool::new(rt.handle().clone());
        let got = drain(pool.task_in(
            &Lane::default(),
            1,
            |_| -> Option<u8> { panic!("job") },
            |r| r,
        ));
        assert_eq!(got, [None]);
    }
}
