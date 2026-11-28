use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use mono_core::process::Error as ProcessError;

use super::{Raw, ToolRun};

pub(crate) fn bin_dir(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for n in names {
        let p = dir.path().join(n);
        std::fs::write(&p, "").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir
}

pub(crate) struct Replay<F>(pub F);

impl<F> ToolRun for Replay<F>
where
    F: Fn(&str, &Path) -> Raw + Send + Sync,
{
    fn run(
        &self,
        binary: &Path,
        cwd: &Path,
        _: &[&str],
        _: &OsStr,
        _: Duration,
    ) -> Result<Raw, ProcessError> {
        Ok((self.0)(
            &binary.file_name().unwrap().to_string_lossy(),
            cwd,
        ))
    }
}

pub(crate) fn raw(code: i32, stdout: &[u8], stderr: &str) -> Raw {
    Raw {
        code: Some(code),
        stdout: stdout.to_vec(),
        stderr: stderr.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_build_what_they_say() {
        let dir = bin_dir(&["a", "b"]);
        assert!(dir.path().join("a").is_file());
        let runner = Replay(|name: &str, _: &Path| raw(4, name.as_bytes(), "e"));
        let out = runner
            .run(
                &dir.path().join("b"),
                dir.path(),
                &[],
                OsStr::new(""),
                Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(
            (out.code, out.stdout, out.stderr.as_str()),
            (Some(4), b"b".to_vec(), "e")
        );
    }
}
