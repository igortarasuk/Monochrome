mod agents;
mod audit;
mod env;
mod general;
mod linear;
mod notify;
mod repos;
mod state;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::Context;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::domain::{Repo, RepoId};
use crate::store::{self, Store, repos as repo_rows};

pub use agents::{AgentSettings, Checkout, Chosen, GitIdentity, ProfileLine, parse_profile};
#[cfg(test)]
use audit::write_shrinking;
pub use audit::{
    AuditSettings, DEFAULT_UPSTREAM, EditError, Fault, SessionAudit, edit_rules, edit_rules_marked,
    loopback, parse_rules, pin_to_project, project_key, rules_for, stored_rules,
    stored_rules_marked,
};
pub use env::{
    Branches, EnvKind, EnvLoad, EnvOp, EnvRow, EnvSettings, EnvValue, EnvVar, MASK_MIN, ScopeRows,
    check_list, check_name, check_var, maskable, parse_env,
};
pub use general::{
    CodeColours, DiffLayout, FileIcons, GeneralSettings, LogLevel, SoftWrap, Theme, TrailingNewline,
};
pub use linear::{
    LinearSettings, PLANNER as LINEAR_PLANNER, REFRESH_DEFAULT as LINEAR_REFRESH_DEFAULT,
};
pub use notify::NotifySettings;
#[cfg(any(test, feature = "test-support"))]
pub use repos::plant_shelf;
pub use repos::{GroupMeta, RepositorySettings, Shelf};
pub use state::{State, issue_labels, speech_server};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Global,
    Repo(RepoId),
}

