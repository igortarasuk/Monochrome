use time::macros::datetime;

use super::*;
use crate::domain::{Repo, RepoId, RepoMeta, Skill};
use crate::memory::{Draft, Kind, Source};
use crate::redact::Redacted;
use crate::store::{Store, memory, notes, repos, skills};

const T0: OffsetDateTime = datetime!(2026-11-14 09:00:00 UTC);
const WORK: &str = "/home/acme/.claude-work";

fn link(tenant: Option<&str>, actor: &str, clock: u64) -> Link {
    Link {
        project: "git.example.org/acme/widget".into(),
        profile: Some(WORK.into()),
        tenant: tenant.map(str::to_owned),
        id: RecordId {
            actor: actor.into(),
            clock,
        },
    }
}

#[test]
fn the_newest_link_wins_an_unbind_clears_it_and_profiles_stay_apart() {
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let project = "git.example.org/acme/widget";
    assert_eq!(team(c, project, Some(WORK)).unwrap(), None);
    assert!(set(c, &link(Some("team:acme"), "a", 5), T0).unwrap());
    assert!(
        !set(c, &link(Some("team:old"), "b", 4), T0).unwrap(),
        "older loses"
    );
    assert!(
        !set(c, &link(Some("team:acme"), "a", 5), T0).unwrap(),
        "once"
    );
    assert!(
        set(c, &link(Some("team:new"), "b", 5), T0).unwrap(),
        "actor breaks a tie"
    );
    assert_eq!(
        team(c, project, Some(WORK)).unwrap().as_deref(),
        Some("team:new")
    );
    assert_eq!(team(c, project, None).unwrap(), None, "another profile");
    assert_eq!(team(c, project, Some("/home/acme/.claude")).unwrap(), None);
    let listed = of_profile(c, Some(WORK)).unwrap();
    assert_eq!(listed, [link(Some("team:new"), "b", 5)]);
    assert!(set(c, &link(None, "a", 9), T0).unwrap());
    assert_eq!(team(c, project, Some(WORK)).unwrap(), None);
    assert!(of_profile(c, Some(WORK)).unwrap().is_empty());
    let mine = Link {
        profile: None,
        ..link(Some("team:solo"), "a", 1)
    };
    set(c, &mine, T0).unwrap();
    assert_eq!(of_profile(c, None).unwrap(), [mine]);
}

#[test]
fn each_shareable_row_names_its_profile() {
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let repo = Repo {
        id: RepoId::new(),
        path: "/srv/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(c, &repo).unwrap();
    let draft = Draft {
        id: memory::clock(c).unwrap().tick(),
        parent: None,
        session: None,
        kind: Kind::Convention,
        source: Source::Agent,
        text: "use rg".into(),
        links: vec![],
        evidence: vec![],
    };
    let rec = memory::insert(c, repo.id, T0, &[draft]).unwrap()[0].clone();
    c.execute("UPDATE memory SET profile = ?1", params![WORK])
        .unwrap();
    let k = Skill {
        id: SkillId::new(),
        repo: Some(repo.id),
        name: "release".into(),
        body: "b".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert_as(c, &k, Some(WORK)).unwrap();
    let n = notes::insert(
        c,
        repo.id,
        T0,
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
    notes::set_profile(c, n, Some(WORK)).unwrap();
    c.execute(
        "INSERT INTO memory_gc (repo, session, at, added, removed, profile) \
         VALUES (?1, 's', 't', '[]', '[]', ?2)",
        params![uuid_text(repo.id.0), WORK],
    )
    .unwrap();
    let pass = c.last_insert_rowid();
    for of in [
        Of::Record(&rec),
        Of::Skill(k.id),
        Of::Note(n),
        Of::Journal(pass),
    ] {
        assert_eq!(profile_of(c, of).unwrap().as_deref(), Some(WORK), "{of:?}");
    }
    assert_eq!(profile_of(c, Of::Note(-1)).unwrap(), None);
}
