use std::fmt;

use crate::limits::Limits;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u64,
    pub old_lines: u64,
    pub new_start: u64,
    pub new_lines: u64,
    pub lines: Vec<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

impl Attachment {
    pub fn mark(&self) -> String {
        format!("[{}, {} bytes]", self.media_type, self.bytes.len())
    }
}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.mark())
    }
}

#[derive(Clone, PartialEq)]
pub struct PermissionAsk {
    pub request_id: String,
    pub tool_name: String,
    pub display_name: String,
    pub input: serde_json::Value,
    pub description: String,
    pub suggestions: serde_json::Value,
    pub blocked_path: Option<String>,
    pub tool_use_id: String,
}

impl fmt::Debug for PermissionAsk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PermissionAsk")
            .field("request_id", &self.request_id)
            .field("tool_name", &self.tool_name)
            .finish_non_exhaustive()
    }
}

pub const ASK_USER_QUESTION: &str = "AskUserQuestion";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub question: String,
    pub header: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
}

impl PermissionAsk {
    pub fn is_question(&self) -> bool {
        self.tool_name == ASK_USER_QUESTION
    }

    pub fn questions(&self) -> Vec<Question> {
        if !self.is_question() {
            return Vec::new();
        }
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
        let all = self.input["questions"].as_array().into_iter().flatten();
        all.filter(|q| q["question"].is_string())
            .map(|q| Question {
                question: text(&q["question"]),
                header: text(&q["header"]),
                options: q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| QuestionOption {
                        label: text(&o["label"]),
                        description: text(&o["description"]),
                    })
                    .collect(),
                multi_select: q["multiSelect"].as_bool().unwrap_or(false),
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Permission {
    Allow,
    Answer(Vec<(String, String)>),
    Deny { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    Running,
    Completed,
    Ended(String),
}

#[derive(Clone, PartialEq, Eq)]
pub enum TaskChange {
    Started {
        description: String,
        subagent_type: String,
        background: bool,
    },
    Progress {
        steps: u64,
        last_tool: String,
    },
    Status(TaskStatus),
    Model(String),
    Handback(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Task {
    pub tool_use_id: String,
    pub change: TaskChange,
}

impl fmt::Debug for TaskChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Started { background, .. } => {
                return write!(f, "Started(background: {background}, hidden)");
            }
            Self::Progress { steps, .. } => return write!(f, "Progress({steps}, hidden)"),
            Self::Status(s) => return write!(f, "Status({s:?})"),
            Self::Model(_) => "Model",
            Self::Handback(_) => "Handback",
        };
        write!(f, "{name}(hidden)")
    }
}

impl fmt::Debug for Task {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task")
            .field("tool_use_id", &self.tool_use_id)
            .field("change", &self.change)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub message_id: String,
    pub request_id: Option<String>,
    pub model: Option<String>,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: Option<u64>,
    pub at: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Started,
    Text,
    Thinking,
    Delta,
    ToolCall,
    ToolResult,
    Diff,
    Cost,
    Context,
    Usage,
    At,
    Limits,
    PermissionAsked,
    PermissionAnswered,
    Done,
    Error,
    Warning,
    Child,
    Task,
    Read,
}

#[derive(Clone, PartialEq)]
pub enum SessionEvent {
    Started {
        model: String,
        mode: String,
        session: String,
        commands: Vec<String>,
    },
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    Delta {
        thinking: bool,
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolResult {
        id: String,
        content: String,
        is_error: bool,
    },
    Diff {
        path: String,
        hunks: Vec<Hunk>,
    },
    Cost {
        usd: f64,
    },
    Context {
        used: Option<u64>,
        window: Option<u64>,
    },
    Usage(Box<Usage>),
    At {
        id: String,
        at: i64,
        result: bool,
    },
    Limits(Limits),
    PermissionAsked(Box<PermissionAsk>),
    PermissionAnswered {
        request_id: String,
        allowed: bool,
    },
    Done {
        success: bool,
        text: String,
    },
    Error {
        message: String,
    },
    Warning {
        message: String,
    },
    Child {
        parent: String,
        event: Box<SessionEvent>,
    },
    Task(Box<Task>),
    Read,
}

impl SessionEvent {
    pub fn under(parent: Option<&str>, event: Self) -> Self {
        match parent {
            Some(p) => Self::Child {
                parent: p.to_owned(),
                event: Box::new(event),
            },
            None => event,
        }
    }

    pub fn parent(&self) -> Option<&str> {
        match self {
            Self::Child { parent, .. } => Some(parent),
            _ => None,
        }
    }

    pub fn inner(&self) -> &Self {
        let mut e = self;
        while let Self::Child { event, .. } = e {
            e = event;
        }
        e
    }

    pub fn kind(&self) -> EventKind {
        match self {
            Self::Child { .. } => EventKind::Child,
            Self::Task(_) => EventKind::Task,
            Self::Started { .. } => EventKind::Started,
            Self::Text { .. } => EventKind::Text,
            Self::Thinking { .. } => EventKind::Thinking,
            Self::Delta { .. } => EventKind::Delta,
            Self::ToolCall { .. } => EventKind::ToolCall,
            Self::ToolResult { .. } => EventKind::ToolResult,
            Self::Diff { .. } => EventKind::Diff,
            Self::Cost { .. } => EventKind::Cost,
            Self::Context { .. } => EventKind::Context,
            Self::Usage(_) => EventKind::Usage,
            Self::At { .. } => EventKind::At,
            Self::Limits(_) => EventKind::Limits,
            Self::PermissionAsked(_) => EventKind::PermissionAsked,
            Self::PermissionAnswered { .. } => EventKind::PermissionAnswered,
            Self::Done { .. } => EventKind::Done,
            Self::Error { .. } => EventKind::Error,
            Self::Warning { .. } => EventKind::Warning,
            Self::Read => EventKind::Read,
        }
    }
}

impl fmt::Debug for SessionEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SessionEvent::{:?}(hidden)", self.kind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_names_each_variant() {
        let all = [
            (
                SessionEvent::Started {
                    model: String::new(),
                    mode: String::new(),
                    session: String::new(),
                    commands: Vec::new(),
                },
                EventKind::Started,
            ),
            (
                SessionEvent::Text {
                    text: String::new(),
                },
                EventKind::Text,
            ),
            (
                SessionEvent::Thinking {
                    text: String::new(),
                },
                EventKind::Thinking,
            ),
            (
                SessionEvent::Delta {
                    thinking: true,
                    text: String::new(),
                },
                EventKind::Delta,
            ),
            (
                SessionEvent::ToolCall {
                    id: String::new(),
                    name: String::new(),
                    input: serde_json::Value::Null,
                },
                EventKind::ToolCall,
            ),
            (
                SessionEvent::ToolResult {
                    id: String::new(),
                    content: String::new(),
                    is_error: false,
                },
                EventKind::ToolResult,
            ),
            (
                SessionEvent::Diff {
                    path: String::new(),
                    hunks: vec![],
                },
                EventKind::Diff,
            ),
            (SessionEvent::Cost { usd: 0.0 }, EventKind::Cost),
            (
                SessionEvent::Context {
                    used: None,
                    window: None,
                },
                EventKind::Context,
            ),
            (SessionEvent::Limits(Limits::default()), EventKind::Limits),
            (
                SessionEvent::PermissionAsked(Box::new(PermissionAsk {
                    request_id: String::new(),
                    tool_name: String::new(),
                    display_name: String::new(),
                    input: serde_json::Value::Null,
                    description: String::new(),
                    suggestions: serde_json::Value::Null,
                    blocked_path: None,
                    tool_use_id: String::new(),
                })),
                EventKind::PermissionAsked,
            ),
            (
                SessionEvent::PermissionAnswered {
                    request_id: String::new(),
                    allowed: true,
                },
                EventKind::PermissionAnswered,
            ),
            (
                SessionEvent::Done {
                    success: true,
                    text: String::new(),
                },
                EventKind::Done,
            ),
            (
                SessionEvent::Error {
                    message: String::new(),
                },
                EventKind::Error,
            ),
            (
                SessionEvent::under(Some("toolu_1"), SessionEvent::Cost { usd: 0.0 }),
                EventKind::Child,
            ),
            (
                SessionEvent::Task(Box::new(Task {
                    tool_use_id: String::new(),
                    change: TaskChange::Status(TaskStatus::Running),
                })),
                EventKind::Task,
            ),
        ];
        for (event, kind) in all {
            assert_eq!(event.kind(), kind);
        }
    }

    #[test]
    fn an_ask_shows_its_id_and_tool_but_never_its_input() {
        let ask = PermissionAsk {
            request_id: "id_1".into(),
            tool_name: "Bash".into(),
            display_name: "Bash".into(),
            input: serde_json::json!({"command": "echo hunter2-secret"}),
            description: String::new(),
            suggestions: serde_json::Value::Null,
            blocked_path: None,
            tool_use_id: String::new(),
        };
        let shown = format!("{ask:?}");
        assert!(shown.contains("id_1") && shown.contains("Bash"));
        assert!(!shown.contains("hunter2"));
    }

    #[test]
    fn a_child_event_keeps_its_parent_and_unwraps_to_itself() {
        let text = || SessionEvent::Text { text: "a".into() };
        assert_eq!(SessionEvent::under(None, text()), text());
        assert_eq!(SessionEvent::under(None, text()).parent(), None);
        let inner = SessionEvent::under(Some("toolu_2"), text());
        let outer = SessionEvent::under(Some("toolu_1"), inner);
        assert_eq!(outer.parent(), Some("toolu_1"));
        assert_eq!(outer.inner(), &text());
        assert_eq!(text().inner(), &text());
        let secret = SessionEvent::Text {
            text: "hunter2-secret".into(),
        };
        let shown = format!("{:?}", SessionEvent::under(Some("t"), secret));
        assert!(shown.contains("Child") && !shown.contains("hunter2"));
    }

    #[test]
    fn a_task_shows_its_call_and_kind_but_never_its_text() {
        let task = |change| Task {
            tool_use_id: "toolu_7".into(),
            change,
        };
        let secret = || "hunter2-secret".to_owned();
        for change in [
            TaskChange::Started {
                description: secret(),
                subagent_type: secret(),
                background: true,
            },
            TaskChange::Progress {
                steps: 3,
                last_tool: secret(),
            },
            TaskChange::Model(secret()),
            TaskChange::Handback(secret()),
            TaskChange::Status(TaskStatus::Completed),
        ] {
            let shown = format!("{:?}", task(change));
            assert!(shown.contains("toolu_7"), "{shown}");
            assert!(!shown.contains("hunter2"), "{shown}");
        }
    }

    #[test]
    fn debug_hides_the_payload() {
        let e = SessionEvent::Text {
            text: "hunter2-secret".into(),
        };
        let shown = format!("{e:?}");
        assert!(!shown.contains("hunter2"));
        assert!(shown.contains("Text"));
    }
}
