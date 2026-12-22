use std::sync::Arc;

use crate::testing::simulator;
use mono_core::domain::{MergeRequestState, TaskId};

use super::super::branch_view::local_row;
use super::super::model::fixtures::{linear, on_feature, open_mr, orphan};
use super::super::model::{Gen, MrEnd, MrLink, OpEnd};
use super::*;
use crate::pool::Pool;
use mono_core::events::{Bus, Event};

const L: Look = Look::DEFAULT;

fn view_with(model: model::RepoModel) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = model;
    (v, rt)
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<model::Msg> {
    let mut ui = simulator(el);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages()
        .filter_map(|m| match m {
            Msg::Model(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn pressed(pressed: &[model::Msg]) -> String {
    format!("{pressed:?}")
}

fn with_mr() -> model::RepoModel {
    on_feature(linear(Some(open_mr())))
}

#[test]
fn the_header_shows_the_current_merge_request_and_a_press_opens_it() {
    let (v, _rt) = view_with(with_mr());
    let sent = click(v.changes_header(L).unwrap(), "MR !12 open");
    let text = pressed(&sent);
    assert!(text.contains("OpenMr"), "{text}");
    assert!(text.contains("generation: 1"), "{text}");
    assert!(text.contains("merge_requests/12"), "{text}");
    let mut ui = simulator(v.changes_header(L).unwrap());
    assert!(ui.find("Changes · gen 1").is_err());
}

#[test]
fn a_chip_of_older_cards_is_drawn_but_not_pressable() {
    let mut m = with_mr();
    m.update(model::Msg::Changed(Arc::new(
        (*model::fixtures::at(2)).clone(),
    )));
    let (v, _rt) = view_with(m);
    assert!(click(v.changes_header(L).unwrap(), "MR !12 open").is_empty());
}

#[test]
fn a_header_without_a_merge_request_has_no_chip_and_none_before_a_snapshot() {
    let (v, _rt) = view_with(on_feature(linear(None)));
    let mut ui = simulator(v.changes_header(L).unwrap());
    assert!(ui.find("MR !12 open").is_err());
    assert!(
        ui.find(crate::testing::ph(crate::icons::ui::Ui::DotsThree).as_str())
            .is_ok()
    );
    let (empty, _rt) = view_with(model::RepoModel::default());
    assert!(empty.changes_header(L).is_none());
}

#[test]
fn every_state_has_its_word_on_the_chip() {
    for (state, word) in [
        (MergeRequestState::Approved, "approved"),
        (MergeRequestState::Merged, "merged"),
        (MergeRequestState::Closed, "closed"),
    ] {
        let mr = mono_core::domain::MergeRequest { state, ..open_mr() };
        let m = on_feature(linear(Some(mr)));
        let (v, _rt) = view_with(m);
        assert!(
            simulator(v.changes_header(L).unwrap())
                .find(format!("MR !12 {word}"))
                .is_ok()
        );
    }
}

#[test]
fn a_row_shows_the_chip_and_the_task() {
    let m = with_mr();
    let doc = m.branch_state.branches.get().unwrap().clone();
    let feat = doc.cards.iter().find(|c| c.name == "feat/x").unwrap();
    let live = Some(1);
    let mut ui = simulator(local_row(L, feat, false, live, 1));
    assert!(ui.find("ENG-1").is_ok());
    let sent = click(local_row(L, feat, false, live, 1), "MR !12 open");
    assert!(pressed(&sent).contains("OpenMr"));
    let dead = click(local_row(L, feat, false, None, 1), "MR !12 open");
    assert!(
        !pressed(&dead).contains("OpenMr"),
        "a dead chip opens nothing"
    );
}

#[test]
fn a_row_of_a_local_task_has_no_identifier_and_none_means_no_chip() {
    let (v, _rt) = view_with(on_feature(model::fixtures::linear(None)));
    let doc = v.model.branch_state.branches.get().unwrap().clone();
    let mut card = doc
        .cards
        .iter()
        .find(|c| c.name == "feat/x")
        .unwrap()
        .clone();
    let model::Binding::Task { identifier, .. } = &mut card.binding else {
        panic!("a task card");
    };
    *identifier = None;
    let mut ui = simulator(local_row(L, &card, false, Some(1), 1));
    assert!(ui.find("task").is_ok());
    assert!(ui.find("ENG-1").is_err());
    assert!(ui.find("MR !12 open").is_err());
}

#[test]
fn the_created_link_line_opens_and_dismisses() {
    let (v, _rt) = view_with(on_feature(linear(None)));
    assert!(v.mr_link_line(L).is_none());
    let mut m = on_feature(linear(None));
    m.update(model::Msg::MrEnd(Box::new(MrEnd {
        end: OpEnd::Done,
        created: Some(MrLink {
            branch: "feat/x".into(),
            number: 12,
            url: open_mr().url,
        }),
    })));
    let (v, _rt) = view_with(m);
    let label = format!("MR !12 created · {}", open_mr().url);
    let sent = click(v.mr_link_line(L).unwrap(), &label);
    assert!(pressed(&sent).starts_with("[OpenLink("), "{sent:?}");
    let sent = click(v.mr_link_line(L).unwrap(), "dismiss");
    assert!(pressed(&sent).contains("DismissMrLink"));
}

#[test]
fn a_running_job_is_said_where_the_link_will_be() {
    let mut m = card_model();
    m.update(model::Msg::ConfirmMr {
        generation: 1,
        yes: true,
    });
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.mr_link_line(L).unwrap());
    assert!(
        ui.find("creating the merge request: commit, push, open…")
            .is_ok()
    );
}

fn card_model() -> model::RepoModel {
    let mut m = on_feature(linear(None));
    m.update(model::Msg::MessageEdited("Why\nit\nmatters\nat all".into()));
    m.update(model::Msg::Primary {
        generation: 1,
        act: model::Primary::CreateMr,
    });
    m
}

#[test]
fn the_card_lists_what_is_committed_and_answers_with_its_generation() {
    let (v, _rt) = view_with(card_model());
    assert!(v.mr_card(L).is_some());
    let mut ui = simulator(v.mr_card(L).unwrap());
    for text in [
        "Create MR for feat/x",
        "pushes the commits already made; nothing is committed",
        "4 uncommitted file(s) stay out of the MR:",
        "letters.txt",
        "src/new.rs",
        "body: Why\nit\nmatters…",
    ] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
    let sent = pressed(&click(v.mr_card(L).unwrap(), "Create MR"));
    assert!(
        sent.contains("ConfirmMr") && sent.contains("generation: 1") && sent.contains("yes: true")
    );
    let sent = pressed(&click(v.mr_card(L).unwrap(), "Cancel"));
    assert!(sent.contains("yes: false"), "{sent}");
}

#[test]
fn the_card_says_the_task_prefix_is_added_by_itself() {
    let (v, _rt) = view_with(card_model());
    let mut ui = simulator(v.mr_card(L).unwrap());
    assert!(ui.find("[ENG-1] is added to the title by itself").is_ok());
    let mut m = on_feature(model::Binding::Orphan);
    m.update(model::Msg::Primary {
        generation: 1,
        act: model::Primary::CreateMr,
    });
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.mr_card(L).unwrap());
    assert!(ui.find("[ENG-1] is added to the title by itself").is_err());
}

#[test]
fn typing_in_the_card_edits_the_title_and_the_base() {
    let mut m = card_model();
    m.update(model::Msg::MrTitle(String::new()));
    m.update(model::Msg::MrBase(String::new()));
    let (v, _rt) = view_with(m);
    for (hint, want) in [
        ("title of the merge request", "MrTitle(\"x\")"),
        ("base of the merge request", "MrBase(\"x\")"),
    ] {
        let mut ui = simulator(v.mr_card(L).unwrap());
        ui.click(hint).unwrap();
        ui.typewrite("x");
        let sent: Vec<_> = ui.into_messages().collect();
        assert!(format!("{sent:?}").contains(want), "{hint}: {sent:?}");
    }
}

#[test]
fn a_card_with_nothing_to_commit_says_it_pushes_what_exists() {
    let mut m = card_model();
    let mut s = (*model::fixtures::at(1)).clone();
    s.staged.clear();
    s.unstaged.clear();
    s.untracked.clear();
    m.update(model::Msg::Escape);
    m.snapshot = Some(Arc::new(s));
    m.update(model::Msg::Primary {
        generation: 1,
        act: model::Primary::CreateMr,
    });
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.mr_card(L).unwrap());
    assert!(
        ui.find("pushes the commits already made; nothing is committed")
            .is_ok()
    );
    assert!(
        ui.find("body: empty").is_err(),
        "the body is the composer's"
    );
    let (none, _rt) = view_with(on_feature(linear(None)));
    assert!(none.mr_card(L).is_none());
}

#[test]
fn a_long_file_list_scrolls_inside_the_card() {
    let mut m = card_model();
    let mut s = (*model::fixtures::at(1)).clone();
    s.untracked = (0..40).map(|i| format!("gen/f{i:02}.txt")).collect();
    m.update(model::Msg::Escape);
    m.snapshot = Some(Arc::new(s));
    m.update(model::Msg::Primary {
        generation: 1,
        act: model::Primary::CreateMr,
    });
    let (v, _rt) = view_with(m);
    let size = iced::Size::new(400.0, 400.0);
    let first =
        iced_test::Simulator::with_size(iced::Settings::default(), size, v.mr_card(L).unwrap())
            .find("gen/f00.txt")
            .unwrap()
            .bounds();
    let sent = crate::testing::scroll(v.mr_card(L).unwrap(), size, first.center());
    assert!(
        sent.iter()
            .any(|m| matches!(m, Msg::Scrolled(List::MrFiles, _))),
        "{sent:?}"
    );
}

#[test]
fn a_tooltip_is_the_kit_tip_box_shown_on_hover_only() {
    let target: Element<'_, Msg> = L.text("delete").into();
    let mut ui = simulator(tip(L, target, "the branch is not merged"));
    assert!(ui.find("delete").is_ok());
    assert!(
        ui.find("the branch is not merged").is_err(),
        "hidden at rest"
    );
    let mut tip_ui = simulator(crate::kit::tip::tip_box::<Msg>(
        L,
        "the branch is not merged".into(),
    ));
    assert!(tip_ui.find("the branch is not merged").is_ok());
}

#[test]
fn a_list_is_at_most_so_many_rows_tall() {
    let near = |a: f32, b: f32| (a - b).abs() < f32::EPSILON;
    assert!(near(rows_px(20.0, 2, 5), 40.0));
    assert!(near(rows_px(20.0, 99, 5), 100.0));
    assert!(near(rows_px(20.0, 0, 5), 0.0));
}

#[test]
fn the_body_preview_keeps_the_first_lines() {
    assert_eq!(body_preview("a\nb\nc"), "a\nb\nc");
    assert_eq!(body_preview("a\nb\nc\nd"), "a\nb\nc…");
    assert_eq!(body_preview(""), "");
}

#[test]
fn the_orphans_section_lists_rows_with_their_state_and_actions() {
    let (v, _rt) = view_with(on_feature(linear(None)));
    let mut ui = simulator(v.orphans_section(L));
    let open = crate::testing::ph(crate::icons::ui::Ui::CaretDown);
    for text in [
        "Orphan branches (2)",
        open.as_str(),
        "old",
        "wip",
        "merged",
        "unmerged",
        "attach to task…",
        "delete",
    ] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
    let label = ui.find("Orphan branches (2)").unwrap().bounds();
    let caret = ui.find(open.as_str()).unwrap().bounds();
    assert!(
        caret.x + caret.width <= label.x,
        "the caret leads the label"
    );
    assert_eq!(orphans_label(2), "Orphan branches (2)");
    let sent = pressed(&click(v.orphans_section(L), "Orphan branches (2)"));
    assert!(sent.contains("ToggleOrphans"), "{sent}");
}

#[test]
fn delete_is_offered_for_merged_rows_only() {
    let (v, _rt) = view_with(on_feature(linear(None)));
    let sent = pressed(&click(v.orphans_section(L), "delete"));
    assert!(
        sent.contains("OrphanDelete") && sent.contains("\"old\""),
        "{sent}"
    );
    assert!(sent.contains("generation: 1"), "{sent}");
    let mut m = on_feature(linear(None));
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    doc.orphans = vec![orphan("wip", false)];
    m.branch_state.branches = Gen::default();
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    assert!(click(v.orphans_section(L), "delete").is_empty(), "disabled");
    assert!(click(v.orphans_section(L), "unmerged").is_empty());
}

#[test]
fn a_row_a_worktree_holds_says_where_and_has_no_delete() {
    let mut m = on_feature(linear(None));
    let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
    let mut held = orphan("mc/fb498ec6", true);
    held.delete_blocked = Some("it is checked out at /r/.monochrome-worktrees/fb498ec6".into());
    held.checked_out = Some(".monochrome-worktrees/fb498ec6".into());
    doc.orphans = vec![held];
    m.branch_state.branches = Gen::default();
    m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.orphans_section(L));
    assert!(
        ui.find("checked out at .monochrome-worktrees/fb498ec6")
            .is_ok(),
        "the row says where"
    );
    assert!(
        ui.find("delete").is_err(),
        "no delete, not even a faint one"
    );
}

