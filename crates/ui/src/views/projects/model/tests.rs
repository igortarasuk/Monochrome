use super::*;

pub(crate) fn project(name: &str) -> Project {
    Project {
        id: RepoId::new(),
        name: name.into(),
        path: PathBuf::from(format!("/src/{name}")),
        meta: RepoMeta::default(),
    }
}

pub(crate) fn registry() -> Registry {
    Registry {
        groups: vec![
            ("Gadgetry".into(), vec![project("rock")]),
            ("Wombat".into(), vec![project("proxy"), project("trowel")]),
        ],
        ungrouped: vec![project("ansible"), project("sprout")],
        ..Registry::default()
    }
}

fn loaded_with(registry: Registry, registered: Vec<RepoId>) -> (RailModel, Vec<Effect>) {
    let mut m = RailModel::default();
    let fx = m.boot(Vec::new());
    assert_eq!(
        fx,
        [Effect::Load {
            job: 1,
            register: vec![],
            shelf: None,
        }]
    );
    let fx = m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded {
            registered,
            ..Loaded::of(registry)
        }),
    });
    (m, fx)
}

fn names(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Row::Group {
                name,
                count,
                folded,
                ..
            } => {
                format!("{}{name} ({count})", if *folded { "▸" } else { "▾" })
            }
            Row::Heading => "Projects".into(),
            Row::Project(p) => {
                format!("{}{}", if p.indent { "  " } else { "" }, p.name)
            }
            Row::Archived { count, open } => {
                format!("{}Archived ({count})", if *open { "▾" } else { "▸" })
            }
        })
        .collect()
}

#[test]
fn rows_are_groups_then_the_ungrouped() {
    let (m, _) = loaded_with(registry(), vec![]);
    assert_eq!(
        names(&m.rows()),
        [
            "▾Gadgetry (1)",
            "  rock",
            "▾Wombat (2)",
            "  proxy",
            "  trowel",
            "Projects",
            "ansible",
            "sprout"
        ]
    );
    let only_loose = Registry {
        groups: vec![],
        ungrouped: vec![project("a")],
        ..Registry::default()
    };
    let (m, _) = loaded_with(only_loose, vec![]);
    assert_eq!(names(&m.rows()), ["a"], "no heading without groups");
    assert!(RailModel::default().rows().is_empty());
}

#[test]
fn searchable_lists_unarchived_projects_with_their_groups() {
    let reg = with_meta(|n, m| m.archived = n == "proxy");
    let (m, _) = loaded_with(reg, vec![]);
    let found: Vec<(String, Option<String>)> = m
        .searchable()
        .into_iter()
        .map(|(p, g)| (p.name.clone(), g.map(str::to_owned)))
        .collect();
    let g = |n: &str, g: Option<&str>| (n.to_owned(), g.map(str::to_owned));
    assert_eq!(
        found,
        [
            g("rock", Some("Gadgetry")),
            g("trowel", Some("Wombat")),
            g("ansible", None),
            g("sprout", None),
        ]
    );
    assert!(RailModel::default().searchable().is_empty());
}

#[test]
fn msg_toggle_group_folds_and_unfolds() {
    let (mut m, _) = loaded_with(registry(), vec![]);
    m.update(Msg::ToggleGroup("Gadgetry".into()));
    assert_eq!(names(&m.rows())[..2], ["▸Gadgetry (1)", "▾Wombat (2)"]);
    m.update(Msg::ToggleGroup("Gadgetry".into()));
    assert_eq!(names(&m.rows())[1], "  rock");
}

#[test]
fn msg_loaded_selects_the_first_project_or_the_registered_path() {
    let reg = registry();
    let first = reg.groups[0].1[0].id;
    let (m, fx) = loaded_with(reg.clone(), vec![]);
    assert_eq!(fx, [Effect::Open(first)]);
    assert_eq!(m.selected(), Some(first));
    assert!(m.is_loaded());
    let sprout = reg.ungrouped[1].id;
    let (m, fx) = loaded_with(reg, vec![sprout]);
    assert_eq!(
        (fx, m.selected()),
        (vec![Effect::Open(sprout)], Some(sprout))
    );
    let (m, fx) = loaded_with(Registry::default(), vec![]);
    assert!(fx.is_empty() && m.selected().is_none() && m.projects().is_empty());
}

#[test]
fn msg_loaded_drops_a_stale_load_and_shows_errors() {
    let mut m = RailModel::default();
    m.boot(vec![PathBuf::from("/nope")]);
    m.update(Msg::Reload);
    let stale = m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded {
            ..Loaded::of(registry())
        }),
    });
    assert!(stale.is_empty() && !m.is_loaded());
    m.update(Msg::Loaded {
        job: 2,
        result: Ok(Loaded {
            registered: vec![],
            errors: vec!["/nope: not a git working tree".into()],
            ..Loaded::of(registry())
        }),
    });
    assert_eq!(m.notice(), Some("/nope: not a git working tree"));
    m.update(Msg::Reload);
    m.update(Msg::Loaded {
        job: 3,
        result: Err("database is locked".into()),
    });
    assert_eq!(m.notice(), Some("database is locked"));
    assert!(m.is_loaded(), "the last registry stays");
}

#[test]
fn msg_select_switches_only_to_a_known_other_project() {
    let reg = registry();
    let (mut m, _) = loaded_with(reg.clone(), vec![]);
    let ansible = reg.ungrouped[0].id;
    assert_eq!(m.update(Msg::Select(ansible)), [Effect::Open(ansible)]);
    assert!(m.update(Msg::Select(ansible)).is_empty(), "already shown");
    assert!(m.update(Msg::Select(RepoId::new())).is_empty(), "unknown");
    assert_eq!(m.selected(), Some(ansible));
    assert_eq!(m.project(ansible).map(|p| p.name.as_str()), Some("ansible"));
    assert_eq!(m.projects().len(), 5);
}

#[test]
fn msg_add_picks_registers_and_selects_the_new_project() {
    let (mut m, _) = loaded_with(registry(), vec![]);
    assert_eq!(m.update(Msg::Add), [Effect::PickFolder]);
    assert!(m.is_busy());
    assert!(m.update(Msg::Add).is_empty(), "one picker at a time");
    assert!(m.update(Msg::Picked(None)).is_empty());
    assert!(!m.is_busy());
    m.update(Msg::Add);
    let dir = PathBuf::from("/src/new");
    assert_eq!(
        m.update(Msg::Picked(Some(dir.clone()))),
        [Effect::Register(dir, Some(String::new()))]
    );
    let new = project("new");
    let fx = m.update(Msg::Added(Ok(new.id)));
    assert!(!m.is_busy());
    let Some(Effect::Load { job, register, .. }) = fx.first().cloned() else {
        panic!("{fx:?}");
    };
    assert!(register.is_empty());
    let mut reg = registry();
    reg.ungrouped.push(new.clone());
    let fx = m.update(Msg::Loaded {
        job,
        result: Ok(Loaded { ..Loaded::of(reg) }),
    });
    assert_eq!(fx, [Effect::Open(new.id)]);
    m.update(Msg::Add);
    m.update(Msg::Picked(Some("/tmp".into())));
    assert!(
        m.update(Msg::Added(Err("/tmp: not a git working tree".into())))
            .is_empty()
    );
    assert_eq!(m.notice(), Some("/tmp: not a git working tree"));
    assert_eq!(m.selected(), Some(new.id));
}

#[test]
fn a_reload_keeps_the_selection_while_it_is_registered() {
    let reg = registry();
    let (mut m, _) = loaded_with(reg.clone(), vec![]);
    let sprout = reg.ungrouped[1].id;
    m.update(Msg::Select(sprout));
    let fx = m.update(Msg::Reload);
    let job = match fx.as_slice() {
        [Effect::Load { job, .. }] => *job,
        other => panic!("{other:?}"),
    };
    let fx = m.update(Msg::Loaded {
        job,
        result: Ok(Loaded { ..Loaded::of(reg) }),
    });
    assert!(fx.is_empty());
    assert_eq!(m.selected(), Some(sprout));
}

