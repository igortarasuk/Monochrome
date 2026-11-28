use mono_core::settings::Settings;
use mono_core::store::Store;

use super::*;
use crate::views::settings::jobs;

fn row(name: &str, vault: Option<&str>, masked: bool, default_only: bool) -> EnvRow {
    EnvRow {
        name: name.into(),
        vault: vault.map(str::to_owned),
        value: vault.is_none().then(|| "1".to_owned()),
        kind: if masked {
            EnvKind::Masked
        } else {
            EnvKind::Public
        },
        branches: if default_only {
            Branches::default_only()
        } else {
            Branches::Any
        },
        short: vault.is_none(),
        invalid: None,
    }
}

fn rid() -> RepoId {
    RepoId::new()
}

fn loaded(global: Vec<EnvRow>) -> EnvModel {
    let mut m = EnvModel::default();
    let reads = m.read(None);
    assert_eq!(reads.len(), 1);
    m.update(Msg::Read {
        seq: 1,
        ended: 0,
        scope: Scope::Global,
        result: Ok(global),
    });
    m
}

fn fill(m: &mut EnvModel, name: &str, vault: bool, value: &str) {
    m.update(Msg::Name(name.into()));
    m.update(Msg::Source(vault));
    m.update(Msg::Value(Masked::new(value)));
    m.update(Msg::Where(Where::Any));
}

#[test]
fn a_read_asks_for_every_project_and_the_selected_one() {
    let mut m = EnvModel::default();
    let id = rid();
    let reads = m.read(Some(id));
    assert_eq!(
        reads,
        [
            Effect::Read {
                seq: 1,
                ended: 0,
                scope: Scope::Global
            },
            Effect::Read {
                seq: 1,
                ended: 0,
                scope: Scope::Repo(id)
            },
        ]
    );
    assert_eq!(m.repo(), Some(id));
    m.update(Msg::Read {
        seq: 1,
        ended: 0,
        scope: Scope::Repo(id),
        result: Ok(vec![row("B", None, false, false)]),
    });
    m.update(Msg::Read {
        seq: 1,
        ended: 0,
        scope: Scope::Global,
        result: Ok(vec![row("A", None, false, false)]),
    });
    let names: Vec<(Scope, String)> = m
        .rows()
        .into_iter()
        .map(|(s, r)| (s, r.name.clone()))
        .collect();
    assert_eq!(
        names,
        [(Scope::Global, "A".into()), (Scope::Repo(id), "B".into())]
    );
}

#[test]
fn an_older_read_or_one_for_another_project_is_dropped() {
    let mut m = EnvModel::default();
    let (a, b) = (rid(), rid());
    m.read(Some(a));
    m.read(Some(b));
    m.update(Msg::Read {
        seq: 1,
        ended: 0,
        scope: Scope::Global,
        result: Ok(vec![row("OLD", None, false, false)]),
    });
    m.update(Msg::Read {
        seq: 2,
        ended: 0,
        scope: Scope::Repo(a),
        result: Ok(vec![row("A", None, false, false)]),
    });
    assert!(m.rows().is_empty(), "{:?}", m.rows());
    m.update(Msg::Read {
        seq: 2,
        ended: 0,
        scope: Scope::Global,
        result: Err("store gone".into()),
    });
    assert_eq!(m.error(), Some("store gone"));
}

#[test]
fn adding_sends_one_edit_and_clears_the_value_from_the_form() {
    let mut m = loaded(Vec::new());
    fill(&mut m, "RUST_LOG", false, "debug");
    let fx = m.update(Msg::Add);
    let [Effect::Edit { job: 1, scope, op }] = fx.as_slice() else {
        panic!("{fx:?}");
    };
    assert_eq!(*scope, Scope::Global);
    assert!(matches!(op, EnvOp::Put(v) if v.name == "RUST_LOG"));
    assert!(m.form.value.is_empty() && m.form.name.is_empty());
    assert!(m.busy());
}

#[test]
fn a_bad_draft_is_refused_with_its_reason_and_sends_nothing() {
    let mut m = loaded(Vec::new());
    fill(&mut m, "PATH", false, "x");
    assert!(m.update(Msg::Add).is_empty());
    assert!(m.error().unwrap().contains("PATH"));
    assert_eq!(m.form.name, "PATH", "the form is kept to fix");
}

#[test]
fn masked_needs_a_vault_source() {
    let mut m = loaded(Vec::new());
    m.update(Msg::Source(false));
    m.update(Msg::Masked(true));
    assert!(!m.form.masked, "a plain value cannot be masked");
    m.update(Msg::Source(true));
    m.update(Msg::Masked(true));
    assert!(m.form.masked);
    m.update(Msg::Source(false));
    assert!(!m.form.masked, "switching to plain drops it");
}

