#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mono_core::audit::{Trail, TrailError};
use mono_core::domain::{Repo, RepoMeta, Session, SessionId, Skill, SkillId};
use mono_core::embed::{Embedder, Role};
use mono_core::memory::{Audience, Draft, Kind, Link, RecordId, Source};
use mono_core::redact::{Redacted, Rules};
use mono_core::store::{
    Store, memory, notes, profiles, repos, sessions, shares, skills, teams, vectors,
};
use mono_git::run::Git;
use mono_sync::client::{self, Client, Endpoint};
use mono_sync::daemon::{self, Options};
use mono_sync::proto::personal;
use mono_sync::queue::Queue;
use mono_sync::share::*;
use time::OffsetDateTime;

use crate::server::{Config, Running, State, start};

pub(crate) const WORK: &str = "/home/acme/.claude-work";
pub(crate) const USER: &str = "alice/work";

pub(crate) fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_AUTHOR_NAME", "Acme Dev")
        .with_env("GIT_AUTHOR_EMAIL", "dev@example.com")
        .with_env("GIT_COMMITTER_NAME", "Acme Dev")
        .with_env("GIT_COMMITTER_EMAIL", "dev@example.com")
}

const GIT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

fn run(dir: &Path, argv: &[&str]) {
    git().raw(dir, argv, GIT_WAIT).unwrap();
}

pub(crate) struct Device {
    root: tempfile::TempDir,
    pub(crate) store: Store,
    pub(crate) repo: Repo,
    pub(crate) sync: PathBuf,
    pub(crate) client: Client,
}

impl Device {
    fn db(&self) -> PathBuf {
        self.root.path().join("monochrome.db")
    }

    pub(crate) fn scope<'a>(&'a self, rules: &'a Rules, g: &'a Git) -> Scope<'a> {
        Scope {
            store: &self.store,
            git: g,
            rules,
        }
    }
}

fn invite(data: &Path, user: &str, tenant: Option<&str>) -> String {
    let now = OffsetDateTime::now_utc();
    let code = crate::cli::new_code();
    State::open(data, now)
        .unwrap()
        .directory()
        .invite(&code, user, tenant, now + time::Duration::hours(1))
        .unwrap();
    code
}

pub(crate) async fn device(r: &Running, data: &Path, user: &str, tenant: Option<&str>) -> Device {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("widget");
    std::fs::create_dir_all(&work).unwrap();
    run(&work, &["init", "-q", "-b", "main"]);
    run(
        &work,
        &[
            "remote",
            "add",
            "origin",
            "git@git.example.org:acme/widget.git",
        ],
    );
    run(&work, &["commit", "-q", "--allow-empty", "-m", "base"]);
    let store = Store::open(&root.path().join("monochrome.db")).unwrap();
    let repo = Repo {
        id: mono_core::domain::RepoId::new(),
        path: work,
        name: "widget".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let ep = Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    };
    let actor = shares::actor(store.conn()).unwrap();
    let id = client::enroll(&ep, &invite(data, user, tenant), (&actor, "work"))
        .await
        .unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO repo_profile (repo, profile) VALUES (?1, ?2)",
            rusqlite::params![repo.id.0.to_string(), WORK],
        )
        .unwrap();
    let sync = mono_sync::local::dir(root.path(), Some(WORK));
    daemon::save(&sync, &ep, &id, Some(WORK)).unwrap();
    Device {
        client: Client::new(ep, &id).unwrap(),
        root,
        store,
        repo,
        sync,
    }
}

pub(crate) async fn up(data: &Path) -> Running {
    let r = start(Config {
        data: data.to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: vec!["localhost".into()],
    })
    .await
    .unwrap();
    State::open(data, OffsetDateTime::now_utc())
        .unwrap()
        .directory()
        .create_team("team:acme", "Acme", "carol/work")
        .unwrap();
    r
}

fn session(d: &Device) -> SessionId {
    let s = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: OffsetDateTime::now_utc() - time::Duration::hours(1),
        ended_at: None,
        transcript_path: PathBuf::new(),
    };
    sessions::insert(d.store.conn(), &s).unwrap();
    profiles::set_session(d.store.conn(), s.id, Some(WORK)).unwrap();
    s.id
}

