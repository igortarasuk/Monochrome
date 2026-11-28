use super::*;
use crate::testing::{drain, simulator};
use mono_core::store::Store;

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

fn mono(name: &str) -> Mono {
    Mono {
        id: MonoId::new(),
        name: name.into(),
        soul: "Checks twice.".into(),
        profile: None,
        model: Some("model-a".into()),
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: time::macros::datetime!(2026-11-01 09:00:00 UTC),
        archived: false,
    }
}

fn catalog(monos: Vec<Mono>) -> Catalog {
    Catalog {
        monos,
        repos: vec![(RepoId::new(), "acme".into())],
        profiles: vec!["work".into()],
        working: Vec::new(),
    }
}

fn loaded(monos: Vec<Mono>) -> Editor {
    let mut e = Editor::default();
    assert_eq!(e.update(Msg::Opened), vec![Effect::Load(1)]);
    let _ = e.update(Msg::Loaded(1, Ok(catalog(monos))));
    e
}

fn sees(e: &Editor, texts: &[&str]) {
    let mut ui = simulator(e.view(Look::DEFAULT));
    for t in texts {
        assert!(ui.find(*t).is_ok(), "{t}");
    }
}

#[test]
fn a_load_selects_the_first_active_mono_and_an_old_answer_is_dropped() {
    let mut old = mono("Ancient");
    old.archived = true;
    let (laya, ops) = (mono("Laya"), mono("Ops"));
    let mut e = Editor::default();
    let _ = e.update(Msg::Opened);
    let _ = e.update(Msg::Opened);
    let _ = e.update(Msg::Loaded(1, Ok(catalog(vec![laya.clone()]))));
    assert_eq!(e.selected(), None, "an older read");
    let all = vec![old, laya.clone(), ops.clone()];
    let _ = e.update(Msg::Loaded(2, Ok(catalog(all.clone()))));
    assert_eq!(e.selected(), Some(laya.id));
    let _ = e.update(Msg::Select(ops.id));
    let _ = e.update(Msg::Opened);
    let _ = e.update(Msg::Loaded(3, Ok(catalog(all))));
    assert_eq!(e.selected(), Some(ops.id), "kept across a read");
    let _ = e.update(Msg::Opened);
    let _ = e.update(Msg::Loaded(4, Err("disk".into())));
    assert_eq!(e.notice(), Some("disk"));
}

#[test]
fn create_checks_the_name_and_a_created_mono_is_selected_and_read() {
    let mut e = loaded(vec![]);
    assert!(e.update(Msg::Create).is_empty());
    assert_eq!(e.notice(), Some("a mono needs a name"));
    let _ = e.update(Msg::NewName(" Laya ".into()));
    assert_eq!(e.update(Msg::Create), vec![Effect::Create("Laya".into())]);
    let m = mono("Laya");
    let fx = e.update(Msg::Created(Ok(m.id)));
    assert_eq!(fx, vec![Effect::Load(2), Effect::Changed]);
    assert_eq!((e.selected(), e.notice()), (Some(m.id), None));
    let _ = e.update(Msg::Loaded(2, Ok(catalog(vec![m.clone()]))));
    assert_eq!(e.selected(), Some(m.id));
    let _ = e.update(Msg::Created(Err("a mono named Laya exists".into())));
    assert_eq!(e.notice(), Some("a mono named Laya exists"));
}

#[test]
fn edits_make_a_draft_that_saves_as_one_mono() {
    let m = mono("Laya");
    let repo = catalog(vec![]).repos[0].0;
    let mut e = loaded(vec![m.clone()]);
    assert!(
        e.update(Msg::Save)
            .iter()
            .all(|f| matches!(f, Effect::Save(x) if *x == m))
    );
    for msg in [
        Msg::Name("Laya II".into()),
        Msg::Model("  ".into()),
        Msg::Effort("high".into()),
        Msg::Profile(Some("work".into())),
        Msg::Project(repo, true),
        Msg::MemoryDir("/home/acme/laya".into()),
        Msg::Soul(text_editor::Action::Edit(text_editor::Edit::Insert('!'))),
    ] {
        assert!(e.update(msg).is_empty());
    }
    let want = Mono {
        name: "Laya II".into(),
        model: None,
        effort: Some("high".into()),
        profile: Some("work".into()),
        projects: vec![repo],
        memory_dir: Some("/home/acme/laya".into()),
        soul: "!Checks twice.".into(),
        ..m
    };
    assert_eq!(e.update(Msg::Save), vec![Effect::Save(want)]);
    let _ = e.update(Msg::Project(repo, false));
    let _ = e.update(Msg::MemoryDir("relative".into()));
    assert!(e.update(Msg::Save).is_empty());
    assert!(e.notice().unwrap().contains("absolute"));
    assert_eq!(
        e.update(Msg::Saved(Ok(()))),
        vec![Effect::Load(2), Effect::Changed]
    );
}

#[test]
fn archive_writes_the_saved_mono_and_a_failure_is_shown() {
    let m = mono("Laya");
    let mut e = loaded(vec![m.clone()]);
    let _ = e.update(Msg::Name("dropped".into()));
    let fx = e.update(Msg::Archive(true));
    let want = Mono {
        archived: true,
        ..m
    };
    assert_eq!(fx, vec![Effect::Save(want)], "edits are not archived");
    let _ = e.update(Msg::Saved(Err("disk full".into())));
    assert_eq!(e.notice(), Some("disk full"));
}