use crate::views::projects::menu::{Act, Field, MuteFor, Target};
use crate::widgets::menu::{Item, Key as MenuKey, Msg as RowMsg};

const NOW: i64 = 1_792_184_400;

fn with_meta(edit: impl Fn(&str, &mut RepoMeta)) -> Registry {
    let mut reg = registry();
    for p in reg
        .groups
        .iter_mut()
        .flat_map(|(_, ps)| ps.iter_mut())
        .chain(reg.ungrouped.iter_mut())
    {
        edit(&p.name.clone(), &mut p.meta);
    }
    reg
}

fn id_of(reg: &Registry, name: &str) -> RepoId {
    reg.all().find(|p| p.name == name).unwrap().id
}

fn read(reg: Registry, editors: &[&str]) -> RailModel {
    let mut m = RailModel::default();
    m.boot(Vec::new());
    m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded {
            editors: editors.iter().map(|e| (*e).to_owned()).collect(),
            now: NOW,
            ..Loaded::of(reg)
        }),
    });
    m
}

fn reread(m: &mut RailModel, reg: Registry) -> Vec<Effect> {
    let job = match m.update(Msg::Reload).as_slice() {
        [Effect::Load { job, .. }] => *job,
        other => panic!("{other:?}"),
    };
    m.update(Msg::Loaded {
        job,
        result: Ok(Loaded {
            now: NOW,
            ..Loaded::of(reg)
        }),
    })
}

fn open(m: &mut RailModel, target: Target) {
    m.update(Msg::OpenMenu {
        target,
        at: (30.0, 40.0),
    });
    assert!(m.menu().is_some());
}

#[test]
fn a_project_menu_reads_the_editors_again_and_only_the_latest_read_counts() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &["code"]);
    let open_it = |m: &mut RailModel| {
        m.update(Msg::OpenMenu {
            target: Target::Project(rock),
            at: (0.0, 0.0),
        })
    };
    assert_eq!(open_it(&mut m), [Effect::ReadEditors { job: 1 }]);
    assert_eq!(labels_in(&m.menu_items(), "Open in editor"), ["code"]);
    assert_eq!(open_it(&mut m), [Effect::ReadEditors { job: 2 }]);
    m.update(Msg::Editors {
        job: 2,
        result: Ok(vec!["zed".into(), "kate -b".into()]),
    });
    assert_eq!(
        labels_in(&m.menu_items(), "Open in editor"),
        ["zed", "kate"]
    );
    m.update(Msg::Editors {
        job: 1,
        result: Ok(vec!["old".into()]),
    });
    assert_eq!(
        labels_in(&m.menu_items(), "Open in editor"),
        ["zed", "kate"],
        "the older read is dropped"
    );
    m.update(Msg::Editors {
        job: 1,
        result: Err("stale".into()),
    });
    assert_eq!(m.notice(), None, "and so is its error");
    m.update(Msg::Editors {
        job: 2,
        result: Err("locked".into()),
    });
    assert_eq!(m.notice(), Some("editors: locked"));
    let fx = m.update(Msg::OpenMenu {
        target: Target::Group("Wombat".into()),
        at: (0.0, 0.0),
    });
    assert!(fx.is_empty());
}

fn labels_in(items: &[Item<Act, crate::views::projects::menu::Slot>], title: &str) -> Vec<String> {
    items
        .iter()
        .find_map(|i| match i {
            Item::Sub { label, items } if label == title => Some(labels(items)),
            _ => None,
        })
        .unwrap_or_default()
}

fn press(m: &mut RailModel, label: &str) -> Vec<Effect> {
    fn dig(items: &[Item<Act, crate::views::projects::menu::Slot>], label: &str) -> Option<Act> {
        items.iter().find_map(|i| match i {
            Item::Act {
                label: l,
                act,
                enabled: true,
                ..
            } if l == label => Some(act.clone()),
            Item::Sub { items, .. } => dig(items, label),
            _ => None,
        })
    }
    let Some(act) = dig(&m.menu_items(), label) else {
        panic!("no row {label:?}");
    };
    m.update(Msg::Menu(RowMsg::Act(act)))
}

fn labels(items: &[Item<Act, crate::views::projects::menu::Slot>]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Act { label, .. } | Item::Sub { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_fixed_helpers_name_editors_and_check_names() {
    assert_eq!(editor_label("code -n"), "code");
    assert_eq!(editor_label("/opt/zed/bin/zed --wait"), "zed");
    assert_eq!(editor_label("'my ed' -w"), "my ed");
    assert_eq!(editor_label("'broken"), "'broken");
    assert_eq!(valid_name("  Acme ", 10).unwrap(), "Acme");
    for bad in ["", "   ", "a\nb", "01234567890"] {
        assert!(valid_name(bad, 10).is_err(), "{bad:?}");
    }
    assert!(Write::Meta(RepoId::new(), Meta::Pinned(true)).reloads());
    assert!(!Write::Shelf(String::new(), ShelfEdit::Collapsed(vec![], true)).reloads());
    assert!(!Write::OpenFolder("/x".into()).reloads());
}

#[test]
fn pinned_projects_lead_their_section_and_marks_are_explicit() {
    let reg = with_meta(|n, m| {
        m.pinned = n == "trowel" || n == "sprout";
        m.muted_until = (n == "sprout").then(|| "forever".to_owned());
        m.colour = (n == "rock").then(|| "tag".to_owned());
    });
    let m = read(reg, &[]);
    assert_eq!(
        names(&m.rows()),
        [
            "▾Gadgetry (1)",
            "  rock",
            "▾Wombat (2)",
            "  trowel",
            "  proxy",
            "Projects",
            "sprout",
            "ansible"
        ]
    );
    let rows = m.rows();
    let get = |n: &str| {
        rows.iter()
            .find_map(|r| match r {
                Row::Project(p) if p.name == n => Some(p.clone()),
                _ => None,
            })
            .unwrap()
    };
    assert!(get("sprout").pinned && get("sprout").muted && !get("ansible").muted);
    assert_eq!(get("rock").colour.as_deref(), Some("tag"));
}

#[test]
fn a_mute_that_ran_out_is_not_a_mark() {
    let reg = with_meta(|n, m| {
        m.muted_until = match n {
            "rock" => Some("2026-10-16T20:00:00Z".to_owned()),
            "proxy" => Some("2026-10-16T22:00:00Z".to_owned()),
            _ => None,
        };
    });
    let m = read(reg, &[]);
    let muted: Vec<String> = m
        .rows()
        .into_iter()
        .filter_map(|r| match r {
            Row::Project(p) if p.muted => Some(p.name),
            _ => None,
        })
        .collect();
    assert_eq!(muted, ["proxy"]);
}

#[test]
fn archived_projects_leave_their_section_for_a_collapsed_one_at_the_bottom() {
    let reg = with_meta(|n, m| m.archived = n == "proxy" || n == "ansible");
    let mut m = read(reg.clone(), &[]);
    assert_eq!(
        names(&m.rows()),
        [
            "▾Gadgetry (1)",
            "  rock",
            "▾Wombat (1)",
            "  trowel",
            "Projects",
            "sprout",
            "▸Archived (2)"
        ]
    );
    m.update(Msg::ToggleArchived);
    assert_eq!(
        names(&m.rows())[6..],
        ["▾Archived (2)", "proxy", "ansible"],
        "archived rows are not indented"
    );
    m.update(Msg::ToggleArchived);
    let all = with_meta(|_, m| m.archived = true);
    assert_eq!(names(&read(all, &[]).rows()), ["▸Archived (5)"]);
    let m = read(reg.clone(), &[]);
    let listed: Vec<String> = m.projects().into_iter().map(|(_, n)| n).collect();
    assert_eq!(listed, ["rock", "trowel", "sprout"]);
    let mut m = m;
    assert!(m.update(Msg::Select(id_of(&reg, "proxy"))).is_empty());
}

#[test]
fn the_first_project_shown_is_never_an_archived_one() {
    let reg = with_meta(|n, m| m.archived = n == "rock");
    let first = id_of(&reg, "proxy");
    let m = read(reg, &[]);
    assert_eq!(m.selected(), Some(first));
}

#[test]
fn group_colour_and_folded_state_come_from_the_settings_once() {
    let mut reg = registry();
    reg.group_meta.insert(
        "Wombat".into(),
        GroupMeta {
            colour: Some("lane2".into()),
            collapsed: true,
            glyph: None,
        },
    );
    let mut m = read(reg.clone(), &[]);
    let rows = m.rows();
    assert!(matches!(
        &rows[2],
        Row::Group { name, folded: true, colour: Some(c), .. } if name == "Wombat" && c == "lane2"
    ));
    let fx = m.update(Msg::ToggleGroup("Wombat".into()));
    assert_eq!(
        fx,
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Collapsed(vec!["Wombat".into()], false)
        ))]
    );
    reread(&mut m, reg);
    assert!(matches!(&m.rows()[2], Row::Group { folded: false, .. }));
    let fx = m.update(Msg::ToggleGroup("Gadgetry".into()));
    assert_eq!(
        fx,
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Collapsed(vec!["Gadgetry".into()], true)
        ))]
    );
}