impl Scope {
    pub fn text(&self) -> String {
        match self {
            Scope::Global => "global".into(),
            Scope::Repo(id) => id.0.to_string(),
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text == "global" {
            return Some(Scope::Global);
        }
        uuid::Uuid::parse_str(text)
            .ok()
            .map(|u| Scope::Repo(RepoId(u)))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Store(#[from] store::Error),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Key<T> {
    setting: Setting,
    name: &'static str,
    default: fn() -> T,
}

impl<T> Key<T> {
    pub const fn new(setting: Setting, default: fn() -> T) -> Self {
        Self {
            setting,
            name: setting.name(),
            default,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub seq: u64,
    pub scope: Scope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    General,
    Repositories,
    Git,
    Notifications,
    Linear,
    Agents,
    Monos,
    Audit,
    Sync,
    Tools,
}

impl Section {
    pub const ALL: [Section; 10] = [
        Section::General,
        Section::Repositories,
        Section::Git,
        Section::Notifications,
        Section::Linear,
        Section::Agents,
        Section::Monos,
        Section::Audit,
        Section::Sync,
        Section::Tools,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Repositories => "Repositories",
            Section::Git => "Git",
            Section::Notifications => "Notifications",
            Section::Linear => "Linear",
            Section::Agents => "Agents",
            Section::Monos => "Monos",
            Section::Audit => "Audit",
            Section::Sync => "Sync",
            Section::Tools => "Tools",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeKind {
    Global,
    Repo,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number { min: u16, max: u16 },
    Choice(&'static [&'static str]),
    Bool,
    List,
    Secret,
}

pub const FORGE_REFRESH_DEFAULT: u16 = 60;
const FORGE_REFRESH_MAX: u16 = 3600;

pub const DIFF_LONG_LINE_DEFAULT: u16 = 10_000;
const DIFF_LONG_LINE_MIN: u16 = 100;
const DIFF_LONG_LINE_MAX: u16 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Storage {
    Table,
    RepoRow,
    Secret,
    Private,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Setting {
    Editor,
    MoreEditors,
    Theme,
    CodeColours,
    Glass,
    GlassOpacity,
    UiFontSize,
    MonoFontSize,
    TrailingNewline,
    InlineBlame,
    DiffLayout,
    DiffWrap,
    SoftWrap,
    FileIcons,
    Minimap,
    Motion,
    TerminalCopy,
    LogLevel,
    DefaultBranch,
    AllowDirectCommits,
    GitBinary,
    BranchPattern,
    Sounds,
    Banners,
    NotifyAgentDone,
    NotifyNeedsInput,
    NotifyCiFailed,
    LinearToken,
    LinearEndpoint,
    LinearKeyFile,
    LinearTeam,
    LinearProjects,
    LinearPlanner,
    LinearWeekTargetHours,
    LinearRefreshSecs,
    ForgeRefreshSecs,
    DiffLongLineChars,
    LintTflint,
    LintAnsibleLint,
    LintGolangciLint,
    LintGovulncheck,
    AgentProfiles,
    AgentModel,
    AgentMode,
    AgentEffort,
    AgentBypass,
    AgentProfile,
    AgentCheckout,
    AuditRetentionDays,
    AuditRules,
    AuditProxy,
    AuditSensitiveFiles,
    ApiUpstream,
    SessionEnv,
}

impl Setting {
    pub const ALL: [Setting; 54] = [
        Setting::Editor,
        Setting::MoreEditors,
        Setting::Theme,
        Setting::CodeColours,
        Setting::Glass,
        Setting::GlassOpacity,
        Setting::UiFontSize,
        Setting::MonoFontSize,
        Setting::TrailingNewline,
        Setting::InlineBlame,
        Setting::DiffLayout,
        Setting::DiffWrap,
        Setting::SoftWrap,
        Setting::FileIcons,
        Setting::Minimap,
        Setting::Motion,
        Setting::TerminalCopy,
        Setting::LogLevel,
        Setting::DefaultBranch,
        Setting::AllowDirectCommits,
        Setting::LintTflint,
        Setting::LintAnsibleLint,
        Setting::LintGolangciLint,
        Setting::LintGovulncheck,
        Setting::GitBinary,
        Setting::BranchPattern,
        Setting::ForgeRefreshSecs,
        Setting::DiffLongLineChars,
        Setting::Sounds,
        Setting::Banners,
        Setting::NotifyAgentDone,
        Setting::NotifyNeedsInput,
        Setting::NotifyCiFailed,
        Setting::LinearToken,
        Setting::LinearEndpoint,
        Setting::LinearKeyFile,
        Setting::LinearTeam,
        Setting::LinearProjects,
        Setting::LinearPlanner,
        Setting::LinearWeekTargetHours,
        Setting::LinearRefreshSecs,
        Setting::AgentProfiles,
        Setting::AgentModel,
        Setting::AgentMode,
        Setting::AgentEffort,
        Setting::AgentBypass,
        Setting::AgentProfile,
        Setting::AgentCheckout,
        Setting::SessionEnv,
        Setting::AuditRetentionDays,
        Setting::AuditProxy,
        Setting::AuditSensitiveFiles,
        Setting::ApiUpstream,
        Setting::AuditRules,
    ];

    const fn name(self) -> &'static str {
        match self {
            Setting::Editor => "general.editor",
            Setting::MoreEditors => "general.more_editors",
            Setting::Theme => "general.theme",
            Setting::CodeColours => "general.code_colours",
            Setting::Glass => "general.glass",
            Setting::GlassOpacity => "general.glass_opacity",
            Setting::UiFontSize => "general.ui_font_size",
            Setting::MonoFontSize => "general.mono_font_size",
            Setting::TrailingNewline => "editor.trailing_newline",
            Setting::InlineBlame => "editor.inline_blame",
            Setting::DiffLayout => "diff.layout",
            Setting::DiffWrap => "diff.wrap",
            Setting::SoftWrap => "editor.soft_wrap",
            Setting::FileIcons => "general.file_icons",
            Setting::Minimap => "general.minimap",
            Setting::Motion => "general.motion",
            Setting::TerminalCopy => "general.terminal_copy",
            Setting::LogLevel => "general.log_level",
            Setting::DefaultBranch => "repo.default_branch",
            Setting::AllowDirectCommits => "repo.allow_direct_commits",
            Setting::GitBinary => "git.binary",
            Setting::BranchPattern => "git.branch_pattern",
            Setting::Sounds => "notify.sounds",
            Setting::Banners => "notify.banners",
            Setting::NotifyAgentDone => "notify.agent_done",
            Setting::NotifyNeedsInput => "notify.needs_input",
            Setting::NotifyCiFailed => "notify.ci_failed",
            Setting::LinearToken => "linear.token",
            Setting::LinearEndpoint => "linear.endpoint",
            Setting::LinearKeyFile => "linear.key_file",
            Setting::LinearTeam => "linear.team",
            Setting::LinearProjects => "linear.projects",
            Setting::LinearPlanner => "linear.planner",
            Setting::LinearWeekTargetHours => "linear.week_target_hours",
            Setting::LinearRefreshSecs => "linear.refresh_secs",
            Setting::ForgeRefreshSecs => "forge.refresh_secs",
            Setting::DiffLongLineChars => "diff.long_line_chars",
            Setting::LintTflint => "lint.tflint",
            Setting::LintAnsibleLint => "lint.ansible_lint",
            Setting::LintGolangciLint => "lint.golangci_lint",
            Setting::LintGovulncheck => "lint.govulncheck",
            Setting::AgentProfiles => "agents.profiles",
            Setting::AgentModel => "agents.model",
            Setting::AgentMode => "agents.permission_mode",
            Setting::AgentEffort => "agents.effort",
            Setting::AgentBypass => "agents.allow_bypass",
            Setting::AgentProfile => "agents.profile",
            Setting::AgentCheckout => "agents.checkout",
            Setting::AuditRetentionDays => "audit.retention_days",
            Setting::AuditRules => "audit.rules",
            Setting::AuditProxy => "audit.proxy",
            Setting::AuditSensitiveFiles => "audit.sensitive_files",
            Setting::ApiUpstream => "api.upstream",
            Setting::SessionEnv => "agents.env",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Setting::ALL.into_iter().find(|s| s.name() == name)
    }

    fn storage(self) -> Storage {
        match self {
            Setting::DefaultBranch | Setting::AllowDirectCommits => Storage::RepoRow,
            Setting::LinearToken => Storage::Secret,
            Setting::SessionEnv => Storage::Private,
            _ => Storage::Table,
        }
    }

    pub fn section(self) -> Section {
        match self {
            Setting::Editor
            | Setting::MoreEditors
            | Setting::Theme
            | Setting::CodeColours
            | Setting::Glass
            | Setting::GlassOpacity
            | Setting::UiFontSize
            | Setting::MonoFontSize
            | Setting::TrailingNewline
            | Setting::InlineBlame
            | Setting::DiffLayout
            | Setting::DiffWrap
            | Setting::SoftWrap
            | Setting::FileIcons
            | Setting::Minimap
            | Setting::Motion
            | Setting::TerminalCopy
            | Setting::Sounds
            | Setting::Banners
            | Setting::LogLevel => Section::General,
            Setting::DefaultBranch
            | Setting::AllowDirectCommits
            | Setting::LintTflint
            | Setting::LintAnsibleLint
            | Setting::LintGolangciLint
            | Setting::LintGovulncheck => Section::Repositories,
            Setting::GitBinary
            | Setting::BranchPattern
            | Setting::ForgeRefreshSecs
            | Setting::DiffLongLineChars => Section::Git,
            Setting::NotifyAgentDone | Setting::NotifyNeedsInput | Setting::NotifyCiFailed => {
                Section::Notifications
            }
            Setting::LinearToken
            | Setting::LinearEndpoint
            | Setting::LinearKeyFile
            | Setting::LinearTeam
            | Setting::LinearProjects
            | Setting::LinearPlanner
            | Setting::LinearWeekTargetHours
            | Setting::LinearRefreshSecs => Section::Linear,
            Setting::AgentProfiles
            | Setting::AgentModel
            | Setting::AgentMode
            | Setting::AgentEffort
            | Setting::AgentBypass
            | Setting::AgentProfile
            | Setting::AgentCheckout
            | Setting::SessionEnv => Section::Agents,
            Setting::AuditRetentionDays
            | Setting::AuditRules
            | Setting::AuditProxy
            | Setting::AuditSensitiveFiles
            | Setting::ApiUpstream => Section::Audit,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Setting::Editor => "External editor command",
            Setting::MoreEditors => "More editors",
            Setting::Theme => "Theme",
            Setting::CodeColours => "Editor colours",
            Setting::Glass => "Glass",
            Setting::GlassOpacity => "Glass opacity",
            Setting::UiFontSize => "UI font size",
            Setting::MonoFontSize => "Mono font size",
            Setting::TrailingNewline => "Trailing newline",
            Setting::InlineBlame => "Inline blame",
            Setting::DiffLayout => "Diff layout",
            Setting::DiffWrap => "Wrap diff lines",
            Setting::SoftWrap => "Soft wrap",
            Setting::FileIcons => "File icons",
            Setting::Minimap => "Minimap",
            Setting::Motion => "Motion",
            Setting::TerminalCopy => "Ctrl+C/Ctrl+V copy and paste in terminals",
            Setting::LogLevel => "Log level",
            Setting::DefaultBranch => "Default branch",
            Setting::AllowDirectCommits => "Allow direct commits",
            Setting::GitBinary => "Git binary path",
            Setting::BranchPattern => "Branch name pattern",
            Setting::Sounds => "Sounds",
            Setting::Banners => "Banners",
            Setting::NotifyAgentDone => "Agent finished",
            Setting::NotifyNeedsInput => "Agent needs input",
            Setting::NotifyCiFailed => "CI failed",
            Setting::LinearToken => "Linear API token",
            Setting::LinearEndpoint => "Linear endpoint",
            Setting::LinearKeyFile => "Linear key file",
            Setting::LinearTeam => "Linear team key",
            Setting::LinearProjects => "Linear projects",
            Setting::LinearPlanner => "Sprint planner",
            Setting::LinearWeekTargetHours => "Week target (hours)",
            Setting::LinearRefreshSecs => "Linear cycle refresh (seconds)",
            Setting::ForgeRefreshSecs => "Merge request refresh (seconds)",
            Setting::DiffLongLineChars => "Long diff lines (characters)",
            Setting::LintTflint => "Lint with tflint",
            Setting::LintAnsibleLint => "Lint with ansible-lint",
            Setting::LintGolangciLint => "Lint with golangci-lint",
            Setting::LintGovulncheck => "Scan with govulncheck",
            Setting::AgentProfiles => "Claude profiles",
            Setting::AgentModel => "Agent model",
            Setting::AgentMode => "Agent permission mode",
            Setting::AgentEffort => "Agent effort",
            Setting::AgentBypass => "Allow Bypass permissions",
            Setting::AgentProfile => "Agent profile",
            Setting::AgentCheckout => "Agent checkout",
            Setting::AuditRetentionDays => "Retention (days)",
            Setting::AuditRules => "Redaction rules",
            Setting::AuditProxy => "Egress proxy",
            Setting::AuditSensitiveFiles => "Sensitive files",
            Setting::ApiUpstream => "API upstream",
            Setting::SessionEnv => "Session variables",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Setting::Editor => "argv, no shell; empty means no editor program",
            Setting::MoreEditors => "more commands for a project's Open in editor, one per row",
            Setting::Theme => "applies at next start",
            Setting::CodeColours => "code highlighting; applies at next start",
            Setting::Glass => {
                "applies at next start; the desktop shows through the window; blurred where the compositor blurs (macOS, KDE on Wayland)"
            }
            Setting::UiFontSize | Setting::MonoFontSize => "8 to 32 px",
            Setting::GlassOpacity => "30 to 100 %",
            Setting::TrailingNewline => "on save: keep the file's own, ensure one, or strip it",
            Setting::InlineBlame => "author and age of the current line, after its text",
            Setting::DiffLayout => {
                "diff tabs not switched by hand: sides left and right, or stacked"
            }
            Setting::DiffWrap => "wrap long diff lines at the pane's width, or scroll sideways",
            Setting::SoftWrap => "new editor tabs: wrap at the editor's width, or scroll sideways",
            Setting::FileIcons => "file-type icons: Material in colour, or Seti in grey",
            Setting::Minimap => "the editor's scrollbar as a map of the file, or a thin bar",
            Setting::Motion => "the slow drift behind empty panes; off draws it still",
            Setting::TerminalCopy => {
                "Ctrl+C copies a selection, else interrupts; off: both go to the program"
            }
            Setting::LogLevel => "the log file's level; stderr keeps warnings; next start",
            Setting::DefaultBranch => "commits straight to it are refused unless allowed",
            Setting::AllowDirectCommits => "per repository",
            Setting::GitBinary => "absolute path; empty finds git on PATH",
            Setting::BranchPattern => "placeholders {task} and {slug}; no spaces",
            Setting::Sounds => "a short cue when an agent finishes or needs an answer",
            Setting::Banners => {
                "macOS banners when the window is away or the session is out of sight; asks for permission"
            }
            Setting::NotifyAgentDone | Setting::NotifyNeedsInput | Setting::NotifyCiFailed => {
                "notify about it; a project overrides this; a muted project stays quiet"
            }
            Setting::LinearToken => "personal API key; kept apart from the settings rows",
            Setting::LinearEndpoint => "GraphQL URL; empty uses Linear's public endpoint",
            Setting::LinearKeyFile => {
                "absolute path of a file with the API key; used when no token is set"
            }
            Setting::LinearTeam => "team key such as ENG; empty uses your first team",
            Setting::LinearProjects => {
                "projects a new issue is filed under, comma separated; empty uses the projects you are a member of"
            }
            Setting::LinearPlanner => "the mono the Calendar button made to plan the sprint",
            Setting::LinearWeekTargetHours => "1 to 80; hours the weekly plan aims for",
            Setting::LinearRefreshSecs => {
                "0 to 3600; 0 turns the refresh off; while Calendar is shown"
            }
            Setting::ForgeRefreshSecs => "0 to 3600; 0 turns the refresh off; applies at once",
            Setting::DiffLongLineChars => {
                "100 to 60000; a longer line is cut, without word diff or colours"
            }
            Setting::LintTflint
            | Setting::LintAnsibleLint
            | Setting::LintGolangciLint
            | Setting::LintGovulncheck => {
                "runs when the repository has matching files; a repository overrides it"
            }
            Setting::AgentProfiles => {
                "Name = config dir (CLAUDE_CONFIG_DIR) | Git Name <email>; the identity is optional and signs the profile's commits; a window works under one profile, picked in the rail"
            }
            Setting::AgentModel => "alias or full name; a session fills it unless not set",
            Setting::AgentMode => {
                "the CLI's modes; empty launches in auto; a session fills it unless not set"
            }
            Setting::AgentEffort => "an --effort level; empty passes none",
            Setting::AgentBypass => {
                "new sessions may switch to bypassPermissions; running ones keep theirs"
            }
            Setting::AgentProfile => "the Start control's profile chip; empty is Default",
            Setting::AgentCheckout => "the Start control's checkout chip: own worktree or current",
            Setting::AuditRetentionDays => {
                "0 to 3650; per project, applied at start; 0 keeps everything"
            }
            Setting::AuditRules => "ordered; built-ins can be turned off, not removed",
            Setting::AuditProxy => "sessions send the model's traffic through a masking proxy",
            Setting::AuditSensitiveFiles => {
                "file name globs, one per line; every value read from them is masked"
            }
            Setting::ApiUpstream => "the model API the proxy forwards to",
            Setting::SessionEnv => "variables an agent session gets in its environment",
        }
    }

    pub fn advanced(self) -> bool {
        matches!(
            self,
            Setting::LinearEndpoint
                | Setting::LinearKeyFile
                | Setting::LinearProjects
                | Setting::LinearRefreshSecs
                | Setting::AuditSensitiveFiles
        )
    }

    pub fn in_overlay(self) -> bool {
        !matches!(
            self,
            Setting::LinearWeekTargetHours
                | Setting::LinearPlanner
                | Setting::AgentProfile
                | Setting::AgentCheckout
                | Setting::AuditRules
                | Setting::SessionEnv
                | Setting::DiffWrap
        )
    }

    pub fn scope_kind(self) -> ScopeKind {
        match self {
            Setting::DefaultBranch
            | Setting::AllowDirectCommits
            | Setting::AgentModel
            | Setting::AgentMode
            | Setting::AgentEffort
            | Setting::AgentBypass
            | Setting::AgentProfile
            | Setting::AgentCheckout => ScopeKind::Repo,
            Setting::BranchPattern
            | Setting::NotifyAgentDone
            | Setting::NotifyNeedsInput
            | Setting::NotifyCiFailed
            | Setting::LintTflint
            | Setting::LintAnsibleLint
            | Setting::LintGolangciLint
            | Setting::LintGovulncheck
            | Setting::AuditProxy
            | Setting::AuditSensitiveFiles
            | Setting::SessionEnv => ScopeKind::Both,
            _ => ScopeKind::Global,
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Setting::Theme => Kind::Choice(&general::THEMES),
            Setting::CodeColours => Kind::Choice(&general::CODE_COLOURS),
            Setting::TrailingNewline => Kind::Choice(&general::TRAILING),
            Setting::DiffLayout => Kind::Choice(&general::DIFF_LAYOUTS),
            Setting::SoftWrap => Kind::Choice(&general::SOFT_WRAPS),
            Setting::FileIcons => Kind::Choice(&general::FILE_ICON_SETS),
            Setting::LogLevel => Kind::Choice(&general::LOG_LEVELS),
            Setting::AuditRetentionDays => Kind::Number {
                min: 0,
                max: audit::RETENTION_MAX,
            },
            Setting::AgentCheckout => Kind::Choice(&agents::CHECKOUTS),
            Setting::AgentMode => Kind::Choice(&agents::MODES),
            Setting::ForgeRefreshSecs | Setting::LinearRefreshSecs => Kind::Number {
                min: 0,
                max: FORGE_REFRESH_MAX,
            },
            Setting::DiffLongLineChars => Kind::Number {
                min: DIFF_LONG_LINE_MIN,
                max: DIFF_LONG_LINE_MAX,
            },
            Setting::UiFontSize | Setting::MonoFontSize => Kind::Number {
                min: general::FONT_MIN,
                max: general::FONT_MAX,
            },
            Setting::GlassOpacity => Kind::Number {
                min: general::OPACITY_MIN,
                max: general::OPACITY_MAX,
            },
            Setting::AllowDirectCommits
            | Setting::InlineBlame
            | Setting::DiffWrap
            | Setting::Minimap
            | Setting::Motion
            | Setting::Glass
            | Setting::TerminalCopy
            | Setting::Sounds
            | Setting::Banners
            | Setting::NotifyAgentDone
            | Setting::NotifyNeedsInput
            | Setting::NotifyCiFailed
            | Setting::LintTflint
            | Setting::LintAnsibleLint
            | Setting::LintGolangciLint
            | Setting::LintGovulncheck
            | Setting::AuditProxy
            | Setting::AgentBypass => Kind::Bool,
            Setting::LinearWeekTargetHours => Kind::Number {
                min: linear::WEEK_TARGET_MIN,
                max: linear::WEEK_TARGET_MAX,
            },
            Setting::MoreEditors | Setting::AgentProfiles | Setting::AuditSensitiveFiles => {
                Kind::List
            }
            Setting::LinearToken => Kind::Secret,
            _ => Kind::Text,
        }
    }

    fn default_value(self) -> Value {
        fn of<T: Serialize>(k: &Key<T>) -> Value {
            json!((k.default)())
        }
        match self {
            Setting::Editor => of(&general::EDITOR),
            Setting::Theme => of(&general::THEME),
            Setting::CodeColours => of(&general::CODE_COLOURS_KEY),
            Setting::Glass => of(&general::GLASS),
            Setting::GlassOpacity => of(&general::GLASS_OPACITY),
            Setting::UiFontSize => of(&general::UI_FONT_SIZE),
            Setting::MonoFontSize => of(&general::MONO_FONT_SIZE),
            Setting::TrailingNewline => of(&general::TRAILING_NEWLINE),
            Setting::AllowDirectCommits | Setting::AgentBypass => Value::Bool(false),
            Setting::InlineBlame => of(&general::INLINE_BLAME),
            Setting::DiffLayout => of(&general::DIFF_LAYOUT),
            Setting::DiffWrap => of(&general::DIFF_WRAP),
            Setting::SoftWrap => of(&general::SOFT_WRAP),
            Setting::FileIcons => of(&general::FILE_ICONS),
            Setting::Minimap => of(&general::MINIMAP),
            Setting::Motion => of(&general::MOTION),
            Setting::TerminalCopy => of(&general::TERMINAL_COPY),
            Setting::LogLevel => of(&general::LOG_LEVEL),
            Setting::AuditRetentionDays => of(&audit::RETENTION_DAYS),
            Setting::AuditRules => of(&audit::RULES),
            Setting::AuditProxy => of(&audit::PROXY),
            Setting::ApiUpstream => of(&audit::UPSTREAM),
            Setting::SessionEnv => of(&env::ENV),
            Setting::Sounds => of(&notify::SOUNDS),
            Setting::Banners => of(&notify::BANNERS),
            Setting::NotifyAgentDone => of(&notify::AGENT_DONE),
            Setting::NotifyNeedsInput => of(&notify::NEEDS_INPUT),
            Setting::NotifyCiFailed => of(&notify::CI_FAILED),
            Setting::LintTflint
            | Setting::LintAnsibleLint
            | Setting::LintGolangciLint
            | Setting::LintGovulncheck => Value::Bool(true),
            Setting::MoreEditors | Setting::AgentProfiles => Value::Array(Vec::new()),
            Setting::AuditSensitiveFiles => Value::Array(
                crate::redact::SENSITIVE_FILES
                    .iter()
                    .map(|g| Value::String((*g).to_owned()))
                    .collect(),
            ),
            Setting::DefaultBranch
            | Setting::GitBinary
            | Setting::LinearEndpoint
            | Setting::LinearKeyFile
            | Setting::LinearToken
            | Setting::LinearTeam
            | Setting::LinearProjects
            | Setting::LinearPlanner
            | Setting::AgentModel
            | Setting::AgentMode
            | Setting::AgentEffort
            | Setting::AgentProfile => Value::String(String::new()),
            Setting::LinearWeekTargetHours => Value::from(linear::WEEK_TARGET_DEFAULT),
            Setting::LinearRefreshSecs => Value::from(linear::REFRESH_DEFAULT),
            Setting::AgentCheckout => of(&agents::CHECKOUT),
            Setting::BranchPattern => Value::String("{task}-{slug}".into()),
            Setting::ForgeRefreshSecs => Value::from(FORGE_REFRESH_DEFAULT),
            Setting::DiffLongLineChars => Value::from(DIFF_LONG_LINE_DEFAULT),
        }
    }

    pub fn default_text(self) -> String {
        value_text(&self.default_value())
    }

    pub fn parse(self, text: &str) -> std::result::Result<Parsed, String> {
        self.parse_json(text).map(Parsed)
    }

    fn parse_json(self, text: &str) -> std::result::Result<Value, String> {
        let t = text.trim();
        match self {
            Setting::GitBinary => absolute_or_empty(t, "git binary"),
            Setting::LinearKeyFile => absolute_or_empty(t, "key file"),
            Setting::LinearEndpoint => linear::endpoint(t),
            Setting::LinearTeam => linear::team(t),
            Setting::LinearProjects => Ok(Value::String(linear::projects_text(t))),
            Setting::LinearPlanner => linear::planner(t),
            Setting::LinearToken => linear::token(t),
            Setting::LinearWeekTargetHours => linear::week_target(t),
            Setting::Editor => {
                split_argv(t)?;
                Ok(Value::String(t.into()))
            }
            Setting::MoreEditors => more_editors(t),
            Setting::AuditSensitiveFiles => audit::sensitive_files(t),
            Setting::AuditRetentionDays => audit::retention(t),
            Setting::AuditRules => audit::rules_text(t),
            Setting::ApiUpstream => audit::upstream(t),
            Setting::AgentProfiles => agents::profiles(text),
            Setting::AgentModel | Setting::AgentEffort => agents::model(t),
            Setting::AgentMode => agents::mode(t),
            Setting::AgentProfile => agents::profile_name(t),
            Setting::SessionEnv => env::env_text(t),
            Setting::Theme
            | Setting::CodeColours
            | Setting::AgentCheckout
            | Setting::TrailingNewline
            | Setting::DiffLayout
            | Setting::SoftWrap
            | Setting::FileIcons
            | Setting::LogLevel => {
                let Kind::Choice(words) = self.kind() else {
                    unreachable!("choice settings have a choice kind")
                };
                if words.contains(&t) {
                    Ok(Value::String(t.into()))
                } else {
                    Err(format!("one of: {}", words.join(", ")))
                }
            }
            Setting::BranchPattern => no_space(t, "pattern"),
            Setting::ForgeRefreshSecs | Setting::LinearRefreshSecs => {
                let n: u16 = t.parse().map_err(|_| "a whole number".to_string())?;
                if n <= FORGE_REFRESH_MAX {
                    Ok(Value::from(n))
                } else {
                    Err(format!("between 0 and {FORGE_REFRESH_MAX}"))
                }
            }
            Setting::DiffLongLineChars => {
                let n: u16 = t.parse().map_err(|_| "a whole number".to_string())?;
                if (DIFF_LONG_LINE_MIN..=DIFF_LONG_LINE_MAX).contains(&n) {
                    Ok(Value::from(n))
                } else {
                    Err(format!(
                        "between {DIFF_LONG_LINE_MIN} and {DIFF_LONG_LINE_MAX}"
                    ))
                }
            }
            Setting::DefaultBranch => {
                if t.starts_with('-') || t.contains("..") {
                    return Err("not a valid branch name".into());
                }
                no_space(t, "branch")
            }
            Setting::AllowDirectCommits
            | Setting::InlineBlame
            | Setting::DiffWrap
            | Setting::Minimap
            | Setting::Motion
            | Setting::Glass
            | Setting::TerminalCopy
            | Setting::Sounds
            | Setting::Banners
            | Setting::NotifyAgentDone
            | Setting::NotifyNeedsInput
            | Setting::NotifyCiFailed
            | Setting::LintTflint
            | Setting::LintAnsibleLint
            | Setting::LintGolangciLint
            | Setting::LintGovulncheck
            | Setting::AuditProxy
            | Setting::AgentBypass => match t {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err("true or false".into()),
            },
            Setting::GlassOpacity => {
                let n: u16 = t.parse().map_err(|_| "a whole number".to_string())?;
                if (general::OPACITY_MIN..=general::OPACITY_MAX).contains(&n) {
                    Ok(Value::from(n))
                } else {
                    Err(format!(
                        "between {} and {}",
                        general::OPACITY_MIN,
                        general::OPACITY_MAX
                    ))
                }
            }
            Setting::UiFontSize | Setting::MonoFontSize => {
                let n: u16 = t.parse().map_err(|_| "a whole number".to_string())?;
                if (general::FONT_MIN..=general::FONT_MAX).contains(&n) {
                    Ok(Value::from(n))
                } else {
                    Err(format!(
                        "between {} and {}",
                        general::FONT_MIN,
                        general::FONT_MAX
                    ))
                }
            }
        }
    }

    fn validate(self, value: &Value) -> std::result::Result<(), String> {
        let typed = matches!(
            (self.kind(), value),
            (Kind::Bool, Value::Bool(_))
                | (Kind::Number { .. }, Value::Number(_))
                | (
                    Kind::Text | Kind::Choice(_) | Kind::Secret,
                    Value::String(_)
                )
                | (Kind::List, Value::Array(_))
        );
        if let (Kind::List, Value::Array(items)) = (self.kind(), value)
            && !items.iter().all(Value::is_string)
        {
            return Err("expected a list of strings".into());
        }
        if !typed {
            return Err(format!("expected {}", self.kind_word()));
        }
        self.parse_json(&value_text(value)).map(|_| ())
    }

    fn kind_word(self) -> &'static str {
        match self.kind() {
            Kind::Bool => "a boolean",
            Kind::Number { .. } => "a number",
            Kind::Text | Kind::Choice(_) | Kind::Secret => "a string",
            Kind::List => "a list of strings",
        }
    }

    fn check_scope(self, scope: &Scope) -> Result<()> {
        match (self.scope_kind(), scope) {
            (ScopeKind::Global, Scope::Repo(_)) => {
                Err(Error::Invalid(format!("{} is global only", self.label())))
            }
            (ScopeKind::Repo, Scope::Global) => Err(Error::Invalid(format!(
                "{} is set per repository",
                self.label()
            ))),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed(Value);

impl Parsed {
    pub fn text(&self) -> String {
        value_text(&self.0)
    }
}

pub fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) if items.iter().all(Value::is_string) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

fn absolute_or_empty(t: &str, what: &str) -> std::result::Result<Value, String> {
    if t.is_empty() || Path::new(t).is_absolute() {
        Ok(Value::String(t.into()))
    } else {
        Err(format!("the {what} must be an absolute path"))
    }
}

fn more_editors(t: &str) -> std::result::Result<Value, String> {
    let mut lines = Vec::new();
    for line in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if split_argv(line)?.is_empty() {
            return Err("an editor command needs a program".into());
        }
        lines.push(Value::String(line.to_owned()));
    }
    Ok(Value::Array(lines))
}

fn no_space(t: &str, what: &str) -> std::result::Result<Value, String> {
    if t.is_empty() {
        Err(format!("the {what} cannot be empty"))
    } else if t.chars().any(char::is_whitespace) {
        Err(format!("the {what} cannot contain spaces"))
    } else {
        Ok(Value::String(t.into()))
    }
}

pub fn split_argv(line: &str) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => cur.push(c),
                        None => return Err("unterminated single quote".into()),
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(e @ ('"' | '\\')) => cur.push(e),
                            Some(other) => {
                                cur.push('\\');
                                cur.push(other);
                            }
                            None => return Err("unterminated double quote".into()),
                        },
                        Some(c) => cur.push(c),
                        None => return Err("unterminated double quote".into()),
                    }
                }
            }
            '\\' => {
                started = true;
                cur.push(chars.next().ok_or("trailing backslash")?);
            }
            c if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            c => {
                started = true;
                cur.push(c);
            }
        }
    }
    if started {
        out.push(cur);
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    pub global: Vec<(Setting, String)>,
    pub secrets_set: Vec<Setting>,
    pub repos: Vec<RepoOverview>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoOverview {
    pub repo: Repo,
    pub overrides: Vec<(Setting, String)>,
}

fn immediate<T>(
    settings: &Settings,
    f: impl FnOnce(&rusqlite::Connection) -> Result<T>,
) -> Result<T> {
    let store = settings.store();
    store::atomic(store.conn(), || f(store.conn()))
}

pub struct Settings {
    store: Mutex<Store>,
    watchers: Mutex<HashMap<&'static str, watch::Sender<Change>>>,
}

impl Settings {
    pub fn new(store: Store) -> Self {
        Self {
            store: Mutex::new(store),
            watchers: Mutex::new(HashMap::new()),
        }
    }

    pub fn open_at(path: &Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        Ok(Self::new(Store::open(path)?))
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn with_store<T>(&self, f: impl FnOnce(&Store) -> T) -> T {
        f(&self.store())
    }

    pub fn get<T: DeserializeOwned>(&self, scope: &Scope, key: &Key<T>) -> Result<T> {
        let guard = self.store();
        let conn = guard.conn();
        let mut text = store::settings::get_text(conn, &scope.text(), key.name)?;
        if text.is_none() && *scope != Scope::Global {
            text = store::settings::get_text(conn, &Scope::Global.text(), key.name)?;
        }
        match text {
            Some(t) => Ok(serde_json::from_str(&t)?),
            None => Ok((key.default)()),
        }
    }

    pub fn get_own<T: DeserializeOwned>(&self, scope: &Scope, key: &Key<T>) -> Result<Option<T>> {
        let text = store::settings::get_text(self.store().conn(), &scope.text(), key.name)?;
        text.map(|t| serde_json::from_str(&t).map_err(Error::from))
            .transpose()
    }

    pub fn set<T: Serialize>(&self, scope: &Scope, key: &Key<T>, value: &T) -> Result<()> {
        let json = serde_json::to_value(value)?;
        key.setting.check_scope(scope)?;
        key.setting.validate(&json).map_err(Error::Invalid)?;
        store::settings::set_text(
            self.store().conn(),
            &scope.text(),
            key.name,
            &json.to_string(),
        )?;
        self.notify(key.name, scope);
        Ok(())
    }

    pub fn reset<T>(&self, scope: &Scope, key: &Key<T>) -> Result<bool> {
        key.setting.check_scope(scope)?;
        let had = store::settings::delete(self.store().conn(), &scope.text(), key.name)?;
        if had {
            self.notify(key.name, scope);
        }
        Ok(had)
    }

    pub fn watch<T>(&self, key: &Key<T>) -> watch::Receiver<Change> {
        self.watch_name(key.name)
    }

    pub fn watch_setting(&self, setting: Setting) -> watch::Receiver<Change> {
        self.watch_name(setting.name())
    }

    fn watch_name(&self, name: &'static str) -> watch::Receiver<Change> {
        let mut map = self.watchers.lock().unwrap_or_else(PoisonError::into_inner);
        map.entry(name)
            .or_insert_with(|| {
                watch::channel(Change {
                    seq: 0,
                    scope: Scope::Global,
                })
                .0
            })
            .subscribe()
    }

    fn notify(&self, name: &str, scope: &Scope) {
        let map = self.watchers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = map.get(name) {
            tx.send_modify(|c| {
                c.seq += 1;
                c.scope = scope.clone();
            });
        }
    }

    pub fn overview(&self) -> Result<Overview> {
        let guard = self.store();
        let conn = guard.conn();
        let own = |scope: &Scope, s: Setting| -> Result<Option<String>> {
            let text = store::settings::get_text(conn, &scope.text(), s.name())?;
            Ok(text.map(|t| match serde_json::from_str::<Value>(&t) {
                Ok(v) => value_text(&v),
                Err(_) => t,
            }))
        };
        let mut global = Vec::new();
        let mut repos = Vec::new();
        for s in Setting::ALL {
            if s.storage() == Storage::Table && s.scope_kind() != ScopeKind::Repo {
                let text = own(&Scope::Global, s)?.unwrap_or_else(|| s.default_text());
                global.push((s, text));
            }
        }
        for repo in repo_rows::list(conn)? {
            let scope = Scope::Repo(repo.id);
            let mut overrides = Vec::new();
            for s in Setting::ALL {
                if s.storage() == Storage::Table
                    && s.scope_kind() != ScopeKind::Global
                    && let Some(text) = own(&scope, s)?
                {
                    overrides.push((s, text));
                }
            }
            repos.push(RepoOverview { repo, overrides });
        }
        let mut secrets_set = Vec::new();
        for s in Setting::ALL {
            if s.storage() == Storage::Secret && store::secrets::has_value(conn, s.name())? {
                secrets_set.push(s);
            }
        }
        Ok(Overview {
            global,
            secrets_set,
            repos,
        })
    }

    pub fn write(&self, scope: &Scope, setting: Setting, value: &Parsed) -> Result<()> {
        if setting == Setting::AuditRules {
            return Err(Error::Invalid(format!(
                "{} is changed through edit_rules",
                setting.name()
            )));
        }
        self.write_unlocked(scope, setting, value)
    }

    fn write_unlocked(&self, scope: &Scope, setting: Setting, value: &Parsed) -> Result<()> {
        setting.check_scope(scope)?;
        apply(self.store().conn(), scope, setting, &value.0)?;
        self.notify(setting.name(), scope);
        Ok(())
    }

    pub fn clear(&self, scope: &Scope, setting: Setting) -> Result<bool> {
        setting.check_scope(scope)?;
        if setting.storage() != Storage::Table {
            return Err(Error::Invalid(format!(
                "{} cannot be cleared",
                setting.label()
            )));
        }
        let had = store::settings::delete(self.store().conn(), &scope.text(), setting.name())?;
        if had {
            self.notify(setting.name(), scope);
        }
        Ok(had)
    }

    pub fn set_secret(&self, setting: Setting, value: &str) -> Result<()> {
        let json = secret_json(setting, value)?;
        let text = json.as_str().unwrap_or_default();
        store::secrets::set_value(self.store().conn(), setting.name(), text)?;
        self.notify(setting.name(), &Scope::Global);
        Ok(())
    }

    pub fn clear_secret(&self, setting: Setting) -> Result<bool> {
        secret_only(setting)?;
        let had = store::secrets::clear_value(self.store().conn(), setting.name())?;
        if had {
            self.notify(setting.name(), &Scope::Global);
        }
        Ok(had)
    }

    pub fn secret(&self, setting: Setting) -> Result<Option<String>> {
        secret_only(setting)?;
        Ok(store::secrets::value(self.store().conn(), setting.name())?)
    }
}

pub fn is_secret_name(name: &str) -> bool {
    Setting::from_name(name).is_some_and(|s| s.storage() == Storage::Secret)
}

fn secret_only(setting: Setting) -> Result<()> {
    if setting.storage() == Storage::Secret {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "{} is not a secret",
            setting.label()
        )))
    }
}