#[test]
fn a_dirty_draft_survives_a_read_and_files_of_the_saved_dir_are_kept() {
    let mut m = mono("Laya");
    m.memory_dir = Some("/home/acme/laya".into());
    let mut e = Editor::default();
    let _ = e.update(Msg::Opened);
    let fx = e.update(Msg::Loaded(1, Ok(catalog(vec![m.clone()]))));
    assert_eq!(fx, vec![Effect::Files("/home/acme/laya".into())]);
    let _ = e.update(Msg::Name("Edited".into()));
    let _ = e.update(Msg::Opened);
    assert!(e.update(Msg::Loaded(2, Ok(catalog(vec![m])))).is_empty());
    assert!(e.draft.as_ref().unwrap().dirty(), "the edit is kept");
    let _ = e.update(Msg::Files("/elsewhere".into(), Ok(vec!["x.md".into()])));
    assert!(e.files.is_none(), "not this mono's directory");
    let got = Ok(vec!["notes.md".into()]);
    let _ = e.update(Msg::Files("/home/acme/laya".into(), got));
    let _ = e.update(Msg::Show(Page::Memory));
    sees(&e, &["Directory", "notes.md"]);
    let err = Err("/home/acme/laya: gone".into());
    let _ = e.update(Msg::Files("/home/acme/laya".into(), err));
    sees(&e, &["/home/acme/laya: gone"]);
}

#[test]
fn the_block_lists_monos_and_shows_the_three_pages() {
    let mut old = mono("Ancient");
    old.archived = true;
    let e = Editor::default();
    sees(&e, &["Reading monos…"]);
    let e = loaded(vec![]);
    sees(&e, &["No monos yet."]);
    let mut e = loaded(vec![mono("Laya"), old]);
    sees(
        &e,
        &["Laya", "Ancient", "archived", "General", "Soul", "Memory"],
    );
    sees(&e, &["Name", "Profile", "work", "Model", "not set", "acme"]);
    let _ = e.update(Msg::Profile(Some("gone".into())));
    sees(&e, &["gone (removed)"]);
    let _ = e.update(Msg::Show(Page::Soul));
    sees(&e, &["Opens every session this mono starts."]);
    let _ = e.update(Msg::Show(Page::Memory));
    sees(&e, &["No memory directory chosen."]);
}

#[test]
fn presses_send_create_select_pages_projects_and_archive() {
    let (laya, ops) = (mono("Laya"), mono("Ops"));
    let e = loaded(vec![laya, ops.clone()]);
    let mut ui = simulator(e.view(Look::DEFAULT));
    for label in ["Create", "Ops", "Soul", "acme", "Archive"] {
        ui.click(label).unwrap();
    }
    let msgs: Vec<_> = ui.into_messages().collect();
    assert!(matches!(msgs[0], Msg::Create), "{msgs:?}");
    assert!(matches!(msgs[1], Msg::Select(id) if id == ops.id));
    assert!(matches!(msgs[2], Msg::Show(Page::Soul)));
    assert!(matches!(msgs[3], Msg::Project(_, true)));
    assert!(matches!(msgs[4], Msg::Archive(true)));
    let mut gone = mono("Gone");
    gone.archived = true;
    let e = loaded(vec![gone]);
    let mut ui = simulator(e.view(Look::DEFAULT));
    assert!(ui.find("Restore").is_ok(), "an archived one is restored");
}

#[test]
fn effects_run_over_the_store_and_say_when_it_is_shut() {
    let (pool, _rt) = pool();
    let open = Arc::new(Settings::new(Store::open_in_memory().unwrap()));
    let run = |e| drain(super::run(&pool, Some(open.clone()), e, Some, None));
    let made = run(Effect::Create("Laya".into()));
    let Some(Some(Msg::Created(Ok(id)))) = made.first() else {
        panic!("{made:?}");
    };
    let read = run(Effect::Load(7));
    let Some(Some(Msg::Loaded(7, Ok(c)))) = read.first() else {
        panic!("{read:?}");
    };
    assert_eq!(c.monos[0].id, *id);
    let saved = run(Effect::Save(c.monos[0].clone()));
    assert!(matches!(saved[..], [Some(Msg::Saved(Ok(())))]), "{saved:?}");
    assert!(matches!(run(Effect::Changed)[..], [None]));
    let dir = tempfile::tempdir().unwrap();
    let files = run(Effect::Files(dir.path().into()));
    assert!(matches!(&files[..], [Some(Msg::Files(_, Ok(v)))] if v.is_empty()));
    let shut = |e| drain(super::run(&pool, None, e, Some, None));
    assert!(matches!(
        shut(Effect::Load(1))[..],
        [Some(Msg::Loaded(1, Err(_)))]
    ));
    assert!(matches!(
        shut(Effect::Create("x".into()))[..],
        [Some(Msg::Created(Err(_)))]
    ));
    assert!(matches!(
        shut(Effect::Save(mono("x")))[..],
        [Some(Msg::Saved(Err(_)))]
    ));
}