#[test]
fn a_menu_opens_on_a_known_row_with_its_name_and_closes_when_the_row_goes() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg.clone(), &[]);
    m.update(Msg::OpenMenu {
        target: Target::Project(RepoId::new()),
        at: (1.0, 2.0),
    });
    m.update(Msg::OpenMenu {
        target: Target::Group("Nope".into()),
        at: (1.0, 2.0),
    });
    assert!(m.menu().is_none(), "unknown rows have no menu");
    open(&mut m, Target::Project(rock));
    let menu = m.menu().unwrap();
    assert_eq!((menu.name.as_str(), menu.at), ("rock", (30.0, 40.0)));
    m.update(Msg::Hover(Target::Project(rock), true));
    assert_eq!(m.hovered(), Some(&Target::Project(rock)));
    m.update(Msg::Hover(Target::Group("Wombat".into()), false));
    assert_eq!(m.hovered(), Some(&Target::Project(rock)));
    m.update(Msg::Hover(Target::Project(rock), false));
    assert!(m.hovered().is_none());
    m.update(Msg::Hover(Target::Project(rock), true));
    let mut gone = reg;
    gone.groups[0].1.clear();
    reread(&mut m, gone);
    assert!(m.menu().is_none() && m.hovered().is_none());
    open(&mut m, Target::Group("Wombat".into()));
    m.update(Msg::Menu(RowMsg::Dismiss));
    assert!(m.menu().is_none());
}

#[test]
fn project_settings_sits_after_notification_settings_and_asks_for_that_project() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    open(&mut m, Target::Project(rock));
    let labels: Vec<String> = m
        .menu_items()
        .iter()
        .filter_map(|i| match i {
            crate::widgets::menu::Item::Act { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect();
    let at = |l: &str| labels.iter().position(|x| x == l).unwrap();
    assert_eq!(
        at("Project settings"),
        at("Notification settings") + 1,
        "{labels:?}"
    );
    assert_eq!(
        press(&mut m, "Project settings"),
        [Effect::ProjectSettings(rock)]
    );
    assert!(m.menu().is_none());
}

#[test]
fn every_project_menu_row_asks_for_the_right_work() {
    let reg = with_meta(|n, m| {
        m.logo_path = (n == "rock").then(|| "/img/a.png".into());
    });
    let rock = id_of(&reg, "rock");
    let path = PathBuf::from("/src/rock");
    let mut m = read(reg, &["code -n", "zed"]);
    let table: Vec<(&str, Vec<Effect>)> = vec![
        (
            "Choose logo…",
            vec![Effect::PickImage {
                id: rock,
                image: Image::Logo,
            }],
        ),
        (
            "Remove logo",
            vec![Effect::Write(Write::Meta(rock, Meta::LogoPath(None)))],
        ),
        (
            "Choose background image…",
            vec![Effect::PickImage {
                id: rock,
                image: Image::Background,
            }],
        ),
        (
            "No group",
            vec![Effect::Write(Write::Shelf(
                String::new(),
                ShelfEdit::Group(rock, String::new()),
            ))],
        ),
        (
            "Wombat",
            vec![Effect::Write(Write::Shelf(
                String::new(),
                ShelfEdit::Group(rock, "Wombat".into()),
            ))],
        ),
        (
            "Pin project",
            vec![Effect::Write(Write::Meta(rock, Meta::Pinned(true)))],
        ),
        (
            "Open containing folder",
            vec![Effect::Write(Write::OpenFolder(path.clone()))],
        ),
        (
            "code",
            vec![Effect::Write(Write::OpenEditor {
                path: path.clone(),
                command: "code -n".into(),
            })],
        ),
        (
            "zed",
            vec![Effect::Write(Write::OpenEditor {
                path,
                command: "zed".into(),
            })],
        ),
        (
            "For 1 hour",
            vec![Effect::Write(Write::Mute(rock, MuteFor::Hour))],
        ),
        (
            "Until tomorrow",
            vec![Effect::Write(Write::Mute(rock, MuteFor::Tomorrow))],
        ),
        (
            "Forever",
            vec![Effect::Write(Write::Mute(rock, MuteFor::Forever))],
        ),
        ("Notification settings", vec![Effect::Notifications(rock)]),
        ("Archive", vec![Effect::Guard(rock, Intent::Archive)]),
        ("Delete…", vec![Effect::Guard(rock, Intent::Delete)]),
    ];
    for (label, want) in table {
        open(&mut m, Target::Project(rock));
        assert_eq!(press(&mut m, label), want, "{label}");
        assert!(m.menu().is_none(), "{label} closes the menu");
    }
    for (act, want) in [
        (
            Act::Colour(Some("lane3")),
            Meta::Colour(Some("lane3".into())),
        ),
        (Act::Colour(None), Meta::Colour(None)),
        (Act::Glyph(Some("fox")), Meta::Glyph(Some("fox".into()))),
        (Act::Glyph(None), Meta::Glyph(None)),
        (Act::ClearBackground, Meta::BackgroundPath(None)),
    ] {
        open(&mut m, Target::Project(rock));
        assert_eq!(
            m.update(Msg::Menu(RowMsg::Act(act.clone()))),
            [Effect::Write(Write::Meta(rock, want))],
            "{act:?}"
        );
    }
}

#[test]
fn a_pinned_project_offers_unpin_and_an_archived_one_unarchive_and_selects_when_back() {
    let reg = with_meta(|n, m| {
        m.pinned = n == "rock";
        m.archived = n == "proxy";
    });
    let (rock, proxy) = (id_of(&reg, "rock"), id_of(&reg, "proxy"));
    let mut m = read(reg.clone(), &[]);
    open(&mut m, Target::Project(rock));
    assert_eq!(
        press(&mut m, "Unpin project"),
        [Effect::Write(Write::Meta(rock, Meta::Pinned(false)))]
    );
    open(&mut m, Target::Project(proxy));
    assert!(!labels(&m.menu_items()).contains(&"Archive".to_owned()));
    assert_eq!(
        press(&mut m, "Unarchive"),
        [Effect::Write(Write::Meta(proxy, Meta::Archived(false)))]
    );
    let mut back = reg;
    back.groups[1].1[0].meta.archived = false;
    let fx = reread(&mut m, back);
    assert!(fx.contains(&Effect::Open(proxy)));
    assert_eq!(m.selected(), Some(proxy));
}

#[test]
fn renaming_and_a_new_group_check_their_names_and_keep_the_menu_when_refused() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    open(&mut m, Target::Project(rock));
    m.update(Msg::Menu(RowMsg::Hover(vec![0])));
    m.update(Msg::Menu(RowMsg::Act(Act::Edit(Field::Name, "  ".into()))));
    assert!(
        m.menu().unwrap().nav.path().is_empty(),
        "typing clears the highlight"
    );
    assert!(
        m.update(Msg::Menu(RowMsg::Act(Act::Submit(Field::Name))))
            .is_empty()
    );
    assert!(m.menu().is_some(), "a refused name keeps the menu");
    assert_eq!(m.notice(), Some("the name cannot be empty"));
    m.update(Msg::Menu(RowMsg::Act(Act::Edit(
        Field::Name,
        " Gadgetry bot ".into(),
    ))));
    assert_eq!(
        m.update(Msg::Menu(RowMsg::Act(Act::Submit(Field::Name)))),
        [Effect::Write(Write::Rename(rock, "Gadgetry bot".into()))]
    );
    assert!(m.menu().is_none());
    open(&mut m, Target::Project(rock));
    m.update(Msg::Menu(RowMsg::Hover(vec![9, 4])));
    m.update(Msg::Menu(RowMsg::Act(Act::Edit(
        Field::NewGroup,
        "P".into(),
    ))));
    assert_eq!(
        m.menu().unwrap().nav.path(),
        [9, 4],
        "typing a group keeps its submenu open"
    );
    m.update(Msg::Menu(RowMsg::Act(Act::Edit(
        Field::NewGroup,
        "x".repeat(41),
    ))));
    assert!(
        m.update(Msg::Menu(RowMsg::Act(Act::Submit(Field::NewGroup))))
            .is_empty()
    );
    m.update(Msg::Menu(RowMsg::Act(Act::Edit(
        Field::NewGroup,
        "Platform".into(),
    ))));
    assert_eq!(
        m.update(Msg::Menu(RowMsg::Act(Act::Submit(Field::NewGroup)))),
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Group(rock, "Platform".into())
        ))]
    );
}

