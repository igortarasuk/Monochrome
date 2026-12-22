use std::sync::Arc;

use super::panels::{OpEnd, Pending, STALE};
#[cfg(test)]
use super::popover::PopTab;
use super::primary::BUSY;
use super::stashes::{
    StashDoc, StashEnd, StashJob, StashLine, StashVerb, Stat, push_refusal, stash_lines,
    stash_refusal,
};
use super::{BranchState, Effect, ErrorCard, RepoModel};

impl RepoModel {
    pub(crate) fn stashes_live(&self) -> Option<u64> {
        self.branch_state
            .stashes
            .live(self.latest())
            .map(|_| self.branch_state.stashes.generation())
    }

    pub(crate) fn stash_push_refusal(&self) -> Option<String> {
        let snap = self.snapshot.as_ref()?;
        let untracked = self.branch_state.pop.as_ref().is_some_and(|p| p.untracked);
        push_refusal(snap, &self.allowed(), untracked)
    }

    pub(crate) fn stash_apply_refusal(&self) -> Option<String> {
        stash_refusal(self.snapshot.as_ref()?, &self.allowed())
    }

    pub(super) fn stashes_read(
        &mut self,
        g: u64,
        r: Result<Arc<StashDoc>, ErrorCard>,
    ) -> Vec<Effect> {
        match r {
            Ok(doc) => {
                if self
                    .branch_state
                    .stashes
                    .offer(g, self.latest(), doc.clone())
                {
                    let has = |oid: &String| doc.rows.iter().any(|r| r.oid == *oid);
                    self.branch_state.stats.retain(|oid, _| has(oid));
                    if let Some(p) = &mut self.branch_state.pop {
                        p.expanded.retain(has);
                        let armed = p.drop_armed.clone();
                        if armed.is_some_and(|(i, oid)| {
                            !doc.rows.iter().any(|r| r.index == i && r.oid == oid)
                        }) {
                            p.drop_armed = None;
                        }
                    }
                }
            }
            Err(e) if g >= self.latest() => self.error(e),
            Err(_) => {}
        }
        Vec::new()
    }

    pub(super) fn stash_act(
        &mut self,
        generation: u64,
        index: u32,
        oid: String,
        verb: StashVerb,
    ) -> Vec<Effect> {
        if let Some(p) = &mut self.branch_state.pop {
            p.notice = None;
            if verb != StashVerb::Drop {
                p.drop_armed = None;
            }
        }
        let latest = self.latest();
        let doc = self.branch_state.stashes.live(latest).cloned();
        let there = doc
            .filter(|_| generation == latest)
            .is_some_and(|d| d.rows.iter().any(|r| r.index == index && r.oid == oid));
        if !there {
            self.branch_state.pop_notice_stale();
            return Vec::new();
        }
        if self.pending.is_some() {
            self.branch_state.pop_outcome(BUSY);
            return Vec::new();
        }
        let job = match verb {
            StashVerb::Push => return Vec::new(),
            StashVerb::Drop => {
                let armed = self
                    .branch_state
                    .pop
                    .as_ref()
                    .and_then(|p| p.drop_armed.clone());
                if armed != Some((index, oid.clone())) {
                    if let Some(p) = &mut self.branch_state.pop {
                        p.drop_armed = Some((index, oid));
                    }
                    return Vec::new();
                }
                if let Some(p) = &mut self.branch_state.pop {
                    p.drop_armed = None;
                }
                StashJob::Drop { index, oid }
            }
            StashVerb::Apply | StashVerb::Pop => {
                if let Some(why) = self.stash_apply_refusal() {
                    self.branch_state.pop_outcome(why);
                    return Vec::new();
                }
                if verb == StashVerb::Apply {
                    StashJob::Apply { index, oid }
                } else {
                    StashJob::Pop { index, oid }
                }
            }
        };
        self.start_stash(job)
    }

    pub(super) fn stash_push(&mut self, generation: u64) -> Vec<Effect> {
        if let Some(p) = &mut self.branch_state.pop {
            p.notice = None;
        }
        if generation != self.latest() {
            self.branch_state.pop_notice_stale();
            return Vec::new();
        }
        if self.pending.is_some() {
            self.branch_state.pop_outcome(BUSY);
            return Vec::new();
        }
        if let Some(why) = self.stash_push_refusal() {
            self.branch_state.pop_outcome(why);
            return Vec::new();
        }
        let Some(p) = &self.branch_state.pop else {
            return Vec::new();
        };
        let job = StashJob::Push {
            message: p.message.clone(),
            untracked: p.untracked,
        };
        self.start_stash(job)
    }

