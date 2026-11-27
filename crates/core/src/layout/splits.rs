use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Axis {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group<T> {
    pub id: u32,
    pub tabs: Vec<T>,
    pub active: usize,
}

impl<T: PartialEq> Group<T> {
    pub fn active_tab(&self) -> Option<&T> {
        self.tabs.get(self.active)
    }

    fn remove(&mut self, ix: usize) -> Option<T> {
        if ix >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(ix);
        if ix < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(tab)
    }

    fn add(&mut self, tab: T) {
        if let Some(ix) = self.tabs.iter().position(|t| *t == tab) {
            self.active = ix;
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node<T> {
    Leaf(Group<T>),
    Split {
        id: u32,
        axis: Axis,
        ratio: f32,
        first: Box<Node<T>>,
        second: Box<Node<T>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Splits<T> {
    root: Node<T>,
    focus: u32,
    next_id: u32,
}

impl<T> Default for Splits<T> {
    fn default() -> Self {
        Self {
            root: Node::Leaf(Group {
                id: 0,
                tabs: Vec::new(),
                active: 0,
            }),
            focus: 0,
            next_id: 1,
        }
    }
}

pub fn ratio_at(first_px: f32, total_px: f32, min_px: f32) -> f32 {
    if total_px <= 2.0 * min_px || total_px.is_nan() || !first_px.is_finite() {
        return 0.5;
    }
    first_px.clamp(min_px, total_px - min_px) / total_px
}

impl<T: Clone + PartialEq> Splits<T> {
    pub fn root(&self) -> &Node<T> {
        &self.root
    }

    pub fn focus(&self) -> u32 {
        self.focus
    }

    pub fn groups(&self) -> Vec<&Group<T>> {
        fn walk<'a, T>(n: &'a Node<T>, out: &mut Vec<&'a Group<T>>) {
            match n {
                Node::Leaf(g) => out.push(g),
                Node::Split { first, second, .. } => {
                    walk(first, out);
                    walk(second, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    pub fn group(&self, id: u32) -> Option<&Group<T>> {
        self.groups().into_iter().find(|g| g.id == id)
    }

    fn group_mut(&mut self, id: u32) -> Option<&mut Group<T>> {
        fn walk<T>(n: &mut Node<T>, id: u32) -> Option<&mut Group<T>> {
            match n {
                Node::Leaf(g) => (g.id == id).then_some(g),
                Node::Split { first, second, .. } => walk(first, id).or_else(|| walk(second, id)),
            }
        }
        walk(&mut self.root, id)
    }

    pub fn focused(&self) -> &Group<T> {
        let groups = self.groups();
        let at = groups.iter().position(|g| g.id == self.focus).unwrap_or(0);
        groups[at]
    }

    pub fn set_focus(&mut self, id: u32) -> bool {
        let known = self.group(id).is_some();
        if known {
            self.focus = id;
        }
        known
    }

    pub fn find(&self, tab: &T) -> Option<u32> {
        if self.focused().tabs.contains(tab) {
            return Some(self.focus);
        }
        self.groups()
            .into_iter()
            .find(|g| g.tabs.contains(tab))
            .map(|g| g.id)
    }

    pub fn open(&mut self, tab: T) -> bool {
        let found = self.find(&tab);
        let id = found.unwrap_or(self.focus);
        self.focus = id;
        if let Some(g) = self.group_mut(id) {
            g.add(tab);
        }
        found.is_none()
    }

    pub fn activate(&mut self, id: u32, ix: usize) -> bool {
        match self.group_mut(id) {
            Some(g) if ix < g.tabs.len() => {
                g.active = ix;
                self.focus = id;
                true
            }
            _ => false,
        }
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn replace_leaf(&mut self, id: u32, f: impl FnOnce(Group<T>) -> Node<T>) {
        fn walk<T>(n: &mut Node<T>, id: u32, f: &mut Option<impl FnOnce(Group<T>) -> Node<T>>) {
            match n {
                Node::Leaf(g) if g.id == id => {
                    if let Some(f) = f.take() {
                        let old = std::mem::replace(
                            n,
                            Node::Leaf(Group {
                                id: u32::MAX,
                                tabs: Vec::new(),
                                active: 0,
                            }),
                        );
                        if let Node::Leaf(g) = old {
                            *n = f(g);
                        }
                    }
                }
                Node::Leaf(_) => {}
                Node::Split { first, second, .. } => {
                    walk(first, id, f);
                    walk(second, id, f);
                }
            }
        }
        walk(&mut self.root, id, &mut Some(f));
    }

    fn split_group(&mut self, id: u32, axis: Axis, after: bool, tabs: Vec<T>) -> Option<u32> {
        self.group(id)?;
        let new = self.new_id();
        let split = self.new_id();
        self.replace_leaf(id, |g| {
            let fresh = Node::Leaf(Group {
                id: new,
                tabs,
                active: 0,
            });
            let (first, second) = if after {
                (Node::Leaf(g), fresh)
            } else {
                (fresh, Node::Leaf(g))
            };
            Node::Split {
                id: split,
                axis,
                ratio: 0.5,
                first: Box::new(first),
                second: Box::new(second),
            }
        });
        self.focus = new;
        Some(new)
    }

    pub fn split(&mut self, axis: Axis) -> u32 {
        let tabs: Vec<T> = self.focused().active_tab().cloned().into_iter().collect();
        self.split_group(self.focus, axis, true, tabs)
            .unwrap_or(self.focus)
    }

    pub fn close_tab(&mut self, id: u32, ix: usize) -> Option<T> {
        let g = self.group_mut(id)?;
        let tab = g.remove(ix)?;
        if g.tabs.is_empty() {
            self.close_group(id);
        }
        Some(tab)
    }

    pub fn close_group(&mut self, id: u32) -> Vec<T> {
        fn walk<T>(n: &mut Node<T>, id: u32) -> Option<(Vec<T>, u32)> {
            let Node::Split { first, second, .. } = n else {
                return None;
            };
            let hit = |c: &Node<T>| matches!(c, Node::Leaf(g) if g.id == id);
            let keep = if hit(first) {
                Some(false)
            } else if hit(second) {
                Some(true)
            } else {
                None
            };
            match keep {
                Some(keep_first) => {
                    let placeholder = Node::Leaf(Group {
                        id: u32::MAX,
                        tabs: Vec::new(),
                        active: 0,
                    });
                    let (kept, gone) = if keep_first {
                        (std::mem::replace(&mut **first, placeholder), &mut **second)
                    } else {
                        (std::mem::replace(&mut **second, placeholder), &mut **first)
                    };
                    let tabs = match gone {
                        Node::Leaf(g) => std::mem::take(&mut g.tabs),
                        Node::Split { .. } => Vec::new(),
                    };
                    *n = kept;
                    let near = first_group(n);
                    Some((tabs, near))
                }
                None => walk(first, id).or_else(|| walk(second, id)),
            }
        }
        fn first_group<T>(n: &Node<T>) -> u32 {
            match n {
                Node::Leaf(g) => g.id,
                Node::Split { first, .. } => first_group(first),
            }
        }
        if let Node::Leaf(g) = &mut self.root {
            if g.id != id {
                return Vec::new();
            }
            g.active = 0;
            return std::mem::take(&mut g.tabs);
        }
        match walk(&mut self.root, id) {
            Some((tabs, near)) => {
                if self.focus == id {
                    self.focus = near;
                }
                tabs
            }
            None => Vec::new(),
        }
    }

    pub fn resize(&mut self, id: u32, first_px: f32, total_px: f32, min_px: f32) -> bool {
        fn walk<T>(n: &mut Node<T>, id: u32, r: f32) -> bool {
            match n {
                Node::Leaf(_) => false,
                Node::Split {
                    id: sid,
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    if *sid == id {
                        *ratio = r;
                        true
                    } else {
                        walk(first, id, r) || walk(second, id, r)
                    }
                }
            }
        }
        walk(&mut self.root, id, ratio_at(first_px, total_px, min_px))
    }

    fn rects(&self) -> Vec<(u32, Rect)> {
        fn walk<T>(n: &Node<T>, r: Rect, out: &mut Vec<(u32, Rect)>) {
            match n {
                Node::Leaf(g) => out.push((g.id, r)),
                Node::Split {
                    axis,
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    let ratio = f64::from(*ratio);
                    let (a, b) = match axis {
                        Axis::Row => (
                            Rect {
                                w: r.w * ratio,
                                ..r
                            },
                            Rect {
                                x: r.x + r.w * ratio,
                                w: r.w * (1.0 - ratio),
                                ..r
                            },
                        ),
                        Axis::Column => (
                            Rect {
                                h: r.h * ratio,
                                ..r
                            },
                            Rect {
                                y: r.y + r.h * ratio,
                                h: r.h * (1.0 - ratio),
                                ..r
                            },
                        ),
                    };
                    walk(first, a, out);
                    walk(second, b, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(
            &self.root,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            &mut out,
        );
        out
    }

    fn neighbour(&self, dir: Dir) -> Option<u32> {
        const EPS: f64 = 1e-9;
        let rects = self.rects();
        let (_, f) = *rects.iter().find(|(id, _)| *id == self.focus)?;
        let overlap = |a0: f64, a1: f64, b0: f64, b1: f64| a1.min(b1) - a0.max(b0);
        rects
            .iter()
            .filter(|(id, _)| *id != self.focus)
            .filter_map(|(id, r)| {
                let (touch, shared) = match dir {
                    Dir::Right => (
                        (r.x - (f.x + f.w)).abs() < EPS,
                        overlap(f.y, f.y + f.h, r.y, r.y + r.h),
                    ),
                    Dir::Left => (
                        ((r.x + r.w) - f.x).abs() < EPS,
                        overlap(f.y, f.y + f.h, r.y, r.y + r.h),
                    ),
                    Dir::Down => (
                        (r.y - (f.y + f.h)).abs() < EPS,
                        overlap(f.x, f.x + f.w, r.x, r.x + r.w),
                    ),
                    Dir::Up => (
                        ((r.y + r.h) - f.y).abs() < EPS,
                        overlap(f.x, f.x + f.w, r.x, r.x + r.w),
                    ),
                };
                (touch && shared > EPS * f.w.min(f.h)).then_some((*id, shared))
            })
            .rev()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    pub fn focus_neighbour(&mut self, dir: Dir) -> bool {
        match self.neighbour(dir) {
            Some(id) => {
                self.focus = id;
                true
            }
            None => false,
        }
    }

    pub fn move_tab(&mut self, dir: Dir) -> bool {
        let Some(to) = self.neighbour(dir) else {
            return false;
        };
        let from = self.focus;
        let ix = self.focused().active;
        self.move_to(from, ix, to)
    }

    fn move_to(&mut self, from: u32, ix: usize, to: u32) -> bool {
        if from == to || self.group(to).is_none() {
            return false;
        }
        let Some(tab) = self.group_mut(from).and_then(|g| g.remove(ix)) else {
            return false;
        };
        if let Some(g) = self.group_mut(to) {
            g.add(tab);
        }
        self.focus = to;
        if self.group(from).is_some_and(|g| g.tabs.is_empty()) {
            self.close_group(from);
        }
        true
    }

    pub fn drop_on_edge(&mut self, from: u32, ix: usize, onto: u32, edge: Edge) -> bool {
        let alone = self.group(from).is_some_and(|g| g.tabs.len() == 1);
        if from == onto && alone || self.group(onto).is_none() {
            return false;
        }
        let Some(tab) = self.group_mut(from).and_then(|g| g.remove(ix)) else {
            return false;
        };
        let (axis, after) = match edge {
            Edge::Left => (Axis::Row, false),
            Edge::Right => (Axis::Row, true),
            Edge::Top => (Axis::Column, false),
            Edge::Bottom => (Axis::Column, true),
        };
        let new = self.split_group(onto, axis, after, vec![tab]);
        if self.group(from).is_some_and(|g| g.tabs.is_empty()) {
            self.close_group(from);
        }
        if let Some(new) = new {
            self.focus = new;
        }
        true
    }

    pub fn map_tabs(&mut self, f: impl Fn(&T) -> Option<T>) {
        fn walk<T>(n: &mut Node<T>, f: &impl Fn(&T) -> Option<T>) {
            match n {
                Node::Leaf(g) => {
                    for t in &mut g.tabs {
                        if let Some(new) = f(t) {
                            *t = new;
                        }
                    }
                }
                Node::Split { first, second, .. } => {
                    walk(first, f);
                    walk(second, f);
                }
            }
        }
        walk(&mut self.root, &f);
    }

    pub fn replace_in(&mut self, id: u32, from: &T, to: T) -> bool {
        if self.group(id).is_some_and(|g| g.tabs.contains(&to)) {
            return false;
        }
        let Some(slot) = self
            .group_mut(id)
            .and_then(|g| g.tabs.iter_mut().find(|t| *t == from))
        else {
            return false;
        };
        *slot = to;
        true
    }

    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        let gone: Vec<(u32, usize)> = self
            .groups()
            .iter()
            .flat_map(|g| {
                g.tabs
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, t)| !keep(t))
                    .map(|(ix, _)| (g.id, ix))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (id, ix) in gone {
            self.close_tab(id, ix);
        }
    }

    fn valid(&self) -> bool {
        fn walk<T>(n: &Node<T>, ids: &mut Vec<u32>) -> bool {
            match n {
                Node::Leaf(g) => {
                    ids.push(g.id);
                    true
                }
                Node::Split {
                    id,
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    ids.push(*id);
                    *ratio > 0.0 && *ratio < 1.0 && walk(first, ids) && walk(second, ids)
                }
            }
        }
        let mut ids = Vec::new();
        if !walk(&self.root, &mut ids) {
            return false;
        }
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        ids.len() == n && ids.iter().all(|i| *i < self.next_id) && self.group(self.focus).is_some()
    }
}

const KEY: &str = "ui.splits";

fn clamp_active<T>(n: &mut Node<T>) {
    match n {
        Node::Leaf(g) => g.active = g.active.min(g.tabs.len().saturating_sub(1)),
        Node::Split { first, second, .. } => {
            clamp_active(first);
            clamp_active(second);
        }
    }
}

pub fn load<T: DeserializeOwned + Clone + PartialEq>(
    conn: &Connection,
    scope: &str,
) -> Option<Splits<T>> {
    let text = crate::store::settings::get_text(conn, scope, KEY).ok()??;
    let mut splits: Splits<T> = serde_json::from_str(&text).ok()?;
    if !splits.valid() {
        return None;
    }
    clamp_active(&mut splits.root);
    Some(splits)
}

pub fn save<T: Serialize>(
    conn: &Connection,
    scope: &str,
    splits: &Splits<T>,
) -> anyhow::Result<()> {
    let json = serde_json::to_string(splits)?;
    crate::store::settings::set_text(conn, scope, KEY, &json)?;
    Ok(())
}

#[cfg(test)]
mod tests;
