use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use super::*;

pub(crate) struct TestAgent {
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

pub(crate) fn agent() -> TestAgent {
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

pub(crate) fn keygen(dir: &Path, name: &str, kind: &[&str], pass: &str) -> PathBuf {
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

pub(crate) fn add(a: &TestAgent, key: &Path) {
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

pub(crate) const ED: [&str; 2] = ["-t", "ed25519"];
pub(crate) const RSA: [&str; 4] = ["-t", "rsa", "-b", "2048"];
pub(crate) const ECDSA: [&str; 4] = ["-t", "ecdsa", "-b", "256"];

fn openssh_fingerprint(pubkey: &Path) -> String {
    let out = Command::new("ssh-keygen")
        .args(["-l", "-E", "sha256", "-f"])
        .arg(pubkey)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_owned()
}

#[test]
fn the_agent_lists_its_keys_names_the_unusable_ones_and_signs_the_same_bytes_twice() {
    let a = agent();
    let keys = tempfile::tempdir().unwrap();
    let ed = keygen(keys.path(), "id_ed25519", &ED, "");
    let rsa = keygen(keys.path(), "id_rsa", &RSA, "");
    let ec = keygen(keys.path(), "id_ecdsa", &ECDSA, "");
    for k in [&ed, &rsa, &ec] {
        add(&a, k);
    }
    let found = agent_keys(&a.socket).unwrap();
    assert_eq!(found.len(), 3);
    let by = |alg: &str| found.iter().find(|k| k.algorithm == alg).unwrap();
    assert_eq!(
        by("ssh-ed25519").fingerprint,
        openssh_fingerprint(&ed.with_extension("pub"))
    );
    assert_eq!(by("ssh-ed25519").name, "id_ed25519");
    let ecdsa = by("ecdsa-sha2-nistp256");
    assert!(!ecdsa.usable());
    assert!(ecdsa.refused.as_deref().unwrap().contains("never repeats"));
    let e = sign(ecdsa, b"x", None).unwrap_err().to_string();
    assert!(e.contains("id_ecdsa") && e.contains("ECDSA"), "{e}");
    for alg in ["ssh-ed25519", "ssh-rsa"] {
        let k = by(alg);
        let one = sign(k, b"monochrome-log-psk/v1/u/fp", None).unwrap();
        let two = sign(k, b"monochrome-log-psk/v1/u/fp", None).unwrap();
        assert_eq!(*one, *two, "{alg} signatures repeat");
        let other = sign(k, b"something else", None).unwrap();
        assert_ne!(*one, *other);
    }
}

#[test]
fn a_key_file_signs_like_the_agent_and_a_locked_one_needs_its_passphrase() {
    let a = agent();
    let keys = tempfile::tempdir().unwrap();
    let ed = keygen(keys.path(), "id_ed25519", &ED, "");
    keygen(keys.path(), "id_rsa", &RSA, "");
    keygen(keys.path(), "id_locked", &ED, "correct horse");
    add(&a, &ed);
    let files = file_keys(keys.path());
    assert_eq!(files.len(), 3);
    let file_ed = files
        .iter()
        .find(|k| k.name.ends_with("id_ed25519"))
        .unwrap();
    let agent_ed = &agent_keys(&a.socket).unwrap()[0];
    assert_eq!(file_ed.fingerprint, agent_ed.fingerprint);
    let data = b"monochrome-log-psk/v1/alice/work/fp";
    assert_eq!(
        *sign(file_ed, data, None).unwrap(),
        *sign(agent_ed, data, None).unwrap(),
        "one key, one signature, whichever source"
    );
    let file_rsa = files.iter().find(|k| k.algorithm == "ssh-rsa").unwrap();
    assert!(file_rsa.refused.as_deref().unwrap().contains("ssh-agent"));
    let lk = files
        .iter()
        .find(|k| k.name.ends_with("id_locked"))
        .unwrap();
    assert!(lk.locked && lk.usable());
    assert!(matches!(sign(lk, data, None), Err(KeyError::Passphrase(_))));
    let wrong = Zeroizing::new("wrong".to_owned());
    assert!(matches!(
        sign(lk, data, Some(&wrong)),
        Err(KeyError::Key { .. })
    ));
    let right = Zeroizing::new("correct horse".to_owned());
    let s1 = sign(lk, data, Some(&right)).unwrap();
    assert_eq!(*s1, *sign(lk, data, Some(&right)).unwrap());
    let all = discover(Some(&a.socket), Some(keys.path()));
    assert_eq!(all.len(), 3, "the agent's copy wins, files add the rest");
    assert!(matches!(all[0].source, Source::Agent(_)));
    assert!(discover(Some(Path::new("/nonexistent/agent.sock")), None).is_empty());
}

#[test]
fn hardware_and_ecdsa_keys_are_refused_by_name() {
    for alg in [
        "sk-ssh-ed25519@openssh.com",
        "sk-ecdsa-sha2-nistp256@openssh.com",
    ] {
        assert!(refusal(alg).unwrap().contains("hardware"), "{alg}");
    }
    assert!(refusal("ecdsa-sha2-nistp384").unwrap().contains("ECDSA"));
    assert!(refusal("ssh-dss").unwrap().contains("not supported"));
    assert_eq!(refusal("ssh-ed25519"), None);
    assert_eq!(refusal("ssh-rsa"), None);
}
