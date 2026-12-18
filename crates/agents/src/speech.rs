use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

pub const HF_BASE: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";
pub const CURRENT: &str = "current.bin";
pub const RECORDER: &str = "pw-record";
const CONNECT: Duration = Duration::from_secs(3);
const ANSWER: Duration = Duration::from_secs(120);
const STOP_WAIT: Duration = Duration::from_secs(3);
const WAV_HEADER: usize = 44;
const CHUNK: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offered {
    pub name: &'static str,
    pub size_mb: u32,
    pub sha256: &'static str,
    pub note: &'static str,
}

impl Offered {
    #[must_use]
    pub fn file(&self) -> String {
        file_of(self.name)
    }
}

pub const OFFERED: &[Offered] = &[
    Offered {
        name: "large-v3-turbo",
        size_mb: 1549,
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        note: "best for Ukrainian, fast on a GPU",
    },
    Offered {
        name: "large-v3-turbo-q5_0",
        size_mb: 547,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        note: "a little weaker, a third of the memory",
    },
    Offered {
        name: "large-v3",
        size_mb: 2951,
        sha256: "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        note: "most accurate, slower",
    },
    Offered {
        name: "small",
        size_mb: 465,
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        note: "weak in Ukrainian, for a CPU",
    },
];

fn file_of(name: &str) -> String {
    format!("ggml-{name}.bin")
}

fn name_of(file: &str) -> Option<String> {
    file.strip_prefix("ggml-")?
        .strip_suffix(".bin")
        .map(str::to_owned)
}

#[must_use]
pub fn models_dir(data_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let base = data_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/share"))
        })?;
    Some(base.join("whisper/models"))
}

#[must_use]
pub fn current(dir: &Path) -> Option<String> {
    let target = std::fs::read_link(dir.join(CURRENT)).ok()?;
    name_of(target.file_name()?.to_str()?)
}

#[must_use]
pub fn installed(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = OFFERED
        .iter()
        .filter(|o| dir.join(o.file()).is_file())
        .map(|o| o.name.to_owned())
        .collect();
    if let Some(c) = current(dir).filter(|c| dir.join(file_of(c)).is_file())
        && !out.contains(&c)
    {
        out.push(c);
    }
    out
}

pub fn choose(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let file = file_of(name);
    let model = dir.join(&file);
    if !model.is_file() {
        return Err(format!("{file} is not in {}", dir.display()));
    }
    let fresh = dir.join(format!("{CURRENT}.new"));
    let _ = std::fs::remove_file(&fresh);
    std::os::unix::fs::symlink(&file, &fresh).map_err(|e| e.to_string())?;
    std::fs::rename(&fresh, dir.join(CURRENT)).map_err(|e| e.to_string())?;
    Ok(model)
}

fn agent(answer: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT))
        .timeout_recv_response(answer)
        .timeout_recv_body(answer)
        .build()
        .into()
}

fn base(host: &str) -> &str {
    host.trim().trim_end_matches('/')
}

enum Part<'a> {
    Field(&'a str, &'a str),
    File(&'a str, &'a str, &'a [u8]),
}

fn multipart(parts: &[Part<'_>]) -> (String, Vec<u8>) {
    let boundary = format!("mono-{}", uuid::Uuid::now_v7().simple());
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match part {
            Part::Field(name, value) => {
                body.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}")
                        .as_bytes(),
                );
            }
            Part::File(name, file, bytes) => {
                body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: audio/wav\r\n\r\n"
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(bytes);
            }
        }
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn post(url: &str, parts: &[Part<'_>]) -> Result<(u16, String), String> {
    let (kind, body) = multipart(parts);
    let mut reply = agent(Some(ANSWER))
        .post(url)
        .header("content-type", &kind)
        .send(&body[..])
        .map_err(|e| format!("no server at {url}: {e}"))?;
    let status = reply.status().as_u16();
    let text = reply
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    Ok((status, text.trim().to_owned()))
}

pub fn load(host: &str, model: &Path) -> Result<(), String> {
    let path = model.to_string_lossy();
    let url = format!("{}/load", base(host));
    match post(&url, &[Part::Field("model", &path)])? {
        (200, _) => Ok(()),
        (status, text) => Err(format!("/load answered {status}: {text}")),
    }
}

#[derive(Deserialize)]
struct Heard {
    text: String,
}

pub fn transcribe(host: &str, wav: &[u8]) -> Result<String, String> {
    let url = format!("{}/inference", base(host));
    let parts = [
        Part::File("file", "dictation.wav", wav),
        Part::Field("response_format", "json"),
    ];
    match post(&url, &parts)? {
        (200, text) => serde_json::from_str::<Heard>(&text)
            .map(|h| h.text.trim().to_owned())
            .map_err(|e| format!("the server's answer is not a transcript: {e}")),
        (status, text) => Err(format!("/inference answered {status}: {text}")),
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub fn download(
    from: &str,
    dir: &Path,
    o: &Offered,
    seen: &dyn Fn(u64, u64),
) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let url = format!("{}/{}", base(from), o.file());
    let mut reply = agent(None)
        .get(&url)
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let status = reply.status().as_u16();
    if status != 200 {
        return Err(format!("{url} answered {status}"));
    }
    let total = reply
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let part = dir.join(format!("{}.part", o.file()));
    let got = save(reply.body_mut().as_reader(), &part, total, seen);
    let checked = got.and_then(|sum| {
        if sum == o.sha256 {
            Ok(())
        } else {
            Err(format!("{} arrived damaged: SHA-256 {sum}", o.file()))
        }
    });
    match checked {
        Ok(()) => std::fs::rename(&part, dir.join(o.file())).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn save(
    mut from: impl std::io::Read,
    to: &Path,
    total: u64,
    seen: &dyn Fn(u64, u64),
) -> Result<String, String> {
    let mut out = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut sum = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    loop {
        let n = from.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sum.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        seen(done, total);
    }
    out.sync_all().map_err(|e| e.to_string())?;
    Ok(hex(&sum.finalize()))
}

#[must_use]
pub fn recorder(path: &OsStr) -> Option<PathBuf> {
    mono_core::process::find_on_path(path, RECORDER)
}

#[derive(Debug)]
pub struct Recorder {
    child: Option<Child>,
    out: PathBuf,
}

impl Recorder {
    pub fn start(binary: &Path, out: &Path) -> Result<Self, String> {
        let _ = std::fs::remove_file(out);
        let args = ["--rate", "16000", "--channels", "1", "--format", "s16"]
            .map(OsStr::new)
            .into_iter()
            .chain([out.as_os_str()])
            .collect::<Vec<_>>();
        let child = mono_core::process::spawn_held(binary, &args)
            .map_err(|e| format!("{}: {e}", binary.display()))?;
        Ok(Self {
            child: Some(child),
            out: out.to_owned(),
        })
    }

    pub fn stop(mut self) -> Result<Vec<u8>, String> {
        let Some(mut child) = self.child.take() else {
            return Err("the recording has already ended".into());
        };
        if let Ok(pid) = i32::try_from(child.id()) {
            let _ = nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(pid),
                nix::sys::signal::Signal::SIGINT,
            );
        }
        let until = Instant::now() + STOP_WAIT;
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
        let read = std::fs::read(&self.out);
        let _ = std::fs::remove_file(&self.out);
        let wav = read.map_err(|e| format!("no recording: {e}"))?;
        if wav.len() <= WAV_HEADER {
            return Err("the recording is empty; check the microphone".into());
        }
        Ok(wav)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(&self.out);
    }
}

#[cfg(test)]
mod tests;
