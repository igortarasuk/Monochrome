use mono_core::domain::TaskId;
use mono_git::ops::OpRequest;

use super::branches::BranchDoc;
use super::panels::STALE;
use super::primary::BUSY;
use super::{BranchState, Effect, ErrorCard, RepoModel};
use crate::widgets::menu::{Item, Key, Nav, Outcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AttachChoice {
    Task(TaskId),
    Note,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AttachMenu {
    pub generation: u64,
    pub branch: String,
    pub at: Option<(f32, f32)>,
    pub create: bool,
    pub from: Option<String>,
}

pub(crate) fn attach_refusal(doc: &BranchDoc) -> Option<&'static str> {
    if doc.no_store {
        Some("no task store: tasks cannot be read")
    } else if !doc.registered {
        Some("register this project to attach its branches")
    } else {
        None
    }
}

impl RepoModel {
    pub(super) fn orphan_attach(
        &mut self,
        generation: u64,
        branch: String,
        at: Option<(f32, f32)>,
    ) -> Vec<Effect> {
        let latest = self.latest();
        let doc = self.branch_state.branches.live(latest).cloned();
        let Some(doc) =
            doc.filter(|d| generation == latest && d.orphans.iter().any(|o| o.branch == branch))
        else {
            self.set_notice(STALE);
            return Vec::new();
        };
        if let Some(why) = attach_refusal(&doc) {
            self.set_notice(why);
            return Vec::new();
        }
        self.menu = None;
        self.menu_nav = Nav::default();
        self.branch_state.attach_menu = Some(AttachMenu {
            generation,
            branch,
            at,
            create: false,
            from: None,
        });
        Vec::new()
    }

    pub(super) fn attach_pick(&mut self, choice: AttachChoice) -> Vec<Effect> {
        let Some(menu) = self.branch_state.attach_menu.take() else {
            return Vec::new();
        };
        self.menu_nav = Nav::default();
        let AttachChoice::Task(task) = choice else {
            return Vec::new();
        };
        if menu.create {
            return self.create_for_task(menu.generation, (menu.branch, menu.from), task);
        }
        let latest = self.latest();
        let still = self.branch_state.branches.live(latest).is_some_and(|d| {
            menu.generation == latest && d.orphans.iter().any(|o| o.branch == menu.branch)
        });
        if !still {
            self.set_notice(STALE);
            return Vec::new();
        }
        vec![Effect::Attach {
            branch: menu.branch,
            task,
        }]
    }

    pub(super) fn attach_key(&mut self, key: Key) -> Vec<Effect> {
        let items = self.branch_state.attach_items();
        match self.menu_nav.key(key, &items) {
            Outcome::Act(choice) => self.attach_pick(choice),
            Outcome::Close => {
                self.branch_state.attach_menu = None;
                self.menu_nav = Nav::default();
                Vec::new()
            }
            Outcome::Stay => Vec::new(),
        }
    }

    pub(super) fn attached(&mut self, r: Result<(), ErrorCard>) -> Vec<Effect> {
        match r {
            Ok(()) => match self.snapshot.clone() {
                Some(snap) => vec![self.branch_state.load_branches(snap)],
                None => Vec::new(),
            },
            Err(card) => {
                self.error(card);
                Vec::new()
            }
        }
    }

    pub(super) fn orphan_delete(&mut self, generation: u64, branch: String) -> Vec<Effect> {
        let latest = self.latest();
        let doc = self.branch_state.branches.live(latest).cloned();
        let row = doc
            .filter(|_| generation == latest)
            .and_then(|d| d.orphans.iter().find(|o| o.branch == branch).cloned());
        let Some(row) = row else {
            self.set_notice(STALE);
            return Vec::new();
        };
        if let Some(why) = &row.delete_blocked {
            self.set_notice(format!("{branch}: {why}"));
            return Vec::new();
        }
        if self.pending.is_some() {
            self.set_notice(BUSY);
            return Vec::new();
        }
        self.op(OpRequest::DeleteMergedBranch {
            name: branch,
            oid: row.oid,
        })
    }

    pub(crate) fn takes_keys(&self) -> bool {
        self.menu.is_some()
            || self.branch_state.attach_menu.is_some()
            || self.explorer.menu.is_some()
            || self.history.menu.is_some()
            || self.changes.changes_menu.is_some()
            || self.branch_state.pop.is_some()
            || self.finding.finder.is_some()
    }
}

impl BranchState {
    pub(crate) fn attach_menu(&self) -> Option<&AttachMenu> {
        self.attach_menu.as_ref()
    }

    pub(crate) fn orphans_open(&self) -> bool {
        !self.orphans_folded
    }

    pub(crate) fn attach_items(&self) -> Vec<Item<AttachChoice, ()>> {
        let Some(doc) = self.branches.get() else {
            return Vec::new();
        };
        let mut items: Vec<_> = doc
            .roots
            .iter()
            .map(|t| Item::act(t.label.clone(), AttachChoice::Task(t.id)))
            .collect();
        if items.is_empty() {
            items.push(
                Item::act("no root tasks", AttachChoice::Note).disabled("create one on the Board"),
            );
        }
        if doc.roots_more > 0 {
            let why = format!("{} older not shown", doc.roots_more);
            items.push(Item::act("more tasks", AttachChoice::Note).disabled(&why));
        }
        items
    }

    pub(super) fn toggle_orphans(&mut self) {
        self.orphans_folded = !self.orphans_folded;
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, branch_doc, kinds, linear, on_feature, orphan};
    use super::super::{Gen, Msg};
    use super::*;
    use std::sync::Arc;

    fn model() -> RepoModel {
        on_feature(linear(None))
    }

    fn open_menu(m: &mut RepoModel, branch: &str) {
        let generation = m.latest();
        let at = (30.0, 40.0);
        let branch = branch.to_owned();
        m.update(Msg::OrphanAttach {
            generation,
            branch,
            at,
        });
    }

    fn root_id(m: &RepoModel) -> TaskId {
        m.branch_state.branches.get().unwrap().roots[0].id
    }

    fn with_doc(m: &mut RepoModel, f: impl FnOnce(&mut BranchDoc)) {
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        f(&mut doc);
        m.branch_state.branches = Gen::default();
        m.update(Msg::Branches(m.latest(), Ok(Arc::new(doc))));
    }

    #[test]
    fn the_section_folds_and_unfolds() {
        let mut m = model();
        assert!(m.branch_state.orphans_open());
        assert!(m.update(Msg::ToggleOrphans).is_empty());
        assert!(!m.branch_state.orphans_open());
        m.update(Msg::ToggleOrphans);
        assert!(m.branch_state.orphans_open());
    }

    #[test]
    fn attach_opens_the_menu_at_the_press() {
        let mut m = model();
        open_menu(&mut m, "old");
        let menu = m.branch_state.attach_menu().unwrap();
        assert_eq!((menu.generation, menu.branch.as_str()), (1, "old"));
        assert_eq!(menu.at, Some((30.0, 40.0)));
        assert!(m.takes_keys());
        assert_eq!(m.notice(), None);
    }

    #[test]
    fn attach_is_refused_for_a_stale_frame_a_vanished_row_or_no_store() {
        let mut m = model();
        let stale = m.update(Msg::OrphanAttach {
            generation: 0,
            branch: "old".into(),
            at: (0.0, 0.0),
        });
        assert!(stale.is_empty() && m.branch_state.attach_menu().is_none());
        assert_eq!(m.notice(), Some(STALE));
        let mut m = model();
        open_menu(&mut m, "gone");
        assert!(m.branch_state.attach_menu().is_none());
        assert_eq!(m.notice(), Some(STALE));
        for (no_store, registered, why) in [
            (true, true, "no task store"),
            (false, false, "register this project"),
        ] {
            let mut m = model();
            with_doc(&mut m, |d| {
                d.no_store = no_store;
                d.registered = registered;
            });
            open_menu(&mut m, "old");
            assert!(m.branch_state.attach_menu().is_none());
            assert!(m.notice().unwrap().contains(why), "{:?}", m.notice());
        }
    }

    #[test]
    fn the_menu_lists_root_tasks_and_says_when_there_are_none_or_more() {
        let mut m = model();
        let items = m.branch_state.attach_items();
        assert_eq!(items.len(), 1);
        assert!(matches!(
            &items[0],
            Item::Act { label, act: AttachChoice::Task(_), enabled: true, .. } if label == "[ENG-1] fix the thing"
        ));
        with_doc(&mut m, |d| {
            d.roots.clear();
            d.roots_more = 4;
        });
        let items = m.branch_state.attach_items();
        assert_eq!(items.len(), 2);
        for (item, label, hint) in [
            (&items[0], "no root tasks", "create one on the Board"),
            (&items[1], "more tasks", "4 older not shown"),
        ] {
            assert!(matches!(
                item,
                Item::Act { label: l, hint: Some(h), enabled: false, act: AttachChoice::Note, .. }
                    if l == label && h == hint
            ));
        }
        m.branch_state.branches = Gen::default();
        assert!(m.branch_state.attach_items().is_empty());
    }

    #[test]
    fn a_chosen_task_attaches_the_row_of_that_snapshot() {
        let mut m = model();
        let task = root_id(&m);
        open_menu(&mut m, "old");
        let fx = m.update(Msg::AttachPick(AttachChoice::Task(task)));
        assert!(m.branch_state.attach_menu().is_none());
        assert_eq!(kinds(&fx), ["attach"]);
        assert!(matches!(
            &fx[0],
            Effect::Attach { branch, task: t } if branch == "old" && *t == task
        ));
    }

    #[test]
    fn a_note_row_or_a_pick_without_a_menu_attaches_nothing() {
        let mut m = model();
        open_menu(&mut m, "old");
        assert!(m.update(Msg::AttachPick(AttachChoice::Note)).is_empty());
        assert!(m.branch_state.attach_menu().is_none());
        let task = root_id(&m);
        assert!(
            m.update(Msg::AttachPick(AttachChoice::Task(task)))
                .is_empty()
        );
        assert_eq!(m.notice(), None);
    }

    #[test]
    fn a_row_that_left_the_cards_is_not_attached() {
        let mut m = model();
        let task = root_id(&m);
        open_menu(&mut m, "old");
        with_doc(&mut m, |d| d.orphans.clear());
        assert!(
            m.update(Msg::AttachPick(AttachChoice::Task(task)))
                .is_empty()
        );
        assert_eq!(m.notice(), Some(STALE));
    }

    #[test]
    fn the_menu_dies_with_its_snapshot() {
        let mut m = model();
        open_menu(&mut m, "old");
        m.update(Msg::Changed(Arc::new((*at(2)).clone())));
        assert!(m.branch_state.attach_menu().is_none());
        assert!(!m.takes_keys());
    }

    #[test]
    fn the_keyboard_walks_the_menu() {
        use crate::widgets::menu::Key;
        let mut m = model();
        let task = root_id(&m);
        open_menu(&mut m, "old");
        assert!(m.update(Msg::MenuKey(Key::Down)).is_empty());
        let fx = m.update(Msg::MenuKey(Key::Enter));
        assert!(matches!(fx.as_slice(), [Effect::Attach { task: t, .. }] if *t == task));
        open_menu(&mut m, "old");
        assert!(m.update(Msg::MenuKey(Key::Esc)).is_empty());
        assert!(m.branch_state.attach_menu().is_none());
        open_menu(&mut m, "old");
        m.update(Msg::MenuHover(vec![0]));
        assert!(m.update(Msg::Escape).is_empty());
        assert!(m.branch_state.attach_menu().is_none());
    }

    #[test]
    fn opening_the_attach_menu_closes_a_segment_picker() {
        let mut m = model();
        m.menu = Some(super::super::Menu {
            seg: super::super::Segment::Indent,
            group: 0,
            rel: "a.rs".into(),
            at: None,
        });
        open_menu(&mut m, "old");
        assert!(m.menu.is_none() && m.branch_state.attach_menu().is_some());
    }

    #[test]
    fn a_finished_attach_reads_the_cards_again_and_a_failure_is_a_card() {
        let mut m = model();
        let fx = m.update(Msg::Attached(Ok(())));
        assert_eq!(kinds(&fx), ["branches"]);
        let card = ErrorCard::plain("Cannot attach the branch", "the task is gone");
        assert!(m.update(Msg::Attached(Err(card.clone()))).is_empty());
        assert_eq!(m.errors, [card]);
        let mut none = RepoModel::default();
        assert!(none.update(Msg::Attached(Ok(()))).is_empty());
    }

    #[test]
    fn a_merged_orphan_is_deleted_with_its_tip() {
        let mut m = model();
        let fx = m.update(Msg::OrphanDelete {
            generation: 1,
            branch: "old".into(),
        });
        assert!(matches!(
            fx.as_slice(),
            [Effect::Op(_, _, OpRequest::DeleteMergedBranch { name, oid })]
                if name == "old" && *oid == "a".repeat(40)
        ));
    }

    #[test]
    fn an_unmerged_orphan_is_refused_with_the_reason() {
        let mut m = model();
        let fx = m.update(Msg::OrphanDelete {
            generation: 1,
            branch: "wip".into(),
        });
        assert!(fx.is_empty());
        assert_eq!(m.notice(), Some("wip: not merged into main"));
    }

    #[test]
    fn a_delete_from_an_old_frame_or_for_a_missing_row_is_refused() {
        for (generation, branch) in [(0, "old"), (1, "gone")] {
            let mut m = model();
            let fx = m.update(Msg::OrphanDelete {
                generation,
                branch: branch.into(),
            });
            assert!(fx.is_empty(), "{branch}");
            assert_eq!(m.notice(), Some(STALE));
        }
        let mut m = model();
        m.update(Msg::Changed(Arc::new((*at(2)).clone())));
        let fx = m.update(Msg::OrphanDelete {
            generation: 1,
            branch: "old".into(),
        });
        assert!(fx.is_empty());
        assert_eq!(m.notice(), Some(STALE));
    }

    #[test]
    fn a_delete_waits_for_the_running_op() {
        let mut m = model();
        m.pending = Some(super::super::panels::Pending {
            op: mono_git::state::Op::Fetch,
            sent: None,
            generation: 1,
            finished: false,
        });
        let fx = m.update(Msg::OrphanDelete {
            generation: 1,
            branch: "old".into(),
        });
        assert!(fx.is_empty());
        assert_eq!(m.notice(), Some(BUSY));
    }

    #[test]
    fn attach_needs_a_store_and_a_registered_project() {
        let mut doc = (*branch_doc(true)).clone();
        assert_eq!(attach_refusal(&doc), None);
        doc.registered = false;
        assert!(attach_refusal(&doc).unwrap().contains("register"));
        doc.no_store = true;
        assert!(attach_refusal(&doc).unwrap().contains("no task store"));
        assert_eq!(doc.orphans[0], orphan("old", true));
    }

    fn read_of(fx: &[Effect]) -> u64 {
        match fx {
            [Effect::LoadBranches(_, read)] => *read,
            other => panic!("one card read: {:?}", kinds(other)),
        }
    }

    fn doc_read(m: &RepoModel, read: u64) -> Arc<BranchDoc> {
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        doc.read = read;
        Arc::new(doc)
    }

    #[test]
    fn task_changes_reload_the_cards_one_at_a_time() {
        let mut m = model();
        let first = read_of(&m.update(Msg::TasksChanged));
        for _ in 0..5 {
            assert!(m.update(Msg::TasksChanged).is_empty());
        }
        let fx = m.update(Msg::Branches(1, Ok(doc_read(&m, first))));
        let second = read_of(&fx);
        assert!(second > first);
        let fx = m.update(Msg::Branches(1, Ok(doc_read(&m, second))));
        assert!(fx.is_empty(), "nothing was asked meanwhile");
        let fx = m.update(Msg::TasksChanged);
        assert_eq!(kinds(&fx), ["branches"], "free again");
        let mut none = RepoModel::default();
        assert!(none.update(Msg::TasksChanged).is_empty());
    }

    #[test]
    fn a_snapshot_read_landing_mid_reload_does_not_end_the_reload() {
        let mut m = model();
        let reload = read_of(&m.update(Msg::TasksChanged));
        assert!(m.update(Msg::TasksChanged).is_empty());
        let fx = m.update(Msg::Branches(1, Ok(doc_read(&m, reload - 1))));
        assert!(fx.is_empty(), "the reload is still running");
        assert!(m.update(Msg::TasksChanged).is_empty(), "still coalesced");
        let fx = m.update(Msg::Branches(1, Ok(doc_read(&m, reload))));
        assert_eq!(kinds(&fx), ["branches"], "the queued reload goes now");
    }

    #[test]
    fn an_older_read_never_replaces_a_newer_one_of_the_same_snapshot() {
        let mut m = model();
        let mut newer = (*doc_read(&m, 7)).clone();
        newer.orphans.clear();
        m.update(Msg::Branches(1, Ok(Arc::new(newer))));
        m.update(Msg::Branches(1, Ok(doc_read(&m, 3))));
        let shown = m.branch_state.branches.get().unwrap();
        assert_eq!(shown.read, 7);
        assert!(shown.orphans.is_empty(), "the older read was dropped");
    }

    #[test]
    fn a_failed_read_ends_the_reload_it_may_have_been() {
        let mut m = model();
        read_of(&m.update(Msg::TasksChanged));
        m.update(Msg::TasksChanged);
        let card = ErrorCard::plain("Cannot read the branches", "boom");
        let fx = m.update(Msg::Branches(1, Err(card)));
        assert_eq!(kinds(&fx), ["branches"]);
    }

    #[test]
    fn a_reload_asked_during_a_policy_mismatch_is_not_lost() {
        let mut m = model();
        let read = read_of(&m.update(Msg::TasksChanged));
        m.update(Msg::TasksChanged);
        let mut doc = (*doc_read(&m, read)).clone();
        doc.policy.remote = Some("elsewhere".into());
        let fx = m.update(Msg::Branches(1, Ok(Arc::new(doc))));
        assert_eq!(kinds(&fx), ["branches", "read-policy"]);
    }
}