#[test]
fn the_move_to_group_submenu_lists_the_groups_and_marks_the_current_one() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    open(&mut m, Target::Project(rock));
    let items = m.menu_items();
    let Some(Item::Sub { items: groups, .. }) = items
        .iter()
        .find(|i| matches!(i, Item::Sub { label, .. } if label == "Move to group"))
    else {
        panic!("no submenu")
    };
    let checked: Vec<&str> = groups
        .iter()
        .filter_map(|i| match i {
            Item::Act {
                label,
                checked: true,
                ..
            } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(checked, ["Gadgetry"]);
    assert_eq!(labels(groups), ["No group", "Gadgetry", "Wombat"]);
    assert!(
        matches!(groups.last(), Some(Item::Custom { .. })),
        "then the new-group field"
    );
}

#[test]
fn the_editor_and_unmute_rows_say_when_they_cannot_be_used() {
    let reg = with_meta(|n, m| m.muted_until = (n == "rock").then(|| "forever".to_owned()));
    let (rock, proxy) = (id_of(&reg, "rock"), id_of(&reg, "proxy"));
    let mut m = read(reg, &[]);
    open(&mut m, Target::Project(proxy));
    let items = m.menu_items();
    assert!(items.iter().any(|i| matches!(
        i,
        Item::Act { label, enabled: false, hint: Some(h), .. } if label == "Open in editor" && h == "none set"
    )));
    let mute = items
        .iter()
        .find_map(|i| match i {
            Item::Sub { label, items } if label == "Mute notifications" => Some(items),
            _ => None,
        })
        .unwrap();
    assert!(
        mute.iter()
            .any(|i| matches!(i, Item::Act { label, enabled: false, .. } if label == "Unmute"))
    );
    open(&mut m, Target::Project(rock));
    let items = m.menu_items();
    let mute = items
        .iter()
        .find_map(|i| match i {
            Item::Sub { label, items } if label == "Mute notifications" => Some(items),
            _ => None,
        })
        .unwrap();
    assert!(
        mute.iter()
            .any(|i| matches!(i, Item::Act { label, enabled: true, .. } if label == "Unmute"))
    );
    assert_eq!(
        press(&mut m, "Unmute"),
        [Effect::Write(Write::Mute(rock, MuteFor::Off))]
    );
    open(&mut m, Target::Project(rock));
    assert!(
        m.update(Msg::Menu(RowMsg::Act(Act::OpenEditor(9))))
            .is_empty()
    );
}

#[test]
fn group_menu_rows_rename_colour_fold_and_delete() {
    let reg = registry();
    let mut m = read(reg, &[]);
    open(&mut m, Target::Group("Wombat".into()));
    assert_eq!(
        labels(&m.menu_items()),
        ["Collapse all", "Expand all", "Delete group"]
    );
    m.update(Msg::Menu(RowMsg::Act(Act::Edit(
        Field::Name,
        "Monitoring".into(),
    ))));
    assert_eq!(
        m.update(Msg::Menu(RowMsg::Act(Act::Submit(Field::Name)))),
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Rename("Wombat".into(), "Monitoring".into())
        ))]
    );
    open(&mut m, Target::Group("Wombat".into()));
    assert_eq!(
        m.update(Msg::Menu(RowMsg::Act(Act::Colour(Some("lane4"))))),
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Colour("Wombat".into(), Some("lane4".into()))
        ))]
    );
    open(&mut m, Target::Group("Wombat".into()));
    m.update(Msg::Menu(RowMsg::Act(Act::Edit(
        Field::Name,
        String::new(),
    ))));
    assert!(
        m.update(Msg::Menu(RowMsg::Act(Act::Submit(Field::Name))))
            .is_empty()
    );
    assert!(m.menu().is_some());
    m.update(Msg::Menu(RowMsg::Dismiss));
    open(&mut m, Target::Group("Wombat".into()));
    let fx = press(&mut m, "Collapse all");
    assert_eq!(
        fx,
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Collapsed(vec!["Gadgetry".into(), "Wombat".into()], true)
        ))]
    );
    assert!(
        m.rows()
            .iter()
            .all(|r| !matches!(r, Row::Project(p) if p.indent))
    );
    open(&mut m, Target::Group("Wombat".into()));
    assert_eq!(
        press(&mut m, "Expand all"),
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Collapsed(vec!["Gadgetry".into(), "Wombat".into()], false)
        ))]
    );
    assert!(
        m.rows()
            .iter()
            .any(|r| matches!(r, Row::Project(p) if p.indent))
    );
    open(&mut m, Target::Group("Wombat".into()));
    assert!(press(&mut m, "Delete group").is_empty());
    assert_eq!(m.confirming_group(), Some("Wombat"));
    assert!(m.menu().is_none());
    assert!(m.update(Msg::DeleteGroupAnswer(false)).is_empty());
    assert_eq!(m.confirming_group(), None);
    assert!(
        m.update(Msg::DeleteGroupAnswer(true)).is_empty(),
        "nothing asked"
    );
    open(&mut m, Target::Group("Wombat".into()));
    press(&mut m, "Delete group");
    m.update(Msg::Escape);
    assert_eq!(m.confirming_group(), None, "Esc cancels");
    open(&mut m, Target::Group("Wombat".into()));
    press(&mut m, "Delete group");
    assert_eq!(
        m.update(Msg::DeleteGroupAnswer(true)),
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Delete("Wombat".into())
        ))]
    );
    open(&mut m, Target::Group("Gadgetry".into()));
    assert!(m.update(Msg::Menu(RowMsg::Act(Act::Pin))).is_empty());
    let rock = id_of(&registry(), "rock");
    let _ = rock;
}

