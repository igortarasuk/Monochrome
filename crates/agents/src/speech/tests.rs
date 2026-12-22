use std::os::unix::fs::PermissionsExt as _;
use std::sync::Mutex;

use super::*;
use crate::linear::testserver::{Server, serve};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/whisper");
const WAV: &[u8] = b"RIFF\x24\x00\x00\x00WAVEfmt dictated-speech-bytes";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FIXTURES}/{name}")).unwrap()
}

fn host(s: &Server) -> String {
    s.endpoint.trim_end_matches("/graphql").to_owned()
}

fn offered(bytes: &[u8]) -> Offered {
    let sum: &'static str = Box::leak(hex(&Sha256::digest(bytes)).into_boxed_str());
    Offered {
        name: "tiny-test",
        size_mb: 1,
        sha256: sum,
        note: "test",
    }
}

fn touch(dir: &Path, name: &str) {
    std::fs::write(dir.join(file_of(name)), b"model").unwrap();
}

#[test]
fn a_recording_goes_up_as_a_wav_file_and_the_real_transcript_comes_back_trimmed() {
    let s = serve(vec![(200, fixture("inference.json"))]);
    let text = transcribe(&format!("{}/", host(&s)), WAV).unwrap();
    assert_eq!(
        text,
        "And so, my fellow Americans, ask not what your country can do for you, ask what you can do for your country."
    );
    let seen = s.finish();
    let request = &seen[0];
    assert!(request.starts_with("POST /inference "), "{request}");
    assert!(
        request.contains("name=\"file\"; filename=\"dictation.wav\"\r\nContent-Type: audio/wav"),
        "{request}"
    );
    assert!(request.contains("dictated-speech-bytes"), "{request}");
    assert!(
        request.contains("name=\"response_format\"\r\n\r\njson\r\n"),
        "{request}"
    );
}

#[test]
fn a_refused_recording_reports_the_servers_status_and_words() {
    let s = serve(vec![
        (400, fixture("inference_bad_audio.txt")),
        (200, b"Load was successful!".to_vec()),
    ]);
    let e = transcribe(&host(&s), WAV).unwrap_err();
    assert_eq!(e, "/inference answered 400: Invalid request");
    let e = transcribe(&host(&s), WAV).unwrap_err();
    assert!(
        e.starts_with("the server's answer is not a transcript"),
        "{e}"
    );
    s.finish();
}

#[test]
fn load_names_the_model_path_and_reads_the_real_answers() {
    let s = serve(vec![
        (200, fixture("load_ok.txt")),
        (400, fixture("load_missing.txt")),
    ]);
    let model = Path::new("/models/ggml-small.bin");
    load(&host(&s), model).unwrap();
    let e = load(&host(&s), model).unwrap_err();
    assert_eq!(e, "/load answered 400: Invalid request");
    let seen = s.finish();
    assert!(seen[0].starts_with("POST /load "), "{}", seen[0]);
    assert!(
        seen[0].contains("name=\"model\"\r\n\r\n/models/ggml-small.bin\r\n"),
        "{}",
        seen[0]
    );
}