#[test]
fn a_draft_needs_an_explicit_branch_choice_and_globs_are_split_on_spaces() {
    let mut m = loaded(Vec::new());
    m.update(Msg::Name("DEPLOY".into()));
    m.update(Msg::Source(true));
    m.update(Msg::Value(Masked::new("acme-deploy")));
    assert!(m.update(Msg::Add).is_empty());
    assert_eq!(m.error(), Some(CHOOSE), "no default choice");
    m.update(Msg::Where(Where::Globs));
    m.update(Msg::Globs(" release/*  ENG-* ".into()));
    let fx = m.update(Msg::Add);
    let [
        Effect::Edit {
            op: EnvOp::Put(v), ..
        },
    ] = fx.as_slice()
    else {
        panic!("{fx:?}");
    };
    assert_eq!(
        v.branches,
        Branches::Only {
            default: false,
            globs: vec!["release/*".into(), "ENG-*".into()]
        }
    );
    m.update(Msg::Name("OTHER".into()));
    m.update(Msg::Value(Masked::new("acme-other")));
    m.update(Msg::Where(Where::Default));
    let fx = m.update(Msg::Add);
    assert!(
        matches!(&fx[..], [] | [Effect::Edit { .. }]),
        "queued behind the first: {fx:?}"
    );
    let queued: Vec<&EnvOp> = m.queue.iter().map(|(_, op)| op).collect();
    assert!(
        matches!(queued[..], [EnvOp::Put(v)] if v.branches == Branches::default_only()),
        "{queued:?}"
    );
}

#[test]
fn the_form_draws_the_three_choices_and_the_globs_field_only_for_branches() {
    let mut m = loaded(Vec::new());
    let list = VirtualList::rows("settings-env-test");
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, None));
    for t in ["any branch", "default branch only", "branches"] {
        assert!(ui.find(t).is_ok(), "{t}");
    }
    assert!(ui.find("release/* ENG-*").is_err());
    ui.click("default branch only").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert_eq!(sent, [Msg::Where(Where::Default)]);
    m.update(Msg::Where(Where::Globs));
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, None));
    assert!(ui.find("release/* ENG-*").is_ok(), "the globs field");
}

#[test]
fn the_project_scope_needs_a_selected_project() {
    let mut m = loaded(Vec::new());
    m.update(Msg::ForProject(true));
    assert!(!m.form.for_project);
    let id = rid();
    m.read(Some(id));
    m.update(Msg::ForProject(true));
    fill(&mut m, "A", true, "acme-token");
    let fx = m.update(Msg::Add);
    assert!(matches!(&fx[..], [Effect::Edit { scope: Scope::Repo(r), .. }] if *r == id));
    m.read(None);
    assert!(!m.form.for_project, "no project, no project scope");
}

#[test]
fn edits_run_one_at_a_time_in_order_and_rows_land_after_the_last() {
    let mut m = loaded(vec![row("A", None, false, false)]);
    let first = m.update(Msg::Remove(Scope::Global, "A".into()));
    assert_eq!(first.len(), 1);
    let queued = m.update(Msg::SetKind {
        scope: Scope::Global,
        name: "B".into(),
        kind: EnvKind::Masked,
    });
    assert!(queued.is_empty(), "waits for the first");
    assert!(
        m.update(Msg::Done {
            job: 9,
            scope: Scope::Global,
            result: Ok(Vec::new())
        })
        .is_empty()
    );
    let next = m.update(Msg::Done {
        job: 1,
        scope: Scope::Global,
        result: Ok(Vec::new()),
    });
    assert!(matches!(
        &next[..],
        [Effect::Edit {
            job: 2,
            op: EnvOp::SetKind { .. },
            ..
        }]
    ));
    assert_eq!(m.rows().len(), 1, "an edit of the scope still waits");
    m.update(Msg::Done {
        job: 2,
        scope: Scope::Global,
        result: Ok(vec![row("B", None, false, true)]),
    });
    assert_eq!(m.rows()[0].1.name, "B");
    assert!(!m.busy());
}

#[test]
fn a_read_started_before_an_edit_ended_is_dropped() {
    let mut m = loaded(Vec::new());
    m.read(None);
    m.update(Msg::Remove(Scope::Global, "A".into()));
    m.update(Msg::Done {
        job: 1,
        scope: Scope::Global,
        result: Ok(vec![row("NEW", None, false, false)]),
    });
    m.update(Msg::Read {
        seq: 2,
        ended: 0,
        scope: Scope::Global,
        result: Ok(Vec::new()),
    });
    assert_eq!(m.rows()[0].1.name, "NEW");
}

