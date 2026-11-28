#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use mono_core::domain::{Skill, SkillId};
use mono_core::store::{shares, skills, teams};
use mono_sync::proto::Row;
use mono_sync::share::{Dest, Item, MAGIC, ShareError, TEAM_LINK, TeamDenied, preview, share};
use mono_sync::teams::*;
use time::OffsetDateTime;

use crate::server::State;
use crate::tests::share::{USER, WORK, device, git, rules, tick, up};

fn links(d: &crate::tests::share::Device) -> Vec<String> {
    teams::of_profile(d.store.conn(), Some(WORK))
        .unwrap()
        .into_iter()
        .filter_map(|l| l.tenant)
        .collect()
}

fn team_link_rows(d: &crate::tests::share::Device) -> usize {
    shares::shared(d.store.conn())
        .unwrap()
        .iter()
        .filter(|s| s.item_kind == TEAM_LINK)
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_bound_to_one_team_of_its_profile_and_my_devices_agree() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let now = OffsetDateTime::now_utc();
    let dir = State::open(data.path(), now).unwrap();
    dir.directory()
        .create_team("team:beta", "Beta", "carol/work")
        .unwrap();
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let b = device(&r, data.path(), USER, None).await;
    let g = git();
    assert_eq!(tenants(&a.sync).unwrap(), ["team:acme"]);
    assert_eq!(bound(&a.store, &g, &a.repo, Some(WORK)).unwrap(), None);
    for wrong in ["team:beta", "personal:alice/work"] {
        let no = bind((&a.store, &g), &a.sync, (&a.repo, Some(wrong)), None, now);
        assert!(
            matches!(&no, Err(ShareError::Refused(w)) if w.contains("not in the team")),
            "{no:?}"
        );
    }
    let fresh = tempfile::tempdir().unwrap();
    let no = bind((&a.store, &g), fresh.path(), (&a.repo, None), None, now);
    assert!(matches!(no, Err(ShareError::Refused(w)) if w.contains("not joined")));
    let got = bind(
        (&a.store, &g),
        &a.sync,
        (&a.repo, Some("team:acme")),
        None,
        now,
    )
    .unwrap();
    assert_eq!(got.as_deref(), Some("team:acme"));
    bind(
        (&a.store, &g),
        &a.sync,
        (&a.repo, Some("team:acme")),
        None,
        now,
    )
    .unwrap();
    assert_eq!(team_link_rows(&a), 1, "binding twice records once");
    assert_eq!(
        bound(&a.store, &g, &a.repo, Some(WORK)).unwrap().as_deref(),
        Some("team:acme")
    );
    let code = crate::cli::new_code();
    dir.directory()
        .invite(
            &code,
            USER,
            Some("team:beta"),
            now + time::Duration::hours(1),
        )
        .unwrap();
    dir.directory().join(&code, USER, now).unwrap();
    tick(&a).await;
    assert_eq!(tenants(&a.sync).unwrap(), ["team:acme", "team:beta"]);
    let k = Skill {
        id: SkillId::new(),
        repo: Some(a.repo.id),
        name: "release".into(),
        body: "Tag, then push the tag.".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert_as(a.store.conn(), &k, Some(WORK)).unwrap();
    let rules = rules();
    let s = a.scope(&rules, &g);
    let item = Item::Skill(k.id);
    let p = preview(&s, &item).unwrap();
    let beta = Dest::Team("team:beta".into());
    let no = share(&s, &a.sync, (&item, &beta, &p.bytes), None, now);
    assert!(
        matches!(&no, Err(ShareError::Refused(w)) if w == "this project's team is team:acme"),
        "{no:?}"
    );
    tick(&b).await;
    assert_eq!(links(&b), ["team:acme"], "my other device agrees");
    bind((&b.store, &g), &b.sync, (&b.repo, None), None, now).unwrap();
    assert!(links(&b).is_empty());
    tick(&b).await;
    tick(&a).await;
    assert!(links(&a).is_empty(), "the unbind reached my first device");
    let p = preview(&s, &item).unwrap();
    assert_eq!(
        (p.team_allowed, p.team_denied),
        (false, Some(TeamDenied::NoTeam))
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_team_link_pushed_into_a_team_never_binds_a_teammates_project() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, Some("team:acme")).await;
    let c = device(&r, data.path(), "carol/work", None).await;
    let actor = shares::actor(a.store.conn()).unwrap();
    let body = format!(
        "{MAGIC}\nkind: {TEAM_LINK}\nid: p\nproject: git.example.org/acme/widget\nteam: team:acme\n---\n"
    );
    let row = Row {
        actor,
        clock: 1,
        kind: TEAM_LINK.into(),
        body,
        origin: None,
    };
    a.client.push("team:acme", vec![row]).await.unwrap();
    tick(&c).await;
    assert!(links(&c).is_empty());
    r.stop().await;
}