    fn start_stash(&mut self, job: StashJob) -> Vec<Effect> {
        self.pending = Some(Pending::stash(self.latest()));
        vec![Effect::Stash(job)]
    }

    pub(super) fn stash_done(&mut self, verb: StashVerb, end: StashEnd) -> Vec<Effect> {
        self.pending = None;
        if let StashEnd::Ended(_, Some(at)) = &end
            && self.latest() < *at
        {
            self.pending = Some(Pending {
                finished: true,
                generation: at - 1,
                ..Pending::stash(0)
            });
        }
        let word = verb.word();
        match end {
            StashEnd::Nothing => self.branch_state.pop_outcome("nothing to stash"),
            StashEnd::Ended(OpEnd::Done | OpEnd::Skipped(_), _) => {
                if let Some(p) = &mut self.branch_state.pop {
                    p.drop_armed = None;
                    if verb == StashVerb::Push {
                        p.message.clear();
                    }
                }
            }
            StashEnd::Ended(OpEnd::Conflicted(n), _) => {
                let text =
                    format!("{word}: stopped on a conflict in {n} file(s); the stash is kept");
                self.branch_state.pop_outcome(text);
            }
            StashEnd::Ended(OpEnd::Stale, _) => self.branch_state.pop_outcome(STALE),
            StashEnd::Ended(OpEnd::Failed(card), _) => {
                let line = card.detail.lines().next().unwrap_or_default();
                self.branch_state
                    .pop_outcome(format!("{word} failed: {line}"));
                self.error(card);
            }
        }
        if self.snapshot.is_some() && !self.no_repo() {
            vec![Effect::LoadStashes(self.latest())]
        } else {
            Vec::new()
        }
    }

    #[cfg(test)]
    pub(crate) fn on_stashes(&self) -> bool {
        self.branch_state
            .pop
            .as_ref()
            .is_some_and(|p| p.tab == PopTab::Stashes)
    }
}

impl BranchState {
    pub(super) fn stash_open(&mut self, oid: &str) -> Vec<Effect> {
        let known = self
            .stashes
            .get()
            .is_some_and(|d| d.rows.iter().any(|r| r.oid == oid));
        if !known {
            self.pop_notice_stale();
            return Vec::new();
        }
        let Some(p) = &mut self.pop else {
            return Vec::new();
        };
        if !p.expanded.remove(oid) {
            p.expanded.insert(oid.to_owned());
            let cached = matches!(self.stats.get(oid), Some(Stat::Ready(_) | Stat::Loading));
            if !cached {
                self.stats.insert(oid.to_owned(), Stat::Loading);
                return vec![Effect::StashStat(oid.to_owned())];
            }
        }
        Vec::new()
    }
}

impl BranchState {
    fn pop_notice_stale(&mut self) {
        self.pop_outcome(STALE);
    }
}

impl BranchState {
    pub(crate) fn stashes(&self) -> Option<&Arc<StashDoc>> {
        self.stashes.get()
    }

    pub(crate) fn stash_lines(&self) -> Vec<StashLine> {
        let (Some(p), Some(doc)) = (&self.pop, self.stashes.get()) else {
            return Vec::new();
        };
        stash_lines(doc, &p.expanded, &self.stats)
    }

    pub(super) fn stat_read(&mut self, oid: String, r: Result<String, ErrorCard>) {
        if self.stats.get(&oid) != Some(&Stat::Loading) {
            return;
        }
        let stat = match r {
            Ok(text) => Stat::Ready(text),
            Err(card) => Stat::Failed(card.detail.lines().next().unwrap_or("failed").to_owned()),
        };
        self.stats.insert(oid, stat);
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, kinds, linear, on_feature, stash_doc};
    use super::super::popover::PopMsg;
    use super::super::{Gen, Msg};
    use super::*;
    use mono_git::state::HeadState;

    fn model() -> RepoModel {
        let mut m = on_feature(linear(None));
        m.update(Msg::Pop(PopMsg::Toggle));
        m.update(Msg::Pop(PopMsg::Stashes(1, Ok(stash_doc()))));
        m
    }

    fn pop(m: &mut RepoModel, msg: PopMsg) -> Vec<Effect> {
        m.update(Msg::Pop(msg))
    }