#[test]
fn the_keyboard_drives_the_menu() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    assert!(
        m.update(Msg::MenuKey(MenuKey::Down)).is_empty(),
        "no menu, no keys"
    );
    open(&mut m, Target::Project(rock));
    m.update(Msg::MenuKey(MenuKey::Down));
    assert_eq!(
        m.menu().unwrap().nav.path(),
        [1],
        "after the header slot: Choose logo…"
    );
    assert_eq!(
        m.update(Msg::MenuKey(MenuKey::Enter)),
        [Effect::PickImage {
            id: rock,
            image: Image::Logo
        }]
    );
    assert!(m.menu().is_none());
    open(&mut m, Target::Project(rock));
    let items = m.menu_items();
    let ix = items
        .iter()
        .position(|i| matches!(i, Item::Sub { label, .. } if label == "Move to group"))
        .unwrap();
    m.update(Msg::Menu(RowMsg::Open(vec![ix])));
    assert_eq!(m.menu().unwrap().nav.path().len(), 2);
    m.update(Msg::Escape);
    assert_eq!(m.menu().unwrap().nav.path(), [ix]);
    m.update(Msg::Escape);
    assert!(m.menu().is_none());
}

#[test]
fn archive_stops_the_watcher_writes_and_moves_the_selection_on() {
    let reg = registry();
    let (rock, proxy) = (id_of(&reg, "rock"), id_of(&reg, "proxy"));
    let mut m = read(reg, &[]);
    assert_eq!(m.selected(), Some(rock));
    let fx = m.update(Msg::Proceed(rock, Intent::Archive));
    assert_eq!(
        fx[..2],
        [
            Effect::Stop(rock),
            Effect::Write(Write::Meta(rock, Meta::Archived(true)))
        ]
    );
    assert_eq!(fx[2], Effect::Open(proxy), "the next project is shown");
    assert_eq!(m.selected(), Some(proxy));
    assert!(
        m.update(Msg::Proceed(RepoId::new(), Intent::Archive))
            .is_empty()
    );
    assert_eq!(m.selected(), Some(proxy));
    let only = Registry {
        ungrouped: vec![project("only")],
        ..Registry::default()
    };
    let id = only.ungrouped[0].id;
    let mut m = read(only, &[]);
    let fx = m.update(Msg::Proceed(id, Intent::Archive));
    assert_eq!(fx.len(), 2);
    assert_eq!(m.selected(), None);
}

#[test]
fn delete_asks_first_names_the_project_and_unregisters_only_on_yes() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    assert!(
        m.update(Msg::Proceed(RepoId::new(), Intent::Delete))
            .is_empty()
    );
    assert!(m.confirming().is_none());
    assert!(m.update(Msg::Proceed(rock, Intent::Delete)).is_empty());
    assert_eq!(m.confirming().map(|p| p.name.as_str()), Some("rock"));
    assert!(m.update(Msg::DeleteAnswer(false)).is_empty());
    assert!(m.confirming().is_none());
    m.update(Msg::Proceed(rock, Intent::Delete));
    m.update(Msg::Escape);
    assert!(m.confirming().is_none(), "Esc cancels the question first");
    assert!(
        m.update(Msg::DeleteAnswer(true)).is_empty(),
        "nothing to answer"
    );
    m.update(Msg::Proceed(rock, Intent::Delete));
    assert_eq!(
        m.update(Msg::DeleteAnswer(true)),
        [
            Effect::Stop(rock),
            Effect::Write(Write::Shelf(
                String::new(),
                ShelfEdit::Leave(rock, Vec::new())
            ))
        ]
    );
}

#[test]
fn a_write_that_failed_says_why_and_one_that_changed_the_registry_reloads() {
    let mut m = read(registry(), &[]);
    assert!(
        m.update(Msg::Done {
            result: Ok(()),
            reload: false
        })
        .is_empty()
    );
    assert!(matches!(
        m.update(Msg::Done {
            result: Ok(()),
            reload: true
        })
        .as_slice(),
        [Effect::Load { .. }]
    ));
    assert!(
        m.update(Msg::Done {
            result: Err("unknown repository".into()),
            reload: true
        })
        .is_empty()
    );
    assert_eq!(m.notice(), Some("unknown repository"));
    m.update(Msg::Refuse("Save or close first: a.rs".into()));
    assert_eq!(m.notice(), Some("Save or close first: a.rs"));
}

#[test]
fn an_image_pick_stores_its_path_and_a_cancelled_pick_stores_nothing() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    for (image, want) in [
        (Image::Logo, Meta::LogoPath(Some("/i/l.png".into()))),
        (
            Image::Background,
            Meta::BackgroundPath(Some("/i/l.png".into())),
        ),
    ] {
        assert_eq!(
            m.update(Msg::ImagePicked {
                id: rock,
                image,
                path: Some("/i/l.png".into())
            }),
            [Effect::Write(Write::Meta(rock, want))]
        );
    }
    assert!(
        m.update(Msg::ImagePicked {
            id: rock,
            image: Image::Logo,
            path: None
        })
        .is_empty()
    );
}

fn pix() -> Arc<Pixmap> {
    Arc::new(Pixmap::glyph(&glyphs::folder(), theme::TEXT_STRONG))
}

fn logo() -> Logo {
    Logo {
        big: pix(),
        small: pix(),
    }
}

#[test]
fn logos_are_read_once_per_path_and_a_result_applies_only_to_its_path() {
    let reg = with_meta(|n, m| m.logo_path = (n == "rock").then(|| "/img/a.png".into()));
    let rock = id_of(&reg, "rock");
    let mut m = RailModel::default();
    m.boot(Vec::new());
    let fx = m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded {
            ..Loaded::of(reg.clone())
        }),
    });
    assert_eq!(
        fx,
        [
            Effect::Open(rock),
            Effect::LoadLogo {
                id: rock,
                path: "/img/a.png".into()
            }
        ]
    );
    let p = m.project(rock).unwrap().clone();
    assert_eq!(m.picture(&p, true).note, None);
    m.update(Msg::LogoRead {
        id: rock,
        path: "/img/old.png".into(),
        result: Ok(logo()),
    });
    let side = glyphs::avatar_side(1);
    assert_eq!(m.picture(&p, true).pixmap.size(), (side, side));
    let big = Logo {
        big: Arc::new(Pixmap::from_rgba(32, 32, &[255; 32 * 32 * 4]).unwrap()),
        small: Arc::new(Pixmap::from_rgba(16, 16, &[255; 16 * 16 * 4]).unwrap()),
    };
    m.update(Msg::LogoRead {
        id: rock,
        path: "/img/a.png".into(),
        result: Ok(big),
    });
    assert_eq!(m.picture(&p, true).pixmap.size(), (16, 16));
    assert_eq!(m.picture(&p, false).pixmap.size(), (32, 32));
    assert!(reread(&mut m, reg.clone()).is_empty());
    let mut moved = reg;
    moved.groups[0].1[0].meta.logo_path = Some("/img/b.png".into());
    let fx = reread(&mut m, moved);
    assert_eq!(
        fx,
        [Effect::LoadLogo {
            id: rock,
            path: "/img/b.png".into()
        }]
    );
    let gone = with_meta(|n, meta| {
        if n == "rock" {
            meta.logo_path = Some("/img/gone.png".into());
            meta.glyph = Some("fox".into());
            meta.colour = Some("tag".into());
        }
    });
    let rock = id_of(&gone, "rock");
    let mut m = read(gone, &[]);
    let p = m.project(rock).unwrap().clone();
    let t = PathBuf::from("/img/gone.png");
    let id = p.id;
    m.update(Msg::LogoRead {
        id,
        path: t,
        result: Err("/img/gone.png: No such file or directory".into()),
    });
    let pic = m.picture(&p, true);
    assert!(pic.note.unwrap().contains("No such file"));
    assert_eq!(pic.pixmap, glyphs::avatar(Animal::Fox, Some(theme::TAG), 1));
    assert!(pic.avatar);
    m.update(Msg::Proceed(id, Intent::Delete));
    m.update(Msg::DeleteAnswer(true));
}

