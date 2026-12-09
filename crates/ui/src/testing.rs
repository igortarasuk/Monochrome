pub(crate) mod ca;
pub(crate) mod geometry;

use iced::Task;
use iced::futures::StreamExt;
use iced_test::runtime::{Action, task};

pub(crate) fn drain<T: Send + 'static>(t: Task<T>) -> Vec<T> {
    let Some(stream) = task::into_stream(t) else {
        return Vec::new();
    };
    iced::futures::executor::block_on(stream.collect::<Vec<_>>())
        .into_iter()
        .filter_map(|a| match a {
            Action::Output(m) => Some(m),
            _ => None,
        })
        .collect()
}

/// Whether the task quits the app. Other actions are dropped as they come, so a task that waits
/// on a window's answer ends instead of waiting for a window that is not there.
pub(crate) fn exits<T: Send + 'static>(t: Task<T>) -> bool {
    let Some(stream) = task::into_stream(t) else {
        return false;
    };
    let mut stream = std::pin::pin!(stream.any(|a| std::future::ready(matches!(a, Action::Exit))));
    iced::futures::executor::block_on(stream.as_mut())
}

/// What a task asked of the windows. The measurements are answered as they are asked, so a task
/// that waits on a window ends; other actions are dropped as they come.
#[derive(Debug, Default)]
pub(crate) struct Asked<T> {
    pub(crate) outputs: Vec<T>,
    pub(crate) sizes: usize,
    pub(crate) maximized: usize,
    pub(crate) closed: Vec<iced::window::Id>,
}

pub(crate) fn asked<T: Send + 'static>(t: Task<T>, size: iced::Size, maximized: bool) -> Asked<T> {
    use iced_test::runtime::window::Action as W;
    let mut out = Asked {
        outputs: Vec::new(),
        sizes: 0,
        maximized: 0,
        closed: Vec::new(),
    };
    let Some(mut stream) = task::into_stream(t) else {
        return out;
    };
    while let Some(action) = iced::futures::executor::block_on(stream.next()) {
        match action {
            Action::Output(m) => out.outputs.push(m),
            Action::Window(W::GetSize(_, tx)) => {
                out.sizes += 1;
                let _ = tx.send(size);
            }
            Action::Window(W::GetMaximized(_, tx)) => {
                out.maximized += 1;
                let _ = tx.send(maximized);
            }
            Action::Window(W::Close(id)) => out.closed.push(id),
            _ => {}
        }
    }
    out
}

/// A pool whose jobs in flight are counted, so a flow can wait until nothing is running.
pub(crate) fn counting_pool(
    handle: tokio::runtime::Handle,
) -> (
    crate::pool::Pool,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    (crate::pool::Pool::new(handle).counting(busy.clone()), busy)
}

/// A wiring with its own bus, as the shell hands them to a view.
pub(crate) fn wired(
    wiring: crate::wiring::AgentWiring,
) -> (crate::wiring::AgentWiring, mono_core::events::Bus) {
    (wiring, mono_core::events::Bus::new())
}

/// Ties to an empty wiring on a pool whose runtime runs no thread of its own: for specs that end
/// sessions and have nothing to publish.
pub(crate) fn idle_ties() -> crate::wiring::Ties {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let pool = crate::pool::Pool::new(rt.handle().clone());
    std::mem::forget(rt);
    crate::wiring::Ties {
        wiring: wiring(),
        bus: mono_core::events::Bus::new(),
        pool,
    }
}

/// Whether an event that `want` accepts is waiting on the receiver.
pub(crate) fn heard(
    rx: &mut tokio::sync::broadcast::Receiver<mono_core::events::Event>,
    want: impl Fn(&mono_core::events::Event) -> bool,
) -> bool {
    use tokio::sync::broadcast::error::TryRecvError;
    loop {
        match rx.try_recv() {
            Ok(e) if want(&e) => return true,
            Ok(_) | Err(TryRecvError::Lagged(_)) => {}
            Err(_) => return false,
        }
    }
}

