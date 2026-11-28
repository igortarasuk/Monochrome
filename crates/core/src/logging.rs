//! The one way a log line reaches a sink. Every line is masked by the built-in redaction rules
//! before it is written, so a binary that sets up its own subscriber cannot forget to. Log lines
//! are an archive and get every rule; the error a failed binary prints is read by its caller (an
//! agent running a helper subcommand) and gets the precise rules, so the ids it names survive.

use std::io::Write;
use std::sync::Arc;

use tracing_subscriber::EnvFilter;

use crate::redact::{Redacted, redact_text};

pub trait Sink: Send + Sync {
    fn put(&self, line: &[u8]);
}

pub struct Stderr;

impl Sink for Stderr {
    fn put(&self, line: &[u8]) {
        let _ = std::io::stderr().lock().write_all(line);
    }
}

/// One formatted event, collected whole and masked when it is dropped.
pub struct Line {
    buf: Vec<u8>,
    sink: Arc<dyn Sink>,
}

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let clean = redact_text(&String::from_utf8_lossy(&self.buf));
        self.sink.put(clean.as_bytes());
    }
}

pub fn lines(sink: Arc<dyn Sink>) -> impl Fn() -> Line + Send + Sync + 'static {
    move || Line {
        buf: Vec::new(),
        sink: sink.clone(),
    }
}

/// The filter named by `RUST_LOG` (read once by the binary and passed in) when it parses, else
/// `default`.
#[must_use]
pub fn filter(rust_log: Option<&str>, default: &str) -> EnvFilter {
    rust_log
        .and_then(|text| EnvFilter::try_new(text).ok())
        .unwrap_or_else(|| EnvFilter::new(default))
}

/// Panic messages carry whatever the failing code formatted into them. They go through the
/// installed subscriber, so they are masked like every other line.
pub fn panics_to_log() {
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("panic: {info}\n{}", std::backtrace::Backtrace::capture());
    }));
}

/// What a binary prints when `main` fails: the error chain, masked where a secret is certain.
#[must_use]
pub fn fatal_text(error: &anyhow::Error) -> String {
    Redacted::precise(&format!("Error: {error:#}\n")).into_string()
}

/// The end of a failed `main`: the masked error on stderr and the failure exit code. The
/// runtime's own report of a returned `Err` is not masked.
#[must_use]
pub fn fatal(error: &anyhow::Error) -> std::process::ExitCode {
    Stderr.put(fatal_text(error).as_bytes());
    std::process::ExitCode::FAILURE
}

/// The setup of a binary that logs to stderr only (helper subcommands, the sync daemon and
/// server): masked lines, `rust_log` or `default` as the filter.
pub fn init_stderr(rust_log: Option<&str>, default: &str) {
    tracing_subscriber::fmt()
        .with_env_filter(filter(rust_log, default))
        .with_writer(lines(Arc::new(Stderr)))
        .init();
    panics_to_log();
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct Keep(Mutex<Vec<u8>>);

    impl Sink for Keep {
        fn put(&self, line: &[u8]) {
            self.0.lock().unwrap().extend_from_slice(line);
        }
    }

    #[test]
    fn a_line_accepts_a_flush_and_hands_its_text_over_on_drop() {
        let keep = Arc::new(Keep(Mutex::new(Vec::new())));
        let mut line = lines(keep.clone())();
        line.write_all(b"one ").unwrap();
        line.flush().unwrap();
        line.write_all(b"two").unwrap();
        drop(line);
        assert_eq!(keep.0.lock().unwrap().as_slice(), b"one two");
    }

    #[test]
    fn a_secret_in_a_line_is_masked_before_the_sink_sees_it() {
        let keep = Arc::new(Keep(Mutex::new(Vec::new())));
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let mut line = lines(keep.clone())();
        line.write_all(format!("push failed with {secret}\n").as_bytes())
            .unwrap();
        drop(line);
        let seen = String::from_utf8(keep.0.lock().unwrap().clone()).unwrap();
        assert!(seen.starts_with("push failed with "), "{seen}");
        assert!(!seen.contains(&secret), "{seen}");
    }

    #[test]
    fn a_fatal_error_is_masked_before_it_is_printed() {
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let error = anyhow::anyhow!("join refused for {secret}").context("cannot join");
        let text = fatal_text(&error);
        assert!(
            text.starts_with("Error: cannot join: join refused for "),
            "{text}"
        );
        assert!(!text.contains(&secret), "{text}");
    }

    #[test]
    fn a_fatal_error_keeps_the_ids_it_names_and_a_log_line_does_not() {
        let id = "0b9e1c4a-7f3d-4e2b-9a61-5c8d2f7e3b10";
        let sha = "3f2a9c1e8b7d6a5f4e3d2c1b0a9f8e7d6c5b4a39";
        let error = anyhow::anyhow!("no such session {id} at {sha}");
        assert_eq!(
            fatal_text(&error),
            format!("Error: no such session {id} at {sha}\n")
        );
        let keep = Arc::new(Keep(Mutex::new(Vec::new())));
        let mut line = lines(keep.clone())();
        line.write_all(format!("resumed at {sha}").as_bytes())
            .unwrap();
        drop(line);
        let seen = String::from_utf8(keep.0.lock().unwrap().clone()).unwrap();
        assert!(!seen.contains(sha), "a log file is an archive: {seen}");
    }

    #[test]
    fn the_filter_is_the_given_text_when_it_parses_and_the_default_otherwise() {
        assert_eq!(
            filter(Some("mono_ui=trace"), "warn").to_string(),
            "mono_ui=trace"
        );
        assert_eq!(filter(None, "warn").to_string(), "warn");
        assert_eq!(filter(Some("=[not a filter"), "error").to_string(), "error");
    }
}