    fn act(m: &mut RepoModel, generation: u64, verb: StashVerb) -> Vec<Effect> {
        let r = stash_doc().rows[1].clone();
        let (index, oid) = (r.index, r.oid);
        let msg = PopMsg::StashAct {
            generation,
            index,
            oid,
            verb,
        };
        pop(m, msg)
    }

    fn line(m: &RepoModel) -> Option<&str> {
        m.branch_state
            .popover()?
            .notice
            .as_ref()
            .map(|n| n.text.as_str())
    }

    fn job(fx: &[Effect]) -> Option<&StashJob> {
        match fx {
            [Effect::Stash(job)] => Some(job),
            _ => None,
        }
    }

    fn oid1() -> String {
        stash_doc().rows[1].oid.clone()
    }

    #[test]
    fn the_list_is_read_for_the_latest_generation_and_an_older_one_is_dropped() {
        let mut m = model();
        assert_eq!(m.stashes_live(), Some(1));
        assert_eq!(m.branch_state.stashes().unwrap().rows.len(), 2);
        m.update(Msg::Changed(at(2)));
        assert_eq!(m.stashes_live(), None, "drawn, not to act on");
        assert_eq!(m.branch_state.stashes().unwrap().rows.len(), 2);
        let empty = Arc::new(StashDoc::default());
        pop(&mut m, PopMsg::Stashes(1, Ok(empty.clone())));
        assert_eq!(
            m.branch_state.stashes().unwrap().rows.len(),
            2,
            "gen 1 is too old"
        );
        pop(&mut m, PopMsg::Stashes(2, Ok(empty)));
        assert_eq!(
            (
                m.stashes_live(),
                m.branch_state.stashes().unwrap().rows.len()
            ),
            (Some(2), 0)
        );
    }

    #[test]
    fn a_new_generation_reads_the_list_again_only_while_the_popover_is_open() {
        let mut m = model();
        let fx = m.update(Msg::Changed(at(2)));
        assert!(kinds(&fx).contains(&"stashes"));
        pop(&mut m, PopMsg::Close);
        let fx = m.update(Msg::Changed(at(3)));
        assert!(!kinds(&fx).contains(&"stashes"));
        let fx = pop(&mut m, PopMsg::Toggle);
        assert!(matches!(fx.last(), Some(Effect::LoadStashes(3))));
    }

    #[test]
    fn a_failed_read_is_a_card_unless_it_is_for_an_older_generation() {
        let mut m = model();
        m.update(Msg::Changed(at(2)));
        let card = ErrorCard::plain("Cannot read the stashes", "boom");
        pop(&mut m, PopMsg::Stashes(1, Err(card.clone())));
        assert!(m.errors.is_empty());
        pop(&mut m, PopMsg::Stashes(2, Err(card.clone())));
        assert_eq!(m.errors, [card]);
        assert_eq!(
            m.branch_state.stashes().unwrap().rows.len(),
            2,
            "the old list stays drawn"
        );
    }

    #[test]
    fn a_read_drops_what_belonged_to_a_stash_that_is_gone() {
        let mut m = model();
        pop(&mut m, PopMsg::StashOpen(oid1()));
        act(&mut m, 1, StashVerb::Drop);
        assert!(m.branch_state.popover().unwrap().drop_armed.is_some());
        assert_eq!(m.branch_state.stats.len(), 1);
        let one = StashDoc {
            rows: vec![stash_doc().rows[0].clone()],
        };
        m.update(Msg::Changed(at(2)));
        pop(&mut m, PopMsg::Stashes(2, Ok(Arc::new(one))));
        let p = m.branch_state.popover().unwrap();
        assert!(p.drop_armed.is_none() && p.expanded.is_empty());
        assert!(m.branch_state.stats.is_empty());
    }

    #[test]
    fn the_chevron_reads_the_diffstat_once_and_folds() {
        let mut m = model();
        let oid = oid1();
        let fx = pop(&mut m, PopMsg::StashOpen(oid.clone()));
        assert!(matches!(fx.as_slice(), [Effect::StashStat(o)] if *o == oid));
        assert_eq!(m.branch_state.stats[&oid], Stat::Loading);
        assert!(
            m.branch_state.stash_lines().len() == 3,
            "the row, a note, the other row"
        );
        pop(
            &mut m,
            PopMsg::Stat(oid.clone(), Ok(" a.txt | 2 +-\n".into())),
        );
        assert_eq!(
            m.branch_state.stats[&oid],
            Stat::Ready(" a.txt | 2 +-\n".into())
        );
        assert!(pop(&mut m, PopMsg::StashOpen(oid.clone())).is_empty());
        assert!(m.branch_state.popover().unwrap().expanded.is_empty());
        assert!(pop(&mut m, PopMsg::StashOpen(oid.clone())).is_empty());
        assert!(m.branch_state.popover().unwrap().expanded.contains(&oid));
    }