#[test]
fn attach_reports_where_it_was_pressed() {
    let (v, _rt) = view_with(on_feature(linear(None)));
    let sent = click(v.orphans_section(L), "attach to task…");
    let model::Msg::OrphanAttach {
        generation,
        branch,
        at,
    } = &sent[0]
    else {
        panic!("{sent:?}");
    };
    assert_eq!((*generation, branch.as_str()), (1, "old"));
    assert!(at.0.is_finite() && at.1.is_finite());
}

#[test]
fn rows_of_older_cards_are_drawn_but_not_actionable() {
    let mut m = on_feature(linear(None));
    m.update(model::Msg::Changed(Arc::new(
        (*model::fixtures::at(2)).clone(),
    )));
    let (v, _rt) = view_with(m);
    assert!(simulator(v.orphans_section(L)).find("old").is_ok());
    assert!(click(v.orphans_section(L), "delete").is_empty());
    assert!(click(v.orphans_section(L), "attach to task…").is_empty());
}

#[test]
fn a_section_says_why_it_has_no_rows() {
    let note = |f: &dyn Fn(&mut model::BranchDoc), text: &str| {
        let mut m = on_feature(linear(None));
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        f(&mut doc);
        m.branch_state.branches = Gen::default();
        m.update(model::Msg::Branches(1, Ok(Arc::new(doc))));
        let (v, _rt) = view_with(m);
        assert!(simulator(v.orphans_section(L)).find(text).is_ok(), "{text}");
    };
    note(&|d| d.orphans.clear(), "no orphan branches");
    note(&|d| d.no_store = true, "no task store");
    note(
        &|d| d.registered = false,
        "project not registered: no tasks to attach to",
    );
    note(
        &|d| d.orphan_error = Some("disk I/O error".into()),
        "the task store cannot be read: disk I/O error",
    );
}

