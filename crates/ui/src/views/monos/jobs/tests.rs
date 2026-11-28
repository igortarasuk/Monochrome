use super::*;
use mono_core::settings::ProfileLine;
use time::macros::datetime;

const NOW: time::OffsetDateTime = datetime!(2026-11-01 09:00:00 UTC);

fn settings() -> (tempfile::TempDir, Settings) {
    let dir = tempfile::tempdir().unwrap();
    let s = Settings::open_at(&dir.path().join("m.db")).unwrap();
    (dir, s)
}

fn repo(s: &Settings, path: &str, archived: bool) -> RepoId {
    let mut r = mono_core::domain::Repo {
        id: RepoId::new(),
        path: path.into(),
        name: path.rsplit('/').next().unwrap().into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    r.meta.archived = archived;
    s.with_store(|st| repos::insert(st.conn(), &r)).unwrap();
    r.id
}

#[test]
fn the_catalog_holds_monos_live_projects_and_stored_profiles() {
    let (_d, s) = settings();
    let acme = repo(&s, "/src/acme", false);
    repo(&s, "/src/old", true);
    let line = ProfileLine {
        name: "work".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    };
    AgentSettings::set_profiles(&s, &[line]).unwrap();
    let id = create(&s, "  Laya ", NOW).unwrap();
    let c = catalog(&s).unwrap();
    assert_eq!(c.monos.len(), 1);
    assert_eq!((c.monos[0].id, c.monos[0].name.as_str()), (id, "Laya"));
    assert_eq!(
        c.repos,
        vec![(acme, "acme".to_owned())],
        "archived left out"
    );
    assert_eq!(c.profiles, ["work"]);
    assert!(c.working.is_empty());
}

#[test]
fn a_name_is_checked_and_a_taken_one_is_said_plainly() {
    assert_eq!(valid_name(" Ops "), Ok("Ops".into()));
    assert!(valid_name("  ").is_err());
    assert!(valid_name(&"x".repeat(NAME_MAX + 1)).is_err());
    let (_d, s) = settings();
    create(&s, "Ops", NOW).unwrap();
    assert_eq!(
        create(&s, "ops", NOW),
        Err("a mono named ops exists".into())
    );
    assert!(create(&s, "", NOW).is_err());
}

#[test]
fn a_save_writes_every_field_and_a_gone_mono_is_refused() {
    let (_d, s) = settings();
    let acme = repo(&s, "/src/acme", false);
    let id = create(&s, "Laya", NOW).unwrap();
    create(&s, "Ops", NOW).unwrap();
    let mut m = catalog(&s).unwrap().monos.remove(0);
    assert_eq!(m.id, id);
    m.soul = "Checks twice.".into();
    m.projects = vec![acme];
    m.model = Some("model-a".into());
    save(&s, &m).unwrap();
    assert_eq!(catalog(&s).unwrap().monos[0], m);
    m.name = "Ops".into();
    assert_eq!(save(&s, &m), Err("a mono named Ops exists".into()));
    let gone = Mono {
        id: MonoId::new(),
        ..m
    };
    assert_eq!(save(&s, &gone), Err("Ops is gone".into()));
}

#[test]
fn prepare_offers_the_mono_to_its_first_live_project() {
    let (_d, s) = settings();
    let old = repo(&s, "/src/old", true);
    let acme = repo(&s, "/src/acme", false);
    let line = ProfileLine {
        name: "work".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    };
    AgentSettings::set_profiles(&s, &[line]).unwrap();
    let id = create(&s, "Laya", NOW).unwrap();
    assert_eq!(
        prepare(&s, id),
        Err("Laya has no project; pick one in Settings → Monos".into())
    );
    let mem = tempfile::tempdir().unwrap();
    crate::testing::put(mem.path().join("notes.md"), "x");
    let mut m = catalog(&s).unwrap().monos.remove(0);
    m.projects = vec![old, acme];
    m.profile = Some("work".into());
    m.model = Some("model-m".into());
    m.memory_dir = Some(mem.path().into());
    save(&s, &m).unwrap();
    let h = prepare(&s, id).unwrap();
    assert_eq!(
        (h.repo, h.project.as_str()),
        (acme, "acme"),
        "archived skipped"
    );
    assert_eq!(h.title, "Laya · acme");
    let st = &h.start;
    assert_eq!((st.repo, st.mono.id, st.parent), (acme, id, None));
    assert_eq!(st.mono.model.as_deref(), Some("model-m"));
    assert_eq!(st.profile.as_ref().map(|p| p.name.as_str()), Some("work"));
    assert_eq!(st.files, ["notes.md"]);
    assert_eq!(sessions(&s, id).unwrap(), vec![]);
}

#[test]
fn prepare_refuses_a_removed_profile_and_an_archived_mono() {
    let (_d, s) = settings();
    let acme = repo(&s, "/src/acme", false);
    let id = create(&s, "Ops", NOW).unwrap();
    let mut m = catalog(&s).unwrap().monos.remove(0);
    m.projects = vec![acme];
    m.profile = Some("gone".into());
    save(&s, &m).unwrap();
    assert_eq!(
        prepare(&s, id),
        Err("profile gone was removed; pick another".into())
    );
    m.archived = true;
    save(&s, &m).unwrap();
    assert_eq!(prepare(&s, id), Err("the mono is gone or archived".into()));
    assert!(prepare(&s, MonoId::new()).is_err());
}

#[test]
fn a_run_starts_in_its_project_or_fails_with_the_reason_recorded() {
    let (_d, s) = settings();
    let (acme, beta) = (repo(&s, "/src/acme", false), repo(&s, "/src/beta", false));
    let id = create(&s, "Laya", NOW).unwrap();
    let mut m = s
        .with_store(|st| monos::get(st.conn(), id))
        .unwrap()
        .unwrap();
    m.projects = vec![acme, beta];
    save(&s, &m).unwrap();
    let ask = |repo: Option<RepoId>| {
        let r = mono_runs::Run {
            id: 0,
            mono: id,
            repo,
            prompt: "are all proxies up?".into(),
            parent: None,
            schedule: None,
            session: None,
            requested_at: NOW,
            error: None,
        };
        s.with_store(|st| mono_runs::request(st.conn(), &r))
            .unwrap()
    };
    let bus = mono_core::events::Bus::new();
    let h = prepare_run(&s, ask(Some(beta)), &bus).unwrap().unwrap();
    assert_eq!(h.repo, beta);
    assert_eq!(h.start.run.as_ref().unwrap().prompt, "are all proxies up?");
    m.projects = Vec::new();
    save(&s, &m).unwrap();
    let mut rx = bus.subscribe();
    let lost = ask(None);
    assert!(
        prepare_run(&s, lost, &bus)
            .unwrap_err()
            .contains("has no project")
    );
    let row = s
        .with_store(|st| mono_runs::run(st.conn(), lost))
        .unwrap()
        .unwrap();
    assert!(row.error.unwrap().contains("has no project"));
    assert!(crate::testing::heard(&mut rx, |e| matches!(
        e,
        mono_core::events::Event::MonoRun(id) if *id == lost
    )));
    assert_eq!(
        prepare_run(&s, lost, &bus),
        Ok(None),
        "a failed run starts nothing"
    );
    assert!(prepare_run(&s, lost + 100, &bus).is_err());
}

#[test]
fn the_calendar_button_makes_one_planner_and_reopens_it() {
    let (_d, s) = settings();
    let acme = repo(&s, "/src/acme", false);
    let refused = prepare_planner(&s, None, NOW).unwrap_err();
    assert!(refused.contains("select a project"), "{refused}");
    let first = prepare_planner(&s, Some(acme), NOW).unwrap();
    let again = prepare_planner(&s, None, NOW).unwrap();
    assert_eq!(first.start.mono.id, again.start.mono.id);
    assert_eq!(first.repo, acme);
    assert!(first.start.mono.soul.contains("linear_plan"));
    let monos = s.with_store(|st| monos::list(st.conn())).unwrap();
    assert_eq!(monos.len(), 1, "a second press makes no second planner");
    let kept = LinearSettings::load(&s).unwrap().planner;
    assert_eq!(kept, Some(first.start.mono.id));
}

#[test]
fn a_run_prompt_reaches_the_child_with_its_hashes_and_ids_and_without_a_key() {
    let tx = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
    let validator = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
    let sha = "9fceb02d0ae598e95dc970b74767f19372d61af8";
    let key = "ghp_FAKEfakeFAKEfake0123456789abcdefABCD";
    let (_d, s) = settings();
    let acme = repo(&s, "/src/acme", false);
    let id = create(&s, "Laya", NOW).unwrap();
    let mut m = s
        .with_store(|st| monos::get(st.conn(), id))
        .unwrap()
        .unwrap();
    m.projects = vec![acme];
    save(&s, &m).unwrap();
    let asked = format!("Investigate tx {tx} on validator {validator}, diff against {sha}");
    let r = mono_runs::Run {
        id: 0,
        mono: id,
        repo: Some(acme),
        prompt: format!("{asked} with {key}"),
        parent: None,
        schedule: None,
        session: None,
        requested_at: NOW,
        error: None,
    };
    let run = s
        .with_store(|st| mono_runs::request(st.conn(), &r))
        .unwrap();
    let bus = mono_core::events::Bus::new();
    let h = prepare_run(&s, run, &bus).unwrap().unwrap();
    let prompt = &h.start.run.as_ref().unwrap().prompt;
    assert!(prompt.starts_with(&format!("{asked} with ")), "{prompt}");
    assert!(!prompt.contains(key), "{prompt}");
}