    #[test]
    fn a_failed_diffstat_is_kept_as_a_line_and_read_again_on_the_next_open() {
        let mut m = model();
        let oid = oid1();
        pop(&mut m, PopMsg::StashOpen(oid.clone()));
        let card = ErrorCard::plain("Cannot read the stash", "the stash is gone");
        pop(&mut m, PopMsg::Stat(oid.clone(), Err(card)));
        assert_eq!(
            m.branch_state.stats[&oid],
            Stat::Failed("the stash is gone".into())
        );
        pop(&mut m, PopMsg::StashOpen(oid.clone()));
        let fx = pop(&mut m, PopMsg::StashOpen(oid.clone()));
        assert!(matches!(fx.as_slice(), [Effect::StashStat(_)]));
        pop(&mut m, PopMsg::Stat("f".repeat(40), Ok("x".into())));
        assert!(!m.branch_state.stats.contains_key(&"f".repeat(40)));
        pop(&mut m, PopMsg::Stat(oid.clone(), Ok("late".into())));
        assert_eq!(m.branch_state.stats[&oid], Stat::Ready("late".into()));
        pop(&mut m, PopMsg::Stat(oid.clone(), Ok("later".into())));
        assert_eq!(
            m.branch_state.stats[&oid],
            Stat::Ready("late".into()),
            "read once"
        );
    }

    #[test]
    fn a_chevron_for_an_unknown_stash_says_the_state_changed() {
        let mut m = model();
        assert!(pop(&mut m, PopMsg::StashOpen("f".repeat(40))).is_empty());
        assert_eq!(line(&m), Some(STALE));
        pop(&mut m, PopMsg::Close);
        assert!(pop(&mut m, PopMsg::StashOpen(oid1())).is_empty());
    }

    #[test]
    fn apply_and_pop_carry_the_oid_and_the_index_and_lock() {
        for (verb, want) in [
            (
                StashVerb::Apply,
                StashJob::Apply {
                    index: 1,
                    oid: oid1(),
                },
            ),
            (
                StashVerb::Pop,
                StashJob::Pop {
                    index: 1,
                    oid: oid1(),
                },
            ),
        ] {
            let mut m = model();
            let fx = act(&mut m, 1, verb);
            assert_eq!(job(&fx), Some(&want));
            assert!(m.pending.is_some());
            assert!(act(&mut m, 1, verb).is_empty(), "one at a time");
            assert_eq!(line(&m), Some(BUSY));
        }
    }

    #[test]
    fn drop_asks_once_and_any_other_press_takes_the_question_back() {
        let mut m = model();
        assert!(act(&mut m, 1, StashVerb::Drop).is_empty());
        assert_eq!(
            m.branch_state.popover().unwrap().drop_armed,
            Some((1, oid1()))
        );
        let fx = act(&mut m, 1, StashVerb::Apply);
        assert!(job(&fx).is_some());
        assert!(m.branch_state.popover().unwrap().drop_armed.is_none());
        m.pending = None;
        assert!(act(&mut m, 1, StashVerb::Drop).is_empty());
        let fx = act(&mut m, 1, StashVerb::Drop);
        assert_eq!(
            job(&fx),
            Some(&StashJob::Drop {
                index: 1,
                oid: oid1()
            })
        );
        assert!(m.branch_state.popover().unwrap().drop_armed.is_none());
        m.pending = None;
        let other = PopMsg::StashAct {
            generation: 1,
            index: 0,
            oid: stash_doc().rows[0].oid.clone(),
            verb: StashVerb::Drop,
        };
        assert!(pop(&mut m, other).is_empty());
        assert!(
            act(&mut m, 1, StashVerb::Drop).is_empty(),
            "another row: asks again"
        );
        assert_eq!(
            m.branch_state.popover().unwrap().drop_armed,
            Some((1, oid1()))
        );
        pop(&mut m, PopMsg::Tab(PopTab::Stashes));
        assert!(m.branch_state.popover().unwrap().drop_armed.is_none());
    }

