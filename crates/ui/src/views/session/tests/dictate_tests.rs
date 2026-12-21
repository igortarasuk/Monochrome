use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;

use super::*;
use crate::views::session::dictate::{self as d, Dictation};
use crate::views::session::transcript::Entry;

const HEARD: &[u8] = include_bytes!("../../../../../../tests/fixtures/whisper/inference.json");
const FAKE: &str = r#"#!/bin/sh
out=""
for a in "$@"; do out="$a"; done
trap 'printf "RIFF%064d" 0 > "$out"; exit 1' INT
echo $$ > "$out.pid"
while :; do sleep 0.02; done
"#;

fn said(v: &SessionView, id: TabId) -> Vec<String> {
    let (entries, _) = v.model.agent(id).unwrap().transcript.input();
    entries
        .iter()
        .filter_map(|e| match &**e {
            Entry::Note(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn whisper_once(status: u16, body: &'static [u8]) -> (String, std::thread::JoinHandle<Vec<u8>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = stream.read(&mut chunk).unwrap();
            got.extend_from_slice(&chunk[..n]);
            let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") else {
                assert!(n > 0, "the request ended inside its head");
                continue;
            };
            let head = String::from_utf8_lossy(&got[..end]).to_ascii_lowercase();
            let want: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map_or(0, |v| v.trim().parse().unwrap());
            if got.len() >= end + 4 + want || n == 0 {
                break;
            }
        }
        let head = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        got
    });
    (address, served)
}

fn with_recorder(v: &mut SessionView, dir: &Path) {
    let bin = dir.join(mono_agents::speech::RECORDER);
    std::fs::write(&bin, FAKE).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    v.wiring.launch.path = Some(dir.as_os_str().to_owned());
    v.wiring.launch.runtime_dir = Some(dir.as_os_str().to_owned());
}

fn pid_of(dir: &Path) -> String {
    let until = Instant::now() + std::time::Duration::from_secs(5);
    while Instant::now() < until {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".wav.pid")
                && let Ok(t) = std::fs::read_to_string(e.path())
                && t.ends_with('\n')
            {
                return t.trim().to_owned();
            }
        }
        std::thread::yield_now();
    }
    panic!("the recorder never started");
}

fn settle_untimed(v: &mut SessionView, c: &Ctx<'_>, msgs: Vec<Msg>) {
    let mut queue: std::collections::VecDeque<Msg> = msgs.into();
    while let Some(m) = queue.pop_front() {
        if matches!(m, Msg::DictateTick(_)) {
            continue;
        }
        queue.extend(drain(v.update(m, c)));
    }
}

#[cfg(target_os = "linux")]
fn gone(pid: &str) -> bool {
    let until = Instant::now() + std::time::Duration::from_secs(5);
    while Path::new(&format!("/proc/{pid}")).exists() && Instant::now() < until {
        std::thread::yield_now();
    }
    !Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(target_os = "linux")]
fn no_recorder_from(dir: &Path) -> bool {
    let mark = dir.to_string_lossy().into_owned();
    let alive = || {
        std::fs::read_dir("/proc").unwrap().flatten().any(|e| {
            std::fs::read(e.path().join("cmdline"))
                .is_ok_and(|c| String::from_utf8_lossy(&c).contains(&mark))
        })
    };
    let until = Instant::now() + std::time::Duration::from_secs(5);
    while alive() && Instant::now() < until {
        std::thread::yield_now();
    }
    !alive()
}

#[test]
fn pressing_the_microphone_starts_a_dictation_only_with_a_speech_server() {
    let (v, id) = seated(Vec::new());
    let mut sim = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(sim.find(ph(Ui::Microphone).as_str()).is_err());
    drop(sim);
    v.wiring.set_speech(Some("http://127.0.0.1:8178".into()));
    let mut sim = crate::testing::simulator(v.view(Look::DEFAULT));
    sim.click(ph(Ui::Microphone).as_str()).unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        sent.iter()
            .any(|m| matches!(m, Msg::DictateDown(t) if *t == id)),
        "{sent:?}"
    );
}

#[test]
fn ctrl_space_in_a_focused_message_box_starts_a_dictation_when_a_server_is_set() {
    use iced::keyboard::{Key, Modifiers};
    use iced::widget::text_editor::{Binding, KeyPress, Status};
    let kp = |key: Key, modifiers, focused: bool| KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: if focused {
            Status::Focused { is_hovered: false }
        } else {
            Status::Active
        },
    };
    let space = Key::Named(iced::keyboard::key::Named::Space);
    assert!(matches!(
        view::dictate_key(3, true, &kp(space.clone(), Modifiers::CTRL, true)),
        Some(Binding::Custom(Msg::DictateDown(3)))
    ));
    assert!(view::dictate_key(3, false, &kp(space.clone(), Modifiers::CTRL, true)).is_none());
    assert!(view::dictate_key(3, true, &kp(space.clone(), Modifiers::empty(), true)).is_none());
    assert!(
        view::dictate_key(
            3,
            true,
            &kp(space.clone(), Modifiers::CTRL | Modifiers::SHIFT, true)
        )
        .is_none()
    );
    assert!(view::dictate_key(3, true, &kp(space, Modifiers::CTRL, false)).is_none());
}