#[test]
fn the_background_is_read_for_the_selected_project_only_and_shown_when_ready() {
    let reg = with_meta(|n, m| {
        m.background_path = (n == "rock" || n == "proxy").then(|| format!("/img/{n}.png").into());
    });
    let (rock, proxy) = (id_of(&reg, "rock"), id_of(&reg, "proxy"));
    let mut m = RailModel::default();
    m.boot(Vec::new());
    let fx = m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded { ..Loaded::of(reg) }),
    });
    assert_eq!(
        fx,
        [
            Effect::Open(rock),
            Effect::LoadBackground {
                id: rock,
                path: "/img/rock.png".into()
            }
        ]
    );
    assert!(m.background().is_none(), "not read yet");
    m.update(Msg::BackgroundRead {
        id: proxy,
        path: "/img/proxy.png".into(),
        result: Ok(pix()),
    });
    assert!(
        m.background().is_none(),
        "another project's result is dropped"
    );
    m.update(Msg::BackgroundRead {
        id: rock,
        path: "/img/rock.png".into(),
        result: Err("unreadable".into()),
    });
    assert!(m.background().is_none(), "unreadable: no background");
    let fx = m.update(Msg::Select(proxy));
    assert_eq!(
        fx,
        [
            Effect::Open(proxy),
            Effect::LoadBackground {
                id: proxy,
                path: "/img/proxy.png".into()
            }
        ]
    );
    m.update(Msg::BackgroundRead {
        id: proxy,
        path: "/img/proxy.png".into(),
        result: Ok(pix()),
    });
    assert!(m.background().is_some());
    let fx = m.update(Msg::Select(RepoId::new()));
    assert!(fx.is_empty());
    m.update(Msg::Select(m.projects()[2].0));
    assert!(m.background().is_none());
}

