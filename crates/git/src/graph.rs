use crate::parse::log::Commit;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub parent_row: Option<usize>,
    pub lane: usize,
    pub colour_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lane {
    pub lane: usize,
    pub colour_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub lane: usize,
    pub colour_index: usize,
    pub tip: bool,
    pub through: Vec<Lane>,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graph {
    pub rows: Vec<Row>,
    pub lane_count: usize,
}

#[derive(Clone, Copy)]
struct Waiting<'a> {
    id: &'a str,
    colour: usize,
}

fn first_free(lanes: &mut Vec<Option<Waiting<'_>>>) -> usize {
    match lanes.iter().position(Option::is_none) {
        Some(i) => i,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

pub fn layout(commits: &[Commit]) -> Graph {
    let mut index: HashMap<&str, usize> = HashMap::with_capacity(commits.len());
    for (i, c) in commits.iter().enumerate() {
        index.entry(c.id.as_str()).or_insert(i);
    }
    let mut lanes: Vec<Option<Waiting<'_>>> = Vec::new();
    let mut next_colour = 0usize;
    let mut lane_count = 0usize;
    let mut rows = Vec::with_capacity(commits.len());

    for c in commits {
        let id = c.id.as_str();
        let waiting: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, w)| w.is_some_and(|w| w.id == id))
            .map(|(i, _)| i)
            .collect();
        let tip = waiting.is_empty();
        let (lane, colour) = match waiting.first() {
            Some(&l) => (l, lanes[l].map_or(0, |w| w.colour)),
            None => {
                let l = first_free(&mut lanes);
                next_colour += 1;
                (l, next_colour - 1)
            }
        };
        let through: Vec<Lane> = lanes
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                w.filter(|w| w.id != id).map(|w| Lane {
                    lane: i,
                    colour_index: w.colour,
                })
            })
            .collect();

        let mut free_after: Vec<usize> = waiting.clone();
        let mut edges = Vec::with_capacity(c.parents.len());
        let mut claimed = false;
        for p in &c.parents {
            let pid = p.as_str();
            let row_of = index.get(pid).copied();
            if row_of.is_some_and(|r| r <= rows.len()) {
                continue;
            }
            let existing = lanes.iter().position(|w| w.is_some_and(|w| w.id == pid));
            let (pl, pc) = match existing {
                Some(l) => (l, lanes[l].map_or(0, |w| w.colour)),
                None if !claimed => {
                    claimed = true;
                    (lane, colour)
                }
                None => {
                    let l = first_free(&mut lanes);
                    next_colour += 1;
                    (l, next_colour - 1)
                }
            };
            if existing.is_none() {
                lanes[pl] = Some(Waiting {
                    id: pid,
                    colour: pc,
                });
            } else if !claimed && lanes[lane].is_some_and(|w| w.id == id) {
                lanes[lane] = None;
            }
            edges.push(Edge {
                parent_row: row_of,
                lane: pl,
                colour_index: pc,
            });
        }
        if claimed {
            free_after.retain(|&l| l != lane);
        }
        for l in free_after {
            lanes[l] = None;
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        lane_count = lane_count.max(lanes.len()).max(lane + 1);
        rows.push(Row {
            lane,
            colour_index: colour,
            tip,
            through,
            edges,
        });
    }
    Graph { rows, lane_count }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::log::parse_log;
    use std::collections::BTreeSet;
    use time::OffsetDateTime;

    fn c(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: id.into(),
            parents: parents.iter().map(|p| (*p).into()).collect(),
            author: "a".into(),
            time: OffsetDateTime::UNIX_EPOCH,
            subject: String::new(),
            refs: Vec::new(),
        }
    }

    fn lanes_of(g: &Graph) -> Vec<usize> {
        g.rows.iter().map(|r| r.lane).collect()
    }

    fn above(r: &Row) -> BTreeSet<usize> {
        let mut s: BTreeSet<usize> = r.through.iter().map(|l| l.lane).collect();
        if !r.tip {
            s.insert(r.lane);
        }
        s
    }

    fn below(r: &Row) -> BTreeSet<usize> {
        let mut s: BTreeSet<usize> = r.through.iter().map(|l| l.lane).collect();
        s.extend(r.edges.iter().map(|e| e.lane));
        s
    }

    fn assert_consistent(g: &Graph) {
        let n = g.rows.len();
        for (i, r) in g.rows.iter().enumerate() {
            let mut seen = BTreeSet::new();
            seen.insert(r.lane);
            for l in &r.through {
                assert!(seen.insert(l.lane), "row {i}: lane {} held twice", l.lane);
            }
            assert!(r.lane < g.lane_count);
            if let Some(next) = g.rows.get(i + 1) {
                assert_eq!(below(r), above(next), "row {i} -> {}", i + 1);
            }
            for e in &r.edges {
                let through = Lane {
                    lane: e.lane,
                    colour_index: e.colour_index,
                };
                let end = match e.parent_row {
                    Some(p) => {
                        assert!(p > i, "row {i}: edge goes up to {p}");
                        assert_eq!(g.rows[p].lane, e.lane, "row {i} -> {p}");
                        assert_eq!(g.rows[p].colour_index, e.colour_index);
                        assert!(!g.rows[p].tip);
                        p
                    }
                    None => n,
                };
                for (k, row) in g.rows.iter().enumerate().take(end).skip(i + 1) {
                    assert!(row.through.contains(&through), "row {i}: edge lost at {k}");
                }
            }
        }
    }

    #[test]
    fn empty() {
        assert_eq!(layout(&[]), Graph::default());
    }

    #[test]
    fn linear() {
        let g = layout(&[c("c", &["b"]), c("b", &["a"]), c("a", &[])]);
        assert_eq!(lanes_of(&g), [0, 0, 0]);
        assert_eq!(g.lane_count, 1);
        assert!(g.rows[0].tip && !g.rows[1].tip);
        assert_eq!(g.rows[0].edges[0].parent_row, Some(1));
        assert!(g.rows[2].edges.is_empty());
        assert_consistent(&g);
    }

    #[test]
    fn one_merge_reuses_lane() {
        let g = layout(&[
            c("m", &["b", "f"]),
            c("b", &["a"]),
            c("f", &["a"]),
            c("a", &[]),
        ]);
        assert_eq!(lanes_of(&g), [0, 0, 1, 0]);
        assert_eq!(g.rows[0].edges[1].lane, 1);
        assert_eq!(
            g.rows[1].through,
            [Lane {
                lane: 1,
                colour_index: 1
            }]
        );
        assert_eq!(g.rows[2].edges[0].lane, 0);
        assert_eq!(g.lane_count, 2);
        assert_consistent(&g);

        let g = layout(&[
            c("m", &["b", "f"]),
            c("f", &["b"]),
            c("b", &["x", "g"]),
            c("g", &["x"]),
            c("x", &[]),
        ]);
        assert_eq!(g.lane_count, 2);
        assert_eq!(g.rows[2].edges[1].lane, 1);
        assert_consistent(&g);
    }

    #[test]
    fn octopus() {
        let g = layout(&[
            c("m", &["a", "b", "d"]),
            c("a", &["r"]),
            c("b", &["r"]),
            c("d", &["r"]),
            c("r", &[]),
        ]);
        let lanes: Vec<usize> = g.rows[0].edges.iter().map(|e| e.lane).collect();
        assert_eq!(lanes, [0, 1, 2]);
        assert_eq!(lanes_of(&g), [0, 0, 1, 2, 0]);
        assert!(g.rows[2].edges[0].lane == 0 && g.rows[3].edges[0].lane == 0);
        assert_eq!(g.lane_count, 3);
        assert_consistent(&g);
    }

    #[test]
    fn two_parallel_branches() {
        let g = layout(&[
            c("x2", &["x1"]),
            c("y2", &["y1"]),
            c("x1", &["r"]),
            c("y1", &["r"]),
            c("r", &[]),
        ]);
        assert_eq!(lanes_of(&g), [0, 1, 0, 1, 0]);
        assert_eq!(g.lane_count, 2);
        assert_ne!(g.rows[0].colour_index, g.rows[1].colour_index);
        assert_eq!(g.rows[0].colour_index, g.rows[2].colour_index);
        assert_consistent(&g);
    }

    #[test]
    fn out_of_order_parent_gets_no_edge() {
        let g = layout(&[c("x", &["r"]), c("p", &["r"]), c("y", &["p"]), c("r", &[])]);
        assert!(g.rows[2].edges.is_empty());
        assert!(g.rows[3].through.is_empty());
        assert_consistent(&g);
    }

    #[test]
    fn duplicate_id_first_wins() {
        let g = layout(&[c("x", &["b"]), c("b", &[]), c("b", &[])]);
        assert_eq!(g.rows[0].edges[0].parent_row, Some(1));
        assert!(g.rows[2].tip);
        assert_consistent(&g);
    }

    #[test]
    fn released_lane_is_reused_by_second_parent() {
        let g = layout(&[
            c("s", &["a"]),
            c("m", &["a", "f"]),
            c("f", &["a"]),
            c("a", &[]),
        ]);
        assert_eq!(g.rows[1].lane, 1);
        assert_eq!(g.rows[1].edges[0].lane, 0);
        assert_eq!(g.rows[1].edges[1].lane, 1);
        assert_eq!(g.lane_count, 2);
        assert_consistent(&g);
    }

    #[test]
    fn missing_parent_runs_off_bottom() {
        let g = layout(&[c("b", &["gone"]), c("c", &["gone2"]), c("a", &[])]);
        assert_eq!(g.rows[0].edges[0].parent_row, None);
        assert_eq!(g.rows[1].through.len(), 1);
        assert_eq!(g.rows[2].through.len(), 2);
        assert_consistent(&g);
    }

    #[test]
    fn fixture_log() {
        let raw = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/git/log.txt"
        ))
        .unwrap();
        let commits = parse_log(&raw).unwrap();
        assert_eq!(commits.len(), 50);
        let g = layout(&commits);
        assert_eq!(g.rows.len(), 50);
        assert!(commits.iter().any(|c| c.parents.len() == 4));
        assert_consistent(&g);
    }

    #[test]
    fn five_thousand_commits_finish() {
        let commits = synthetic(5_000);
        let g = layout(&commits);
        assert_eq!(g.rows.len(), 5_000);
        assert_consistent(&g);
    }

    fn synthetic(n: usize) -> Vec<Commit> {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        let mut out: Vec<Commit> = vec![c("c0", &[])];
        let mut heads = vec![0usize];
        for i in 1..n {
            let k = rnd(heads.len());
            let id = format!("c{i}");
            let roll = rnd(10);
            if roll == 0 {
                out.push(c(&id, &[&format!("c{}", heads[k])]));
                heads.push(i);
            } else if roll == 1 && heads.len() > 1 {
                let j = (k + 1 + rnd(heads.len() - 1)) % heads.len();
                out.push(c(
                    &id,
                    &[&format!("c{}", heads[k]), &format!("c{}", heads[j])],
                ));
                heads[k] = i;
                heads.swap_remove(j);
            } else {
                out.push(c(&id, &[&format!("c{}", heads[k])]));
                heads[k] = i;
            }
        }
        out.reverse();
        out
    }
}