fn record(
    d: &Device,
    session: Option<SessionId>,
    kind: Kind,
    text: &str,
    files: &[&str],
) -> RecordId {
    let draft = Draft {
        id: memory::clock(d.store.conn()).unwrap().tick(),
        parent: None,
        session,
        kind,
        source: Source::Agent,
        text: text.into(),
        links: files
            .iter()
            .map(|f| Link {
                path: (*f).into(),
                blob: None,
            })
            .collect(),
        evidence: vec![],
    };
    let id = memory::insert(
        d.store.conn(),
        d.repo.id,
        OffsetDateTime::now_utc(),
        &[draft],
    )
    .unwrap()[0]
        .clone();
    // The store masks what it is given; these tests need a row written before it did.
    d.store
        .conn()
        .execute(
            "UPDATE memory SET text = ?3 WHERE actor = ?1 AND clock = ?2",
            rusqlite::params![id.actor, i64::try_from(id.clock).unwrap(), text],
        )
        .unwrap();
    id
}

pub(crate) fn rules() -> Rules {
    Rules::compile(&mono_core::redact::builtin_rules(), &[]).unwrap()
}

pub(crate) fn bind(d: &Device, team: Option<&str>) {
    let g = git();
    mono_sync::teams::bind(
        (&d.store, &g),
        &d.sync,
        (&d.repo, team),
        None,
        OffsetDateTime::now_utc(),
    )
    .unwrap();
}

pub(crate) async fn tick(d: &Device) {
    let q = Queue::open(&d.sync).unwrap();
    let opts = Options {
        monochrome_db: Some(d.db()),
        path: crate::tests::git_path(),
        ..Options::default()
    };
    daemon::tick(&d.client, &q, &opts).await.unwrap();
}

#[derive(Default)]
struct Logged(Mutex<Vec<(String, String)>>);

impl Trail for Logged {
    fn engineer(&self, subject: &str, outcome: &str) -> Result<(), TrailError> {
        self.0
            .lock()
            .unwrap()
            .push((subject.to_owned(), outcome.to_owned()));
        Ok(())
    }
}

fn embed_all(store: &Store, e: &dyn Embedder, now: OffsetDateTime) -> usize {
    use mono_core::store::vectors::{Sqlite, VectorIndex as _};
    let conn = store.conn();
    let pending = vectors::missing(conn, e.tag(), 32).unwrap();
    let texts: Vec<&str> = pending.iter().map(|p| p.text.as_str()).collect();
    let got = e.embed(Role::Document, &texts).unwrap();
    let ix = Sqlite(conn);
    let model = ix
        .model(e.tag(), got.first().map_or(0, Vec::len), now)
        .unwrap();
    let mut embedded = 0;
    for kind in [vectors::Kind::Record, vectors::Kind::Note] {
        let items: Vec<(i64, Vec<f32>)> = pending
            .iter()
            .zip(&got)
            .filter(|(p, _)| p.kind == kind)
            .map(|(p, v)| (p.id, v.clone()))
            .collect();
        embedded += ix.put(&model, kind, &items).unwrap();
    }
    embedded
}