fn secret_json(setting: Setting, value: &str) -> Result<Value> {
    secret_only(setting)?;
    setting.parse_json(value).map_err(Error::Invalid)
}

fn apply(
    conn: &rusqlite::Connection,
    scope: &Scope,
    setting: Setting,
    value: &Value,
) -> Result<()> {
    match (setting.storage(), scope) {
        (Storage::Table | Storage::Private, _) => {
            store::settings::set_text(conn, &scope.text(), setting.name(), &value.to_string())?;
        }
        (Storage::RepoRow, Scope::Repo(id)) => {
            let found = match (setting, value) {
                (Setting::DefaultBranch, Value::String(b)) => {
                    repo_rows::set_default_branch(conn, *id, b)?
                }
                (Setting::AllowDirectCommits, Value::Bool(a)) => {
                    repo_rows::set_allow_direct_commits(conn, *id, *a)?
                }
                _ => {
                    return Err(Error::Invalid(format!(
                        "{} has a bad value",
                        setting.label()
                    )));
                }
            };
            if !found {
                return Err(Error::Invalid("unknown repository".into()));
            }
        }
        (Storage::RepoRow, Scope::Global) => {
            return Err(Error::Invalid(format!(
                "{} is set per repository",
                setting.label()
            )));
        }
        (Storage::Secret, _) => {
            return Err(Error::Invalid(format!(
                "{} is a secret, set it as one",
                setting.label()
            )));
        }
    }
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
impl Setting {
    pub fn plant(self, conn: &rusqlite::Connection, text: &str) -> store::Result<()> {
        store::settings::set_text(conn, &Scope::Global.text(), self.name(), text)
    }
}

#[cfg(test)]
mod tests;
