use ropey::Rope;
use tree_sitter::{InputEdit, Point};

use super::layout::{char_at_col, display_col, word_at, word_boundary};
use super::text::Indent;

pub(crate) use commands::reload_patch;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub(crate) fn cursor(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    pub fn range(self) -> std::ops::Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub(crate) fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    Home,
    End,
    PageUp(usize),
    PageDown(usize),
    DocStart,
    DocEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Typing,
    Backspace,
    DeleteForward,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    at: usize,
    removed: String,
    inserted: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    id: u64,
    kind: Kind,
    changes: Vec<Change>,
    before: Selection,
    after: Selection,
}

pub(crate) fn input_edit(text: &Rope, from: usize, to: usize, inserted: &str) -> InputEdit {
    let point = |byte: usize| {
        let line = text.byte_to_line(byte);
        Point::new(line, byte - text.line_to_byte(line))
    };
    let start_byte = text.char_to_byte(from);
    let old_end_byte = text.char_to_byte(to);
    let start_position = point(start_byte);
    let lines = inserted.matches('\n').count();
    let new_end_position = match inserted.rfind('\n') {
        Some(i) => Point::new(start_position.row + lines, inserted.len() - i - 1),
        None => Point::new(start_position.row, start_position.column + inserted.len()),
    };
    InputEdit {
        start_byte,
        old_end_byte,
        new_end_byte: start_byte + inserted.len(),
        start_position,
        old_end_position: point(old_end_byte),
        new_end_position,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    text: Rope,
    selection: Selection,
    goal: Option<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    sealed: bool,
    next_id: u64,
    version: u64,
}

impl Document {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            text: Rope::from_str(text),
            next_id: 1,
            ..Self::default()
        }
    }

    pub(crate) fn append_loaded(&mut self, piece: Rope) {
        self.text.append(piece);
        self.version += 1;
    }

    pub(crate) fn replace_loaded(&mut self, text: Rope) {
        let n = text.len_chars();
        self.text = text;
        self.version += 1;
        self.undo.clear();
        self.redo.clear();
        self.goal = None;
        self.selection = Selection {
            anchor: self.selection.anchor.min(n),
            head: self.selection.head.min(n),
        };
    }

    pub fn text(&self) -> &Rope {
        &self.text
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn step_id(&self) -> u64 {
        self.undo.last().map_or(0, |s| s.id)
    }

    #[cfg(test)]
    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(crate) fn seal(&mut self) {
        self.sealed = true;
    }

    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.text.len_chars());
        let line = self.text.char_to_line(pos);
        (line, pos - self.text.line_to_char(line))
    }

    fn line_len(&self, line: usize) -> usize {
        let l = self.text.line(line);
        let n = l.len_chars();
        if n > 0 && l.char(n - 1) == '\n' {
            n - 1
        } else {
            n
        }
    }

    pub(crate) fn pos(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.text.len_lines() - 1);
        self.text.line_to_char(line) + col.min(self.line_len(line))
    }

    pub fn selected_text(&self) -> String {
        self.text.slice(self.selection.range()).to_string()
    }

    pub(crate) fn set_cursor(&mut self, pos: usize, extend: bool) {
        let pos = pos.min(self.text.len_chars());
        self.selection = if extend {
            Selection {
                anchor: self.selection.anchor,
                head: pos,
            }
        } else {
            Selection::cursor(pos)
        };
        self.goal = None;
        self.sealed = true;
    }

    pub(crate) fn goal(&self) -> Option<usize> {
        self.goal
    }

    pub(crate) fn clear_goal(&mut self) {
        self.goal = None;
    }

    pub(crate) fn place(&mut self, pos: usize, extend: bool, goal: Option<usize>) {
        self.set_cursor(pos, extend);
        self.goal = goal;
    }

    pub(crate) fn select(&mut self, sel: Selection) {
        let len = self.text.len_chars();
        self.selection = Selection {
            anchor: sel.anchor.min(len),
            head: sel.head.min(len),
        };
        self.goal = None;
        self.sealed = true;
    }

    pub(crate) fn select_all(&mut self) {
        self.select(Selection {
            anchor: 0,
            head: self.text.len_chars(),
        });
    }

    pub(crate) fn select_word(&mut self, pos: usize) {
        let r = word_at(&self.text, pos);
        self.select(Selection {
            anchor: r.start,
            head: r.end,
        });
    }

    pub(crate) fn motion(&mut self, m: Motion, extend: bool) {
        let sel = self.selection;
        let head = sel.head;
        let (line, col) = self.line_col(head);
        let goal = self
            .goal
            .unwrap_or_else(|| display_col(self.text.line(line), col));
        let vertical = |doc: &Self, to: Option<usize>| match to {
            Some(l) => {
                doc.text.line_to_char(l) + char_at_col(doc.text.line(l), goal).min(doc.line_len(l))
            }
            None => head,
        };
        let last = self.text.len_lines() - 1;
        let (to, keep_goal) = match m {
            Motion::Left if !extend && !sel.is_empty() => (sel.range().start, false),
            Motion::Right if !extend && !sel.is_empty() => (sel.range().end, false),
            Motion::Left => (head.saturating_sub(1), false),
            Motion::Right => ((head + 1).min(self.text.len_chars()), false),
            Motion::WordLeft => (word_boundary(&self.text, head, false), false),
            Motion::WordRight => (word_boundary(&self.text, head, true), false),
            Motion::Up if line == 0 => (0, false),
            Motion::Up => (vertical(self, Some(line - 1)), true),
            Motion::Down if line == last => (self.text.len_chars(), false),
            Motion::Down => (vertical(self, Some(line + 1)), true),
            Motion::PageUp(n) => (vertical(self, Some(line.saturating_sub(n.max(1)))), true),
            Motion::PageDown(n) => (vertical(self, Some((line + n.max(1)).min(last))), true),
            Motion::Home => {
                let start = self.text.line_to_char(line);
                let first = self
                    .text
                    .line(line)
                    .chars()
                    .take(self.line_len(line))
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();
                (if col == first { start } else { start + first }, false)
            }
            Motion::End => (self.text.line_to_char(line) + self.line_len(line), false),
            Motion::DocStart => (0, false),
            Motion::DocEnd => (self.text.len_chars(), false),
        };
        self.selection = if extend {
            Selection {
                anchor: sel.anchor,
                head: to,
            }
        } else {
            Selection::cursor(to)
        };
        self.goal = keep_goal.then_some(goal);
        self.sealed = true;
    }

    fn edit(&mut self, kind: Kind, changes: Vec<Change>, after: Selection) -> Vec<InputEdit> {
        let before = self.selection;
        let edits = self.apply(&changes);
        self.selection = after;
        self.goal = None;
        self.redo.clear();
        let merged = !self.sealed
            && kind != Kind::Other
            && changes.len() == 1
            && self.undo.last_mut().is_some_and(|last| {
                last.kind == kind
                    && last.changes.len() == 1
                    && coalesce(&mut last.changes[0], &changes[0], kind)
            });
        if merged {
            if let Some(last) = self.undo.last_mut() {
                last.after = after;
            }
        } else {
            let id = self.next_id;
            self.next_id += 1;
            self.undo.push(Step {
                id,
                kind,
                changes,
                before,
                after,
            });
        }
        self.sealed = kind == Kind::Other;
        edits
    }

    fn apply(&mut self, changes: &[Change]) -> Vec<InputEdit> {
        let mut edits = Vec::with_capacity(changes.len());
        for c in changes {
            let to = c.at + c.removed.chars().count();
            edits.push(input_edit(&self.text, c.at, to, &c.inserted));
            self.text.remove(c.at..to);
            self.text.insert(c.at, &c.inserted);
            self.version += 1;
        }
        edits
    }

    fn replace_selection(&self, text: &str) -> (Change, Selection) {
        let r = self.selection.range();
        let change = Change {
            at: r.start,
            removed: self.text.slice(r.clone()).to_string(),
            inserted: text.to_owned(),
        };
        let end = r.start + text.chars().count();
        (change, Selection::cursor(end))
    }

    pub(crate) fn type_text(&mut self, text: &str) -> Vec<InputEdit> {
        if text.is_empty() {
            return Vec::new();
        }
        let (c, after) = self.replace_selection(text);
        self.edit(Kind::Typing, vec![c], after)
    }

    pub(crate) fn paste(&mut self, text: &str) -> Vec<InputEdit> {
        let text = text.replace("\r\n", "\n");
        if text.is_empty() && self.selection.is_empty() {
            return Vec::new();
        }
        let (c, after) = self.replace_selection(&text);
        self.edit(Kind::Other, vec![c], after)
    }

    pub(crate) fn delete_selection(&mut self) -> Vec<InputEdit> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        let (c, after) = self.replace_selection("");
        self.edit(Kind::Other, vec![c], after)
    }

    pub(crate) fn newline(&mut self) -> Vec<InputEdit> {
        let start = self.selection.range().start;
        let (line, col) = self.line_col(start);
        let lead: String = self
            .text
            .line(line)
            .chars()
            .take(col)
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let (c, after) = self.replace_selection(&format!("\n{lead}"));
        self.edit(Kind::Other, vec![c], after)
    }

    pub(crate) fn backspace(&mut self) -> Vec<InputEdit> {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let head = self.selection.head;
        if head == 0 {
            return Vec::new();
        }
        let c = Change {
            at: head - 1,
            removed: self.text.char(head - 1).to_string(),
            inserted: String::new(),
        };
        self.edit(Kind::Backspace, vec![c], Selection::cursor(head - 1))
    }

    pub(crate) fn delete_forward(&mut self) -> Vec<InputEdit> {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let head = self.selection.head;
        if head >= self.text.len_chars() {
            return Vec::new();
        }
        let c = Change {
            at: head,
            removed: self.text.char(head).to_string(),
            inserted: String::new(),
        };
        self.edit(Kind::DeleteForward, vec![c], Selection::cursor(head))
    }

    fn selected_lines(&self) -> std::ops::Range<usize> {
        let r = self.selection.range();
        let first = self.text.char_to_line(r.start);
        let mut last = self.text.char_to_line(r.end);
        if last > first && r.end == self.text.line_to_char(last) {
            last -= 1;
        }
        first..last + 1
    }

    pub(crate) fn indent(&mut self, indent: Indent) -> Vec<InputEdit> {
        let lines = self.selected_lines();
        if self.selection.is_empty() || lines.len() == 1 && !self.whole_lines() {
            let unit = match indent {
                Indent::Tabs => "\t".to_owned(),
                Indent::Spaces(_) => {
                    let (line, col) = self.line_col(self.selection.range().start);
                    let at = display_col(self.text.line(line), col);
                    let w = indent.columns();
                    " ".repeat(w - at % w)
                }
            };
            let (c, after) = self.replace_selection(&unit);
            return self.edit(Kind::Other, vec![c], after);
        }
        let unit = indent.unit();
        let n = unit.chars().count();
        let changes: Vec<Change> = lines
            .filter(|l| self.line_len(*l) > 0)
            .map(|l| Change {
                at: self.text.line_to_char(l),
                removed: String::new(),
                inserted: unit.clone(),
            })
            .collect();
        let shift = |pos: usize| pos + changes.iter().filter(|c| c.at < pos).count() * n;
        let sel = self.selection;
        let after = Selection {
            anchor: shift(sel.anchor),
            head: shift(sel.head),
        };
        let changes = changes
            .into_iter()
            .enumerate()
            .map(|(i, c)| Change {
                at: c.at + i * n,
                ..c
            })
            .collect();
        self.edit(Kind::Other, changes, after)
    }

    fn whole_lines(&self) -> bool {
        let r = self.selection.range();
        let (_, col) = self.line_col(r.start);
        col == 0 && !self.selection.is_empty() && self.text.slice(r).chars().any(|c| c == '\n')
    }

    pub(crate) fn outdent(&mut self, indent: Indent) -> Vec<InputEdit> {
        let w = indent.columns();
        let mut changes = Vec::new();
        let mut removed_before = 0;
        let sel = self.selection;
        for l in self.selected_lines() {
            let start = self.text.line_to_char(l);
            let mut take = 0;
            let mut cols = 0;
            for c in self.text.line(l).chars() {
                if cols >= w {
                    break;
                }
                match c {
                    ' ' => cols += 1,
                    '\t' => cols = w,
                    _ => break,
                }
                take += 1;
            }
            if take == 0 {
                continue;
            }
            let removed: String = self.text.slice(start..start + take).to_string();
            changes.push(Change {
                at: start - removed_before,
                removed,
                inserted: String::new(),
            });
            removed_before += take;
        }
        if changes.is_empty() {
            return Vec::new();
        }
        let after = Self::outdented_selection(&changes, sel);
        self.edit(Kind::Other, changes, after)
    }

    fn outdented_selection(changes: &[Change], sel: Selection) -> Selection {
        let map = |p: usize| {
            let mut out = p;
            let mut shift = 0;
            for c in changes {
                let at = c.at + shift;
                let n = c.removed.chars().count();
                if p > at {
                    out -= n.min(p - at);
                }
                shift += n;
            }
            out
        };
        Selection {
            anchor: map(sel.anchor),
            head: map(sel.head),
        }
    }

    pub(crate) fn undo(&mut self) -> Vec<InputEdit> {
        let Some(step) = self.undo.pop() else {
            return Vec::new();
        };
        let inverse: Vec<Change> = step
            .changes
            .iter()
            .rev()
            .map(|c| Change {
                at: c.at,
                removed: c.inserted.clone(),
                inserted: c.removed.clone(),
            })
            .collect();
        let edits = self.apply(&inverse);
        self.selection = step.before;
        self.goal = None;
        self.sealed = true;
        self.redo.push(step);
        edits
    }

    pub(crate) fn redo(&mut self) -> Vec<InputEdit> {
        let Some(step) = self.redo.pop() else {
            return Vec::new();
        };
        let edits = self.apply(&step.changes);
        self.selection = step.after;
        self.goal = None;
        self.sealed = true;
        self.undo.push(step);
        edits
    }
}

fn coalesce(last: &mut Change, next: &Change, kind: Kind) -> bool {
    let len = |s: &str| s.chars().count();
    match kind {
        Kind::Typing if next.removed.is_empty() && next.at == last.at + len(&last.inserted) => {
            last.inserted.push_str(&next.inserted);
            true
        }
        Kind::Backspace
            if last.inserted.is_empty()
                && next.inserted.is_empty()
                && next.at + len(&next.removed) == last.at =>
        {
            last.at = next.at;
            last.removed.insert_str(0, &next.removed);
            true
        }
        Kind::DeleteForward
            if last.inserted.is_empty() && next.inserted.is_empty() && next.at == last.at =>
        {
            last.removed.push_str(&next.removed);
            true
        }
        _ => false,
    }
}

mod commands;
#[cfg(test)]
mod tests;
