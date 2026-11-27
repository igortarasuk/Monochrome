use std::collections::HashSet;
use std::hash::Hash;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Node<Id> {
    pub id: Id,
    pub label: String,
    pub children: Vec<Node<Id>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row<Id> {
    pub id: Id,
    pub label: String,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
}

#[derive(Clone, Debug)]
pub struct Expanded<Id>(HashSet<Id>);

impl<Id> Default for Expanded<Id> {
    fn default() -> Self {
        Self(HashSet::new())
    }
}

impl<Id: Eq + Hash> Expanded<Id> {
    pub fn contains(&self, id: &Id) -> bool {
        self.0.contains(id)
    }

    pub fn toggle(&mut self, id: Id) {
        if !self.0.remove(&id) {
            self.0.insert(id);
        }
    }
}

impl<Id: Eq + Hash> FromIterator<Id> for Expanded<Id> {
    fn from_iter<I: IntoIterator<Item = Id>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

pub fn flatten<Id: Clone + Eq + Hash>(roots: &[Node<Id>], expanded: &Expanded<Id>) -> Vec<Row<Id>> {
    fn walk<Id: Clone + Eq + Hash>(
        nodes: &[Node<Id>],
        depth: usize,
        expanded: &Expanded<Id>,
        out: &mut Vec<Row<Id>>,
    ) {
        for node in nodes {
            let open = !node.children.is_empty() && expanded.contains(&node.id);
            out.push(Row {
                id: node.id.clone(),
                label: node.label.clone(),
                depth,
                has_children: !node.children.is_empty(),
                expanded: open,
            });
            if open {
                walk(&node.children, depth + 1, expanded, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(roots, 0, expanded, &mut out);
    out
}

pub(crate) const INDENT: f32 = 16.0;

pub fn strong_guide(depths: &[usize], selected: Option<usize>) -> Option<(usize, Range<usize>)> {
    let s = selected?;
    let depth = *depths.get(s)?;
    let level = depth.checked_sub(1)?;
    let parent = depths[..s].iter().rposition(|d| *d == level)?;
    let end = depths[parent + 1..]
        .iter()
        .position(|d| *d <= level)
        .map_or(depths.len(), |n| parent + 1 + n);
    Some((level, parent + 1..end))
}

pub fn disclosure<Id>(r: &Row<Id>) -> &'static str {
    match (r.has_children, r.expanded) {
        (false, _) => " ",
        (true, false) => "▸",
        (true, true) => "▾",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u32, children: Vec<Node<u32>>) -> Node<u32> {
        Node {
            id,
            label: format!("n{id}"),
            children,
        }
    }

    fn forest() -> Vec<Node<u32>> {
        vec![
            node(1, vec![node(2, vec![node(3, vec![])]), node(4, vec![])]),
            node(5, vec![]),
        ]
    }

    fn ids(rows: &[Row<u32>]) -> Vec<(u32, usize)> {
        rows.iter().map(|r| (r.id, r.depth)).collect()
    }

    #[test]
    fn collapsed_tree_shows_roots_only() {
        let rows = flatten(&forest(), &Expanded::default());
        assert_eq!(ids(&rows), vec![(1, 0), (5, 0)]);
        assert!(rows[0].has_children && !rows[0].expanded);
        assert!(!rows[1].has_children);
    }

    #[test]
    fn expanding_descends_one_level_at_a_time() {
        let mut open = Expanded::default();
        open.toggle(1);
        assert_eq!(
            ids(&flatten(&forest(), &open)),
            vec![(1, 0), (2, 1), (4, 1), (5, 0)]
        );
        open.toggle(2);
        assert_eq!(
            ids(&flatten(&forest(), &open)),
            vec![(1, 0), (2, 1), (3, 2), (4, 1), (5, 0)]
        );
    }

    #[test]
    fn collapsed_parent_hides_expanded_children() {
        let mut open = Expanded::default();
        open.toggle(2);
        assert_eq!(ids(&flatten(&forest(), &open)), vec![(1, 0), (5, 0)]);
        open.toggle(1);
        open.toggle(1);
        assert!(!open.contains(&1) && open.contains(&2));
    }

    #[test]
    fn leaf_in_expand_state_is_not_marked_expanded() {
        let mut open = Expanded::default();
        open.toggle(5);
        let rows = flatten(&forest(), &open);
        assert!(!rows[1].expanded);
    }

    #[test]
    fn the_strong_guide_spans_the_selected_rows_siblings() {
        let depths = [0, 1, 2, 2, 1, 0];
        assert_eq!(strong_guide(&depths, Some(2)), Some((1, 2..4)));
        assert_eq!(strong_guide(&depths, Some(3)), Some((1, 2..4)));
        assert_eq!(strong_guide(&depths, Some(4)), Some((0, 1..5)));
        assert_eq!(strong_guide(&depths, Some(0)), None, "a root row");
        assert_eq!(strong_guide(&depths, None), None);
        assert_eq!(strong_guide(&depths, Some(9)), None);
        assert_eq!(
            strong_guide(&[0, 1, 1], Some(2)),
            Some((0, 1..3)),
            "to the end"
        );
    }

    #[test]
    fn the_disclosure_glyph_marks_a_leaf_a_closed_and_an_open_branch() {
        let mut r = Row {
            id: 1_u32,
            label: "n1".into(),
            depth: 0,
            has_children: false,
            expanded: false,
        };
        assert_eq!(disclosure(&r), " ");
        r.has_children = true;
        assert_eq!(disclosure(&r), "▸");
        r.expanded = true;
        assert_eq!(disclosure(&r), "▾");
    }
}