#[test]
fn a_folded_section_is_its_header_and_no_cards_means_nothing() {
    let mut m = on_feature(linear(None));
    m.update(model::Msg::ToggleOrphans);
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.orphans_section(L));
    assert!(ui.find("Orphan branches (2)").is_ok());
    let caret = |g| crate::testing::ph(g);
    assert!(
        ui.find(caret(crate::icons::ui::Ui::CaretRight).as_str())
            .is_ok()
    );
    assert!(
        ui.find(caret(crate::icons::ui::Ui::CaretDown).as_str())
            .is_err()
    );
    assert!(ui.find("old").is_err());
    let (empty, _rt) = view_with(model::RepoModel::default());
    assert!(
        simulator(empty.orphans_section(L))
            .find("Orphan branches")
            .is_err()
    );
}

#[test]
fn the_attach_menu_lists_root_tasks_and_a_row_sends_its_task() {
    let (closed, _rt) = view_with(on_feature(linear(None)));
    assert!(closed.attach_menu_view(L).is_none());
    let mut m = on_feature(linear(None));
    m.update(model::Msg::OrphanAttach {
        generation: 1,
        branch: "old".into(),
        at: (20.0, 30.0),
    });
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.attach_menu_view(L).unwrap());
    assert!(ui.find("[ENG-1] fix the thing").is_ok());
    let sent = click(v.attach_menu_view(L).unwrap(), "[ENG-1] fix the thing");
    assert!(pressed(&sent).contains("AttachPick(Task("), "{sent:?}");
}