#[test]
fn holding_records_with_a_running_clock_and_releasing_puts_the_heard_text_in() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = PathBuf::from("/");
    let c = ctx(&pool, &root);
    let dir = tempfile::tempdir().unwrap();
    let (address, served) = whisper_once(200, HEARD);
    let (mut v, id) = seated(Vec::new());
    with_recorder(&mut v, dir.path());
    v.wiring.set_speech(Some(address));
    v.put_prompt(id, "check the proxies");
    settle_untimed(&mut v, &c, vec![Msg::DictateDown(id), Msg::DictateDown(id)]);
    assert!(matches!(v.dictation(id), Dictation::Recording { .. }));
    assert_eq!(v.holding(), Some(id));
    pid_of(dir.path());
    let ticked = drain(v.update(Msg::DictateTick(id), &c));
    assert!(
        matches!(ticked[..], [Msg::DictateTick(t)] if t == id),
        "{ticked:?}"
    );
    settle_untimed(&mut v, &c, vec![Msg::DictateUp(id)]);
    assert!(matches!(v.dictation(id), Dictation::Idle));
    assert_eq!(v.holding(), None);
    assert!(
        drain(v.update(Msg::DictateTick(id), &c)).is_empty(),
        "the clock stops"
    );
    assert_eq!(
        v.composer_text(id).unwrap(),
        "check the proxies\n\nAnd so, my fellow Americans, ask not what your country can do for you, ask what you can do for your country."
    );
    let request = String::from_utf8_lossy(&served.join().unwrap()).into_owned();
    assert!(request.starts_with("POST /inference "), "{request}");
    assert!(request.contains(&format!("RIFF{:064}", 0)), "{request}");
    let left: Vec<PathBuf> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn the_clock_reads_minutes_and_seconds_of_the_recording() {
    assert_eq!(
        d::recording_line(std::time::Duration::from_millis(67_900)),
        "● 1:07 · release to insert · Esc cancels"
    );
    assert!(d::recording_line(std::time::Duration::ZERO).starts_with("● 0:00 "));
}

#[test]
#[cfg(target_os = "linux")]
fn escape_while_holding_cancels_without_asking_the_server() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = PathBuf::from("/");
    let c = ctx(&pool, &root);
    let dir = tempfile::tempdir().unwrap();
    let (mut v, id) = seated(Vec::new());
    with_recorder(&mut v, dir.path());
    v.wiring.set_speech(Some("http://127.0.0.1:9".into()));
    settle_untimed(&mut v, &c, vec![Msg::DictateDown(id)]);
    let pid = pid_of(dir.path());
    settle_untimed(&mut v, &c, vec![Msg::Escape(id), Msg::DictateUp(id)]);
    assert!(matches!(v.dictation(id), Dictation::Idle));
    assert!(gone(&pid), "the recorder is stopped");
    assert_eq!(v.composer_text(id).unwrap_or_default(), "");
    assert!(said(&v, id).is_empty(), "{:?}", said(&v, id));
}

#[test]
#[cfg(target_os = "linux")]
fn a_release_before_the_recorder_started_drops_the_recording() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = PathBuf::from("/");
    let c = ctx(&pool, &root);
    let dir = tempfile::tempdir().unwrap();
    let (mut v, id) = seated(Vec::new());
    with_recorder(&mut v, dir.path());
    v.wiring.set_speech(Some("http://127.0.0.1:9".into()));
    let starting = v.update(Msg::DictateDown(id), &c);
    let _ = drain(v.update(Msg::DictateUp(id), &c));
    assert_eq!(v.holding(), None, "a released hold is not held");
    settle_untimed(&mut v, &c, drain(starting));
    assert!(matches!(v.dictation(id), Dictation::Idle));
    assert!(no_recorder_from(dir.path()), "the late recorder is stopped");
    assert!(said(&v, id).is_empty(), "{:?}", said(&v, id));
}

#[test]
fn a_missing_recorder_or_a_failed_or_silent_dictation_says_so_in_the_session() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = PathBuf::from("/");
    let c = ctx(&pool, &root);
    let empty = tempfile::tempdir().unwrap();
    let (mut v, id) = seated(Vec::new());
    v.wiring.launch.path = Some(empty.path().as_os_str().to_owned());
    settle_untimed(&mut v, &c, vec![Msg::DictateDown(id), Msg::DictateUp(id)]);
    assert!(said(&v, id).is_empty(), "no server set: nothing happens");
    v.wiring.set_speech(Some("http://127.0.0.1:8178".into()));
    settle_untimed(&mut v, &c, vec![Msg::DictateDown(id)]);
    assert!(matches!(v.dictation(id), Dictation::Idle));
    settle_untimed(
        &mut v,
        &c,
        vec![
            Msg::Dictated(id, Ok(String::new())),
            Msg::Dictated(id, Err("/inference answered 400: Invalid request".into())),
        ],
    );
    assert_eq!(
        said(&v, id),
        [
            format!("Dictation: {}", d::NO_RECORDER),
            d::HEARD_NOTHING.to_owned(),
            "Dictation failed: /inference answered 400: Invalid request".to_owned(),
        ]
    );
}
