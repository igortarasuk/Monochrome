use std::ffi::OsStr;
use std::io::BufRead;
use std::path::{Path, PathBuf};

use tokio::sync::mpsc;

pub mod claude;
pub mod clean;
pub mod delta;
pub mod events;
#[cfg(any(test, feature = "test-support"))]
pub mod fake;
pub mod models;
pub mod profiles;
pub mod pty;
mod reads;
pub mod scan;
pub mod transcript;
pub mod watch;

pub use events::{
    ASK_USER_QUESTION, Attachment, EventKind, Hunk, Permission, PermissionAsk, Question,
    QuestionOption, SessionEvent, Task, TaskChange, TaskStatus, Usage,
};
pub use profiles::Profile;
pub use transcript::{Picks, RecordError, Recorder, RemaskedFiles, Replayed, remask_transcripts};

pub fn is_conversation_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub const LINE_MAX: usize = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SpawnError {
    #[error("{0} not found on PATH")]
    NotFound(&'static str),
    #[error("cannot start {harness}: {reason}")]
    Start {
        harness: &'static str,
        reason: String,
    },
    #[error("{0}")]
    Refused(String),
}

#[derive(Debug)]
pub struct SpawnSpec<'a> {
    pub cwd: &'a Path,
    pub project: &'a Path,
    pub model: Option<String>,
    pub resume: Option<String>,
    pub fork: bool,
    pub throwaway: bool,
    pub mode: Option<String>,
    pub effort: Option<String>,
    pub profile: Option<Profile>,
    pub mcp_config: PathBuf,
    pub path_env: &'a OsStr,
    pub recorder: Option<Recorder>,
    pub branch: Option<String>,
    pub allow: Vec<String>,
    pub system: Option<String>,
    pub plugins: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Model(Option<String>),
    Mode(String),
    Effort(String),
}

pub trait Harness: Send + Sync {
    fn name(&self) -> &'static str;
    fn spawn(&self, spec: SpawnSpec<'_>) -> Result<Session, SpawnError>;
}

pub(crate) trait Input: Send {
    fn send(&mut self, text: &str, images: &[Attachment]) -> std::io::Result<String>;
    fn control(&mut self, change: &Change) -> std::io::Result<String>;
    fn answer(&mut self, request_id: &str, answer: &Permission) -> std::io::Result<String>;
    fn interrupt(&mut self) -> std::io::Result<String> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    fn kill(&mut self) -> bool;
    fn pid(&self) -> Option<u32> {
        None
    }
}

pub struct Session {
    events: mpsc::Receiver<SessionEvent>,
    input: Box<dyn Input>,
    recorder: Option<Recorder>,
    /// The span the session was started in: what a call from another thread (the app's) acts in.
    span: tracing::Span,
}

impl Session {
    pub(crate) fn new(
        events: mpsc::Receiver<SessionEvent>,
        input: Box<dyn Input>,
        recorder: Option<Recorder>,
    ) -> Self {
        Self {
            events,
            input,
            recorder,
            span: tracing::Span::current(),
        }
    }

    pub fn events(&mut self) -> &mut mpsc::Receiver<SessionEvent> {
        &mut self.events
    }

    pub fn send(&mut self, text: &str) -> std::io::Result<()> {
        self.send_images(text, &[])
    }

    pub fn send_images(&mut self, text: &str, images: &[Attachment]) -> std::io::Result<()> {
        let _in = self.span.enter();
        let line = self.input.send(text, images)?;
        if let Some(r) = &self.recorder {
            r.append(&line)?;
        }
        Ok(())
    }

    pub fn control(&mut self, change: &Change) -> std::io::Result<()> {
        let _in = self.span.enter();
        let line = self.input.control(change)?;
        if let Some(r) = &self.recorder {
            r.append(&line)?;
        }
        Ok(())
    }