pub(crate) fn load_fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut fonts = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap();
        let icons = [crate::icons::FONT, crate::icons::ui::FONT];
        for f in crate::theme::FONTS.into_iter().chain(icons) {
            fonts.load_font(f.into());
        }
    });
}

pub(crate) fn settings() -> iced::Settings {
    load_fonts();
    iced::Settings {
        default_font: crate::theme::ui_font(),
        ..Default::default()
    }
}

pub(crate) fn ph(icon: crate::icons::ui::Ui) -> String {
    icon.glyph().to_string()
}

pub(crate) fn simulator<'a, M>(el: impl Into<iced::Element<'a, M>>) -> iced_test::Simulator<'a, M> {
    iced_test::Simulator::with_settings(settings(), el)
}

pub(crate) fn put(path: impl AsRef<std::path::Path>, bytes: impl AsRef<[u8]>) {
    use std::io::Write;
    std::fs::File::create(path)
        .unwrap()
        .write_all(bytes.as_ref())
        .unwrap();
}

#[cfg(target_os = "linux")]
pub(crate) fn proc_state(pid: u32) -> Option<String> {
    let stat = read(format!("/proc/{pid}/stat"))?;
    stat.rsplit(')').next().map(|r| r.trim_start().to_owned())
}

#[cfg(target_os = "macos")]
pub(crate) fn proc_state(pid: u32) -> Option<String> {
    let ps = mono_core::process::Program::new("/bin/ps");
    let argv = ["-o", "stat=", "-p", &pid.to_string()];
    let out = ps.run(
        std::path::Path::new("/"),
        &argv,
        std::time::Duration::from_secs(5),
    );
    let state = String::from_utf8_lossy(&out.ok()?.stdout).trim().to_owned();
    (!state.is_empty()).then_some(state)
}

pub(crate) fn read(path: impl AsRef<std::path::Path>) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

pub(crate) fn editor_model(rel: &str, text: &str) -> mono_core::editor::EditorModel {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    put(&path, text);
    let mut m = mono_core::editor::EditorModel::load(&path, rel).unwrap();
    if let Some(job) = m.parse_job(0..60) {
        m.parsed(job.run());
    }
    m
}

/// A search path that holds git, for the jobs that look it up instead of reading `PATH`.
pub(crate) fn git_search() -> std::ffi::OsString {
    let git = mono_git::run::Git::locate().expect("git on PATH");
    git.binary
        .parent()
        .expect("a directory")
        .as_os_str()
        .to_owned()
}

/// A wiring whose launch finds git, for the views whose jobs look it up.
pub(crate) fn wiring() -> crate::wiring::AgentWiring {
    crate::wiring::AgentWiring::default().with_launch(mono_core::environment::Launch {
        path: Some(git_search()),
        ..Default::default()
    })
}

/// A `Trust` whose jobs find git.
pub(crate) fn trust() -> crate::wiring::Trust {
    crate::wiring::Trust {
        git_path: git_search(),
        ..crate::wiring::Trust::default()
    }
}

pub(crate) fn isolated_git(home: &std::path::Path) -> mono_git::run::Git {
    let mut git = mono_git::run::Git::locate()
        .expect("git on PATH")
        .with_env("HOME", home)
        .with_env("XDG_CONFIG_HOME", home)
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_EDITOR", "true");
    for (k, v) in [
        ("GIT_AUTHOR_NAME", "Acme Dev"),
        ("GIT_AUTHOR_EMAIL", "dev@example.com"),
        ("GIT_COMMITTER_NAME", "Acme Dev"),
        ("GIT_COMMITTER_EMAIL", "dev@example.com"),
    ] {
        git = git.with_env(k, v);
    }
    git
}