#[test]
fn a_menu_header_shows_the_picture_and_the_avatar_row_the_project_colour() {
    let reg = with_meta(|n, m| {
        if n == "rock" {
            m.colour = Some("lane1".into());
            m.glyph = Some("owl".into());
        }
    });
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    open(&mut m, Target::Project(rock));
    let items = m.menu_items();
    let header = items
        .iter()
        .find_map(|i| match i {
            Item::Custom {
                slot: crate::views::projects::menu::Slot::Header { picture, draft },
                ..
            } => Some((picture.clone(), draft.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(header.1, "rock");
    assert_eq!(
        header.0.unwrap(),
        glyphs::avatar(Animal::Owl, Some(theme::LANES[1]), 2),
        "the header draws the avatar at twice the cells"
    );
    assert!(items.iter().any(|i| matches!(
        i,
        Item::Custom { slot: crate::views::projects::menu::Slot::Glyphs { colour, current: Some(g), .. }, .. }
            if *colour == Some(theme::LANES[1]) && g == "owl"
    )));
}

#[test]
fn a_group_menu_marks_the_groups_current_colour() {
    let mut reg = registry();
    reg.group_meta.insert(
        "Wombat".into(),
        GroupMeta {
            colour: Some("lane5".into()),
            collapsed: false,
            glyph: None,
        },
    );
    let mut m = read(reg, &[]);
    open(&mut m, Target::Group("Wombat".into()));
    assert!(m.menu_items().iter().any(|i| matches!(
        i,
        Item::Custom { slot: crate::views::projects::menu::Slot::Colours { current: Some(c) }, .. } if c == "lane5"
    )));
}

#[test]
fn a_timed_mute_wakes_the_rail_once_at_its_end_and_the_mark_goes_with_it() {
    let reg = with_meta(|n, m| {
        m.muted_until = match n {
            "rock" => Some("2026-10-16T22:00:00Z".to_owned()),
            "proxy" => Some("2026-10-16T23:00:00Z".to_owned()),
            "sprout" => Some("forever".to_owned()),
            _ => None,
        };
    });
    let mut m = RailModel::default();
    m.boot(Vec::new());
    let fx = m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded {
            now: NOW,
            ..Loaded::of(reg.clone())
        }),
    });
    assert!(
        fx.contains(&Effect::Wake { after: 3600 }),
        "the earliest end: {fx:?}"
    );
    let marked = |m: &RailModel| {
        m.rows()
            .iter()
            .filter(|r| matches!(r, Row::Project(p) if p.muted))
            .count()
    };
    assert_eq!(marked(&m), 3);
    let read_at = |m: &mut RailModel, now: i64| {
        let job = match m.update(Msg::Reload).as_slice() {
            [Effect::Load { job, .. }] => *job,
            other => panic!("{other:?}"),
        };
        m.update(Msg::Loaded {
            job,
            result: Ok(Loaded {
                now,
                ..Loaded::of(reg.clone())
            }),
        })
    };
    let again = read_at(&mut m, NOW + 10);
    assert!(again.is_empty(), "{again:?}");
    let fx = read_at(&mut m, NOW + 3600);
    assert_eq!(marked(&m), 2, "rock is no longer muted");
    assert!(fx.contains(&Effect::Wake { after: 3600 }), "{fx:?}");
    assert_eq!(read(registry(), &[]).wake, None, "nothing timed: no wake");
}

#[test]
fn archiving_twice_does_nothing_the_second_time_and_delete_forgets_the_selection_and_background() {
    let reg = with_meta(|n, m| {
        m.archived = n == "proxy";
        m.background_path = (n == "rock").then(|| "/img/b.png".into());
    });
    let (rock, proxy) = (id_of(&reg, "rock"), id_of(&reg, "proxy"));
    let mut m = read(reg, &[]);
    assert!(
        m.update(Msg::Proceed(proxy, Intent::Archive)).is_empty(),
        "already archived"
    );
    m.update(Msg::BackgroundRead {
        id: rock,
        path: "/img/b.png".into(),
        result: Ok(pix()),
    });
    assert!(m.background().is_some());
    m.update(Msg::Proceed(rock, Intent::Delete));
    m.update(Msg::DeleteAnswer(true));
    assert_eq!(m.selected(), None);
    assert!(m.background().is_none());
}

#[test]
fn the_swatches_and_avatars_are_reachable_by_keyboard() {
    let reg = registry();
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    let key = |m: &mut RailModel, k| m.update(Msg::MenuKey(k));
    open(&mut m, Target::Project(rock));
    key(&mut m, MenuKey::Down);
    key(&mut m, MenuKey::Down);
    key(&mut m, MenuKey::Right);
    key(&mut m, MenuKey::Right);
    assert_eq!(
        key(&mut m, MenuKey::Enter),
        [Effect::Write(Write::Meta(
            rock,
            Meta::Colour(Some("lane2".into()))
        ))]
    );
    open(&mut m, Target::Project(rock));
    for _ in 0..3 {
        key(&mut m, MenuKey::Down);
    }
    key(&mut m, MenuKey::Right);
    assert_eq!(
        key(&mut m, MenuKey::Enter),
        [Effect::Write(Write::Meta(
            rock,
            Meta::Glyph(Some("cat".into()))
        ))]
    );
    open(&mut m, Target::Project(rock));
    key(&mut m, MenuKey::Down);
    key(&mut m, MenuKey::Down);
    for _ in 0..11 {
        key(&mut m, MenuKey::Right);
    }
    assert_eq!(
        key(&mut m, MenuKey::Enter),
        [Effect::Write(Write::Meta(rock, Meta::Colour(None)))]
    );
}

#[test]
fn folding_a_group_above_drops_the_hover_and_one_below_keeps_it() {
    let reg = registry();
    let rock = Target::Project(id_of(&reg, "rock"));
    let sprout = Target::Project(id_of(&reg, "sprout"));
    let mut m = read(reg, &[]);
    m.update(Msg::Hover(rock.clone(), true));
    m.update(Msg::ToggleGroup("Wombat".into()));
    assert_eq!(m.hovered(), Some(&rock), "a fold below moves nothing");
    m.update(Msg::Hover(sprout, true));
    m.update(Msg::ToggleGroup("Gadgetry".into()));
    assert!(m.hovered().is_none(), "{:?}", m.hovered());
}

#[test]
fn closing_the_archived_section_drops_only_a_hover_inside_it() {
    let mut reg = registry();
    reg.ungrouped[0].meta.archived = true;
    let ansible = Target::Project(id_of(&reg, "ansible"));
    let sprout = Target::Project(id_of(&reg, "sprout"));
    let mut m = read(reg, &[]);
    m.update(Msg::ToggleArchived);
    m.update(Msg::Hover(sprout.clone(), true));
    m.update(Msg::ToggleArchived);
    assert_eq!(m.hovered(), Some(&sprout), "the section is below it");
    m.update(Msg::ToggleArchived);
    m.update(Msg::Hover(ansible, true));
    m.update(Msg::ToggleArchived);
    assert!(m.hovered().is_none(), "{:?}", m.hovered());
}

#[test]
fn a_reload_that_shifts_the_rows_drops_the_hover_and_one_that_does_not_keeps_it() {
    let reg = registry();
    let sprout = Target::Project(id_of(&reg, "sprout"));
    let mut m = read(reg.clone(), &[]);
    m.update(Msg::Hover(sprout.clone(), true));
    let _ = reread(&mut m, reg.clone());
    assert_eq!(m.hovered(), Some(&sprout), "same rows, same slot");
    let mut more = reg;
    more.ungrouped.insert(0, project("alpha"));
    let _ = reread(&mut m, more);
    assert!(m.hovered().is_none(), "{:?}", m.hovered());
}

fn glyph_slot(m: &RailModel) -> (Option<String>, Option<u32>, &'static str) {
    m.menu_items()
        .into_iter()
        .find_map(|i| match i {
            Item::Custom {
                slot:
                    crate::views::projects::menu::Slot::Glyphs {
                        current,
                        colour,
                        auto,
                    },
                ..
            } => Some((current, colour, auto)),
            _ => None,
        })
        .expect("the menu has an avatar row")
}

#[test]
fn a_project_shows_its_animal_else_the_one_its_directory_hashes_to() {
    let reg = with_meta(|n, m| match n {
        "rock" => m.glyph = Some("fox".into()),
        "proxy" => m.glyph = Some("crab".into()),
        "sprout" => m.colour = Some("lane2".into()),
        _ => {}
    });
    let m = read(reg.clone(), &[]);
    let pic = |name: &str, small| m.picture(m.project(id_of(&reg, name)).unwrap(), small);
    let (side, double) = (glyphs::avatar_side(1), glyphs::avatar_side(2));
    assert_eq!(
        pic("rock", true).pixmap,
        glyphs::avatar(Animal::Fox, None, 1)
    );
    assert_eq!(
        pic("proxy", true).pixmap,
        glyphs::avatar(avatar::auto_pick("proxy"), None, 1),
        "an older mascot name is no choice"
    );
    assert_eq!(
        pic("ansible", true).pixmap,
        glyphs::avatar(avatar::auto_pick("ansible"), None, 1)
    );
    assert_eq!(
        pic("sprout", true).pixmap,
        glyphs::avatar(avatar::auto_pick("sprout"), Some(theme::LANES[2]), 1),
        "the project colour is the plate"
    );
    assert_eq!(pic("rock", true).pixmap.size(), (side, side));
    assert_eq!(pic("rock", false).pixmap.size(), (double, double));
    assert!(pic("rock", true).avatar);
}

#[test]
fn the_name_auto_hashes_is_the_directory_so_a_rename_keeps_the_animal() {
    let mut reg = registry();
    let rock = reg.groups[0].1[0].clone();
    let before = project_animal(&rock);
    reg.groups[0].1[0].name = "Renamed".into();
    assert_eq!(project_animal(&reg.groups[0].1[0]), before);
    let mut nameless = rock;
    nameless.path = PathBuf::from("/");
    assert_eq!(
        project_animal(&nameless),
        avatar::auto_pick("rock"),
        "no directory: the name"
    );
}

#[test]
fn the_avatar_picker_is_auto_then_the_eight_animals_with_the_hash_shown_for_auto() {
    let reg = with_meta(|n, m| {
        if n == "rock" {
            m.glyph = Some("hamster".into());
        }
    });
    let (rock, sprout) = (id_of(&reg, "rock"), id_of(&reg, "sprout"));
    let mut m = read(reg, &[]);
    assert_eq!(
        glyph_cells(),
        std::iter::once(Act::Glyph(None))
            .chain(avatar::NAMES.into_iter().map(|n| Act::Glyph(Some(n))))
            .collect::<Vec<_>>()
    );
    assert_eq!(glyph_cells().len(), 9);
    open(&mut m, Target::Project(rock));
    assert_eq!(
        glyph_slot(&m),
        (
            Some("hamster".into()),
            None,
            avatar::auto_pick("rock").name()
        )
    );
    open(&mut m, Target::Project(sprout));
    assert_eq!(glyph_slot(&m).0, None);
    assert_eq!(glyph_slot(&m).2, avatar::auto_pick("sprout").name());
}

#[test]
fn a_group_menu_has_the_avatar_picker_and_a_press_writes_the_groups_glyph() {
    let mut reg = registry();
    reg.group_meta.insert(
        "Wombat".into(),
        GroupMeta {
            colour: Some("lane5".into()),
            collapsed: false,
            glyph: Some("rat".into()),
        },
    );
    let mut m = read(reg, &[]);
    open(&mut m, Target::Group("Wombat".into()));
    assert_eq!(
        glyph_slot(&m),
        (
            Some("rat".into()),
            Some(theme::LANES[5]),
            avatar::auto_pick("Wombat").name()
        )
    );
    assert_eq!(
        m.update(Msg::Menu(RowMsg::Act(Act::Glyph(Some("owl"))))),
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Glyph("Wombat".into(), Some("owl".into()))
        ))]
    );
    open(&mut m, Target::Group("Wombat".into()));
    assert_eq!(
        m.update(Msg::Menu(RowMsg::Act(Act::Glyph(None)))),
        [Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Glyph("Wombat".into(), None)
        ))]
    );
    assert!(Write::Shelf(String::new(), ShelfEdit::Glyph("Wombat".into(), None)).reloads());
}

#[test]
fn a_group_row_shows_its_animal_on_the_groups_colour() {
    let mut reg = registry();
    reg.group_meta.insert(
        "Wombat".into(),
        GroupMeta {
            colour: Some("lane5".into()),
            collapsed: false,
            glyph: Some("hedgehog".into()),
        },
    );
    let m = read(reg, &[]);
    assert_eq!(
        m.group_picture("Wombat", Some(theme::LANES[5])),
        glyphs::avatar(Animal::Hedgehog, Some(theme::LANES[5]), 1)
    );
    assert_eq!(
        m.group_picture("Gadgetry", None),
        glyphs::avatar(avatar::auto_pick("Gadgetry"), None, 1),
        "no choice: the name's animal, no plate"
    );
}

#[test]
fn an_older_mascot_name_is_no_choice_so_the_picker_marks_auto() {
    let mut reg = with_meta(|n, m| {
        if n == "rock" {
            m.glyph = Some("crab".into());
        }
    });
    reg.group_meta.insert(
        "Wombat".into(),
        GroupMeta {
            colour: None,
            collapsed: false,
            glyph: Some("ufo".into()),
        },
    );
    let rock = id_of(&reg, "rock");
    let mut m = read(reg, &[]);
    open(&mut m, Target::Project(rock));
    assert_eq!(
        glyph_slot(&m).0,
        None,
        "crab is read as auto, and auto is marked"
    );
    open(&mut m, Target::Group("Wombat".into()));
    assert_eq!(glyph_slot(&m).0, None, "so is a group's old name");
}

