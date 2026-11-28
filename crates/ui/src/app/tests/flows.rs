mod audit;
mod changes;
mod editor;
mod env;
mod history;
mod wrap;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use iced::futures::Stream;
use iced_test::runtime::{Action as Run, task};
use iced_test::selector::{Bounded, Selector};
use tokio::sync::broadcast::error::TryRecvError;

use super::*;

const WINDOW: Size = Size::new(1920.0, 1080.0);

const ASKS: usize = 20;
const MAX_STEPS: usize = 4000;

const DEADLINE: Duration = Duration::from_secs(30);

pub(super) struct Fixture {
    dir: tempfile::TempDir,
    pub(super) git: mono_git::run::Git,
}

impl Fixture {
    fn new() -> Self {
        let dir = crate::testing::temp_repo();
        let git = crate::testing::isolated_git(&dir.path().join("home"));
        let f = Self { dir, git };
        for (k, v) in [
            ("user.name", "Acme Dev"),
            ("user.email", "dev@example.com"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            f.git(&["config", k, v]);
        }
        f
    }

    pub(super) fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("m.db")
    }

    pub(super) fn git(&self, argv: &[&str]) -> String {
        match self.git.raw(&self.repo(), argv, Duration::from_secs(30)) {
            Ok(out) => String::from_utf8_lossy(&out.stdout).trim().to_owned(),
            Err(e) => panic!("{argv:?}: {e}"),
        }
    }

    pub(super) fn write(&self, rel: &str, text: impl AsRef<[u8]>) {
        crate::testing::put(self.repo().join(rel), text);
    }

    pub(super) fn read(&self, rel: &str) -> Option<String> {
        crate::testing::read(self.repo().join(rel))
    }

    fn settings(&self) {
        let db = self.db();
        let settings = mono_core::settings::Settings::open_at(&db).unwrap();
        let mut general = mono_core::settings::GeneralSettings::load(&settings).unwrap();
        general.editor = "/bin/true".into();
        general.save(&settings).unwrap();
        let key = mono_core::settings::Setting::ForgeRefreshSecs;
        settings
            .write(
                &mono_core::settings::Scope::Global,
                key,
                &key.parse("0").unwrap(),
            )
            .unwrap();
    }
}

struct Flag {
    woken: AtomicBool,
    tx: mpsc::Sender<()>,
}

impl Wake for Flag {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.woken.store(true, Ordering::SeqCst);
        let _ = self.tx.send(());
    }
}

type Running = Pin<Box<dyn Stream<Item = Run<Message>>>>;

struct Job {
    stream: Running,
    flag: Arc<Flag>,
    waker: Waker,
}

pub(super) struct Flow {
    pub(super) app: App,
    pub(super) fx: Fixture,
    pub(super) id: RepoId,
    pub(super) seen: Vec<Message>,
    pub(super) fake: mono_agents::harness::fake::FakeHarness,
    queue: VecDeque<Message>,
    jobs: Vec<Job>,
    bus: tokio::sync::broadcast::Receiver<Event>,
    wake_tx: mpsc::Sender<()>,
    wake_rx: mpsc::Receiver<()>,
    busy: Arc<AtomicUsize>,
    rt: tokio::runtime::Runtime,
}