pub(crate) fn failing_git(home: &std::path::Path, refused: &str) -> mono_git::run::Git {
    use std::os::unix::fs::PermissionsExt;
    let mut git = isolated_git(home);
    let script = home.join("failing-git");
    let real = git.binary.display().to_string();
    put(
        &script,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do\n  [ \"$a\" = '{refused}' ] && exit 1\ndone\nexec '{real}' \"$@\"\n"
        ),
    );
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    git.binary = script;
    git
}

pub(crate) fn temp_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let (repo, home) = (dir.path().join("repo"), dir.path().join("home"));
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let git = isolated_git(&home);
    let g = |argv: &[&str]| {
        if let Err(e) = git.raw(&repo, argv, std::time::Duration::from_secs(30)) {
            panic!("{argv:?}: {e}");
        }
    };
    g(&["init", "-q", "-b", "main"]);
    put(repo.join("a.txt"), "one\ntwo\nthree\n");
    put(repo.join("README.md"), "# acme\n");
    put(repo.join("src/lib.rs"), "pub fn f() {}\n");
    g(&["add", "-A"]);
    g(&["commit", "-q", "-m", "base"]);
    g(&["tag", "v1"]);
    g(&["branch", "feat"]);
    put(repo.join("a.txt"), "one\n2\nthree\nfour\n");
    put(repo.join("new.txt"), "n\n");
    dir
}

pub(crate) fn scroll<'a, M: Clone + 'a>(
    el: iced::Element<'a, M>,
    size: iced::Size,
    at: iced::Point,
) -> Vec<M> {
    use iced::mouse::{Event, ScrollDelta};
    let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, el);
    ui.point_at(at);
    let _ = ui.simulate([iced::Event::Mouse(Event::WheelScrolled {
        delta: ScrollDelta::Lines { x: 0.0, y: -5.0 },
    })]);
    ui.into_messages().collect()
}

pub(crate) fn pick_below<M>(ui: &mut iced_test::Simulator<'_, M>, at: iced::Point, drop: f32) {
    use iced::mouse::{Button, Event};
    let step = |ui: &mut iced_test::Simulator<'_, M>, position: iced::Point| {
        ui.point_at(position);
        let _ = ui.simulate([
            iced::Event::Mouse(Event::CursorMoved { position }),
            iced::Event::Mouse(Event::ButtonPressed(Button::Left)),
            iced::Event::Mouse(Event::ButtonReleased(Button::Left)),
        ]);
    };
    step(ui, at);
    step(ui, iced::Point::new(at.x, at.y + drop));
}

pub(crate) fn corrupt_settings(path: &std::path::Path) {
    let store = mono_core::store::Store::open(path).unwrap();
    for (setting, json) in [
        (mono_core::settings::Setting::GitBinary, "5"),
        (mono_core::settings::Setting::Theme, "\"neon\""),
    ] {
        setting.plant(store.conn(), json).unwrap();
    }
}

pub(crate) fn corrupt_registry(path: &std::path::Path) {
    let store = mono_core::store::Store::open(path).unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO repo (id, path, name, default_branch) VALUES ('nope', '/x', 'x', 'main')",
            [],
        )
        .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_runs_futures_and_batches() {
        let t = Task::batch([Task::done(1), Task::future(async { 2 })]);
        let mut got = drain(t);
        got.sort_unstable();
        assert_eq!(got, [1, 2]);
        assert!(drain(Task::<u8>::none()).is_empty());
        assert!(drain(iced::widget::operation::focus::<u8>("x")).is_empty());
    }

    #[test]
    fn a_wheel_over_a_long_list_reports_its_viewport() {
        let list = crate::widgets::virtual_list::VirtualList::rows("t");
        let el = list.view(
            100,
            |ix| crate::theme::Look::DEFAULT.text(ix.to_string()).into(),
            Some,
        );
        let got = scroll(
            el,
            iced::Size::new(200.0, 100.0),
            iced::Point::new(50.0, 50.0),
        );
        assert!(got.iter().any(Option::is_some), "{}", got.len());
    }
}
