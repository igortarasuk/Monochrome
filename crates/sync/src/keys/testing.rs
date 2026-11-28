#![allow(
    clippy::unwrap_used,
    reason = "test support: a failed fixture is a failed test"
)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub struct TestAgent {
    _dir: tempfile::TempDir,
    pub socket: PathBuf,
    child: Child,
}

impl Drop for TestAgent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn agent() -> TestAgent {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agent.sock");
    let child = Command::new("ssh-agent")
        .arg("-D")
        .arg("-a")
        .arg(&socket)
        .env_remove("SSH_AUTH_SOCK")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(socket.exists(), "the test agent did not start");
    TestAgent {
        _dir: dir,
        socket,
        child,
    }
}

pub fn keygen(dir: &Path, name: &str, kind: &[&str], pass: &str) -> PathBuf {
    let path = dir.join(name);
    let ok = Command::new("ssh-keygen")
        .arg("-q")
        .args(kind)
        .args(["-N", pass, "-C", name, "-f"])
        .arg(&path)
        .env_remove("SSH_AUTH_SOCK")
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(ok.success());
    path
}

pub fn add(a: &TestAgent, key: &Path) {
    let ok = Command::new("ssh-add")
        .arg("-q")
        .arg(key)
        .env("SSH_AUTH_SOCK", &a.socket)
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(ok.success());
}

pub const ED: [&str; 2] = ["-t", "ed25519"];
pub const RSA: [&str; 4] = ["-t", "rsa", "-b", "2048"];
pub const ECDSA: [&str; 4] = ["-t", "ecdsa", "-b", "256"];
