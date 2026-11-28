use std::collections::BTreeSet;

use rusqlite::Connection;
use time::macros::datetime;

use super::*;
use crate::domain::{
    Author, CommentPart, CommentSide, InfraKind, InfraNode, InfraNodeId, Mono, MonoId, Provenance,
    Repo, RepoId, RepoMeta, ReviewComment, ReviewCommentId, Secret, SecretAction, SecretApproval,
    SecretAudit, SecretDelivery, SecretId, Session, SessionId, Skill, SkillId, Stage, Task, TaskId,
    TaskSource,
};
use crate::memory::{Draft, Evidence, Kind, RecordId, Source};
use crate::redact::{Redacted, builtin_rules};
use crate::store::skill_review::Proposal;
use crate::store::{
    Store, events, infra, memory, mono_runs, monos, notes, planning, review_comments, secrets,
    sessions, shares, skill_review, skills, tasks,
};

const AT: time::OffsetDateTime = datetime!(2026-11-14 09:00:00 UTC);
const FAKE: &str = "abc123fake";

/// Columns of the schema that do not hold free text, each with one word of why. Columns are
/// `name:why` pairs.
const NOT_FREE_TEXT: &[(&str, &str)] = &[
    (
        "repo",
        "id:key path:path name:label default_branch:ref colour:style glyph:style logo_path:path \
         background_path:path muted_until:time",
    ),
    (
        "task",
        "id:key parent:key source:enum stage:enum tags:label blocked_by:keys updated_at:time",
    ),
    (
        "workstream",
        "id:key task:key repo:key branch:ref merge_request:ref stage:enum",
    ),
    (
        "session",
        "id:key workstream:key harness:enum model:enum started_at:time ended_at:time \
         transcript_path:path base_branch:ref repo:key profile:key worktree:path \
         worktree_branch:ref worktree_removed_at:time synced_tip:hash synced_head:hash \
         synced_at:time mono:key parent:key profile_dir:path",
    ),
    (
        "infra_node",
        "id:key kind:enum name:label links:keys provenance:enum field_origin:enum repo:key",
    ),
    (
        "secret",
        "id:key name:label scope:keys approval:enum created_at:time delivery:enum profile:key",
    ),
    ("secret_audit", "secret:key session:key action:enum at:time"),
    ("setting", "scope:key key:key value:config updated_at:time"),
    ("secret_value", "name:key value:vault updated_at:time"),
    (
        "vault_audit",
        "name:key actor:enum action:enum outcome:enum at:time",
    ),
    ("planning_plans", "issue_id:key identifier:key"),
    (
        "planning_time_entries",
        "id:key issue_id:key identifier:key day:time",
    ),
    (
        "review_comment",
        "session:key path:path side:enum part:enum created_at:time edited_at:time sent_at:time",
    ),
    ("memory_actor", "actor:key"),
    (
        "memory",
        "actor:key parent_actor:key repo:key session:key task:key kind:enum source:enum \
         created_at:time tenant:key profile:key origin:key audience:enum",
    ),
    ("memory_link", "path:path blob:hash"),
    ("memory_evidence", "event:key actor:key"),
    ("memory_cochange", "repo:key session:key a:path b:path"),
    (
        "skill_review",
        "skill:key workstreams:keys reviewed_at:time regenerated_at:time",
    ),
    (
        "mono",
        "id:key name:label profile:key model:enum effort:enum memory_dir:path created_at:time",
    ),
    ("mono_project", "mono:key repo:key"),
    (
        "note",
        "repo:key source:enum session:key event:key created_at:time updated_at:time tenant:key \
         profile:key origin:key",
    ),
    (
        "infra_tool",
        "id:key repo:key name:label kind:enum target:launch args:launch secrets:keys rpc_reads:enum",
    ),
    ("mono_schedule", "mono:key daily_at:time last_run:time"),
    (
        "mono_run",
        "mono:key repo:key parent:key session:key requested_at:time failed_at:time",
    ),
    (
        "memory_gc",
        "repo:key session:key at:time added:keys profile:key",
    ),
    ("repo_mode", "repo:key"),
    (
        "event",
        "actor:key parent_actor:key session:key kind:enum at:time request_id:key profile:key",
    ),
    ("event_tail", "session:key"),
    ("memory_gc_upto", "session:key actor:key"),
    ("repo_profile", "repo:key profile:key"),
    (
        "skill",
        "id:key repo:key name:label sources:paths updated_at:time tenant:key profile:key \
         origin:key audience:enum",
    ),
    ("shadow_retired", "key:key at:time"),
    (
        "share",
        "tenant:key item_kind:enum item_key:key actor:key at:time retracted_at:time",
    ),
    (
        "share_in",
        "actor:key tenant:key item_kind:enum item_key:key origin:key at:time retracted_at:time",
    ),
    ("share_cursor", "place:key"),
    (
        "remote_session",
        "tenant:key session:key origin:key state:enum at:time",
    ),
    (
        "log_wrap",
        "tenant:key key_id:key fingerprint:hash algorithm:enum at:time retired_at:time",
    ),
    ("log_out", "session:key part:key"),
    (
        "log_in",
        "tenant:key session:key part:key sealed:cipher origin:key at:time",
    ),
    (
        "project_team",
        "project:key profile:key tenant:key actor:key at:time",
    ),
    ("vec_model", "tag:key at:time"),
    ("vector", "kind:enum"),
];