fn shelves_of(reg: &Registry) -> BTreeMap<String, Shelf> {
    let mut personal = Shelf::default();
    personal.members.insert(id_of(reg, "rock"), "Home".into());
    personal
        .members
        .insert(id_of(reg, "ansible"), String::new());
    let mut work = Shelf::default();
    work.members.insert(id_of(reg, "rock"), "Platform".into());
    work.members.insert(id_of(reg, "proxy"), "Platform".into());
    work.members.insert(id_of(reg, "sprout"), String::new());
    work.groups.insert(
        "Platform".into(),
        GroupMeta {
            collapsed: true,
            ..GroupMeta::default()
        },
    );
    BTreeMap::from([("Personal".into(), personal), ("Work".into(), work)])
}

fn profiled(registered: Vec<RepoId>) -> (RailModel, Registry, Vec<Effect>) {
    let reg = registry();
    let mut m = RailModel::default();
    m.boot(Vec::new());
    let fx = m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded {
            shelves: shelves_of(&reg),
            profiles: vec!["Personal".into(), "Work".into()],
            registered,
            ..Loaded::of(reg.clone())
        }),
    });
    (m, reg, fx)
}

fn opens(fx: &[Effect]) -> Vec<RepoId> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Open(id) => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn a_profile_shows_only_its_projects_grouped_its_own_way() {
    let (mut m, reg, fx) = profiled(vec![]);
    assert!(
        m.rows().is_empty(),
        "nothing until the window names a profile"
    );
    assert!(opens(&fx).is_empty() && m.selected().is_none());
    let fx = m.update(Msg::Profile(Some("Personal".into())));
    assert_eq!(m.profile(), Some("Personal"));
    assert_eq!(
        names(&m.rows()),
        ["▾Home (1)", "  rock", "Projects", "ansible"]
    );
    assert_eq!(opens(&fx), [id_of(&reg, "rock")]);
    m.update(Msg::Select(id_of(&reg, "ansible")));
    let fx = m.update(Msg::Profile(Some("Work".into())));
    assert_eq!(names(&m.rows()), ["▸Platform (2)", "Projects", "sprout"]);
    assert_eq!(opens(&fx), [id_of(&reg, "proxy")]);
    let fx = m.update(Msg::Profile(Some("Work".into())));
    assert!(fx.is_empty(), "the same profile again");
    let fx = m.update(Msg::Profile(Some("Personal".into())));
    assert_eq!(
        opens(&fx),
        [id_of(&reg, "ansible")],
        "each profile keeps its own pick"
    );
    m.update(Msg::Profile(Some("Empty".into())));
    assert!(
        m.rows().is_empty() && m.selected().is_none(),
        "an empty list"
    );
}

#[test]
fn group_and_delete_writes_go_to_the_profiles_shelf() {
    let (mut m, reg, _) = profiled(vec![]);
    m.update(Msg::Profile(Some("Work".into())));
    let shelf = |e: ShelfEdit| [Effect::Write(Write::Shelf("Work".into(), e))];
    assert_eq!(
        m.update(Msg::ToggleGroup("Platform".into())),
        shelf(ShelfEdit::Collapsed(vec!["Platform".into()], false))
    );
    let proxy = id_of(&reg, "proxy");
    open(&mut m, Target::Project(proxy));
    assert_eq!(
        press(&mut m, "No group"),
        shelf(ShelfEdit::Group(proxy, String::new()))
    );
    m.update(Msg::Proceed(proxy, Intent::Delete));
    let fx = m.update(Msg::DeleteAnswer(true));
    assert_eq!(
        fx,
        [
            Effect::Stop(proxy),
            Effect::Write(Write::Shelf(
                "Work".into(),
                ShelfEdit::Leave(proxy, vec!["Personal".into()])
            ))
        ]
    );
    open(&mut m, Target::Project(proxy));
    assert_eq!(
        press(&mut m, "Pin project"),
        [Effect::Write(Write::Meta(proxy, Meta::Pinned(true)))],
        "a project's own settings stay global"
    );
}

#[test]
fn deleting_a_project_another_profile_holds_closes_only_this_profiles_sessions() {
    let (mut m, reg, _) = profiled(vec![]);
    m.update(Msg::Profile(Some("Work".into())));
    let rock = id_of(&reg, "rock");
    m.update(Msg::Proceed(rock, Intent::Delete));
    let fx = m.update(Msg::DeleteAnswer(true));
    assert_eq!(
        fx,
        [
            Effect::Leave(rock, "Work".into()),
            Effect::Write(Write::Shelf(
                "Work".into(),
                ShelfEdit::Leave(rock, vec!["Personal".into()])
            ))
        ],
        "Personal still holds rock: its sessions live on"
    );
}

#[test]
fn the_profiles_submenu_ticks_and_toggles_a_projects_profiles() {
    let (mut m, reg, _) = profiled(vec![]);
    m.update(Msg::Profile(Some("Work".into())));
    let rock = id_of(&reg, "rock");
    open(&mut m, Target::Project(rock));
    let items = m.menu_items();
    assert_eq!(labels_in(&items, "Profiles"), ["Personal", "Work"]);
    let ticked = |items: &[Item<Act, crate::views::projects::menu::Slot>]| -> Vec<bool> {
        items
            .iter()
            .find_map(|i| match i {
                Item::Sub { label, items } if label == "Profiles" => Some(
                    items
                        .iter()
                        .map(|i| matches!(i, Item::Act { checked: true, .. }))
                        .collect(),
                ),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(ticked(&items), [true, true]);
    assert_eq!(
        press(&mut m, "Personal"),
        [Effect::Write(Write::Shelf(
            "Personal".into(),
            ShelfEdit::Member(rock, false)
        ))]
    );
    let proxy = id_of(&reg, "proxy");
    open(&mut m, Target::Project(proxy));
    assert_eq!(ticked(&m.menu_items()), [false, true]);
    let (m, _) = loaded_with(registry(), vec![]);
    assert!(labels_in(&m.menu_items(), "Profiles").is_empty());
}

#[test]
fn a_folder_registered_before_the_profile_is_known_joins_it() {
    let reg = registry();
    let trowel = id_of(&reg, "trowel");
    let mut m = RailModel::default();
    m.boot(vec![PathBuf::from("/src/trowel")]);
    m.update(Msg::Loaded {
        job: 1,
        result: Ok(Loaded {
            shelves: shelves_of(&reg),
            profiles: vec!["Personal".into()],
            registered: vec![trowel],
            ..Loaded::of(reg.clone())
        }),
    });
    let fx = m.update(Msg::Profile(Some("Personal".into())));
    assert!(fx.contains(&Effect::Write(Write::Shelf(
        "Personal".into(),
        ShelfEdit::Member(trowel, true)
    ))));
    assert_eq!(opens(&fx), [trowel]);
    assert!(names(&m.rows()).contains(&"trowel".to_owned()));
}

#[test]
fn shelved_keeps_the_shelfs_projects_sorted_by_name() {
    let reg = registry();
    let mut shelf = Shelf::default();
    for n in ["trowel", "ansible", "rock"] {
        shelf.members.insert(id_of(&reg, n), "G".into());
    }
    shelf.members.insert(RepoId::new(), "G".into());
    let every: Vec<Project> = reg.all().cloned().collect();
    let got = Registry::shelved(&every, &shelf);
    let members: Vec<&str> = got.groups[0].1.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        members,
        ["ansible", "rock", "trowel"],
        "a gone project drops out"
    );
    assert!(got.ungrouped.is_empty());
}
