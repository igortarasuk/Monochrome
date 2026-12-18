use std::io::{Read as _, Write as _};
use std::path::Path;

use super::*;
use crate::testing::drain;

const LOAD_OK: &[u8] = include_bytes!("../../../../../../tests/fixtures/whisper/load_ok.txt");
const LOAD_MISSING: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/whisper/load_missing.txt");

struct Rig {
    view: SpeechView,
    store: Arc<Settings>,
    home: tempfile::TempDir,
    _rt: tokio::runtime::Runtime,
}

impl Rig {
    fn new() -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let home = tempfile::tempdir().unwrap();
        let mut wiring = crate::testing::wiring();
        wiring.launch.home = Some(home.path().as_os_str().to_owned());
        let view = SpeechView::new(Pool::new(rt.handle().clone()), wiring);
        let store = Arc::new(Settings::new(
            mono_core::store::Store::open_in_memory().unwrap(),
        ));
        Self {
            view,
            store,
            home,
            _rt: rt,
        }
    }

    fn models(&self) -> std::path::PathBuf {
        self.home.path().join(".local/share/whisper/models")
    }

    fn touch(&self, name: &str) {
        std::fs::create_dir_all(self.models()).unwrap();
        std::fs::write(self.models().join(format!("ggml-{name}.bin")), b"model").unwrap();
    }

    fn send(&mut self, msg: Msg) {
        let mut queue = vec![msg];
        while let Some(m) = queue.pop() {
            queue.extend(drain(self.view.update(m, Some(self.store.clone()))));
        }
    }

    fn notice(&self) -> Option<(String, bool)> {
        self.view.notice.clone()
    }
}

fn whisper(replies: Vec<(u16, &'static [u8])>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in replies {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                    let want: usize = head
                        .to_ascii_lowercase()
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:").map(str::to_owned))
                        .map_or(0, |v| v.trim().parse().unwrap());
                    if rest.len() >= want {
                        seen.push(text);
                        break;
                    }
                }
                assert!(n > 0, "the request ended early");
            }
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(body).unwrap();
        }
        seen
    });
    (host, served)
}

fn current_of(dir: &Path) -> std::path::PathBuf {
    std::fs::read_link(dir.join(speech::CURRENT)).unwrap()
}

#[test]
fn the_saved_server_reaches_the_message_boxes_and_an_empty_one_hides_the_microphone() {
    let mut r = Rig::new();
    r.send(Msg::Load);
    assert_eq!(r.view.address, "");
    assert_eq!(r.view.wiring.speech(), None);
    r.send(Msg::Address(" http://127.0.0.1:8178 ".into()));
    r.send(Msg::Save);
    assert_eq!(
        r.view.wiring.speech().as_deref(),
        Some("http://127.0.0.1:8178")
    );
    assert_eq!(r.view.address, "http://127.0.0.1:8178");
    let mut fresh = Rig::new();
    fresh.store = r.store.clone();
    fresh.send(Msg::Load);
    assert_eq!(
        fresh.view.wiring.speech().as_deref(),
        Some("http://127.0.0.1:8178")
    );
    assert_eq!(fresh.view.address, "http://127.0.0.1:8178");
    r.send(Msg::Address(String::new()));
    r.send(Msg::Save);
    assert_eq!(r.view.wiring.speech(), None);
    assert_eq!(
        r.notice(),
        Some(("cleared; the microphone is hidden".to_owned(), false))
    );
}

#[test]
fn picking_a_model_points_current_at_it_and_switches_the_running_server() {
    let mut r = Rig::new();
    r.touch("small");
    r.touch("large-v3-turbo");
    let (host, served) = whisper(vec![(200, LOAD_OK), (400, LOAD_MISSING)]);
    r.send(Msg::Address(host));
    r.send(Msg::Save);
    r.send(Msg::Load);
    assert_eq!(r.view.found.installed, ["large-v3-turbo", "small"]);
    assert_eq!(r.view.found.current, None);
    r.send(Msg::Pick("small".into()));
    assert_eq!(current_of(&r.models()), Path::new("ggml-small.bin"));
    assert_eq!(r.view.found.current.as_deref(), Some("small"));
    assert_eq!(r.notice(), Some(("small is the model".to_owned(), false)));
    r.send(Msg::Pick("large-v3-turbo".into()));
    assert_eq!(
        current_of(&r.models()),
        Path::new("ggml-large-v3-turbo.bin")
    );
    assert_eq!(
        r.notice(),
        Some((
            "large-v3-turbo is the model from the server's next start; now: /load answered 400: Invalid request"
                .to_owned(),
            true
        ))
    );
    let seen = served.join().unwrap();
    let model = r.models().join("ggml-small.bin");
    assert!(seen[0].starts_with("POST /load "), "{}", seen[0]);
    assert!(
        seen[0].contains(&format!("name=\"model\"\r\n\r\n{}\r\n", model.display())),
        "{}",
        seen[0]
    );
}

#[test]
fn without_a_server_a_pick_only_moves_current_and_a_missing_file_is_refused() {
    let mut r = Rig::new();
    r.touch("small");
    r.send(Msg::Pick("small".into()));
    assert_eq!(current_of(&r.models()), Path::new("ggml-small.bin"));
    assert_eq!(r.notice(), Some(("small is the model".to_owned(), false)));
    r.send(Msg::Pick("large-v3".into()));
    let (text, bad) = r.notice().unwrap();
    assert!(
        bad && text.starts_with("ggml-large-v3.bin is not in"),
        "{text}"
    );
    assert_eq!(current_of(&r.models()), Path::new("ggml-small.bin"));
}

#[test]
fn models_not_on_disk_are_offered_for_download_and_a_finished_one_is_picked() {
    let mut r = Rig::new();
    r.touch("large-v3-turbo");
    r.send(Msg::Load);
    let mut sim = crate::testing::simulator(r.view.view(Look::DEFAULT));
    sim.find("large-v3-turbo-q5_0 · ≈547 MB · a little weaker, a third of the memory")
        .unwrap();
    assert!(
        sim.find("large-v3-turbo · ≈1549 MB · best for Ukrainian, fast on a GPU")
            .is_err()
    );
    sim.click(DOWNLOAD).unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        sent.iter()
            .any(|m| matches!(m, Msg::Download("large-v3-turbo-q5_0"))),
        "{sent:?}"
    );
    r.send(Msg::Downloaded(
        "small",
        Err("https://… answered 404".into()),
    ));
    assert_eq!(
        r.notice(),
        Some((
            "small not downloaded: https://… answered 404".to_owned(),
            true
        ))
    );
    r.touch("small");
    r.send(Msg::Downloaded("small", Ok(())));
    assert_eq!(current_of(&r.models()), Path::new("ggml-small.bin"));
    assert_eq!(r.view.found.installed, ["large-v3-turbo", "small"]);
}

#[test]
fn a_download_in_flight_shows_its_progress_and_blocks_a_second_one() {
    let mut r = Rig::new();
    let bytes: Bytes = Arc::new(Mutex::new((300 << 20, 1200 << 20)));
    r.view.pulling = Some(("large-v3", bytes));
    let t = r.view.update(Msg::Download("small"), Some(r.store.clone()));
    assert!(drain(t).is_empty());
    let mut sim = crate::testing::simulator(r.view.view(Look::DEFAULT));
    sim.find("downloading large-v3: 25% (300 / 1200 MB)")
        .unwrap();
    assert_eq!(pull_line("small", (0, 0)), "downloading small…");
}