/// Text columns that hold free text and are not masked yet. Frozen: it may only shrink.
const NOT_YET: &[(&str, &str)] = &[
    // the sync envelope; its text is masked before it is built, the rest is key material
    ("share", "body"),
];
const NOT_YET_COUNT: usize = 1;

/// The columns masked for the precise surface, each with one word for the consumer that needs its
/// text whole: `prompt` (handed to an agent), `branch` (turned into a branch name), `command`
/// (a command line the engineer wrote), `skill` (becomes a skill body), `shown` (the engineer's
/// own words, edited and saved again). Every other registered column is an archive.
const PRECISE: &[(&str, &str)] = &[
    ("task", "title:branch purpose:prompt"),
    ("session", "title:shown"),
    (
        "infra_node",
        "location:prompt access:prompt check_cmd:command logs:prompt notes:prompt",
    ),
    ("secret", "note:shown"),
    ("planning_time_entries", "note:shown"),
    (
        "review_comment",
        "body:prompt hunk:compared anchor:compared anchor_before:compared anchor_after:compared",
    ),
    ("skill", "body:prompt"),
    ("skill_review", "proposal:skill"),
    ("mono", "soul:prompt"),
    ("mono_schedule", "prompt:prompt"),
    ("mono_run", "prompt:prompt error:shown"),
];

/// Registered columns no store function writes yet.
const NO_WRITER: &[&str] = &["mono_schedule.prompt"];

fn words(list: &str) -> impl Iterator<Item = &str> {
    list.split_whitespace()
}