fn pump(v: &mut RepoView, start: impl FnOnce(&mut RepoView) -> iced::Task<Msg>) -> Vec<Msg> {
    let mut queue: std::collections::VecDeque<Msg> = crate::testing::drain(start(v)).into();
    let mut seen = Vec::new();
    while let Some(m) = queue.pop_front() {
        seen.push(m.clone());
        assert!(seen.len() < 500, "no quiet point: {:?}", seen.last());
        queue.extend(crate::testing::drain(v.update(m)));
    }
    seen
}

fn real(dir: &std::path::Path) -> (RepoView, tokio::runtime::Runtime, TaskId) {
    use mono_core::domain::{Repo, RepoMeta, Stage, Task, TaskSource};
    use mono_core::store::{Store, repos, tasks};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let db = dir.join("m.db");
    let root = dir.join("repo").canonicalize().unwrap();
    let store = Store::open(&db).unwrap();
    let repo = Repo {
        id: mono_core::domain::RepoId::new(),
        path: root,
        name: "repo".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let task = Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "Rename the flag".into(),
        purpose: String::new(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(store.conn(), &task).unwrap();
    let mut v = RepoView::new(
        repo.id,
        "repo".into(),
        dir.join("repo"),
        Some(db),
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    pump(&mut v, |v| v.boot());
    (v, rt, task.id)
}

#[test]
fn attaching_an_orphan_binds_it_and_the_bus_reloads_the_cards() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt, task) = real(dir.path());
    let doc = v.model.branch_state.branches.get().unwrap().clone();
    assert!(doc.orphans.iter().any(|o| o.branch == "feat" && o.merged));
    assert_eq!(doc.roots.len(), 1);
    let mut rx = v.bus.subscribe();
    let generation = v.model.latest();
    pump(&mut v, |v| {
        v.apply(model::Msg::OrphanAttach {
            generation,
            branch: "feat".into(),
            at: (5.0, 5.0),
        })
    });
    assert!(v.model.branch_state.attach_menu().is_some());
    pump(&mut v, |v| {
        v.apply(model::Msg::AttachPick(model::AttachChoice::Task(task)))
    });
    let doc = v.model.branch_state.branches.get().unwrap().clone();
    assert!(doc.orphans.is_empty(), "{:?}", doc.orphans);
    let card = doc.cards.iter().find(|c| c.name == "feat").unwrap();
    assert!(matches!(&card.binding, model::Binding::Task { stage, .. } if stage == "doing"));
    let event = std::iter::from_fn(|| rx.try_recv().ok())
        .find(|e| matches!(e, Event::TaskChanged(t) if *t == task))
        .unwrap();
    let seen = pump(&mut v, |v| v.on_bus(&event));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::Branches(..))))
    );
    pump(&mut v, |v| v.apply(model::Msg::Attached(Ok(()))));
    let again = pump(&mut v, |v| {
        v.apply(model::Msg::OrphanAttach {
            generation: v.model.latest(),
            branch: "feat".into(),
            at: (5.0, 5.0),
        })
    });
    assert!(again.is_empty() && v.model.branch_state.attach_menu().is_none());
}