impl Flow {
    pub(super) fn start(prepare: impl FnOnce(&Fixture)) -> Self {
        let fx = Fixture::new();
        prepare(&fx);
        fx.settings();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (pool, busy) = crate::testing::counting_pool(rt.handle().clone());
        let bus = Bus::new();
        let (wake_tx, wake_rx) = mpsc::channel();
        let rx = bus.subscribe();
        spawn_bus_waker(&bus, wake_tx.clone());
        let (mut app, boot) = App::boot(Config {
            paths: vec![fx.repo()],
            db: Some(fx.db()),
            bus,
            agents: crate::wiring::AgentWiring::default(),
            pool,
            zone: mono_core::zone::LocalZone::utc(),
        });
        app.runners = Arc::new(|forge: mono_agents::forge::Forge| {
            Err(mono_agents::forge::Error::MissingTool(forge.tool()))
        });
        let mut flow = Self {
            app,
            fx,
            id: RepoId::new(),
            seen: Vec::new(),
            fake: mono_agents::harness::fake::FakeHarness::replay(Vec::new()),
            queue: VecDeque::new(),
            jobs: Vec::new(),
            bus: rx,
            wake_tx,
            wake_rx,
            busy,
            rt,
        };
        flow.spawn(boot);
        flow.until("the project is opened", |f| {
            f.app.rail.model.selected().is_some()
                && f.app.projects.len() == 1
                && f.app.selected().is_some_and(|v| v.model.latest() >= 1)
        });
        flow.id = flow.app.rail.model.selected().unwrap();
        flow.fake_agent();
        flow.settle();
        flow
    }

    fn fake_agent(&mut self) {
        let id = self.id;
        let pool = self.app.pool.clone();
        let v = self.app.projects.get_mut(&id).unwrap();
        let own = std::mem::replace(
            v,
            RepoView::new(
                id,
                String::new(),
                "/".into(),
                None,
                pool,
                Bus::new(),
                crate::wiring::AgentWiring::default(),
            ),
        );
        *v = own
            .with_search_path("/nonexistent/bin".into())
            .with_sessions(Arc::new(self.fake.clone()), session::SessionEnv::default());
    }

    pub(super) fn project(&self) -> &RepoView {
        &self.app.projects[&self.id]
    }

    pub(super) fn model(&self) -> &repo_model::RepoModel {
        &self.project().model
    }

    fn spawn(&mut self, t: Task<Message>) {
        let Some(stream) = task::into_stream(t) else {
            return;
        };
        let flag = Arc::new(Flag {
            woken: AtomicBool::new(true),
            tx: self.wake_tx.clone(),
        });
        let waker = Waker::from(flag.clone());
        self.jobs.push(Job {
            stream,
            flag,
            waker,
        });
    }

    pub(super) fn send(&mut self, m: Message) {
        self.seen.push(m.clone());
        let _rt = self.rt.enter();
        let t = self.app.update(m);
        self.spawn(t);
    }

    pub(super) fn press(&mut self, m: Message) {
        self.send(m);
        self.settle();
    }

    pub(super) fn act(&mut self, m: impl Into<repo::Msg>) {
        self.press(Message::Project(self.id, m.into()));
    }

    pub(super) fn act_until_seen<M: Into<repo::Msg>>(
        &mut self,
        make: impl Fn(&Self) -> M,
        shown: &'static str,
    ) {
        for _ in 0..ASKS {
            let m = make(self);
            self.act(m);
            if self.sees(shown) {
                return;
            }
        }
        panic!("{shown}: a newer snapshot closed it every time");
    }

    fn poll_jobs(&mut self) -> bool {
        let mut moved = false;
        let mut i = 0;
        while i < self.jobs.len() {
            let job = &mut self.jobs[i];
            if !job.flag.woken.swap(false, Ordering::SeqCst) {
                i += 1;
                continue;
            }
            moved = true;
            let _rt = self.rt.enter();
            let mut cx = Context::from_waker(&job.waker);
            let ended = loop {
                match job.stream.as_mut().poll_next(&mut cx) {
                    Poll::Ready(Some(Run::Output(m))) => self.queue.push_back(m),
                    Poll::Ready(Some(_)) => {}
                    Poll::Ready(None) => break true,
                    Poll::Pending => break false,
                }
            };
            if ended {
                self.jobs.swap_remove(i);
            } else {
                i += 1;
            }
        }
        moved
    }

    fn take_events(&mut self) -> bool {
        let mut any = false;
        loop {
            match self.bus.try_recv() {
                Ok(e) => self.queue.push_back(Message::Bus(e)),
                Err(TryRecvError::Lagged(n)) => self.queue.push_back(Message::BusLagged(n)),
                Err(TryRecvError::Empty | TryRecvError::Closed) => return any,
            }
            any = true;
        }
    }

