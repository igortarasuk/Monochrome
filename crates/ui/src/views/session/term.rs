use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty::{self, Options, Shell};
use iced::futures::{Stream, stream};
use mono_agents::harness::pty::{foreground_group, kill_group};
use tokio::sync::watch;

use super::grid::{Cells, Exit, GridSnap, snapshot};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ShellSpec {
    pub(super) program: PathBuf,
    pub(super) args: Vec<String>,
    pub(super) cwd: PathBuf,
    pub(super) env: Vec<(String, String)>,
    pub(super) cells: Cells,
    pub(super) cell: (f32, f32),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Note {
    Wake,
    Reply(String),
    Code(Option<i32>),
    Exit,
    Input(Vec<u8>),
    Resize(Cells),
    Scroll(i32),
    ScrollTo(usize),
    Shutdown,
}

const GRACE: Duration = Duration::from_millis(500);
const KILLED_GRACE: Duration = Duration::from_secs(5);
pub(crate) const END_LIMIT: Duration = Duration::from_millis(5_500);

#[derive(Debug, Default)]
pub(crate) struct Ended {
    done: Mutex<bool>,
    cv: Condvar,
}

impl Ended {
    fn set(&self) {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.cv.notify_all();
    }

    pub(crate) fn wait(&self, limit: Duration) -> bool {
        let guard = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = self
            .cv
            .wait_timeout_while(guard, limit, |done| !*done)
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }
}

#[derive(Debug)]
pub(crate) struct TermHandle {
    tx: Sender<Note>,
    #[cfg(test)]
    pid: Option<u32>,
    ended: Arc<Ended>,
}

impl TermHandle {
    pub(super) fn input(&self, bytes: Vec<u8>) {
        let _ = self.tx.send(Note::Input(bytes));
    }

    pub(super) fn scroll(&self, lines: i32) {
        let _ = self.tx.send(Note::Scroll(lines));
    }

    pub(super) fn scroll_to(&self, offset: usize) {
        let _ = self.tx.send(Note::ScrollTo(offset));
    }

    pub(super) fn resize(&self, cells: Cells) {
        let _ = self.tx.send(Note::Resize(cells));
    }

    pub(super) fn kill(&self) {
        let _ = self.tx.send(Note::Shutdown);
    }

    pub(super) fn ended(&self) -> Arc<Ended> {
        self.ended.clone()
    }

    #[cfg(test)]
    pub(super) fn pid(&self) -> Option<u32> {
        self.pid
    }

    #[cfg(test)]
    pub(crate) fn probe() -> (Self, Receiver<Note>) {
        let (tx, rx) = channel();
        let ended = Arc::new(Ended::default());
        ended.set();
        (
            Self {
                tx,
                pid: None,
                ended,
            },
            rx,
        )
    }
}

impl Drop for TermHandle {
    fn drop(&mut self) {
        self.kill();
    }
}

#[derive(Clone)]
struct Listener(Sender<Note>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Some(note) = note_of(event) {
            let _ = self.0.send(note);
        }
    }
}

fn note_of(event: Event) -> Option<Note> {
    match event {
        Event::Wakeup => Some(Note::Wake),
        Event::PtyWrite(text) => Some(Note::Reply(text)),
        Event::ChildExit(status) => Some(Note::Code(status.code())),
        Event::Exit => Some(Note::Exit),
        _ => None,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a cell is a few pixels"
)]
fn window_size(cells: Cells, cell: (f32, f32)) -> WindowSize {
    WindowSize {
        num_lines: cells.rows,
        num_cols: cells.cols,
        cell_width: cell.0.max(1.0) as u16,
        cell_height: cell.1.max(1.0) as u16,
    }
}

#[derive(Debug)]
pub(crate) struct Started {
    pub(super) handle: TermHandle,
    pub(super) frames: watch::Receiver<Arc<GridSnap>>,
}

fn refuse(spec: &ShellSpec) -> Option<String> {
    if !spec.program.is_absolute() {
        return Some(format!(
            "{} is not an absolute path",
            spec.program.display()
        ));
    }
    if !spec.cwd.is_dir() {
        return Some(format!("{} is not a directory", spec.cwd.display()));
    }
    None
}