#[test]
fn a_download_lands_whole_only_when_its_checksum_matches() {
    let bytes = b"ggml model weights".to_vec();
    let good = offered(&bytes);
    let bad = Offered {
        sha256: "00",
        ..good
    };
    let s = serve(vec![
        (200, bytes.clone()),
        (200, bytes.clone()),
        (404, b"Entry not found".to_vec()),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let models = dir.path().join("whisper/models");
    let last = Mutex::new((0, 0));
    let seen = |d, t| *last.lock().unwrap() = (d, t);
    download(&host(&s), &models, &good, &seen).unwrap();
    assert_eq!(std::fs::read(models.join(good.file())).unwrap(), bytes);
    assert_eq!(*last.lock().unwrap(), (18, 18));
    std::fs::remove_file(models.join(good.file())).unwrap();
    let e = download(&host(&s), &models, &bad, &seen).unwrap_err();
    assert!(e.contains("arrived damaged"), "{e}");
    let e = download(&host(&s), &models, &good, &seen).unwrap_err();
    assert!(e.ends_with("answered 404"), "{e}");
    let left: Vec<_> = std::fs::read_dir(&models).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    let requests = s.finish();
    assert!(
        requests[0].starts_with("GET /ggml-tiny-test.bin "),
        "{}",
        requests[0]
    );
}

#[test]
fn choosing_a_model_points_current_at_it_and_lists_what_is_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    assert_eq!(current(d), None);
    assert!(installed(d).is_empty());
    touch(d, "small");
    touch(d, "large-v3-turbo");
    assert_eq!(installed(d), ["large-v3-turbo", "small"]);
    let path = choose(d, "small").unwrap();
    assert_eq!(path, d.join("ggml-small.bin"));
    assert_eq!(current(d).as_deref(), Some("small"));
    assert_eq!(
        std::fs::read_link(d.join(CURRENT)).unwrap(),
        PathBuf::from("ggml-small.bin")
    );
    choose(d, "large-v3-turbo").unwrap();
    assert_eq!(current(d).as_deref(), Some("large-v3-turbo"));
    let e = choose(d, "large-v3").unwrap_err();
    assert!(e.starts_with("ggml-large-v3.bin is not in"), "{e}");
    assert_eq!(current(d).as_deref(), Some("large-v3-turbo"));
    touch(d, "medium");
    choose(d, "medium").unwrap();
    assert_eq!(installed(d), ["large-v3-turbo", "small", "medium"]);
}

#[test]
fn the_models_folder_is_under_the_data_home_or_the_home() {
    let at = |d: Option<&str>, h: Option<&str>| models_dir(d.map(OsStr::new), h.map(OsStr::new));
    assert_eq!(
        at(Some("/data"), Some("/home/acme")),
        Some(PathBuf::from("/data/whisper/models"))
    );
    assert_eq!(
        at(Some("data"), Some("/home/acme")),
        Some(PathBuf::from("/home/acme/.local/share/whisper/models"))
    );
    assert_eq!(at(None, Some("acme")), None);
    assert_eq!(at(None, None), None);
}

#[test]
fn every_offer_names_a_ggml_file_and_a_full_checksum() {
    for o in OFFERED {
        assert_eq!(name_of(&o.file()).as_deref(), Some(o.name));
        assert_eq!(o.sha256.len(), 64, "{}", o.name);
        assert!(
            o.sha256.chars().all(|c| c.is_ascii_hexdigit()),
            "{}",
            o.name
        );
    }
    assert_eq!(name_of("current.bin"), None);
}

const FAKE: &str = r#"#!/bin/sh
out=""
for a in "$@"; do out="$a"; done
trap 'printf "RIFF %s " "$*" > "$out"; printf "%064d" 0 >> "$out"; exit 1' INT
echo $$ > "$out.pid"
while :; do sleep 0.02; done
"#;

fn fake_recorder(dir: &Path, script: &str) -> PathBuf {
    let bin = dir.join(RECORDER);
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn wait_for(path: &Path) -> String {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if let Ok(t) = std::fs::read_to_string(path)
            && t.ends_with('\n')
        {
            return t;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} never appeared", path.display());
}

#[test]
fn stopping_interrupts_the_recorder_and_hands_back_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_recorder(dir.path(), FAKE);
    let out = dir.path().join("take.wav");
    let rec = Recorder::start(&bin, &out).unwrap();
    wait_for(&dir.path().join("take.wav.pid"));
    let wav = String::from_utf8(rec.stop().unwrap()).unwrap();
    assert!(
        wav.starts_with(&format!(
            "RIFF --rate 16000 --channels 1 --format s16 {} ",
            out.display()
        )),
        "{wav}"
    );
    assert!(!out.exists(), "the recording is not left on disk");
}

#[test]
fn a_recording_without_sound_data_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let header_only = FAKE.replace(
        r#"printf "RIFF %s " "$*" > "$out"; printf "%064d" 0 >> "$out";"#,
        r#"printf "RIFF%040d" 0 > "$out";"#,
    );
    assert_ne!(header_only, FAKE);
    let bin = fake_recorder(dir.path(), &header_only);
    let out = dir.path().join("take.wav");
    let rec = Recorder::start(&bin, &out).unwrap();
    wait_for(&dir.path().join("take.wav.pid"));
    let e = rec.stop().unwrap_err();
    assert_eq!(e, "the recording is empty; check the microphone");
}

#[test]
#[cfg(target_os = "linux")]
fn dropping_a_recording_kills_the_recorder_and_deletes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_recorder(dir.path(), FAKE);
    let out = dir.path().join("take.wav");
    std::fs::write(&out, b"stale").unwrap();
    let rec = Recorder::start(&bin, &out).unwrap();
    assert!(!out.exists(), "a stale file is removed before recording");
    let pid = wait_for(&dir.path().join("take.wav.pid"));
    std::fs::write(&out, b"partial").unwrap();
    drop(rec);
    assert!(!Path::new(&format!("/proc/{}", pid.trim())).exists());
    assert!(!out.exists());
}

#[test]
fn the_recorder_is_found_on_the_injected_path_only() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_recorder(dir.path(), FAKE);
    assert_eq!(recorder(dir.path().as_os_str()), Some(bin));
    assert_eq!(recorder(OsStr::new("")), None);
    let e = Recorder::start(&dir.path().join("missing"), &dir.path().join("x.wav")).unwrap_err();
    assert!(e.contains("missing"), "{e}");
}