#[test]
fn an_unrelated_bus_event_changes_nothing() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt, _) = real(dir.path());
    let seen = pump(&mut v, |v| {
        v.on_bus(&Event::SessionOutput(mono_core::domain::SessionId::new()))
    });
    assert!(seen.is_empty());
}

#[test]
fn a_create_mr_that_cannot_push_ends_as_a_card_and_frees_the_panel() {
    let dir = crate::testing::temp_repo();
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let work = dir.path().join("repo");
    let run = |argv: &[&str]| {
        git.raw(&work, argv, std::time::Duration::from_secs(30))
            .unwrap();
    };
    run(&["switch", "-q", "feat"]);
    crate::testing::put(work.join("feat.txt"), "f\n");
    run(&["add", "feat.txt"]);
    run(&["commit", "-q", "-m", "feat"]);
    let (mut v, _rt, _) = real(dir.path());
    let generation = v.model.latest();
    pump(&mut v, |v| {
        v.apply(model::Msg::Primary {
            generation,
            act: model::Primary::CreateMr,
        })
    });
    assert!(v.model.remote.mr_ask().is_some(), "{:?}", v.model.notice());
    let seen = pump(&mut v, |v| {
        v.apply(model::Msg::ConfirmMr {
            generation,
            yes: true,
        })
    });
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::MrEnd(_))))
    );
    let card = v.model.errors.last().unwrap();
    assert_eq!(card.title, "Create MR failed");
    assert!(card.detail.contains("no origin remote"), "{}", card.detail);
    assert!(work.join("new.txt").exists(), "nothing was committed");
}