#[test]
fn a_refused_edit_shows_its_reason_and_reads_the_rows_back() {
    let stored = row("A", Some("acme"), false, false);
    let mut m = loaded(vec![stored.clone()]);
    m.update(Msg::SetKind {
        scope: Scope::Global,
        name: "A".into(),
        kind: EnvKind::Masked,
    });
    assert_eq!(m.rows()[0].1.kind, EnvKind::Masked, "shown at once");
    let back = m.update(Msg::Done {
        job: 1,
        scope: Scope::Global,
        result: Err("variable A: a masked value needs at least 8 characters".into()),
    });
    assert!(m.error().unwrap().contains("at least 8"));
    assert_eq!(
        back,
        [Effect::Read {
            seq: 2,
            ended: 1,
            scope: Scope::Global
        }]
    );
    m.update(Msg::Read {
        seq: 2,
        ended: 1,
        scope: Scope::Global,
        result: Ok(vec![stored]),
    });
    assert_eq!(m.rows()[0].1.kind, EnvKind::Public, "the stored kind again");
    assert!(
        m.update(Msg::Scrolled(Port {
            offset: 0.0,
            height: 10.0,
            width: 10.0,
            content: 10.0
        }))
        .is_empty()
    );
}

#[test]
fn the_pool_jobs_edit_and_read_the_rows() {
    let s = Settings::new(Store::open_in_memory().unwrap());
    let v = EnvVar {
        name: "RUST_LOG".into(),
        value: EnvValue::Plain("1".into()),
        kind: EnvKind::Public,
        branches: Branches::Any,
    };
    let rows = jobs::env_edit(&s, &Scope::Global, EnvOp::Put(v), None).unwrap();
    assert_eq!(rows, [row("RUST_LOG", None, false, false)]);
    assert_eq!(jobs::env_rows(&s, &Scope::Global).unwrap(), rows);
    let masked = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: EnvKind::Masked,
        branches: Branches::Any,
    };
    let why = jobs::env_edit(&s, &Scope::Global, EnvOp::Put(masked), None).unwrap_err();
    assert!(why.contains("the vault is not open"), "{why}");
}

#[test]
fn the_block_lists_public_values_vault_names_and_branches() {
    let mut m = loaded(vec![
        row("RUST_LOG", None, false, false),
        row("TOKEN", Some("acme-token"), true, true),
    ]);
    m.update(Msg::Name("NEW".into()));
    m.update(Msg::Where(Where::Any));
    let list = VirtualList::rows("settings-env-test");
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, None));
    for t in [
        "Environment",
        "RUST_LOG",
        "1 (not masked: too short)",
        "TOKEN",
        "vault: acme-token",
        "default branch",
        "every project",
    ] {
        assert!(ui.find(t).is_ok(), "{t}");
    }
    ui.click("Add").unwrap();
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert_eq!(sent, ["Add"]);
}

#[test]
fn a_row_removes_and_toggles_through_its_own_controls() {
    let m = loaded(vec![row("TOKEN", Some("acme-token"), true, false)]);
    let list = VirtualList::rows("settings-env-test");
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, Some("acme")));
    ui.click(crate::testing::ph(Ui::Trash).as_str()).unwrap();
    ui.click("masked").unwrap();
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(sent[0].starts_with("Remove(Global, \"TOKEN\")"), "{sent:?}");
    assert!(
        sent.iter()
            .any(|s| s.starts_with("SetKind") && s.contains("kind: Public")),
        "{sent:?}"
    );
}

#[test]
fn an_empty_block_says_so_and_a_refusal_replaces_the_note() {
    let mut m = loaded(Vec::new());
    fill(&mut m, "PATH", false, "x");
    m.update(Msg::Add);
    let list = VirtualList::rows("settings-env-test");
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, Some("acme")));
    assert!(ui.find("No session variables.").is_ok());
    assert!(ui.find("acme").is_ok(), "the project scope pill");
    assert!(ui.find("PATH is set by the session itself").is_ok());
}

fn run_edits(m: &mut EnvModel, s: &Settings, mut fx: Vec<Effect>) {
    while let Some(e) = fx.pop() {
        let Effect::Edit { job, scope, op } = e else {
            continue;
        };
        let result = jobs::env_edit(s, &scope, op, None);
        fx.extend(m.update(Msg::Done { job, scope, result }));
    }
}