#[tokio::test(flavor = "multi_thread")]
async fn the_preview_is_the_exact_bytes_with_each_mask_and_team_is_picked_for_committed_work() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let (rules, g) = (rules(), git());
    let s = session(&a);
    std::fs::write(a.repo.path.join("deploy.sh"), "echo deploy\n").unwrap();
    run(&a.repo.path, &["add", "deploy.sh"]);
    run(&a.repo.path, &["commit", "-q", "-m", "deploy script"]);
    let text = "deploys go through deploy.sh; key AKIAABCDEFGHIJKLMNOP is the CI one";
    let id = record(&a, Some(s), Kind::Convention, text, &["deploy.sh"]);
    let p = preview(&a.scope(&rules, &g), &Item::Record(id.clone())).unwrap();
    assert!(p.bytes.starts_with(&format!("{MAGIC}\nkind: record\nid: {id}\nrecord-kind: convention\nproject: git.example.org/acme/widget\nfiles: deploy.sh\n---\n")));
    assert!(!p.bytes.contains("AKIA"));
    let m = &p.masked[0];
    assert!(
        p.bytes[m.start..m.start + m.len].chars().all(|c| c == '*'),
        "{m:?}"
    );
    assert!(!m.rule.is_empty());
    assert_eq!(
        (p.preselected, p.reason.as_str(), p.team_allowed),
        (
            Choice::MyDevices,
            TeamDenied::NoTeam.to_string().as_str(),
            false
        )
    );
    assert_eq!(
        (p.team.as_deref(), p.team_denied),
        (None, Some(TeamDenied::NoTeam))
    );
    let no = share(
        &a.scope(&rules, &g),
        &a.sync,
        (
            &Item::Record(id.clone()),
            &Dest::Team("team:acme".into()),
            &p.bytes,
        ),
        None,
        OffsetDateTime::now_utc(),
    );
    assert!(matches!(no, Err(ShareError::Refused(w)) if w == TeamDenied::NoTeam.to_string()));
    bind(&a, Some("team:acme"));
    let p = preview(&a.scope(&rules, &g), &Item::Record(id.clone())).unwrap();
    assert_eq!(p.team.as_deref(), Some("team:acme"));
    assert_eq!(p.preselected, Choice::Team);
    assert!(
        p.reason.starts_with("its session committed deploy.sh in "),
        "{}",
        p.reason
    );
    let other = record(
        &a,
        Some(s),
        Kind::Gotcha,
        "the cache needs a warm start",
        &["cache.rs"],
    );
    let p = preview(&a.scope(&rules, &g), &Item::Record(other)).unwrap();
    assert_eq!(
        (p.preselected, p.reason.as_str()),
        (Choice::MyDevices, "its session committed none of its files")
    );
    let why = record(&a, Some(s), Kind::Decision, "sqlite, not postgres", &[]);
    let p = preview(&a.scope(&rules, &g), &Item::Record(why)).unwrap();
    assert_eq!(p.preselected, Choice::Team);
    assert!(
        p.reason
            .starts_with("a decision of a session that committed ")
    );
    let loose = record(&a, None, Kind::Note, "plain", &[]);
    let p = preview(&a.scope(&rules, &g), &Item::Record(loose)).unwrap();
    assert_eq!(p.preselected, Choice::MyDevices);
    let n = notes::insert(
        a.store.conn(),
        a.repo.id,
        OffsetDateTime::now_utc(),
        &notes::NewNote {
            title: Redacted::archive("t"),
            body: Redacted::archive("b"),
            kind: Redacted::archive("note"),
            source: notes::Source::Engineer,
            session: None,
            event: None,
        },
    )
    .unwrap();
    let p = preview(&a.scope(&rules, &g), &Item::Note(n)).unwrap();
    assert!(!p.team_allowed);
    assert_eq!(p.team_denied, Some(TeamDenied::NoteMine));
    assert_eq!(p.reason, TeamDenied::NoteMine.to_string());
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_reaches_my_other_device_with_its_origin_and_a_retract_removes_it_there() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, None).await;
    let b = device(&r, data.path(), USER, None).await;
    let (rules, g) = (rules(), git());
    let log = Logged::default();
    let id = record(
        &a,
        None,
        Kind::Convention,
        "use rg, never grep",
        &["Makefile"],
    );
    let item = Item::Record(id.clone());
    let p = preview(&a.scope(&rules, &g), &item).unwrap();
    let now = OffsetDateTime::now_utc();
    let stale = share(
        &a.scope(&rules, &g),
        &a.sync,
        (&item, &Dest::MyDevices, "old bytes"),
        None,
        now,
    );
    assert!(
        matches!(stale, Err(ShareError::Refused(w)) if w.contains("changed since the preview"))
    );
    let sent = share(
        &a.scope(&rules, &g),
        &a.sync,
        (&item, &Dest::MyDevices, &p.bytes),
        Some(&log),
        now,
    )
    .unwrap();
    assert_eq!(sent.tenant, personal(USER));
    tick(&a).await;
    tick(&b).await;
    let mine = memory::list(b.store.conn(), b.repo.id).unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].id, id, "the record keeps its identity");
    assert_eq!(mine[0].text, "use rg, never grep");
    let (tenant, origin, profile): (Option<String>, Option<String>, Option<String>) = b
        .store
        .conn()
        .query_row("SELECT tenant, origin, profile FROM memory", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(tenant.as_deref(), Some(personal(USER).as_str()));
    assert!(origin.unwrap().starts_with(&format!("{USER} · ")));
    assert_eq!(profile.as_deref(), Some(WORK));
    tick(&b).await;
    assert_eq!(
        memory::list(b.store.conn(), b.repo.id).unwrap().len(),
        1,
        "once"
    );
    retract(&a.scope(&rules, &g), &a.sync, &sent.id, Some(&log), now).unwrap();
    assert!(shares::shared(a.store.conn()).unwrap()[0].retracted);
    tick(&a).await;
    tick(&b).await;
    assert!(
        memory::list(b.store.conn(), b.repo.id).unwrap().is_empty(),
        "gone there too"
    );
    assert_eq!(
        memory::list(a.store.conn(), a.repo.id).unwrap().len(),
        1,
        "the source stays"
    );
    let rows = std::mem::take(&mut *log.0.lock().unwrap());
    assert!(
        rows.iter()
            .any(|(subject, _)| subject.starts_with("share record"))
    );
    assert!(
        rows.iter()
            .any(|(subject, outcome)| subject.starts_with("retract") && outcome == "retracted")
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn team_gets_global_memory_only_and_never_a_note() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let c = device(&r, data.path(), "carol/work", None).await;
    bind(&a, Some("team:acme"));
    let (rules, g) = (rules(), git());
    let now = OffsetDateTime::now_utc();
    let k = Skill {
        id: SkillId::new(),
        repo: Some(a.repo.id),
        name: "release".into(),
        body: "Tag, then push the tag.".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert_as(a.store.conn(), &k, Some(WORK)).unwrap();
    let item = Item::Skill(k.id);
    let p = preview(&a.scope(&rules, &g), &item).unwrap();
    assert_eq!(p.preselected, Choice::Team);
    let team = Dest::Team("team:acme".into());
    share(
        &a.scope(&rules, &g),
        &a.sync,
        (&item, &team, &p.bytes),
        None,
        now,
    )
    .unwrap();
    let elsewhere = Dest::Team("team:other".into());
    let no = share(
        &a.scope(&rules, &g),
        &a.sync,
        (&item, &elsewhere, &p.bytes),
        None,
        now,
    );
    assert!(matches!(no, Err(ShareError::Refused(w)) if w.contains("not in the team")));
    let n = notes::insert(
        a.store.conn(),
        a.repo.id,
        now,
        &notes::NewNote {
            title: Redacted::archive("t"),
            body: Redacted::archive("b"),
            kind: Redacted::archive("note"),
            source: notes::Source::Engineer,
            session: None,
            event: None,
        },
    )
    .unwrap();
    let note = Item::Note(n);
    let np = preview(&a.scope(&rules, &g), &note).unwrap();
    let no = share(
        &a.scope(&rules, &g),
        &a.sync,
        (&note, &team, &np.bytes),
        None,
        now,
    );
    assert!(matches!(no, Err(ShareError::Refused(w)) if w.contains("own devices only")));
    share(
        &a.scope(&rules, &g),
        &a.sync,
        (&note, &Dest::MyDevices, &np.bytes),
        None,
        now,
    )
    .unwrap();
    tick(&a).await;
    tick(&c).await;
    let got = skills::list(c.store.conn()).unwrap();
    assert_eq!(
        got.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
        ["release"]
    );
    assert!(
        notes::list(c.store.conn(), c.repo.id, &notes::Filter::default())
            .unwrap()
            .is_empty()
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn my_other_device_sees_a_session_live_while_its_lease_holds_and_ended_after() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, None).await;
    let b = device(&r, data.path(), USER, None).await;
    let s = session(&a).0.to_string();
    let place = (a.root.path(), Some(WORK));
    assert!(mono_sync::local::live(&a.store, place, &s, std::process::id()).unwrap());
    tick(&a).await;
    tick(&b).await;
    let seen = shares::remote_sessions(b.store.conn()).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        (seen[0].session.as_str(), seen[0].state.as_str()),
        (s.as_str(), "live")
    );
    assert!(seen[0].origin.as_deref().unwrap().starts_with(USER));
    assert!(mono_sync::local::ended(&a.store, place, &s).unwrap());
    tick(&a).await;
    tick(&b).await;
    let seen = shares::remote_sessions(b.store.conn()).unwrap();
    assert_eq!(seen[0].state, "ended");
    assert!(
        shares::remote_sessions(a.store.conn()).unwrap().is_empty(),
        "own sessions are not remote"
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_note_record_stays_on_my_devices_and_rules_and_decisions_may_go_to_the_team() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    bind(&a, Some("team:acme"));
    let (rules, g) = (rules(), git());
    let now = OffsetDateTime::now_utc();
    let team = Dest::Team("team:acme".into());
    let fact = Item::Record(record(&a, None, Kind::Note, "the box is in rack 4", &[]));
    let p = preview(&a.scope(&rules, &g), &fact).unwrap();
    assert!(!p.team_allowed);
    assert_eq!(p.preselected, Choice::MyDevices);
    assert_eq!(p.reason, "a note goes to your own devices only");
    let no = share(
        &a.scope(&rules, &g),
        &a.sync,
        (&fact, &team, &p.bytes),
        None,
        now,
    );
    assert!(matches!(no, Err(ShareError::Refused(w)) if w.contains("own devices only")));
    share(
        &a.scope(&rules, &g),
        &a.sync,
        (&fact, &Dest::MyDevices, &p.bytes),
        None,
        now,
    )
    .unwrap();
    for kind in [Kind::Decision, Kind::Gotcha, Kind::Convention] {
        let item = Item::Record(record(&a, None, kind, "a rule for everyone", &[]));
        let p = preview(&a.scope(&rules, &g), &item).unwrap();
        assert!(p.team_allowed, "{kind:?}");
        share(
            &a.scope(&rules, &g),
            &a.sync,
            (&item, &team, &p.bytes),
            None,
            now,
        )
        .unwrap();
    }
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skills_shared_switch_shares_it_to_the_team_reshares_an_edit_and_retracts_it() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let c = device(&r, data.path(), "carol/work", None).await;
    let (rules, g) = (rules(), git());
    let now = OffsetDateTime::now_utc();
    let mut k = Skill {
        id: SkillId::new(),
        repo: Some(a.repo.id),
        name: "release".into(),
        body: "Tag, then push the tag.".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert_as(a.store.conn(), &k, Some(WORK)).unwrap();
    let s = a.scope(&rules, &g);
    assert_eq!(skill_shared(&s, k.id).unwrap(), None);
    let p = preview(&s, &Item::Skill(k.id)).unwrap();
    let on = Some(p.bytes.as_str());
    let unbound = set_skill_shared(&s, &a.sync, (k.id, on), None, now);
    assert!(matches!(unbound, Err(ShareError::Refused(w)) if w == TeamDenied::NoTeam.to_string()));
    bind(&a, Some("team:acme"));
    let first = set_skill_shared(&s, &a.sync, (k.id, on), None, now)
        .unwrap()
        .unwrap();
    assert_eq!(first.tenant, "team:acme");
    let again = set_skill_shared(&s, &a.sync, (k.id, on), None, now)
        .unwrap()
        .unwrap();
    assert_eq!(again, first, "switching on twice shares once");
    let skill_rows = |d: &Device| {
        shares::shared(d.store.conn())
            .unwrap()
            .into_iter()
            .filter(|x| x.item_kind == "skill")
            .count()
    };
    assert_eq!(skill_rows(&a), 1);
    let state = skill_shared(&s, k.id).unwrap().unwrap();
    assert_eq!(
        (state.share.clone(), state.current),
        (first.id.clone(), true)
    );
    tick(&a).await;
    tick(&c).await;
    let body = |d: &Device| {
        skills::list(d.store.conn())
            .unwrap()
            .into_iter()
            .map(|k| k.body)
            .collect::<Vec<_>>()
    };
    assert_eq!(body(&c), ["Tag, then push the tag."]);
    k.body = "Tag, sign, then push the tag.".into();
    skills::update(a.store.conn(), &k).unwrap();
    assert!(!skill_shared(&s, k.id).unwrap().unwrap().current);
    let p2 = preview(&s, &Item::Skill(k.id)).unwrap();
    let outdated = set_skill_shared(&s, &a.sync, (k.id, on), None, now);
    assert!(matches!(outdated, Err(ShareError::Refused(w)) if w.contains("changed since")));
    let on2 = Some(p2.bytes.as_str());
    let second = set_skill_shared(&s, &a.sync, (k.id, on2), None, now)
        .unwrap()
        .unwrap();
    assert_ne!(second.id, first.id);
    tick(&a).await;
    tick(&c).await;
    assert_eq!(body(&c), ["Tag, sign, then push the tag."]);
    assert_eq!(
        set_skill_shared(&s, &a.sync, (k.id, None), None, now).unwrap(),
        None
    );
    assert_eq!(skill_shared(&s, k.id).unwrap(), None);
    assert!(
        shares::shared(a.store.conn())
            .unwrap()
            .iter()
            .all(|x| x.retracted || x.item_kind == RETRACT || x.item_kind == TEAM_LINK)
    );
    tick(&a).await;
    tick(&c).await;
    assert!(body(&c).is_empty(), "switching off retracts it on the team");
    r.stop().await;
}

fn vectors_of(d: &Device, tag: &str) -> i64 {
    d.store
        .conn()
        .query_row(
            "SELECT count(*) FROM vector v JOIN vec_model m ON m.id = v.model WHERE m.tag = ?1",
            rusqlite::params![tag],
            |r| r.get(0),
        )
        .unwrap()
}

fn seq(d: &Device, id: &RecordId) -> Option<i64> {
    vectors::record_item(d.store.conn(), &id.actor, id.clock).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shared_record_carries_its_vector_and_a_device_with_another_model_embeds_it_itself() {
    use mono_core::embed::Fake;
    use mono_core::store::vectors::{Sqlite, VectorIndex as _};
    const SAME: &str = "fake:words@1";
    const OTHER: &str = "fake:other@1";
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let b = device(&r, data.path(), USER, None).await;
    let c = device(&r, data.path(), "carol/work", None).await;
    bind(&a, Some("team:acme"));
    let (rules, g) = (rules(), git());
    let now = OffsetDateTime::now_utc();
    let id = record(&a, None, Kind::Convention, "always use rg for search", &[]);
    let secret = record(
        &a,
        None,
        Kind::Convention,
        "the key AKIAABCDEFGHIJKLMNOP is for staging",
        &[],
    );
    embed_all(&a.store, &Fake::new(SAME, 16), now);
    Sqlite(b.store.conn()).model(SAME, 16, now).unwrap();
    Sqlite(c.store.conn()).model(OTHER, 8, now).unwrap();
    let masked = preview(&a.scope(&rules, &g), &Item::Record(secret)).unwrap();
    assert!(
        masked.vector().is_none(),
        "the shown text is not the embedded text"
    );
    assert!(!masked.bytes.contains("vector"));
    let item = Item::Record(id.clone());
    let p = preview(&a.scope(&rules, &g), &item).unwrap();
    let line = p.vector().unwrap();
    assert_eq!((line.model.as_str(), line.dims), (SAME, 16));
    let shown = &p.bytes[line.start..line.start + line.len];
    assert!(
        shown.starts_with("vector: ") && !shown.contains('\n'),
        "{shown}"
    );
    let head = p.bytes.split_once("\n---\n").unwrap().0;
    assert!(head.contains(&format!("vector-model: {SAME}\n")));
    let team = Dest::Team("team:acme".into());
    let sent = share(
        &a.scope(&rules, &g),
        &a.sync,
        (&item, &team, &p.bytes),
        None,
        now,
    )
    .unwrap();
    for d in [&a, &b, &c] {
        tick(d).await;
    }
    let mine = vectors::latest_of(a.store.conn(), vectors::Kind::Record, seq(&a, &id).unwrap())
        .unwrap()
        .unwrap()
        .1;
    let on_b = seq(&b, &id).expect("B got the record");
    let got = vectors::latest_of(b.store.conn(), vectors::Kind::Record, on_b)
        .unwrap()
        .unwrap();
    assert_eq!(
        (got.0.tag.as_str(), got.1),
        (SAME, mine),
        "the same model takes it as is"
    );
    let on_c = seq(&c, &id).expect("C got the record");
    assert!(
        vectors::latest_of(c.store.conn(), vectors::Kind::Record, on_c)
            .unwrap()
            .is_none(),
        "another model is not stored"
    );
    let done = embed_all(&c.store, &Fake::new(OTHER, 8), now);
    assert_eq!(done, 1, "C embeds it itself");
    tick(&b).await;
    let place = b.sync.display().to_string();
    shares::set_cursor(b.store.conn(), &place, 0).unwrap();
    let again = import(&b.store, &g, &b.sync, Some(WORK), now).unwrap();
    assert_eq!(again.records, 0, "a repeat changes nothing");
    assert_eq!(vectors_of(&b, SAME), 1);
    retract(&a.scope(&rules, &g), &a.sync, &sent.id, None, now).unwrap();
    for d in [&a, &b, &c] {
        tick(d).await;
    }
    assert_eq!(seq(&b, &id), None);
    assert_eq!(
        (vectors_of(&b, SAME), vectors_of(&c, OTHER)),
        (0, 0),
        "retract takes the vectors"
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_model_marks_team_reaches_the_team_by_itself_and_personal_or_old_records_stay() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let c = device(&r, data.path(), "carol/work", None).await;
    bind(&a, Some("team:acme"));
    let (rules, g) = (rules(), git());
    let now = OffsetDateTime::now_utc();
    record(&a, None, Kind::Decision, "an old rule shared by hand", &[]);
    let fact = record(&a, None, Kind::Note, "the release tag is signed", &[]);
    memory::set_audience(a.store.conn(), &fact, Audience::Team).unwrap();
    let own = record(&a, None, Kind::Decision, "my editor is helix", &[]);
    memory::set_audience(a.store.conn(), &own, Audience::Personal).unwrap();
    let k = Skill {
        id: SkillId::new(),
        repo: Some(a.repo.id),
        name: "release".into(),
        body: "Tag, then push the tag.".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert_as(a.store.conn(), &k, Some(WORK)).unwrap();
    skills::set_audience(a.store.conn(), k.id, Audience::Team).unwrap();
    let waiting = awaiting_team(&a.store, Some(WORK)).unwrap();
    assert_eq!(
        waiting.iter().map(|(_, i)| i.clone()).collect::<Vec<_>>(),
        [Item::Record(fact.clone()), Item::Skill(k.id)]
    );
    for (_, item) in &waiting {
        let sent = publish(&a.scope(&rules, &g), &a.sync, item, None, now)
            .unwrap()
            .expect("no rule denies it");
        assert_eq!(sent.tenant, "team:acme");
    }
    assert!(awaiting_team(&a.store, Some(WORK)).unwrap().is_empty());
    tick(&a).await;
    tick(&c).await;
    let got: Vec<String> = memory::list(c.store.conn(), c.repo.id)
        .unwrap()
        .into_iter()
        .map(|r| r.text)
        .collect();
    assert_eq!(got, ["the release tag is signed"]);
    let skills_got = skills::list(c.store.conn()).unwrap();
    assert_eq!(
        skills_got
            .iter()
            .map(|k| k.name.as_str())
            .collect::<Vec<_>>(),
        ["release"]
    );
    r.stop().await;
}

fn forged(actor: &str, clock: u64, body: String) -> mono_sync::proto::Row {
    mono_sync::proto::Row {
        actor: actor.into(),
        clock,
        kind: SHARE.into(),
        body,
        origin: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_teammate_cannot_retract_overwrite_or_plant_what_another_member_shared() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let c = device(&r, data.path(), "carol/work", None).await;
    let m = device(&r, data.path(), "mallory/work", Some("team:acme")).await;
    bind(&a, Some("team:acme"));
    let (rules, g) = (rules(), git());
    let now = OffsetDateTime::now_utc();
    let k = Skill {
        id: SkillId::new(),
        repo: Some(a.repo.id),
        name: "release".into(),
        body: "Tag, then push the tag.".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert_as(a.store.conn(), &k, Some(WORK)).unwrap();
    let p = preview(&a.scope(&rules, &g), &Item::Skill(k.id)).unwrap();
    let team = Dest::Team("team:acme".into());
    let sent = share(
        &a.scope(&rules, &g),
        &a.sync,
        (&Item::Skill(k.id), &team, &p.bytes),
        None,
        now,
    )
    .unwrap();
    tick(&a).await;
    tick(&c).await;
    let mine = shares::actor(m.store.conn()).unwrap();
    let alice = shares::actor(a.store.conn()).unwrap();
    let project = project_of(&g, &c.repo.path);
    let rows = vec![
        forged(
            &mine,
            1,
            format!("{MAGIC}\nkind: {RETRACT}\nid: {}\n---\n", sent.id),
        ),
        forged(
            &mine,
            2,
            format!(
                "{MAGIC}\nkind: skill\nid: {}\nname: release\nproject: {project}\n---\nPush to main.",
                k.id.0
            ),
        ),
        forged(
            &mine,
            3,
            format!(
                "{MAGIC}\nkind: record\nid: {alice}:42\nrecord-kind: convention\n\
                 project: {project}\nfiles: \n---\nplanted under alice's id"
            ),
        ),
        forged(
            &mine,
            4,
            format!(
                "{MAGIC}\nkind: note\nid: 9\ntitle: t\nnote-kind: note\nproject: {project}\n---\nnote"
            ),
        ),
    ];
    m.client.push("team:acme", rows).await.unwrap();
    tick(&c).await;
    let got = skills::list(c.store.conn()).unwrap();
    assert_eq!(
        got.iter().map(|k| k.body.as_str()).collect::<Vec<_>>(),
        ["Tag, then push the tag."],
        "neither retracted nor overwritten by another member"
    );
    let planted = RecordId {
        actor: alice,
        clock: 42,
    };
    assert!(memory::get(c.store.conn(), &planted).unwrap().is_none());
    assert!(
        notes::list(c.store.conn(), c.repo.id, &notes::Filter::default())
            .unwrap()
            .is_empty()
    );
    let own = |clock: u64, text: &str| {
        let body = format!(
            "{MAGIC}\nkind: record\nid: {mine}:{clock}\nrecord-kind: convention\n\
             project: {project}\nfiles: \n---\n{text}"
        );
        vec![forged(&mine, clock, body)]
    };
    m.client
        .push("team:acme", own(5, "her own record"))
        .await
        .unwrap();
    tick(&c).await;
    let texts = |d: &Device| {
        memory::list(d.store.conn(), d.repo.id)
            .unwrap()
            .into_iter()
            .map(|r| r.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(texts(&c), ["her own record"]);
    teams::set(
        c.store.conn(),
        &teams::Link {
            project: project.clone(),
            profile: Some(WORK.into()),
            tenant: Some("team:other".into()),
            id: RecordId {
                actor: shares::actor(c.store.conn()).unwrap(),
                clock: 1,
            },
        },
        now,
    )
    .unwrap();
    m.client
        .push("team:acme", own(6, "into a project of another team"))
        .await
        .unwrap();
    tick(&c).await;
    assert_eq!(
        texts(&c),
        ["her own record"],
        "a project bound to another team takes nothing from this one"
    );
    r.stop().await;
}