    fn step(&mut self, steps: &mut usize, what: &str) -> bool {
        while let Some(m) = self.queue.pop_front() {
            *steps += 1;
            assert!(
                *steps < MAX_STEPS,
                "{what}: no quiet point after {MAX_STEPS} messages; last {:?}",
                self.seen.last()
            );
            self.send(m);
        }
        let polled = self.poll_jobs();
        let events = self.take_events();
        !polled && !events && self.queue.is_empty() && self.busy.load(Ordering::SeqCst) == 0
    }

    fn wait(&self, deadline: Instant, what: &str) {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            self.wake_rx.recv_timeout(left).is_ok(),
            "{what}: nothing happened for {DEADLINE:?}; {} jobs running, {} streams open, last {:?}",
            self.busy.load(Ordering::SeqCst),
            self.jobs.len(),
            self.seen.last()
        );
    }

    pub(super) fn settle(&mut self) {
        let deadline = Instant::now() + DEADLINE;
        let mut steps = 0;
        while !self.step(&mut steps, "settle") {
            if self.busy.load(Ordering::SeqCst) > 0 && self.queue.is_empty() {
                self.wait(deadline, "settle");
            }
        }
    }

    pub(super) fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + DEADLINE;
        let mut steps = 0;
        loop {
            let quiet = self.step(&mut steps, what);
            if done(self) {
                return;
            }
            if quiet || self.queue.is_empty() {
                self.wait(deadline, what);
            }
        }
    }

    pub(super) fn step_until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + DEADLINE;
        let mut steps = 0;
        while !done(self) {
            if let Some(m) = self.queue.pop_front() {
                steps += 1;
                assert!(steps < MAX_STEPS, "{what}: not reached");
                self.send(m);
                continue;
            }
            if !self.poll_jobs() && !self.take_events() && self.queue.is_empty() {
                self.wait(deadline, what);
            }
        }
    }

    fn ui(&self) -> iced_test::Simulator<'_, Message> {
        iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, self.app.view())
    }

    pub(super) fn sees<S>(&self, target: S) -> bool
    where
        S: Selector + Send,
        S::Output: Clone + Send,
    {
        self.ui().find(target).is_ok()
    }

    pub(super) fn click<S>(&mut self, target: S)
    where
        S: Selector + Send + std::fmt::Debug,
        S::Output: Bounded + Clone + Send + Sync + 'static,
    {
        self.type_into(target, "");
    }

    pub(super) fn type_into<S>(&mut self, target: S, text: &str)
    where
        S: Selector + Send + std::fmt::Debug,
        S::Output: Bounded + Clone + Send + Sync + 'static,
    {
        let msgs: Vec<Message> = {
            let mut ui = self.ui();
            let name = format!("{target:?}");
            if let Err(e) = ui.click(target) {
                panic!("click {name}: {e}");
            }
            if !text.is_empty() {
                ui.typewrite(text);
            }
            ui.into_messages().collect()
        };
        for m in msgs {
            self.send(m);
        }
        self.settle();
    }
}

fn spawn_bus_waker(bus: &Bus, tx: mpsc::Sender<()>) {
    let mut rx = bus.subscribe();
    std::thread::spawn(move || {
        loop {
            match rx.blocking_recv() {
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    if tx.send(()).is_err() {
                        return;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

#[test]
fn flow_boots_the_real_app_on_a_real_repository_to_a_quiet_point() {
    let flow = Flow::start(|_| {});
    let snap = flow.model().snapshot.clone().unwrap();
    assert!(snap.untracked.contains(&"new.txt".to_owned()), "{snap:?}");
    assert!(flow.sees("Changes"));
    assert!(flow.sees("a.txt"));
    assert_eq!(flow.busy.load(Ordering::SeqCst), 0);
}