#[test]
fn an_unmask_and_an_always_on_a_branch_from_a_start_each_change_their_own_field() {
    let s = Settings::new(Store::open_in_memory().unwrap());
    let token = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: EnvKind::Masked,
        branches: Branches::default_only(),
    };
    mono_core::settings::EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(token), &|_| Ok(()))
        .unwrap();
    let mut m = loaded(jobs::env_rows(&s, &Scope::Global).unwrap());
    let list = VirtualList::rows("settings-env-test");
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, None));
    ui.click("masked").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    let mut fx = Vec::new();
    for msg in sent {
        fx.extend(m.update(msg));
    }
    let always = EnvOp::AllowBranch {
        name: "TOKEN".into(),
        branch: "feat".into(),
    };
    jobs::env_edit(&s, &Scope::Global, always, None).unwrap();
    run_edits(&mut m, &s, fx);
    assert_eq!(m.error(), None);
    let rows = jobs::env_rows(&s, &Scope::Global).unwrap();
    assert_eq!(rows[0].kind, EnvKind::Public, "unmasked by the click");
    assert!(
        rows[0].branches.allows(Some("feat"), Some("main")),
        "the start's branch kept: {:?}",
        rows[0].branches
    );
}

#[test]
fn an_invalid_row_shows_why_offers_only_remove_and_a_list_that_does_not_read_offers_clear() {
    let mut bad = row("PATH", None, false, false);
    bad.invalid = Some("PATH is set by the session itself".into());
    let mut m = loaded(vec![bad]);
    let list = VirtualList::rows("settings-env-test");
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, None));
    assert!(
        ui.find("invalid: PATH is set by the session itself")
            .is_ok()
    );
    ui.click("masked").unwrap();
    ui.click(crate::testing::ph(Ui::Trash).as_str()).unwrap();
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert_eq!(sent, ["Remove(Global, \"PATH\")"], "the toggle is off");
    let id = rid();
    m.read(Some(id));
    m.update(Msg::Read {
        seq: 2,
        ended: 0,
        scope: Scope::Repo(id),
        result: Err("agents.env does not read: clear the list to start again".into()),
    });
    assert_eq!(m.broken(), [Scope::Repo(id)]);
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, Some("acme")));
    ui.click("Clear acme's list").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert_eq!(sent, [Msg::Clear(Scope::Repo(id))]);
    let fx = m.update(Msg::Clear(Scope::Repo(id)));
    assert!(matches!(
        &fx[..],
        [Effect::Edit {
            op: EnvOp::Clear,
            ..
        }]
    ));
    m.update(Msg::Done {
        job: 1,
        scope: Scope::Repo(id),
        result: Ok(Vec::new()),
    });
    assert!(m.broken().is_empty(), "read fine again");
    m.update(Msg::Read {
        seq: 2,
        ended: 0,
        scope: Scope::Repo(id),
        result: Err("gone".into()),
    });
    m.read(None);
    assert!(
        m.broken().is_empty(),
        "another project's list is not offered"
    );
}

#[test]
fn a_project_switch_forgets_the_old_projects_broken_list_only() {
    let mut m = EnvModel::default();
    let (a, b) = (rid(), rid());
    m.read(Some(a));
    for scope in [Scope::Global, Scope::Repo(a)] {
        m.update(Msg::Read {
            seq: 1,
            ended: 0,
            scope,
            result: Err("unreadable".into()),
        });
    }
    assert_eq!(m.broken().len(), 2);
    m.read(Some(b));
    assert_eq!(m.broken(), [Scope::Global]);
}

#[test]
fn the_value_box_sends_what_is_typed_and_rows_draw_in_style() {
    let m = loaded(vec![row("TOKEN", Some("acme-token"), true, false)]);
    let list = VirtualList::rows("settings-env-test");
    let mut ui = crate::testing::simulator(view(Look::DEFAULT, &m, &list, None));
    assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
    ui.click("value").unwrap();
    ui.typewrite("v");
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(sent.iter().any(|s| s.starts_with("Value(")), "{sent:?}");
}

#[test]
fn the_forms_pills_wrap_at_a_narrow_width_and_never_squeeze() {
    use crate::testing::geometry::{first_overlap, uncut_ui};
    let l = Look::DEFAULT;
    let mut m = loaded(Vec::new());
    m.update(Msg::Where(Where::Globs));
    let list = VirtualList::rows("settings-env-test");
    let el = iced::widget::container(view(l, &m, &list, Some("a-long-project-name"))).width(260.0);
    let mut ui = crate::testing::simulator(el);
    let pills = [
        "any branch",
        "default branch only",
        "branches",
        "every project",
        "a-long-project-name",
        "masked",
        "Add",
    ];
    let mut drawn = Vec::new();
    for t in pills {
        let b = ui.find(t).unwrap_or_else(|_| panic!("{t}")).bounds();
        assert!(uncut_ui(l, t, b), "{t} squeezed: {b:?}");
        assert!(b.x + b.width <= 260.5, "{t} past the edge: {b:?}");
        drawn.push(b);
    }
    assert_eq!(first_overlap(&drawn), None, "{drawn:?}");
}
