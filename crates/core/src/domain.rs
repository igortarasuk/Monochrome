use serde::{Deserialize, Serialize};

macro_rules! id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(pub uuid::Uuid);
        impl $name {
            pub fn new() -> Self {
                Self(uuid::Uuid::now_v7())
            }

            pub fn parse(text: &str) -> Option<Self> {
                uuid::Uuid::parse_str(text).ok().map(Self)
            }
        }
        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}

id!(RepoId);
id!(TaskId);
id!(WorkstreamId);
id!(SessionId);
id!(SkillId);
id!(InfraNodeId);
id!(SecretId);
id!(MonoId);
id!(ToolId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskSource {
    Local,
    Linear { identifier: String, url: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Todo,
    Doing,
    Review,
    Merged,
    Deployed,
    Verified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub parent: Option<TaskId>,
    pub source: TaskSource,
    pub title: String,
    pub purpose: String,
    pub stage: Stage,
    pub tags: Vec<String>,
    pub blocked_by: Vec<TaskId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workstream {
    pub id: WorkstreamId,
    pub task: TaskId,
    pub repo: RepoId,
    pub branch: String,
    pub merge_request: Option<MergeRequest>,
    pub stage: Stage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeRequest {
    pub url: String,
    pub number: u64,
    pub state: MergeRequestState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeRequestState {
    Open,
    Approved,
    Merged,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repo {
    pub id: RepoId,
    pub path: std::path::PathBuf,
    pub name: String,
    pub default_branch: String,
    pub allow_direct_commits: bool,
    #[serde(default)]
    pub meta: RepoMeta,
}

pub const AVATAR_NAMES: [&str; 8] = [
    "cat",
    "dog",
    "fox",
    "owl",
    "hamster",
    "chinchilla",
    "rat",
    "hedgehog",
];

pub const MUTE_FOREVER: &str = "forever";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoMeta {
    pub colour: Option<String>,
    pub glyph: Option<String>,
    pub logo_path: Option<std::path::PathBuf>,
    pub background_path: Option<std::path::PathBuf>,
    pub pinned: bool,
    pub archived: bool,
    pub muted_until: Option<String>,
}

impl RepoMeta {
    pub fn muted_at(&self, now_unix: i64) -> bool {
        match self.muted_until.as_deref() {
            Some(MUTE_FOREVER) => true,
            Some(t) => mute_end(t).is_some_and(|end| end > now_unix),
            None => false,
        }
    }
}

impl RepoMeta {
    pub fn mute_expires(&self, now_unix: i64) -> Option<i64> {
        let end = mute_end(self.muted_until.as_deref().filter(|t| *t != MUTE_FOREVER)?)?;
        (end > now_unix).then_some(end)
    }
}

fn mute_end(text: &str) -> Option<i64> {
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(time::OffsetDateTime::unix_timestamp)
}

pub fn valid_mute(text: &str) -> bool {
    text == MUTE_FOREVER || mute_end(text).is_some()
}

pub fn mute_for(now_unix: i64, secs: i64) -> Option<String> {
    let end = time::OffsetDateTime::from_unix_timestamp(now_unix.checked_add(secs)?).ok()?;
    end.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub id: SkillId,
    pub repo: Option<RepoId>,
    pub name: String,
    pub body: String,
    pub sources: Vec<SkillSource>,
    pub stale: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSource {
    pub repo: RepoId,
    pub path: String,
    pub blob: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfraNode {
    pub id: InfraNodeId,
    pub kind: InfraKind,
    pub name: String,
    pub location: String,
    pub access: String,
    pub check: Option<String>,
    pub links: Vec<InfraNodeId>,
    pub provenance: Provenance,
    #[serde(default)]
    pub repo: Option<RepoId>,
    #[serde(default)]
    pub logs: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    McpStdio,
    McpHttp,
    HttpApi,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSecret {
    pub name: String,
    pub var: String,
    #[serde(default)]
    pub env: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub id: ToolId,
    pub repo: RepoId,
    pub name: String,
    pub kind: ToolKind,
    pub target: String,
    pub args: Vec<String>,
    pub secrets: Vec<ToolSecret>,
    pub enabled: bool,
    #[serde(default)]
    pub rpc_reads: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfraKind {
    Host,
    Service,
    Database,
    Queue,
    Cluster,
    Domain,
    Repo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub author: Author,
    pub session: Option<SessionId>,
    #[serde(with = "rfc3339")]
    pub at: time::OffsetDateTime,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    Engineer,
    Agent { harness: String, model: String },
    Importer { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub workstream: Option<WorkstreamId>,
    pub harness: String,
    pub model: String,
    pub started_at: time::OffsetDateTime,
    pub ended_at: Option<time::OffsetDateTime>,
    pub transcript_path: std::path::PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mono {
    pub id: MonoId,
    pub name: String,
    pub soul: String,
    pub profile: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub projects: Vec<RepoId>,
    pub memory_dir: Option<std::path::PathBuf>,
    pub created_at: time::OffsetDateTime,
    pub archived: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ReviewCommentId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentSide {
    Old,
    New,
}

impl CommentSide {
    pub fn word(self) -> &'static str {
        match self {
            CommentSide::Old => "old",
            CommentSide::New => "new",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentPart {
    Range,
    Staged,
    Unstaged,
}

impl CommentPart {
    pub fn word(self) -> &'static str {
        match self {
            CommentPart::Range => "range",
            CommentPart::Staged => "staged",
            CommentPart::Unstaged => "unstaged",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: ReviewCommentId,
    pub session: SessionId,
    pub path: String,
    pub side: CommentSide,
    pub line: u32,
    pub part: CommentPart,
    pub hunk: String,
    pub anchor: String,
    pub anchor_before: Option<String>,
    pub anchor_after: Option<String>,
    pub body: String,
    pub created_at: time::OffsetDateTime,
    pub edited_at: Option<time::OffsetDateTime>,
    pub sent_at: Option<time::OffsetDateTime>,
    pub outdated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Secret {
    pub id: SecretId,
    pub name: String,
    pub scope: Vec<RepoId>,
    pub approval: SecretApproval,
    pub created_at: time::OffsetDateTime,
    #[serde(default)]
    pub delivery: SecretDelivery,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub allow_shell: bool,
    #[serde(default)]
    pub profile: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretDelivery {
    #[default]
    Broker,
    File,
}

pub const SECRET_MARK: char = '~';

pub fn secret_logical(stored: &str) -> &str {
    stored.split_once(SECRET_MARK).map_or(stored, |(n, _)| n)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretApproval {
    AlwaysAsk,
    RunOnly,
    Allow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretAction {
    Run,
    Reveal,
    Denied,
    Copy,
    Env,
    Policy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretAudit {
    pub id: i64,
    pub secret: SecretId,
    pub session: Option<SessionId>,
    pub action: SecretAction,
    pub argv: Option<String>,
    pub at: time::OffsetDateTime,
    pub exit_code: Option<i32>,
    pub reason: Option<String>,
}

mod rfc3339 {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use time::OffsetDateTime;
    use time::format_description::well_known::Rfc3339;

    pub(crate) fn serialize<S: Serializer>(t: &OffsetDateTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&t.format(&Rfc3339).map_err(serde::ser::Error::custom)?)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<OffsetDateTime, D::Error> {
        OffsetDateTime::parse(&String::deserialize(d)?, &Rfc3339).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_side_and_part_name_themselves_as_stored() {
        assert_eq!(CommentSide::Old.word(), "old");
        assert_eq!(CommentSide::New.word(), "new");
        assert_eq!(CommentPart::Range.word(), "range");
        assert_eq!(CommentPart::Staged.word(), "staged");
        assert_eq!(CommentPart::Unstaged.word(), "unstaged");
        let text = serde_json::to_string(&CommentPart::Unstaged).unwrap();
        assert_eq!(text, "\"unstaged\"", "the store writes the same word");
    }

    #[test]
    fn an_id_reads_back_from_its_text_and_nothing_else() {
        let id = SessionId::new();
        assert_eq!(SessionId::parse(&id.0.to_string()), Some(id));
        assert_eq!(RepoId::parse("engineer"), None);
    }

    fn muted(until: Option<&str>, now: i64) -> bool {
        RepoMeta {
            muted_until: until.map(str::to_owned),
            ..RepoMeta::default()
        }
        .muted_at(now)
    }

    #[test]
    fn mute_is_forever_until_an_instant_or_off() {
        let end = "2026-10-17T00:00:00+03:00";
        assert!(!muted(None, 0));
        assert!(muted(Some("forever"), i64::MAX));
        assert!(muted(Some(end), 1_792_184_399));
        assert!(!muted(Some(end), 1_792_184_400));
        assert!(
            !muted(Some("soon"), 0),
            "a value nobody understands mutes nothing"
        );
    }

    #[test]
    fn a_timed_mute_says_when_it_ends_and_the_others_never_do() {
        let m = |t: Option<&str>| RepoMeta {
            muted_until: t.map(str::to_owned),
            ..RepoMeta::default()
        };
        let end = "2026-10-17T00:00:00+03:00";
        assert_eq!(
            m(Some(end)).mute_expires(1_792_184_399),
            Some(1_792_184_400)
        );
        assert_eq!(m(Some(end)).mute_expires(1_792_184_400), None, "ended");
        assert_eq!(m(Some("forever")).mute_expires(0), None);
        assert_eq!(m(Some("soon")).mute_expires(0), None);
        assert_eq!(m(None).mute_expires(0), None);
    }

    #[test]
    fn mute_values_are_checked_and_made_from_a_duration() {
        assert!(valid_mute("forever") && valid_mute("2026-10-17T00:00:00Z"));
        assert!(!valid_mute("tomorrow") && !valid_mute(""));
        let t = mute_for(1_792_184_400, 3600).unwrap();
        assert_eq!(t, "2026-10-16T22:00:00Z");
        assert!(valid_mute(&t));
        assert_eq!(mute_for(i64::MAX, 1), None);
        assert_eq!(mute_for(i64::MAX - 1, 0), None, "beyond the calendar");
    }

    #[test]
    fn a_repo_row_without_identity_reads_as_the_default() {
        let json = r#"{"id":"0192f0a0-0000-7000-8000-000000000000","path":"/x","name":"x","default_branch":"main","allow_direct_commits":false}"#;
        let repo: Repo = serde_json::from_str(json).unwrap();
        assert_eq!(repo.meta, RepoMeta::default());
    }
}