#[test]
fn a_link_goes_to_the_desktop_opener_or_says_it_is_missing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::temp_repo();
    let (v, _rt, _) = real(dir.path());
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let opener = bin.join(crate::views::repo::editor::OPENER);
    crate::testing::put(&opener, "#!/bin/sh\nexit 0\n");
    std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755)).unwrap();
    let url = "https://forge.example.com/acme/x/-/merge_requests/12".to_owned();
    let mut v = v.with_search_path(bin.into_os_string());
    let seen = pump(&mut v, |v| v.apply(model::Msg::OpenLink(url.clone())));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::UrlOpened(Ok(()))))),
        "{seen:?}"
    );
    assert!(v.model.errors.is_empty());
    let mut v = v.with_search_path(dir.path().join("empty").into_os_string());
    pump(&mut v, |v| v.apply(model::Msg::OpenLink(url.clone())));
    assert!(
        v.model.errors[0]
            .detail
            .contains(crate::views::repo::editor::OPENER),
        "{:?}",
        v.model.errors
    );
}

#[test]
fn a_task_menu_opened_by_the_keyboard_draws_bottom_right() {
    let mut m = on_feature(linear(None));
    m.update(model::Msg::Pop(model::PopMsg::Toggle));
    m.update(model::Msg::Pop(model::PopMsg::Pick {
        generation: 1,
        pick: model::Pick::CreateTask("fresh".into()),
        at: None,
    }));
    assert_eq!(m.branch_state.attach_menu().and_then(|a| a.at), None);
    let (v, _rt) = view_with(m);
    let mut ui = simulator(v.attach_menu_view(L).unwrap());
    assert!(ui.find("[ENG-1] fix the thing").is_ok());
}