    #[test]
    fn a_press_is_refused_for_an_old_frame_a_moved_index_or_an_unknown_stash() {
        let mut m = model();
        assert!(act(&mut m, 0, StashVerb::Apply).is_empty());
        assert_eq!(line(&m), Some(STALE));
        let wrong_oid = PopMsg::StashAct {
            generation: 1,
            index: 1,
            oid: stash_doc().rows[0].oid.clone(),
            verb: StashVerb::Pop,
        };
        assert!(pop(&mut m, wrong_oid).is_empty());
        let wrong_index = PopMsg::StashAct {
            generation: 1,
            index: 0,
            oid: oid1(),
            verb: StashVerb::Pop,
        };
        assert!(pop(&mut m, wrong_index).is_empty());
        m.update(Msg::Changed(at(2)));
        assert!(act(&mut m, 1, StashVerb::Apply).is_empty());
        assert!(
            act(&mut m, 2, StashVerb::Apply).is_empty(),
            "not read for 2 yet"
        );
        assert!(m.pending.is_none());
        pop(&mut m, PopMsg::Stashes(2, Ok(stash_doc())));
        assert!(act(&mut m, 2, StashVerb::Push).is_empty());
    }

    #[test]
    fn apply_and_pop_say_why_off_a_branch_but_drop_still_works() {
        let mut m = model();
        let mut s = (*at(2)).clone();
        s.head = HeadState::Detached {
            commit: "c0ffee1".into(),
        };
        m.update(Msg::Changed(Arc::new(s)));
        pop(&mut m, PopMsg::Stashes(2, Ok(stash_doc())));
        assert!(act(&mut m, 2, StashVerb::Apply).is_empty());
        let why = line(&m).unwrap().to_owned();
        assert!(why.starts_with("Stash: not while detached"), "{why}");
        assert!(m.stash_apply_refusal().is_some());
        assert!(act(&mut m, 2, StashVerb::Drop).is_empty(), "asks first");
        let fx = act(&mut m, 2, StashVerb::Drop);
        assert!(job(&fx).is_some());
    }

    #[test]
    fn stash_changes_runs_with_the_message_and_toggle_and_only_for_the_latest() {
        let mut m = model();
        pop(&mut m, PopMsg::StashMessage("wip: widget".into()));
        pop(&mut m, PopMsg::StashUntracked(true));
        let fx = pop(&mut m, PopMsg::StashPush { generation: 1 });
        let want = StashJob::Push {
            message: "wip: widget".into(),
            untracked: true,
        };
        assert_eq!(job(&fx), Some(&want));
        assert!(m.pending.is_some());
        assert!(pop(&mut m, PopMsg::StashPush { generation: 1 }).is_empty());
        assert_eq!(line(&m), Some(BUSY));
        m.pending = None;
        assert!(pop(&mut m, PopMsg::StashPush { generation: 0 }).is_empty());
        assert_eq!(line(&m), Some(STALE));
    }

    #[test]
    fn stash_changes_says_why_when_the_work_tree_is_clean_or_new_files_only() {
        let mut m = model();
        let mut s = (*at(2)).clone();
        s.unstaged.clear();
        s.staged.clear();
        s.untracked = vec!["n.txt".into()];
        m.update(Msg::Changed(Arc::new(s)));
        assert!(pop(&mut m, PopMsg::StashPush { generation: 2 }).is_empty());
        assert_eq!(
            line(&m),
            Some("Stash: only new files; tick include untracked")
        );
        assert!(m.stash_push_refusal().is_some());
        pop(&mut m, PopMsg::StashUntracked(true));
        assert_eq!(m.stash_push_refusal(), None);
        let fx = pop(&mut m, PopMsg::StashPush { generation: 2 });
        assert!(job(&fx).is_some());
        let bare = RepoModel::default();
        assert_eq!(bare.stash_push_refusal(), None);
        assert_eq!(bare.stash_apply_refusal(), None);
    }

    #[test]
    fn a_finished_job_unlocks_clears_the_box_and_reads_the_list_again() {
        let mut m = model();
        pop(&mut m, PopMsg::StashMessage("wip".into()));
        pop(&mut m, PopMsg::StashPush { generation: 1 });
        let end = StashEnd::Ended(OpEnd::Done, None);
        let fx = pop(&mut m, PopMsg::StashDone(StashVerb::Push, end));
        assert!(matches!(fx.as_slice(), [Effect::LoadStashes(1)]));
        assert!(m.pending.is_none());
        assert_eq!(m.branch_state.popover().unwrap().message, "");
        assert_eq!(line(&m), None);
        pop(&mut m, PopMsg::StashMessage("keep".into()));
        let end = StashEnd::Ended(OpEnd::Done, None);
        pop(&mut m, PopMsg::StashDone(StashVerb::Apply, end));
        assert_eq!(m.branch_state.popover().unwrap().message, "keep");
    }

