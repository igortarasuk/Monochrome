use std::sync::Arc;

use mono_git::state::Snapshot;

use super::{
    BranchDoc, ChangesState, DiffDoc, DiffKey, Effect, ErrorCard, LogDoc, Policy, RepoModel,
    TreeDoc, explorer,
};

impl RepoModel {
    pub(super) fn opened(
        &mut self,
        snapshot: &Arc<Snapshot>,
        policy: Option<Policy>,
        watch_error: Option<String>,
    ) -> Vec<Effect> {
        if let Some(e) = watch_error {
            self.error(ErrorCard::plain("Watcher did not start", e));
        }
        self.store_policy = policy;
        let mut fx = self.on_snapshot(snapshot);
        fx.extend(self.found_pending());
        fx
    }

    pub(super) fn policy_changed(&self) -> Vec<Effect> {
        if self.snapshot.is_some() {
            vec![Effect::ReadPolicy]
        } else {
            Vec::new()
        }
    }

    pub(super) fn policy_read(&mut self, p: Policy) -> Vec<Effect> {
        if self.store_policy.as_ref() == Some(&p) {
            return Vec::new();
        }
        self.store_policy = Some(p);
        match self.snapshot.clone() {
            Some(snap) => vec![self.branch_state.load_branches(snap)],
            None => Vec::new(),
        }
    }

    pub(super) fn tree_read(&mut self, g: u64, t: Arc<TreeDoc>) -> Vec<Effect> {
        if self.tree.offer(g, self.latest(), t) {
            self.auto_select()
        } else {
            Vec::new()
        }
    }

    pub(super) fn diff_read(
        &mut self,
        g: u64,
        key: DiffKey,
        r: Result<Arc<DiffDoc>, ErrorCard>,
    ) -> Vec<Effect> {
        if self.diff_state.selection.as_ref() != Some(&key) || g < self.latest() {
            return Vec::new();
        }
        match r {
            Ok(d) => {
                if self.diff_state.diff.offer(g, self.latest(), d) {
                    self.diff_state.diff_error = None;
                    return self.diff_state.diff_changed();
                }
            }
            Err(e) => self.diff_state.diff_error = Some((key, e)),
        }
        Vec::new()
    }

    pub(super) fn log_read(&mut self, g: u64, r: Result<Arc<LogDoc>, ErrorCard>) -> Vec<Effect> {
        match r {
            Ok(d) if d.scope != self.history.scope => Vec::new(),
            Ok(d) => {
                if self.log.offer_newer(g, d) {
                    let mut fx = self.refilter();
                    fx.extend(self.reveal_pending());
                    fx.extend(self.auto_select());
                    fx
                } else {
                    Vec::new()
                }
            }
            Err(e) => {
                if g >= self.latest() {
                    self.error(e);
                }
                Vec::new()
            }
        }
    }

    pub(super) fn branches_read(
        &mut self,
        g: u64,
        r: Result<Arc<BranchDoc>, ErrorCard>,
    ) -> Vec<Effect> {
        let again = self.reload_done(r.as_ref().ok().map(|d| d.read));
        match r {
            Ok(d) if self.store_policy.as_ref().is_some_and(|p| *p != d.policy) => {
                let mut fx = again;
                fx.push(Effect::ReadPolicy);
                return fx;
            }
            Ok(d) if d.read < self.branch_state.reload.applied => {}
            Ok(d) => {
                let read = d.read;
                if self.branch_state.branches.offer_newer(g, d) {
                    self.branch_state.reload.applied = read;
                    self.branch_state.pop_rebuild();
                }
            }
            Err(e) if g >= self.latest() => self.error(e),
            Err(_) => {}
        }
        again
    }

    pub(super) fn committed_layer(
        &mut self,
        g: u64,
        layer: Option<mono_git::committed::Committed>,
    ) -> Vec<Effect> {
        let marks = layer
            .as_ref()
            .map(explorer::committed_marks)
            .unwrap_or_default();
        if !self.diff_state.committed.offer_newer(g, Arc::new(layer)) {
            return Vec::new();
        }
        self.diff_state.committed_marks = marks;
        let open: Vec<String> = self.editors.docs.keys().cloned().collect();
        self.committed_reads(open)
    }
}

impl ChangesState {
    pub(super) fn dirty_read(&mut self, g: u64, counts: Option<(u64, u64)>) -> Vec<Effect> {
        match counts {
            Some(c) => {
                self.dirty.offer_newer(g, Arc::new(c));
            }
            None if g >= self.dirty.generation() => self.dirty.clear(),
            None => {}
        }
        Vec::new()
    }
}
