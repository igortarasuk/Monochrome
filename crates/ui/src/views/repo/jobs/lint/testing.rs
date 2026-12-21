use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mono_agents::lint::{Raw, ToolRun};
use mono_core::process::Error as ProcessError;

pub(crate) const TFLINT: &[u8] =
    include_bytes!("../../../../../../../tests/fixtures/lint/tflint_findings.json");
pub(crate) const TFLINT_CLEAN: &[u8] =
    include_bytes!("../../../../../../../tests/fixtures/lint/tflint_clean.json");
pub(crate) const ANSIBLE_FILE: &[u8] =
    include_bytes!("../../../../../../../tests/fixtures/lint/ansible_lint_file.json");
pub(crate) const GOLANGCI: &[u8] =
    include_bytes!("../../../../../../../tests/fixtures/lint/golangci_lint_findings.txt");
pub(crate) const GOVULNCHECK_CLEAN: &[u8] =
    include_bytes!("../../../../../../../tests/fixtures/lint/govulncheck_clean.json");

pub(crate) struct Replay {
    calls: Mutex<Vec<String>>,
    argvs: Mutex<Vec<Vec<String>>>,
    answer: Box<dyn Fn(&str) -> Raw + Send + Sync>,
}

impl Replay {
    pub(crate) fn new(answer: impl Fn(&str) -> Raw + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            argvs: Mutex::new(Vec::new()),
            answer: Box::new(answer),
        })
    }

    pub(crate) fn called(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    pub(crate) fn argvs(&self) -> Vec<Vec<String>> {
        self.argvs.lock().unwrap().clone()
    }
}

impl ToolRun for Replay {
    fn run(
        &self,
        binary: &Path,
        _: &Path,
        argv: &[&str],
        _: &OsStr,
        _: Duration,
    ) -> Result<Raw, ProcessError> {
        let name = binary.file_name().unwrap().to_string_lossy().into_owned();
        self.calls.lock().unwrap().push(name.clone());
        let argv = argv.iter().map(|a| (*a).to_owned()).collect();
        self.argvs.lock().unwrap().push(argv);
        Ok((self.answer)(&name))
    }
}

pub(crate) fn raw(code: i32, stdout: &[u8]) -> Raw {
    Raw {
        code: Some(code),
        stdout: stdout.to_vec(),
        stderr: String::new(),
    }
}

pub(crate) fn fixtures(name: &str) -> Raw {
    match name {
        "tflint" => raw(2, TFLINT),
        "ansible-lint" => raw(2, ANSIBLE_FILE),
        "go" => raw(0, GOVULNCHECK_CLEAN),
        _ => raw(1, GOLANGCI),
    }
}

pub(crate) fn bin_dir(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for n in names {
        let p = dir.path().join(n);
        crate::testing::put(&p, "");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir
}