fn schema(conn: &Connection) -> BTreeSet<(String, String)> {
    let mut stmt = conn
        .prepare(
            "SELECT m.name, p.name FROM sqlite_master m, pragma_table_info(m.name) p \
             WHERE m.type = 'table' AND m.sql NOT LIKE 'CREATE VIRTUAL%' \
             AND upper(p.type) = 'TEXT' AND m.name NOT IN \
             (SELECT name || suffix FROM sqlite_master, \
              (SELECT '_data' AS suffix UNION SELECT '_idx' UNION SELECT '_content' \
               UNION SELECT '_docsize' UNION SELECT '_config') \
              WHERE sql LIKE 'CREATE VIRTUAL%')",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap();
    rows.map(|r| r.unwrap()).collect()
}

fn declared(list: &[(&str, &str)], keep_why: bool) -> BTreeSet<(String, String)> {
    list.iter()
        .flat_map(|(table, cols)| {
            words(cols).map(move |c| {
                let name = if keep_why {
                    c.split(':').next().unwrap_or(c)
                } else {
                    c
                };
                ((*table).to_owned(), name.to_owned())
            })
        })
        .collect()
}

fn registered() -> BTreeSet<(String, String)> {
    on(|_| true)
}

fn on(keep: fn(&Column) -> bool) -> BTreeSet<(String, String)> {
    MASKED
        .iter()
        .flat_map(|t| {
            t.columns
                .iter()
                .filter(move |c| keep(c))
                .map(move |(c, _, _)| (t.table.to_owned(), (*c).to_owned()))
        })
        .collect()
}

fn keyed(set: BTreeSet<(String, String)>) -> BTreeSet<String> {
    set.into_iter().map(|(t, c)| format!("{t}.{c}")).collect()
}

#[test]
fn every_registered_column_declares_the_surface_its_readers_need() {
    let wire = on(|c| c.2 == Surface::Wire);
    assert!(wire.is_empty(), "the store masks for no wire: {wire:?}");
    let argv = on(|c| c.1 == Argv && c.2 != Archive);
    assert!(
        argv.is_empty(),
        "an argv list is an audit archive: {argv:?}"
    );
    assert_eq!(
        on(|c| c.2 == Precise),
        declared(PRECISE, true),
        "the precise columns are the ones PRECISE names"
    );
    for (_, cols) in PRECISE {
        assert!(
            words(cols).all(|c| c.split(':').nth(1).is_some_and(|why| !why.is_empty())),
            "every precise column names its reader: {cols}"
        );
    }
}

#[test]
fn every_text_column_is_masked_or_named_as_not_free_text() {
    let s = Store::open_in_memory().unwrap();
    let all = schema(s.conn());
    let (masked, plain, frozen) = (
        registered(),
        declared(NOT_FREE_TEXT, true),
        declared(NOT_YET, false),
    );
    for (name, set) in [
        ("masked", &masked),
        ("not free text", &plain),
        ("not yet", &frozen),
    ] {
        let stale: Vec<_> = set.difference(&all).collect();
        assert!(
            stale.is_empty(),
            "{name} names columns the schema lacks: {stale:?}"
        );
    }
    for (a, b, what) in [
        (&masked, &plain, "masked and not free text"),
        (&masked, &frozen, "masked and not yet"),
        (&plain, &frozen, "not free text and not yet"),
    ] {
        let both: Vec<_> = a.intersection(b).collect();
        assert!(both.is_empty(), "declared twice, {what}: {both:?}");
    }
    let known: BTreeSet<_> = masked
        .iter()
        .chain(&plain)
        .chain(&frozen)
        .cloned()
        .collect();
    let missing: Vec<_> = all.difference(&known).collect();
    assert!(
        missing.is_empty(),
        "text columns that are neither masked nor declared not free text: {missing:?}; add them \
         to MASKED (and write them through Redacted) or to NOT_FREE_TEXT with a word of why"
    );
    assert_eq!(frozen.len(), NOT_YET_COUNT, "the frozen list only shrinks");
    for (_, cols) in NOT_FREE_TEXT {
        assert!(
            words(cols).all(|c| c.split(':').nth(1).is_some_and(|why| !why.is_empty())),
            "every not-free-text column says why: {cols}"
        );
    }
}

#[test]
fn masking_twice_is_masking_once() {
    let corpus = [
        "git clone https://bob:hunter2@example.com/x.git",
        "TOKEN=abc123",
        r#"{"password": "hunter2", "user": "bob"}"#,
        "Authorization: Bearer abc.def",
        "deploy --token abc123def --env stage",
        "api_key: 'k' and plain words",
        "ghp_0123456789abcdefghijABCDEFGHIJ012345 in a sentence",
        "already ******** masked ********",
        "",
    ];
    let argv = [r#"["deploy","--token","abc123def"]"#, r#"["ls","-la"]"#];
    let rules = Rules::compile(&builtin_rules(), &[]).unwrap();
    for text in corpus {
        let once = rules.mask(text, Archive);
        assert_eq!(rules.mask(&once, Archive), once, "{text}");
        assert_eq!(Redacted::archive(&once), once, "{text}");
        let once = rules.mask(text, Precise);
        assert_eq!(rules.mask(&once, Precise), once, "{text}");
        assert_eq!(Redacted::precise(&once), once, "{text}");
        assert_eq!(
            rules.mask(&once, Archive),
            rules.mask(text, Archive),
            "{text}"
        );
    }
    for text in argv {
        let once = rules.mask_argv(text);
        assert_eq!(rules.mask_argv(&once), once, "{text}");
    }
    let doc = r#"{"body":"TOKEN=abc123","blob":"0123456789abcdef0123456789abcdef01234567"}"#;
    for surface in [Archive, Precise] {
        let once = rules.mask_json(doc, &["body"], surface);
        assert_eq!(rules.mask_json(&once, &["body"], surface), once);
        assert!(
            once.contains("0123456789abcdef0123456789abcdef01234567"),
            "{once}"
        );
    }
}

struct Fx {
    s: Store,
    repo: RepoId,
    session: SessionId,
}

impl Fx {
    fn new() -> Self {
        let s = Store::open_in_memory().unwrap();
        let repo = RepoId::new();
        crate::store::repos::insert(
            s.conn(),
            &Repo {
                id: repo,
                path: "/src/acme".into(),
                name: "acme".into(),
                default_branch: "main".into(),
                allow_direct_commits: false,
                meta: RepoMeta::default(),
            },
        )
        .unwrap();
        let session = SessionId::new();
        sessions::insert(
            s.conn(),
            &Session {
                id: session,
                workstream: None,
                harness: "claude".into(),
                model: "m".into(),
                started_at: AT,
                ended_at: None,
                transcript_path: "/t/x.jsonl".into(),
            },
        )
        .unwrap();
        Self { s, repo, session }
    }

    fn c(&self) -> &Connection {
        self.s.conn()
    }

    fn secret(&self) -> Secret {
        let s = Secret {
            id: SecretId::new(),
            name: format!("S_{}", SecretId::new().0.simple()),
            scope: vec![],
            approval: SecretApproval::AlwaysAsk,
            created_at: AT,
            delivery: SecretDelivery::Broker,
            note: String::new(),
            allow_shell: false,
            profile: None,
        };
        secrets::insert(self.c(), &s).unwrap();
        s
    }

    fn skill(&self, body: &str) -> Skill {
        let k = Skill {
            id: SkillId::new(),
            repo: Some(self.repo),
            name: format!("k-{}", SkillId::new().0.simple()),
            body: body.into(),
            sources: vec![],
            stale: false,
        };
        skills::insert(self.c(), &k).unwrap();
        k
    }

    fn mono(&self, soul: &str) -> Mono {
        Mono {
            id: MonoId::new(),
            name: format!("m-{}", MonoId::new().0.simple()),
            soul: soul.into(),
            profile: None,
            model: None,
            effort: None,
            projects: vec![self.repo],
            memory_dir: None,
            created_at: AT,
            archived: false,
        }
    }

    fn draft(&self, text: &str, excerpt: &str) -> Draft {
        let mut clock = memory::clock(self.c()).unwrap();
        Draft {
            id: clock.tick(),
            parent: None,
            session: None,
            kind: Kind::Gotcha,
            source: Source::Agent,
            text: text.into(),
            links: vec![],
            evidence: vec![Evidence {
                event: "e1".into(),
                excerpt: excerpt.into(),
            }],
        }
    }

    fn incoming(n: u64, tenant: &str) -> shares::Incoming {
        shares::Incoming {
            share: RecordId {
                actor: "other".into(),
                clock: n,
            },
            tenant: tenant.into(),
            origin: Some("laptop".into()),
            profile: None,
            at: AT,
        }
    }
}

fn node(text: &str) -> InfraNode {
    InfraNode {
        id: InfraNodeId::new(),
        kind: InfraKind::Host,
        name: format!("n-{}", InfraNodeId::new().0.simple()),
        location: text.into(),
        access: text.into(),
        check: Some(text.into()),
        links: vec![],
        provenance: Provenance {
            author: Author::Engineer,
            session: None,
            at: AT,
        },
        repo: None,
        logs: text.into(),
        notes: text.into(),
    }
}

type Probe = fn(&Fx, &str);

/// One real writer path per registered column, each handed a fake secret.
fn probes() -> Vec<(&'static str, Probe)> {
    vec![
        ("task.title", |f, t| {
            let task = Task {
                id: TaskId::new(),
                parent: None,
                source: TaskSource::Local,
                title: t.into(),
                purpose: String::new(),
                stage: Stage::Todo,
                tags: vec![],
                blocked_by: vec![],
            };
            tasks::insert(f.c(), &task).unwrap();
            tasks::update(f.c(), &task).unwrap();
        }),
        ("task.purpose", |f, t| {
            let task = Task {
                id: TaskId::new(),
                parent: None,
                source: TaskSource::Local,
                title: "t".into(),
                purpose: t.into(),
                stage: Stage::Todo,
                tags: vec![],
                blocked_by: vec![],
            };
            tasks::insert(f.c(), &task).unwrap();
            tasks::set_purpose(f.c(), task.id, &Redacted::precise(t)).unwrap();
            tasks::update(f.c(), &task).unwrap();
        }),
        ("session.title", |f, t| {
            let origin = sessions::Origin {
                repo: f.repo,
                branch: None,
                title: t.into(),
                profile: None,
            };
            sessions::set_origin(f.c(), f.session, &origin).unwrap();
        }),
        ("infra_node.location", |f, t| {
            let n = node(t);
            infra::insert(f.c(), &n).unwrap();
            infra::update(f.c(), &n).unwrap();
        }),
        ("infra_node.access", |f, t| {
            infra::insert(f.c(), &node(t)).unwrap();
        }),
        ("infra_node.check_cmd", |f, t| {
            infra::insert(f.c(), &node(t)).unwrap();
        }),
        ("infra_node.logs", |f, t| {
            infra::insert(f.c(), &node(t)).unwrap();
        }),
        ("infra_node.notes", |f, t| {
            infra::insert(f.c(), &node(t)).unwrap();
        }),
        ("secret.note", |f, t| {
            let mut s = f.secret();
            s.note = t.into();
            secrets::update(f.c(), &s).unwrap();
            let mut s2 = s;
            s2.id = SecretId::new();
            s2.name = "OTHER".into();
            secrets::insert(f.c(), &s2).unwrap();
        }),
        ("secret_audit.argv", |f, t| {
            let s = f.secret();
            let argv = format!(r#"["deploy","--token","{t}"]"#);
            audit(f, &s, Some(argv), None);
        }),
        ("secret_audit.reason", |f, t| {
            let s = f.secret();
            audit(f, &s, None, Some(t.to_owned()));
        }),
        ("planning_time_entries.note", |f, t| {
            planning::log(
                f.c(),
                ("i", "ENG-1"),
                time::macros::date!(2026 - 11 - 14),
                1.0,
                t,
                1,
            )
            .unwrap();
        }),
        ("review_comment.body", |f, t| {
            let c = comment(f, ("@@", "x", None, None), t);
            review_comments::edit(f.c(), ReviewCommentId(c.id.0), &Redacted::precise(t), AT)
                .unwrap();
        }),
        ("review_comment.hunk", |f, t| {
            let c = comment(f, (t, "x", None, None), "b");
            review_comments::reanchor(f.c(), ReviewCommentId(c.id.0), 2, t, false).unwrap();
        }),
        ("review_comment.anchor", |f, t| {
            comment(f, ("@@", t, None, None), "b");
        }),
        ("review_comment.anchor_before", |f, t| {
            comment(f, ("@@", "x", Some(t), None), "b");
        }),
        ("review_comment.anchor_after", |f, t| {
            comment(f, ("@@", "x", None, Some(t)), "b");
        }),
        ("memory.text", |f, t| {
            memory::insert(f.c(), f.repo, AT, &[f.draft(t, "")]).unwrap();
            let rec = shares::InRecord {
                id: RecordId {
                    actor: "other".into(),
                    clock: 9,
                },
                kind: Kind::Note,
                text: Redacted::archive(t),
                paths: vec![],
            };
            shares::import_record(f.c(), &Fx::incoming(1, "team:a"), f.repo, &rec).unwrap();
        }),
        ("memory_evidence.excerpt", |f, t| {
            memory::insert(f.c(), f.repo, AT, &[f.draft("plain", t)]).unwrap();
        }),
        ("memory_gc.removed", |f, t| {
            let removed = serde_json::json!([{"id": "x", "kind": "note", "text": t}]);
            let removed = Redacted::json(&removed.to_string(), &["text"], Surface::Archive);
            memory::apply_pass(f.c(), f.repo, f.session, AT, (&[], &[]), &removed).unwrap();
        }),
        ("skill.body", |f, t| {
            let mut k = f.skill(t);
            skills::update(f.c(), &k).unwrap();
            k.id = SkillId::new();
            k.name = "other".into();
            skills::insert_as(f.c(), &k, None).unwrap();
            k.id = SkillId::new();
            k.name = "imported".into();
            shares::import_skill(f.c(), &Fx::incoming(2, "team:a"), &k).unwrap();
        }),
        ("skill_review.proposal", |f, t| {
            let k = f.skill("old");
            let p = Proposal {
                body: t.into(),
                sources: vec![],
            };
            assert!(skill_review::propose(f.c(), k.id, &p).unwrap());
        }),
        ("mono.soul", |f, t| {
            let mut m = f.mono(t);
            monos::insert(f.c(), &m).unwrap();
            m.soul = t.into();
            monos::update(f.c(), &m).unwrap();
        }),
        ("mono_run.prompt", |f, t| {
            let m = f.mono("s");
            monos::insert(f.c(), &m).unwrap();
            run(f, &m, t);
        }),
        ("mono_run.error", |f, t| {
            let m = f.mono("s");
            monos::insert(f.c(), &m).unwrap();
            let id = run(f, &m, "go");
            mono_runs::fail(f.c(), id, &Redacted::precise(t), AT).unwrap();
        }),
        ("note.title", |f, t| {
            let n = new_note(t, "body");
            notes::insert(f.c(), f.repo, AT, &n).unwrap();
            let id = notes::insert(f.c(), f.repo, AT, &new_note("t", "b")).unwrap();
            let (title, body, kind) = (
                Redacted::archive(t),
                Redacted::archive("b"),
                Redacted::archive("k"),
            );
            notes::edit(f.c(), id, &title, &body, &kind, AT).unwrap();
        }),
        ("note.body", |f, t| {
            notes::insert(f.c(), f.repo, AT, &new_note("t", t)).unwrap();
            notes::append(f.c(), f.repo, None, "report", &Redacted::archive(t), AT).unwrap();
            let inc = Fx::incoming(3, "team:a");
            let imported = (
                &Redacted::archive("note"),
                &Redacted::archive("t"),
                &Redacted::archive(t),
            );
            shares::import_note(f.c(), &inc, f.repo, imported).unwrap();
        }),
        ("note.kind", |f, t| {
            let mut n = new_note("t", "b");
            n.kind = Redacted::archive(t);
            notes::insert(f.c(), f.repo, AT, &n).unwrap();
        }),
        ("event.body", |f, t| {
            let e = events::NewEvent {
                session: f.session,
                line: None,
                parent: None,
                kind: "user/message".into(),
                at: AT,
                body: Redacted::archive(t),
                request_id: None,
            };
            events::append(f.c(), &e).unwrap();
        }),
    ]
}

fn audit(f: &Fx, s: &Secret, argv: Option<String>, reason: Option<String>) {
    let a = SecretAudit {
        id: 0,
        secret: s.id,
        session: None,
        action: SecretAction::Run,
        argv,
        at: AT,
        exit_code: None,
        reason,
    };
    secrets::audit(f.c(), &a).unwrap();
}

fn run(f: &Fx, m: &Mono, prompt: &str) -> i64 {
    let r = mono_runs::Run {
        id: 0,
        mono: m.id,
        repo: Some(f.repo),
        prompt: prompt.into(),
        parent: None,
        schedule: None,
        session: None,
        requested_at: AT,
        error: None,
    };
    mono_runs::request(f.c(), &r).unwrap()
}

fn new_note(title: &str, body: &str) -> notes::NewNote {
    notes::NewNote {
        title: Redacted::archive(title),
        body: Redacted::archive(body),
        kind: Redacted::archive("data"),
        source: notes::Source::Engineer,
        session: None,
        event: None,
    }
}

fn comment(
    f: &Fx,
    (hunk, anchor, before, after): (&str, &str, Option<&str>, Option<&str>),
    body: &str,
) -> ReviewComment {
    review_comments::add(
        f.c(),
        &review_comments::New {
            session: f.session,
            path: "a.rs".into(),
            side: CommentSide::New,
            line: 1,
            part: CommentPart::Range,
            hunk: hunk.into(),
            anchor: anchor.into(),
            anchor_before: before.map(Into::into),
            anchor_after: after.map(Into::into),
            body: body.into(),
            at: AT,
        },
    )
    .unwrap()
}

fn stored(conn: &Connection, key: &str) -> String {
    let (table, column) = key.split_once('.').unwrap();
    conn.query_row(
        &format!("SELECT coalesce(group_concat({column}, ' | '), '') FROM {table}"),
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn every_registered_column_is_written_masked_by_the_function_that_writes_it() {
    let probes = probes();
    let keys: BTreeSet<String> = probes.iter().map(|p| p.0.to_owned()).collect();
    let want: BTreeSet<String> = registered()
        .into_iter()
        .map(|(t, c)| format!("{t}.{c}"))
        .filter(|k| !NO_WRITER.contains(&k.as_str()))
        .collect();
    assert_eq!(keys, want, "one probe per registered column");
    for (key, probe) in probes {
        let f = Fx::new();
        probe(&f, &format!("TOKEN={FAKE}"));
        let text = stored(f.c(), key);
        assert!(!text.is_empty(), "{key}: the probe wrote nothing");
        assert!(!text.contains(FAKE), "{key} stores the secret: {text}");
    }
}

const TX: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
const SHA: &str = "9fceb02d0ae598e95dc970b74767f19372d61af8";
const UUID: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
const ADDRESS: &str = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48";
const POD: &str = "geth-mainnet-7c9d8f6b5-abcde";
const IDENT: &str = "rollout_20241105a_mainnet_validators";
const PROVIDER_KEY: &str = "ghp_FAKEfakeFAKEfake0123456789abcdefABCD";
const VAULT: &str = "hunter2-acme-fake";

fn operational() -> String {
    format!("Investigate tx {TX} at {SHA} for validator {UUID} on {ADDRESS} in {POD} via {IDENT}")
}

#[test]
fn a_precise_column_keeps_hashes_ids_and_names_and_masks_secrets_written_or_added_later() {
    let precise = keyed(on(|c| c.2 == Precise));
    let mut seen = 0;
    for (key, probe) in probes() {
        if !precise.contains(key) {
            continue;
        }
        seen += 1;
        let f = Fx::new();
        probe(
            &f,
            &format!("{} key {PROVIDER_KEY} TOKEN={FAKE} {VAULT}", operational()),
        );
        let text = stored(f.c(), key);
        for whole in [TX, SHA, UUID, ADDRESS, POD, IDENT] {
            assert!(text.contains(whole), "{key} lost {whole}: {text}");
        }
        for secret in [PROVIDER_KEY, FAKE] {
            assert!(!text.contains(secret), "{key} stores {secret}: {text}");
        }
        all(f.c(), &vault(VAULT)).unwrap();
        let text = stored(f.c(), key);
        assert!(!text.contains(VAULT), "{key} keeps the vault value: {text}");
        for whole in [TX, SHA, UUID, ADDRESS, POD, IDENT] {
            assert!(
                text.contains(whole),
                "{key} lost {whole} to a re-mask: {text}"
            );
        }
    }
    let written = precise
        .iter()
        .filter(|k| !NO_WRITER.contains(&k.as_str()))
        .count();
    assert_eq!(seen, written, "every written precise column");
}

const B64: &str = "Zm9vYmFyQmF6UXV4MTIzNDU2Nzg5MGFiY2RlZkdISUpL";
const MID_LINE: &str = "Xk9mQ2vL8";

fn key_hex() -> String {
    "c0ffee12".repeat(8)
}

fn crypto_secrets() -> String {
    let phrase = format!("{} about", ["abandon"; 11].join(" "));
    format!(
        "cast send --private-key 0x{hex} SIGNING_KEY={B64} MNEMONIC=\"{phrase}\" Staging db, \
         password: {MID_LINE}",
        hex = key_hex()
    )
}

const PUBLIC_NAMES: [&str; 9] = [
    "cache_key=user:42",
    "the key: restart the node",
    "tokenId: 42",
    "seed: 42",
    "auth: true",
    "secret: ${VAR}",
    "password_file: /etc/x",
    "session: 7c9e6679-7425-40de-944b-e07fc1f90ae7",
    "public_key: 0x04",
];

#[test]
fn a_precise_column_masks_keys_mnemonics_and_mid_line_passwords_and_keeps_public_names() {
    let precise = keyed(on(|c| c.2 == Precise));
    for (key, probe) in probes() {
        if !precise.contains(key) {
            continue;
        }
        let f = Fx::new();
        let public = format!("{}{}", PUBLIC_NAMES.join(" | "), key_hex().repeat(2));
        probe(
            &f,
            &format!("{} {} | {public}", operational(), crypto_secrets()),
        );
        let text = stored(f.c(), key);
        for whole in [TX, SHA, UUID, ADDRESS, POD, IDENT] {
            assert!(text.contains(whole), "{key} lost {whole}: {text}");
        }
        for whole in PUBLIC_NAMES {
            assert!(text.contains(whole), "{key} lost {whole}: {text}");
        }
        for secret in [B64, "abandon", MID_LINE, &format!("0x{}", key_hex())] {
            assert!(!text.contains(secret), "{key} stores {secret}: {text}");
        }
    }
}

#[test]
fn an_archive_column_still_masks_what_only_looks_like_a_secret() {
    let archive = keyed(on(|c| c.2 == Archive));
    for (key, probe) in probes() {
        if !archive.contains(key) {
            continue;
        }
        let f = Fx::new();
        probe(&f, &operational());
        let text = stored(f.c(), key);
        for gone in [SHA, POD, IDENT] {
            assert!(!text.contains(gone), "{key} keeps {gone}: {text}");
        }
    }
}

#[test]
fn a_secret_after_its_flag_is_masked_in_the_audit_row() {
    let f = Fx::new();
    let s = f.secret();
    audit(
        &f,
        &s,
        Some(r#"["deploy","--token","abc123def"]"#.into()),
        None,
    );
    let argv = stored(f.c(), "secret_audit.argv");
    assert_eq!(argv, r#"["deploy","--token","****************"]"#);
}

fn vault(value: &str) -> Rules {
    let values = [("acme".to_owned(), zeroize::Zeroizing::new(value.to_owned()))];
    Rules::compile(&builtin_rules(), &values).unwrap()
}

#[test]
fn a_vault_value_added_later_leaves_every_table_that_held_it() {
    let f = Fx::new();
    let v = "hunter2-acme-fake";
    let s = f.secret();
    let e = |n: u64| events::NewEvent {
        session: f.session,
        line: Some(n),
        parent: None,
        kind: "user/message".into(),
        at: AT,
        body: Redacted::archive(&format!("{{\"text\":\"use {v}\"}}")),
        request_id: None,
    };
    events::append(f.c(), &e(0)).unwrap();
    audit(
        &f,
        &s,
        Some(format!(r#"["deploy","--key","{v}"]"#)),
        Some(format!("said {v}")),
    );
    let task = Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: format!("rotate {v}"),
        purpose: String::new(),
        stage: Stage::Todo,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(f.c(), &task).unwrap();
    let done = all(f.c(), &vault(v)).unwrap();
    assert_eq!(
        done.tables().collect::<Vec<_>>(),
        [("event", 1), ("secret_audit", 1), ("task", 1)]
    );
    for key in [
        "event.body",
        "secret_audit.argv",
        "secret_audit.reason",
        "task.title",
    ] {
        assert!(!stored(f.c(), key).contains(v), "{key}");
    }
    assert!(
        stored(f.c(), "task.title").contains("rotate"),
        "the rest stays"
    );
    assert_eq!(
        all(f.c(), &vault(v)).unwrap(),
        Remasked::default(),
        "nothing left to do"
    );
}

#[test]
fn rows_past_one_batch_are_all_visited() {
    let f = Fx::new();
    let v = "hunter2-acme-fake";
    let n = BATCH * 2 + 5;
    for i in 0..n {
        let body = Redacted::archive(&format!("line {i} {v}"));
        let e = events::NewEvent {
            session: f.session,
            line: Some(i as u64),
            parent: None,
            kind: "assistant".into(),
            at: AT,
            body,
            request_id: None,
        };
        events::append(f.c(), &e).unwrap();
    }
    let done = all(f.c(), &vault(v)).unwrap();
    assert_eq!(done.rows("event"), n);
    assert!(!stored(f.c(), "event.body").contains(v));
}

#[test]
fn json_columns_stay_valid_and_keep_their_ids() {
    let f = Fx::new();
    let k = f.skill("old");
    let v = "hunter2-acme-fake";
    let p = Proposal {
        body: format!("use {v}"),
        sources: vec![crate::domain::SkillSource {
            repo: f.repo,
            path: "docs/a.md".into(),
            blob: "0123456789abcdef0123456789abcdef01234567".into(),
        }],
    };
    assert!(skill_review::propose(f.c(), k.id, &p).unwrap());
    let done = all(f.c(), &vault(v)).unwrap();
    assert_eq!(done.rows("skill_review"), 1);
    let got = skill_review::get(f.c(), k.id).unwrap().proposal.unwrap();
    assert!(!got.body.contains(v), "{}", got.body);
    assert_eq!(got.sources, p.sources);
}

#[test]
fn the_secure_delete_setting_is_put_back_and_the_wal_is_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mono.db");
    let s = Store::open(&path).unwrap();
    let v = "hunter2-acme-fake";
    let e = events::NewEvent {
        session: SessionId::new(),
        line: None,
        parent: None,
        kind: "assistant".into(),
        at: AT,
        body: Redacted::archive(&format!("{}{v}", "padding ".repeat(500))),
        request_id: None,
    };
    events::append(s.conn(), &e).unwrap();
    assert_eq!(all(s.conn(), &vault(v)).unwrap().rows("event"), 1);
    let secure: bool = s
        .conn()
        .query_row("PRAGMA secure_delete", [], |r| r.get(0))
        .unwrap();
    assert!(!secure);
    for file in [path, dir.path().join("mono.db-wal")] {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !bytes.windows(v.len()).any(|w| w == v.as_bytes()),
            "{} still holds the value",
            file.display()
        );
    }
}
