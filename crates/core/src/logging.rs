use std::io::Write;
use std::sync::{Arc, OnceLock};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{FormatTime, SystemTime};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, FormattedFields};
use tracing_subscriber::registry::LookupSpan;

use crate::redact::{Redacted, Rules, Surface};

pub const SESSION_SPAN: &str = "session";
pub const SESSION: &str = "session";
pub const REPO: &str = "repo";
const BOUNDARY: char = '\u{1e}';

#[must_use]
pub fn session_span(
    id: impl std::fmt::Display,
    repo: Option<impl std::fmt::Display>,
) -> tracing::Span {
    tracing::error_span!(
        target: "mono_agents::session",
        "session",
        session = %id,
        repo = repo.map(tracing::field::display),
    )
}

pub fn inherit<T>(work: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let span = tracing::Span::current();
    move || span.in_scope(work)
}

type Source = dyn Fn() -> Option<Arc<Rules>> + Send + Sync;

#[derive(Clone, Default)]
pub struct LiveMask(Arc<OnceLock<Box<Source>>>);

impl LiveMask {
    pub fn install(&self, source: impl Fn() -> Option<Arc<Rules>> + Send + Sync + 'static) -> bool {
        self.0.set(Box::new(source)).is_ok()
    }

    fn rules(&self) -> Option<Arc<Rules>> {
        self.0.get().and_then(|source| source())
    }
}

pub struct Shape;

impl<S, N> FormatEvent<S, N> for Shape
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'w> FormatFields<'w> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut out: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        let meta = event.metadata();
        SystemTime.format_time(&mut out)?;
        write!(out, " {:>5} ", meta.level())?;
        ctx.visit_spans(|span| {
            if span.name() == SESSION_SPAN
                && let Some(fields) = span.extensions().get::<FormattedFields<N>>()
                && !fields.is_empty()
            {
                write!(out, "{fields} ")?;
            }
            Ok::<(), std::fmt::Error>(())
        })?;
        write!(out, "{BOUNDARY}{}: ", meta.target())?;
        ctx.format_fields(out.by_ref(), event)?;
        writeln!(out)
    }
}

pub trait Sink: Send + Sync {
    fn put(&self, line: &[u8]);
}

pub struct Stderr;

impl Sink for Stderr {
    fn put(&self, line: &[u8]) {
        let _ = std::io::stderr().lock().write_all(line);
    }
}

pub struct Line {
    buf: Vec<u8>,
    sink: Arc<dyn Sink>,
    mask: LiveMask,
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
        let live = self.mask.rules();
        let rules: &Rules = match &live {
            Some(live) => live,
            None => Rules::builtin(),
        };
        let text = String::from_utf8_lossy(&self.buf);
        let clean = match text.split_once(BOUNDARY) {
            Some((ours, theirs)) => {
                let theirs = theirs.replace(BOUNDARY, " ");
                let mut both = rules.mask(ours, Surface::Precise).into_string();
                both.push_str(rules.mask(&theirs, Surface::Archive).as_str());
                both
            }
            None => rules.mask(&text, Surface::Archive).into_string(),
        };
        self.sink.put(clean.as_bytes());
    }
}

pub fn lines(sink: Arc<dyn Sink>, mask: LiveMask) -> impl Fn() -> Line + Send + Sync + 'static {
    move || Line {
        buf: Vec::new(),
        sink: sink.clone(),
        mask: mask.clone(),
    }
}

#[must_use]
pub fn filter(rust_log: Option<&str>, default: &str) -> EnvFilter {
    rust_log
        .and_then(|text| EnvFilter::try_new(text).ok())
        .unwrap_or_else(|| EnvFilter::new(default))
}

pub fn panics_to_log() {
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("panic: {info}\n{}", std::backtrace::Backtrace::capture());
    }));
}

#[must_use]
pub fn fatal_text(error: &anyhow::Error) -> String {
    Redacted::precise(&format!("Error: {error:#}\n")).into_string()
}

pub fn fatal(error: &anyhow::Error) -> std::process::ExitCode {
    Stderr.put(fatal_text(error).as_bytes());
    std::process::ExitCode::FAILURE
}

pub fn init_stderr(rust_log: Option<&str>, default: &str) {
    tracing_subscriber::fmt()
        .with_env_filter(filter(rust_log, default))
        .with_ansi(false)
        .event_format(Shape)
        .with_writer(lines(Arc::new(Stderr), LiveMask::default()))
        .init();
    panics_to_log();
}

#[cfg(any(test, feature = "test-support"))]
pub mod capture {
    use std::sync::{Arc, Mutex, PoisonError};

    use super::{LiveMask, Shape, Sink, lines};

    #[derive(Default)]
    pub struct Captured(Mutex<Vec<u8>>);

    impl Captured {
        pub fn text(&self) -> String {
            let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            String::from_utf8_lossy(&bytes).into_owned()
        }
    }

    impl Sink for Captured {
        fn put(&self, line: &[u8]) {
            let mut bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            bytes.extend_from_slice(line);
        }
    }

    pub fn install() -> Arc<Captured> {
        let seen = Arc::new(Captured::default());
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .event_format(Shape)
            .with_writer(lines(seen.clone(), LiveMask::default()))
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .unwrap_or_else(|e| panic!("a global subscriber is installed already: {e}"));
        seen
    }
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
        let mut line = lines(keep.clone(), LiveMask::default())();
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
        let mut line = lines(keep.clone(), LiveMask::default())();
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
        let mut line = lines(keep.clone(), LiveMask::default())();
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

    const VAULT_VALUE: &str = "acme-token-s3cr3t/x";
    const NEW_VALUE: &str = "acme-rotated-t0k3n/y";

