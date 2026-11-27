use std::collections::{HashMap, HashSet};

use mono_core::domain::TaskId;

use super::doc::BoardDoc;
use crate::widgets::tree::{Expanded, Row, flatten};

pub(crate) const MAX_LANES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Edge {
    pub(crate) blocker: usize,
    pub(crate) blocked: usize,
    pub(crate) lane: usize,
}

impl Edge {
    fn top(&self) -> usize {
        self.blocker.min(self.blocked)
    }

    fn bottom(&self) -> usize {
        self.blocker.max(self.blocked)
    }

    pub(crate) fn touches(&self, ix: usize) -> bool {
        self.blocker == ix || self.blocked == ix
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Blocker,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seg {
    pub(crate) edge: usize,
    pub(crate) lane: usize,
    pub(crate) up: bool,
    pub(crate) down: bool,
    pub(crate) end: Option<End>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Layout {
    pub(crate) rows: Vec<Row<TaskId>>,
    pub(crate) edges: Vec<Edge>,
}

impl Layout {
    pub(crate) fn lanes(&self) -> usize {
        self.edges
            .iter()
            .map(|e| e.lane + 1)
            .max()
            .unwrap_or(0)
            .min(MAX_LANES)
    }

    pub(crate) fn row_of(&self, id: &TaskId) -> Option<usize> {
        self.rows.iter().position(|r| r.id == *id)
    }
}

pub(crate) fn layout(doc: &BoardDoc, expanded: &Expanded<TaskId>) -> Layout {
    let rows = flatten(&doc.forest, expanded);
    let edges = edges(&rows, doc);
    Layout { rows, edges }
}

pub(crate) fn edges(rows: &[Row<TaskId>], doc: &BoardDoc) -> Vec<Edge> {
    let index: HashMap<TaskId, usize> = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
    let mut seen = HashSet::new();
    let mut out: Vec<Edge> = Vec::new();
    for (ix, r) in rows.iter().enumerate() {
        let Some(t) = doc.task(&r.id) else { continue };
        for b in &t.task.blocked_by {
            if let Some(&bi) = index.get(b)
                && bi != ix
                && seen.insert((bi, ix))
            {
                out.push(Edge {
                    blocker: bi,
                    blocked: ix,
                    lane: 0,
                });
            }
        }
    }
    out.sort_by_key(|e| (e.top(), e.bottom()));
    let mut ends: Vec<usize> = Vec::new();
    for e in &mut out {
        let lane = if let Some(l) = ends.iter().position(|end| *end < e.top()) {
            l
        } else {
            ends.push(0);
            ends.len() - 1
        };
        ends[lane] = e.bottom();
        e.lane = lane;
    }
    out
}

pub(crate) fn cell(edges: &[Edge], ix: usize) -> Vec<Seg> {
    edges
        .iter()
        .enumerate()
        .filter(|(_, e)| e.top() <= ix && ix <= e.bottom())
        .map(|(n, e)| {
            let end = if e.blocker == ix {
                Some(End::Blocker)
            } else if e.blocked == ix {
                Some(End::Blocked)
            } else {
                None
            };
            Seg {
                edge: n,
                lane: e.lane.min(MAX_LANES - 1),
                up: ix > e.top(),
                down: ix < e.bottom(),
                end,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::doc::{build, tests::task};
    use super::*;
    use mono_core::domain::Task;

    fn blocked(mut t: Task, by: &[&Task]) -> Task {
        t.blocked_by = by.iter().map(|b| b.id).collect();
        t
    }

    fn pairs(l: &Layout) -> Vec<(usize, usize, usize)> {
        l.edges
            .iter()
            .map(|e| (e.blocker, e.blocked, e.lane))
            .collect()
    }

    #[test]
    fn edges_join_visible_rows_in_the_first_free_lane() {
        let a = task("a", None);
        let b = task("b", None);
        let c = blocked(task("c", None), &[&a]);
        let d = blocked(task("d", None), &[&b, &c]);
        let doc = build(vec![a, b, c, d], vec![], vec![]);
        let l = layout(&doc, &Expanded::default());
        assert_eq!(pairs(&l), vec![(0, 2, 0), (1, 3, 1), (2, 3, 2)]);
        assert_eq!(l.lanes(), 3);
    }

    #[test]
    fn a_lane_is_reused_once_its_edge_has_ended() {
        let a = task("a", None);
        let b = blocked(task("b", None), &[&a]);
        let c = task("c", None);
        let d = blocked(task("d", None), &[&c]);
        let doc = build(vec![a, b, c, d], vec![], vec![]);
        let l = layout(&doc, &Expanded::default());
        assert_eq!(pairs(&l), vec![(0, 1, 0), (2, 3, 0)]);
        assert_eq!(l.lanes(), 1);
    }

    #[test]
    fn hidden_ends_duplicates_and_self_edges_give_nothing() {
        let p = task("p", None);
        let kid = task("kid", Some(p.id));
        let mut me = blocked(task("me", None), &[&kid]);
        me.blocked_by.push(me.id);
        let twice = blocked(task("twice", None), &[&p, &p]);
        let doc = build(vec![p.clone(), kid.clone(), me, twice], vec![], vec![]);
        let closed = layout(&doc, &Expanded::default());
        assert_eq!(pairs(&closed), vec![(0, 2, 0)], "kid is folded away");
        let open: Expanded<TaskId> = [p.id].into_iter().collect();
        let l = layout(&doc, &open);
        assert_eq!(l.row_of(&kid.id), Some(1));
        assert_eq!(pairs(&l), vec![(0, 3, 0), (1, 2, 1)]);
        assert!(l.row_of(&TaskId::new()).is_none());
        assert_eq!(Layout::default().lanes(), 0);
    }

    #[test]
    fn an_edge_below_its_blocker_goes_up_too() {
        let late = task("late", None);
        let mut first = task("first", None);
        let blocker = task("blocker", None);
        first.blocked_by = vec![blocker.id];
        let doc = build(vec![late, first, blocker], vec![], vec![]);
        let l = layout(&doc, &Expanded::default());
        assert_eq!(pairs(&l), vec![(2, 1, 0)]);
        let segs = cell(&l.edges, 1);
        assert_eq!(segs[0].end, Some(End::Blocked));
        assert!(segs[0].down && !segs[0].up);
        assert_eq!(cell(&l.edges, 2)[0].end, Some(End::Blocker));
        assert!(cell(&l.edges, 0).is_empty());
        assert!(l.edges[0].touches(2) && !l.edges[0].touches(0));
    }

    #[test]
    fn cells_draw_through_lines_and_cap_the_lane() {
        let edges: Vec<Edge> = (0..6)
            .map(|lane| Edge {
                blocker: 0,
                blocked: 9,
                lane,
            })
            .collect();
        let mid = cell(&edges, 4);
        assert_eq!(mid.len(), 6);
        assert!(mid.iter().all(|s| s.up && s.down && s.end.is_none()));
        assert_eq!(mid[5].lane, MAX_LANES - 1);
        assert_eq!(mid[5].edge, 5);
        let top = cell(&edges, 0);
        assert!(top.iter().all(|s| !s.up && s.down));
        let bottom = cell(&edges, 9);
        assert!(bottom.iter().all(|s| s.up && !s.down));
        assert!(cell(&edges, 10).is_empty());
    }
}