    pub fn answer_permission(
        &mut self,
        request_id: &str,
        answer: &Permission,
    ) -> std::io::Result<()> {
        let _in = self.span.enter();
        let line = self.input.answer(request_id, answer)?;
        if let Some(r) = &self.recorder {
            r.append(&line)?;
        }
        Ok(())
    }

    pub fn interrupt(&mut self) -> std::io::Result<()> {
        let _in = self.span.enter();
        let line = self.input.interrupt()?;
        if let Some(r) = &self.recorder {
            r.append(&line)?;
        }
        Ok(())
    }

    pub fn kill(&mut self) -> bool {
        let _in = self.span.enter();
        self.input.kill()
    }

    pub fn pid(&self) -> Option<u32> {
        self.input.pid()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _in = self.span.enter();
        let _ = self.input.kill();
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    Closed,
    Dropped,
    Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Pumped {
    pub done: bool,
    pub ended: Ended,
}

#[derive(Debug, PartialEq, Eq)]
enum Line {
    Eof,
    Text(String),
    Overlong(String),
}

const PREFIX_MAX: usize = 4096;

fn read_line<R: BufRead>(r: &mut R, cap: usize) -> std::io::Result<Line> {
    let mut buf: Vec<u8> = Vec::new();
    let mut over = false;
    let mut seen = false;
    loop {
        let chunk = r.fill_buf()?;
        if chunk.is_empty() {
            return Ok(match (seen, over) {
                (false, _) => Line::Eof,
                (true, true) => Line::Overlong(lossy(&buf)),
                (true, false) => Line::Text(lossy(&buf)),
            });
        }
        seen = true;
        let (take, found) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (i, true),
            None => (chunk.len(), false),
        };
        if !over {
            if buf.len() + take > cap {
                over = true;
                let keep = PREFIX_MAX.min(cap);
                buf.truncate(keep);
                let room = keep - buf.len();
                buf.extend_from_slice(&chunk[..take.min(room)]);
            } else {
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        r.consume(take + usize::from(found));
        if found {
            return Ok(if over {
                Line::Overlong(lossy(&buf))
            } else {
                Line::Text(lossy(&buf))
            });
        }
    }
}

fn lossy(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.trim_end_matches('\r').to_owned()
}

fn raw_record(line: &str) -> String {
    serde_json::json!({ "type": "raw", "text": line }).to_string()
}

fn is_pty_eof(err: &std::io::Error) -> bool {
    err.raw_os_error() == Some(5)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn pump<R: BufRead>(
    reader: R,
    recorder: Option<&Recorder>,
    parse: &mut dyn FnMut(&str) -> Option<Vec<SessionEvent>>,
    emit: &mut dyn FnMut(SessionEvent) -> bool,
) -> Pumped {
    pump_masked(reader, recorder, parse, Masks::default(), emit)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Masks<'a> {
    pub vars: Option<&'a mono_core::redact::Rules>,
    pub files: Option<&'a mono_core::redact::Rules>,
    pub raw: Option<&'a dyn Fn(&str)>,
    pub overlong: Option<&'a dyn Fn(&str)>,
}

#[derive(Default)]
struct Preview {
    thinking: bool,
    raw: String,
}

impl Preview {
    fn pass(
        &mut self,
        mask: &mono_core::redact::Rules,
        event: SessionEvent,
    ) -> Option<SessionEvent> {
        let masked = |text: &str| crate::session_env::mask_line(mask, text);
        match event {
            SessionEvent::Delta { thinking, text } => {
                if thinking != self.thinking {
                    self.thinking = thinking;
                    self.raw.clear();
                }
                self.raw.push_str(&text);
                let (at, space) = self.raw.char_indices().rfind(|(_, c)| c.is_whitespace())?;
                let tail = self.raw.split_off(at + space.len_utf8());
                let head = std::mem::replace(&mut self.raw, tail);
                Some(SessionEvent::Delta {
                    thinking,
                    text: masked(&head),
                })
            }
            SessionEvent::Text { text } => {
                self.raw.clear();
                Some(SessionEvent::Text {
                    text: masked(&text),
                })
            }
            SessionEvent::Thinking { text } => {
                self.raw.clear();
                Some(SessionEvent::Thinking {
                    text: masked(&text),
                })
            }
            other => Some(other),
        }
    }
}

#[derive(Default)]
struct WriteStreak(bool);

impl WriteStreak {
    fn failed(&mut self, e: &std::io::Error) -> Option<String> {
        if std::mem::replace(&mut self.0, true) {
            return None;
        }
        tracing::warn!("transcript write failed: {:?}", e.kind());
        Some(format!("transcript write failed: {:?}", e.kind()))
    }

    fn ok(&mut self) {
        self.0 = false;
    }
}

pub(crate) fn pump_masked<R: BufRead>(
    mut reader: R,
    recorder: Option<&Recorder>,
    parse: &mut dyn FnMut(&str) -> Option<Vec<SessionEvent>>,
    masks: Masks<'_>,
    emit: &mut dyn FnMut(SessionEvent) -> bool,
) -> Pumped {
    let mut done = false;
    let mut streak = WriteStreak::default();
    let mut reads = reads::Reads::default();
    let mut preview = Preview::default();
    let files = masks
        .files
        .unwrap_or_else(|| mono_core::redact::Rules::builtin());
    loop {
        let line = match read_line(&mut reader, LINE_MAX) {
            Ok(Line::Eof) => {
                return Pumped {
                    done,
                    ended: Ended::Closed,
                };
            }
            Ok(Line::Text(l)) => {
                if let Some(tap) = masks.raw {
                    tap(&l);
                }
                let l = match masks.vars {
                    Some(m) => crate::session_env::mask_line(m, &l),
                    None => l,
                };
                reads.line(files, l)
            }
            Ok(Line::Overlong(prefix)) => {
                if let Some(tap) = masks.overlong {
                    tap(&prefix);
                }
                let message = format!("a line over {LINE_MAX} bytes was dropped");
                if !emit(SessionEvent::Error { message }) {
                    return Pumped {
                        done,
                        ended: Ended::Dropped,
                    };
                }
                continue;
            }
            Err(e) if is_pty_eof(&e) => {
                return Pumped {
                    done,
                    ended: Ended::Closed,
                };
            }
            Err(e) => {
                let message = format!("reading the session failed: {:?}", e.kind());
                emit(SessionEvent::Error { message });
                return Pumped {
                    done,
                    ended: Ended::Failed,
                };
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let parsed = parse(&line);
        if let (Some(r), Some(events)) = (&recorder, &parsed) {
            for e in events {
                if let SessionEvent::Started { session, .. } = e
                    && let Err(e) = r.append_conversation(session)
                {
                    tracing::warn!("conversation id not recorded: {e}");
                }
            }
        }
        let streamed = line.starts_with("{\"type\":\"stream_event\"");
        let written = match (&recorder, &parsed) {
            (Some(_), Some(_)) if streamed => None,
            (Some(r), Some(_)) => Some(r.append(&line)),
            (Some(r), None) => Some(r.append(&raw_record(&line))),
            (None, _) => None,
        };
        match written {
            Some(Err(e)) => {
                if let Some(message) = streak.failed(&e)
                    && !emit(SessionEvent::Error { message })
                {
                    return Pumped {
                        done,
                        ended: Ended::Dropped,
                    };
                }
            }
            Some(Ok(())) => streak.ok(),
            None => {}
        }
        let events = parsed.unwrap_or_else(|| vec![SessionEvent::Text { text: line }]);
        for event in events {
            let event = match masks.vars {
                Some(mask) => match preview.pass(mask, event) {
                    Some(e) => e,
                    None => continue,
                },
                None => event,
            };
            done |= event.kind() == EventKind::Done;
            if !emit(event) {
                return Pumped {
                    done,
                    ended: Ended::Dropped,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests;