    fn knowing(value: &str) -> Arc<Rules> {
        let values = [(
            "deploy".to_owned(),
            zeroize::Zeroizing::new(value.to_owned()),
        )];
        let rules = Rules::compile(&crate::redact::builtin_rules(), &values);
        Arc::new(rules.unwrap_or_else(|e| panic!("{e}")).remembering())
    }

    fn logged(mask: &LiveMask, text: &str) -> String {
        let keep = Arc::new(Keep(Mutex::new(Vec::new())));
        let mut line = lines(keep.clone(), mask.clone())();
        line.write_all(text.as_bytes()).unwrap();
        drop(line);
        String::from_utf8(keep.0.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn a_vault_value_is_masked_once_the_live_rules_are_installed_and_follows_their_changes() {
        let mask = LiveMask::default();
        let line = format!("deploy used {VAULT_VALUE} then {NEW_VALUE}\n");
        let before = logged(&mask, &line);
        assert!(
            before.contains(VAULT_VALUE),
            "no built-in rule knows a vault value: {before}"
        );
        let held = Arc::new(Mutex::new(knowing(VAULT_VALUE)));
        let source = held.clone();
        assert!(mask.install(move || Some(source.lock().unwrap().clone())));
        assert!(!mask.install(|| None), "installed once");
        let seen = logged(&mask, &line);
        assert!(!seen.contains(VAULT_VALUE), "{seen}");
        assert!(seen.contains(NEW_VALUE), "not yet known: {seen}");
        *held.lock().unwrap() = knowing(NEW_VALUE);
        let later = logged(&mask, &line);
        assert!(!later.contains(NEW_VALUE), "{later}");
    }

    #[test]
    fn a_line_gets_the_built_in_mask_until_a_source_is_installed_and_when_it_has_none() {
        let mask = LiveMask::default();
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let line = format!("push failed with {secret} and {VAULT_VALUE}\n");
        assert!(!logged(&mask, &line).contains(&secret));
        mask.install(|| None);
        let seen = logged(&mask, &line);
        assert!(
            !seen.contains(&secret) && seen.contains(VAULT_VALUE),
            "{seen}"
        );
    }

    #[test]
    fn the_fatal_error_stays_precise_whatever_the_live_rules_know() {
        let mask = LiveMask::default();
        mask.install(|| Some(knowing(VAULT_VALUE)));
        let id = "0b9e1c4a-7f3d-4e2b-9a61-5c8d2f7e3b10";
        let error = anyhow::anyhow!("no such session {id}");
        assert_eq!(fatal_text(&error), format!("Error: no such session {id}\n"));
        assert!(!logged(&mask, &format!("{VAULT_VALUE}\n")).contains(VAULT_VALUE));
    }

    fn through_a_subscriber(mask: &LiveMask, emit: impl FnOnce()) -> String {
        let keep = Arc::new(Keep(Mutex::new(Vec::new())));
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .event_format(Shape)
            .with_writer(lines(keep.clone(), mask.clone()))
            .finish();
        tracing::subscriber::with_default(subscriber, emit);
        let text = keep.0.lock().unwrap().clone();
        String::from_utf8(text).unwrap()
    }

    #[test]
    fn a_line_inside_a_session_span_keeps_its_ids_while_its_message_is_masked() {
        let id = "0b9e1c4a-7f3d-4e2b-9a61-5c8d2f7e3b10";
        let repo = "7d2f9a10-3c4b-4e8d-8f21-6a0b9c1d2e3f";
        let mask = LiveMask::default();
        mask.install(|| Some(knowing(VAULT_VALUE)));
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let seen = through_a_subscriber(&mask, || {
            session_span(id, Some(repo)).in_scope(|| {
                tracing::warn!(note = %VAULT_VALUE, "push failed with {secret}");
            });
            tracing::warn!("outside {id}");
        });
        let (inside, outside) = seen.trim_end().split_once('\n').unwrap();
        assert!(
            inside.contains(&format!("WARN {SESSION}={id} {REPO}={repo} ")),
            "{inside:?}"
        );
        assert!(inside.contains("push failed with "), "{inside}");
        assert!(
            !inside.contains(&secret) && !inside.contains(VAULT_VALUE),
            "{inside:?}"
        );
        assert!(!outside.contains(&format!("{SESSION}=")), "{outside}");
        assert!(
            !outside.contains(id),
            "outside the span the id is a long word: {outside}"
        );
    }

    #[test]
    fn a_span_without_a_repo_prints_the_session_alone_and_a_thread_can_join_it() {
        let id = "0b9e1c4a-7f3d-4e2b-9a61-5c8d2f7e3b10";
        let seen = through_a_subscriber(&LiveMask::default(), || {
            let span = session_span(id, None::<&str>);
            let _in = span.enter();
            let work = inherit(|| tracing::warn!("on a thread"));
            std::thread::scope(|s| {
                s.spawn(|| {
                    let current = tracing::Span::current();
                    assert!(current.is_none(), "a thread starts outside every span");
                });
            });
            work();
        });
        assert!(seen.contains(&format!("{SESSION}={id} ")), "{seen:?}");
        assert!(!seen.contains(&format!("{REPO}=")), "{seen}");
    }

    #[test]
    fn a_boundary_character_in_a_message_cannot_move_the_split() {
        let seen = through_a_subscriber(&LiveMask::default(), || {
            tracing::warn!("odd {BOUNDARY} text");
        });
        assert!(!seen.contains(BOUNDARY), "{seen:?}");
        assert!(
            seen.contains("odd   text") || seen.contains("odd  text"),
            "{seen:?}"
        );
    }
}