pub(super) fn start(spec: &ShellSpec, id: u64) -> Result<Started, String> {
    if let Some(why) = refuse(spec) {
        return Err(why);
    }
    let options = Options {
        shell: Some(Shell::new(
            spec.program.to_string_lossy().into_owned(),
            spec.args.clone(),
        )),
        working_directory: Some(spec.cwd.clone()),
        drain_on_exit: true,
        env: spec.env.iter().cloned().collect(),
    };
    let size = window_size(spec.cells, spec.cell);
    let pty = tty::new(&options, size, id).map_err(|e| format!("cannot start the shell: {e}"))?;
    let pid = pty.child().id();
    let master = pty.file().try_clone().ok();
    let (tx, rx) = channel();
    let listener = Listener(tx.clone());
    let term = Arc::new(FairMutex::new(Term::new(
        Config::default(),
        &spec.cells,
        listener.clone(),
    )));
    let event_loop = EventLoop::new(term.clone(), listener, pty, true, false)
        .map_err(|e| format!("cannot read the terminal: {e}"))?;
    let to_loop = event_loop.channel();
    let reader = event_loop.spawn();
    let (done_tx, done) = channel::<()>();
    let joiner = std::thread::Builder::new()
        .name(format!("term-{id}-reaper"))
        .spawn(move || {
            let _ = reader.join();
            let _ = done_tx.send(());
        });
    if let Err(e) = joiner {
        let _ = tx.send(Note::Shutdown);
        return Err(format!("cannot start the terminal thread: {:?}", e.kind()));
    }
    let ended = Arc::new(Ended::default());
    let first = Arc::new(snapshot(&term.lock(), None));
    let (frames_tx, mut frames) = watch::channel(first);
    frames.mark_changed();
    let cell = spec.cell;
    let w = Worker {
        term,
        to_loop,
        frames: frames_tx,
        cell,
    };
    let end = End {
        pid,
        master,
        done,
        ended: ended.clone(),
    };
    std::thread::Builder::new()
        .name(format!("term-{id}"))
        .spawn(move || {
            w.run(&rx);
            end.finish(&w);
        })
        .map_err(|e| {
            let _ = tx.send(Note::Shutdown);
            format!("cannot start the terminal thread: {:?}", e.kind())
        })?;
    Ok(Started {
        handle: TermHandle {
            tx,
            #[cfg(test)]
            pid: Some(pid),
            ended,
        },
        frames,
    })
}

struct Worker {
    term: Arc<FairMutex<Term<Listener>>>,
    to_loop: EventLoopSender,
    frames: watch::Sender<Arc<GridSnap>>,
    cell: (f32, f32),
}

impl Worker {
    fn run(&self, rx: &Receiver<Note>) {
        let mut code: Option<i32> = None;
        let mut exited: Option<Exit> = None;
        while let Ok(first) = rx.recv() {
            let mut dirty = false;
            let mut stop = false;
            for note in std::iter::once(first).chain(rx.try_iter()) {
                match note {
                    Note::Wake => dirty = true,
                    Note::Reply(text) => self.send(Msg::Input(Cow::Owned(text.into_bytes()))),
                    Note::Input(bytes) => {
                        dirty |= scroll(&mut self.term.lock(), Scroll::Bottom);
                        self.send(Msg::Input(Cow::Owned(bytes)));
                    }
                    Note::Scroll(lines) => {
                        dirty |= scroll(&mut self.term.lock(), Scroll::Delta(lines));
                    }
                    Note::ScrollTo(offset) => {
                        let mut term = self.term.lock();
                        let now = term.grid().display_offset();
                        let delta = i64::try_from(offset).unwrap_or(i64::MAX)
                            - i64::try_from(now).unwrap_or(0);
                        let delta = i32::try_from(delta).unwrap_or(0);
                        dirty |= scroll(&mut term, Scroll::Delta(delta));
                    }
                    Note::Resize(cells) => {
                        self.term.lock().resize(cells);
                        self.send(Msg::Resize(window_size(cells, self.cell)));
                        dirty = true;
                    }
                    Note::Code(c) => code = c,
                    Note::Exit => {
                        exited = Some(Exit(code));
                        dirty = true;
                        stop = true;
                    }
                    Note::Shutdown => stop = true,
                }
            }
            if dirty {
                let snap = snapshot(&self.term.lock(), exited);
                self.frames.send_replace(Arc::new(snap));
            }
            if stop {
                break;
            }
        }
    }

    fn send(&self, msg: Msg) {
        let _ = self.to_loop.send(msg);
    }
}

fn scroll<T: alacritty_terminal::event::EventListener>(term: &mut Term<T>, by: Scroll) -> bool {
    let before = term.grid().display_offset();
    term.scroll_display(by);
    term.grid().display_offset() != before
}

struct End {
    pid: u32,
    master: Option<std::fs::File>,
    done: Receiver<()>,
    ended: Arc<Ended>,
}

impl End {
    fn finish(self, w: &Worker) {
        let fg = self
            .master
            .as_ref()
            .and_then(|m| foreground_group(std::os::fd::AsFd::as_fd(m)));
        drop(self.master);
        w.send(Msg::Shutdown);
        if self.done.recv_timeout(GRACE).is_err() {
            kill_group(self.pid);
            if let Some(fg) = fg.filter(|g| *g != self.pid) {
                kill_group(fg);
            }
            let _ = self.done.recv_timeout(KILLED_GRACE);
        }
        self.ended.set();
    }
}

pub(super) fn frames(
    rx: watch::Receiver<Arc<GridSnap>>,
) -> impl Stream<Item = Arc<GridSnap>> + Send + 'static {
    stream::unfold(rx, |mut rx| async move {
        rx.changed().await.ok()?;
        let frame = rx.borrow_and_update().clone();
        Some((frame, rx))
    })
}

#[cfg(test)]
mod tests;
