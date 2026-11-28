use super::*;
use crate::views::monos::jobs::Catalog;
use crate::views::monos::page::{Handoff, Msg as PageMsg};
use mono_core::domain::{Mono, MonoId};

fn mono(name: &str) -> Mono {
    Mono {
        id: MonoId::new(),
        name: name.into(),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: time::macros::datetime!(2026-11-01 09:00:00 UTC),
        archived: false,
    }
}

fn read(app: &mut App, seq: u64, monos: Vec<Mono>) {
    let c = Catalog {
        monos,
        ..Catalog::default()
    };
    let _ = app.update(Message::Page(pages::Msg::Monos(PageMsg::Loaded(
        seq,
        Ok(c),
    ))));
}

#[test]
fn the_rail_lists_the_monos_and_a_row_opens_the_page_on_it() {
    let (mut app, _rt, _) = with_projects(&["a"]);
    let (laya, ops) = (mono("Laya"), mono("Ops"));
    read(&mut app, 1, vec![laya, ops.clone()]);
    assert_eq!(app.rail.model.monos.len(), 2);
    let msgs = clicked(&app, "Ops");
    assert!(
        matches!(msgs.as_slice(), [Message::Rail(projects::Msg::OpenMono(id))] if *id == ops.id),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert_eq!(app.active_tab(), Some(&Tab::Page(Page::Monos)));
    assert_eq!(app.pages.monos.model.mono().map(|m| m.id), Some(ops.id));
    assert!(found(&app, "New session"));
}

#[test]
fn a_written_mono_reads_the_page_again_and_settings_opens_at_monos() {
    let (mut app, _rt, _) = with_projects(&["a"]);
    read(&mut app, 1, vec![]);
    assert!(app.rail.model.monos.is_empty());
    let _ = app.update(Message::Settings(views::settings::Msg::MonosChanged));
    read(&mut app, 2, vec![mono("Laya")]);
    assert_eq!(app.rail.model.monos.len(), 1, "the second read landed");
    let _ = app.update(Message::Page(pages::Msg::Monos(PageMsg::OpenSettings)));
    assert!(matches!(app.overlay, Some(Overlay::Settings)));
    assert_eq!(app.settings.model.query(), "Monos");
}

#[test]
fn a_start_selects_its_project_or_says_why_it_cannot() {
    let (mut app, _rt, ids) = with_projects(&["a", "b"]);
    let laya = mono("Laya");
    read(&mut app, 1, vec![laya.clone()]);
    let _ = app.update(Message::Page(pages::Msg::Monos(PageMsg::NewSession)));
    let gone = Handoff {
        repo: mono_core::domain::RepoId::new(),
        project: "gone".into(),
        title: "Laya · gone".into(),
        start: Box::new(crate::views::monos::start::MonoStart {
            mono: laya.clone(),
            repo: mono_core::domain::RepoId::new(),
            profile: None,
            files: Vec::new(),
            parent: None,
            run: None,
        }),
    };
    let _ = app.update(Message::Page(pages::Msg::Monos(PageMsg::Start(gone))));
    {
        let mut page = crate::testing::simulator(app.pages.monos.view(app.look));
        assert!(page.find("gone is not a registered project").is_ok());
    }
    let h = Handoff {
        repo: ids[1],
        project: "b".into(),
        title: "Laya · b".into(),
        start: Box::new(crate::views::monos::start::MonoStart {
            mono: laya,
            repo: ids[1],
            profile: None,
            files: Vec::new(),
            parent: None,
            run: None,
        }),
    };
    let _ = app.update(Message::Page(pages::Msg::Monos(PageMsg::Start(h))));
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    let waiting = app
        .mono_handoff
        .as_ref()
        .map(|h| (h.repo, h.title.as_str()));
    let opened = app.projects.contains_key(&ids[1]);
    assert!(
        opened || waiting == Some((ids[1], "Laya · b")),
        "{waiting:?}"
    );
}

#[test]
fn a_parked_mono_start_is_dropped_when_another_project_is_shown() {
    let (mut app, _rt, ids) = with_projects(&["a", "b"]);
    let laya = mono("Laya");
    let parked = |repo| Handoff {
        repo,
        project: "x".into(),
        title: "Laya · x".into(),
        start: Box::new(crate::views::monos::start::MonoStart {
            mono: laya.clone(),
            repo,
            profile: None,
            files: Vec::new(),
            parent: None,
            run: None,
        }),
    };
    app.mono_handoff = Some(parked(ids[1]));
    let _ = app.open_project(ids[0]);
    assert!(app.mono_handoff.is_none(), "another project shown");
    let missing = mono_core::domain::RepoId::new();
    app.mono_handoff = Some(parked(missing));
    let _ = app.open_project(missing);
    assert!(app.mono_handoff.is_none(), "the project is gone");
}