    #[test]
    fn the_lock_stays_until_the_snapshot_the_job_made_arrives() {
        let mut m = model();
        act(&mut m, 1, StashVerb::Apply);
        let end = StashEnd::Ended(OpEnd::Done, Some(3));
        pop(&mut m, PopMsg::StashDone(StashVerb::Apply, end));
        assert!(m.pending.is_some(), "generation 3 is not here yet");
        assert!(act(&mut m, 1, StashVerb::Pop).is_empty());
        assert_eq!(line(&m), Some(BUSY));
        m.update(Msg::Changed(at(2)));
        assert!(m.pending.is_some(), "an older snapshot does not unlock");
        m.update(Msg::Changed(at(3)));
        assert!(m.pending.is_none());
        for (latest, at) in [(3, Some(3)), (3, Some(2)), (3, None)] {
            let _ = latest;
            m.pending = Some(Pending::stash(3));
            let end = StashEnd::Ended(OpEnd::Done, at);
            pop(&mut m, PopMsg::StashDone(StashVerb::Drop, end));
            assert!(m.pending.is_none(), "{at:?}");
        }
    }

    #[test]
    fn a_pop_that_conflicts_keeps_the_card_open_with_the_conflict_notice() {
        let mut m = model();
        act(&mut m, 1, StashVerb::Pop);
        let end = StashEnd::Ended(OpEnd::Conflicted(2), None);
        pop(&mut m, PopMsg::StashDone(StashVerb::Pop, end));
        assert!(m.branch_state.popover().is_some() && m.pending.is_none());
        assert_eq!(
            line(&m),
            Some("pop: stopped on a conflict in 2 file(s); the stash is kept")
        );
        m.update(Msg::Changed(at(2)));
        assert!(line(&m).unwrap().contains("conflict"));
        pop(&mut m, PopMsg::StashMessage("x".into()));
        assert!(line(&m).is_some());
        pop(&mut m, PopMsg::Stashes(2, Ok(stash_doc())));
        act(&mut m, 2, StashVerb::Drop);
        assert_eq!(line(&m), None);
    }

    #[test]
    fn nothing_to_stash_a_stale_stack_and_a_failure_each_say_so() {
        let mut m = model();
        pop(
            &mut m,
            PopMsg::StashDone(StashVerb::Push, StashEnd::Nothing),
        );
        assert_eq!(line(&m), Some("nothing to stash"));
        let end = StashEnd::Ended(OpEnd::Stale, None);
        pop(&mut m, PopMsg::StashDone(StashVerb::Drop, end));
        assert_eq!(line(&m), Some(STALE));
        let card = ErrorCard::plain("Stash apply failed", "exit 1: error: would overwrite\nmore");
        let end = StashEnd::Ended(OpEnd::Failed(card.clone()), None);
        pop(&mut m, PopMsg::StashDone(StashVerb::Apply, end));
        assert_eq!(
            line(&m),
            Some("apply failed: exit 1: error: would overwrite")
        );
        assert_eq!(m.errors, [card]);
        assert!(m.branch_state.popover().is_some());
        m.pending = Some(Pending::stash(1));
        pop(&mut m, PopMsg::Close);
        let fx = pop(&mut m, PopMsg::StashDone(StashVerb::Pop, StashEnd::Nothing));
        assert!(m.pending.is_none());
        assert!(matches!(fx.as_slice(), [Effect::LoadStashes(1)]));
        let mut bare = RepoModel::default();
        let end = StashEnd::Ended(OpEnd::Done, None);
        assert!(
            bare.update(Msg::Pop(PopMsg::StashDone(StashVerb::Drop, end)))
                .is_empty()
        );
    }

    #[test]
    fn the_lines_follow_the_popover_and_the_list() {
        let mut m = model();
        assert_eq!(m.branch_state.stash_lines().len(), 2);
        m.branch_state.stashes = Gen::default();
        assert!(m.branch_state.stash_lines().is_empty());
        pop(&mut m, PopMsg::Close);
        assert!(m.branch_state.stash_lines().is_empty());
        assert!(!m.on_stashes());
    }
}
