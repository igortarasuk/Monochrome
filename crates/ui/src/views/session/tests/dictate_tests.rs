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

#[test]
fn the_microphone_is_in_the_message_box_only_with_a_speech_server() {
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
            .any(|m| matches!(m, Msg::Dictate(t) if *t == id)),
        "{sent:?}"
    );
}

#[test]
fn a_dictation_records_then_puts_the_heard_text_into_the_message_box() {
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
    settle(&mut v, &c, vec![Msg::Dictate(id)]);
    assert!(matches!(v.dictation(id), Dictation::Recording(_)));
    pid_of(dir.path());
    let mut sim = crate::testing::simulator(v.view(Look::DEFAULT));
    sim.find(d::RECORDING).unwrap();
    sim.click(ph(Ui::StopCircle).as_str()).unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        sent.iter()
            .any(|m| matches!(m, Msg::Dictate(t) if *t == id)),
        "{sent:?}"
    );
    settle(&mut v, &c, vec![Msg::Dictate(id)]);
    assert!(matches!(v.dictation(id), Dictation::Idle));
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
fn escape_while_recording_cancels_without_asking_the_server() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = PathBuf::from("/");
    let c = ctx(&pool, &root);
    let dir = tempfile::tempdir().unwrap();
    let (mut v, id) = seated(Vec::new());
    with_recorder(&mut v, dir.path());
    v.wiring.set_speech(Some("http://127.0.0.1:9".into()));
    settle(&mut v, &c, vec![Msg::Dictate(id)]);
    let pid = pid_of(dir.path());
    settle(&mut v, &c, vec![Msg::Escape(id)]);
    assert!(matches!(v.dictation(id), Dictation::Idle));
    let until = Instant::now() + std::time::Duration::from_secs(5);
    while Path::new(&format!("/proc/{pid}")).exists() && Instant::now() < until {
        std::thread::yield_now();
    }
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "the recorder is stopped"
    );
    assert_eq!(v.composer_text(id).unwrap_or_default(), "");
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
    settle(&mut v, &c, vec![Msg::Dictate(id)]);
    assert!(said(&v, id).is_empty(), "no server set: nothing happens");
    v.wiring.set_speech(Some("http://127.0.0.1:8178".into()));
    settle(&mut v, &c, vec![Msg::Dictate(id)]);
    assert!(matches!(v.dictation(id), Dictation::Idle));
    settle(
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

#[test]
fn a_recorder_that_starts_after_a_cancel_is_stopped_at_once() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = PathBuf::from("/");
    let c = ctx(&pool, &root);
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join(mono_agents::speech::RECORDER);
    std::fs::write(&bin, FAKE).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (mut v, id) = seated(Vec::new());
    v.wiring.set_speech(Some("http://127.0.0.1:8178".into()));
    let out = dir.path().join("late.wav");
    let rec = mono_agents::speech::Recorder::start(&bin, &out).unwrap();
    let pid = pid_of(dir.path());
    settle(
        &mut v,
        &c,
        vec![Msg::DictateStarted(id, Ok(Shared::new(rec)))],
    );
    assert!(matches!(v.dictation(id), Dictation::Idle));
    let until = Instant::now() + std::time::Duration::from_secs(5);
    while Path::new(&format!("/proc/{pid}")).exists() && Instant::now() < until {
        std::thread::yield_now();
    }
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
}
