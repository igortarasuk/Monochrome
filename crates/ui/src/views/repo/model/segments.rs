use std::fmt::Write as _;

use mono_core::editor::text::Indent;
use mono_core::editor::{Command, EditorModel, SaveEncoding};
use mono_core::syntax::{Lang, Symbol, SymbolKind};

use super::bars::{BarAct, BarKind};
use super::{EditorInput, Effect, Input, RepoModel};
use crate::widgets::menu::{Item, Key, Nav, Outcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Segment {
    Position,
    Indent,
    Encoding,
    LineEnding,
    Language,
    Symbol {
        part: usize,
        version: u64,
        offset: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Menu {
    pub seg: Segment,
    pub group: u32,
    pub rel: String,
    pub at: Option<iced::Point>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Indent(Indent),
    LineEnding { crlf: bool },
    Encoding(SaveEncoding),
    Language(Option<Lang>),
    Jump { version: u64, pos: usize },
}

pub(crate) const STALE_JUMP: &str = "the symbols changed underneath: look again";

pub(crate) fn symbol_label(s: &Symbol) -> String {
    match s.kind {
        SymbolKind::Object => format!("{{}} {}", s.name),
        SymbolKind::Array => format!("[ ] {}", s.name),
        _ => s.name.clone(),
    }
}

fn symbol_choices(
    m: &EditorModel,
    (part, version, offset): (usize, u64, usize),
) -> Vec<(String, Choice, bool)> {
    let Some(s) = m
        .symbols()
        .filter(|s| (s.version, s.offset) == (version, offset))
    else {
        return Vec::new();
    };
    let here = s.path.get(part).map(|p| p.start);
    s.siblings
        .get(part)
        .into_iter()
        .flatten()
        .map(|x| {
            (
                symbol_label(x),
                Choice::Jump {
                    version: s.version,
                    pos: x.start,
                },
                Some(x.start) == here,
            )
        })
        .collect()
}

pub(crate) fn segments(m: &EditorModel) -> Vec<(Segment, String)> {
    let doc = m.doc();
    let (line, col) = doc.line_col(doc.selection().head);
    let selected = doc.selection().range().len();
    let mut pos = format!("Ln {}, Col {}", line + 1, col + 1);
    if selected > 0 {
        let _ = write!(pos, " ({selected} selected)");
    }
    let indent = match m.indent() {
        Indent::Spaces(n) => format!("Spaces: {n}"),
        Indent::Tabs => "Tabs".into(),
    };
    vec![
        (Segment::Language, lang_name(m.lang()).to_owned()),
        (Segment::LineEnding, m.line_ending_name().to_owned()),
        (Segment::Encoding, m.encoding_name()),
        (Segment::Indent, indent),
        (Segment::Position, pos),
    ]
}

pub(crate) fn lang_name(lang: Option<Lang>) -> &'static str {
    lang.map_or("Plain Text", Lang::name)
}

pub(crate) fn choices(seg: Segment, m: &EditorModel) -> Vec<(String, Choice, bool)> {
    match seg {
        Segment::Position => Vec::new(),
        Segment::Indent => [
            Indent::Spaces(2),
            Indent::Spaces(4),
            Indent::Spaces(8),
            Indent::Tabs,
        ]
        .into_iter()
        .map(|i| {
            let label = match i {
                Indent::Spaces(n) => format!("Spaces: {n}"),
                Indent::Tabs => "Tabs".into(),
            };
            (label, Choice::Indent(i), m.indent() == i)
        })
        .collect(),
        Segment::LineEnding => [("LF", false), ("CRLF", true)]
            .into_iter()
            .map(|(label, crlf)| {
                let on = m.line_ending_name() == label;
                (label.to_owned(), Choice::LineEnding { crlf }, on)
            })
            .collect(),
        Segment::Encoding => {
            let now = m.encoding_name();
            let opened = m.opened_encoding_name();
            let mut out: Vec<(String, Choice, bool)> = [
                ("UTF-8", SaveEncoding::Utf8),
                ("UTF-8 BOM", SaveEncoding::Utf8Bom),
            ]
            .into_iter()
            .map(|(name, e)| {
                (
                    format!("Save with {name}"),
                    Choice::Encoding(e),
                    now == name,
                )
            })
            .collect();
            if !opened.starts_with("UTF-8") {
                out.push((
                    format!("Save with {opened} (as opened)"),
                    Choice::Encoding(SaveEncoding::AsOpened),
                    now == opened,
                ));
            }
            out
        }
        Segment::Symbol {
            part,
            version,
            offset,
        } => symbol_choices(m, (part, version, offset)),
        Segment::Language => std::iter::once(None)
            .chain(Lang::ALL.into_iter().map(Some))
            .map(|l| (lang_name(l).to_owned(), Choice::Language(l), m.lang() == l))
            .collect(),
    }
}

pub(crate) fn menu_items(seg: Segment, m: &EditorModel) -> Vec<Item<Choice, ()>> {
    choices(seg, m)
        .into_iter()
        .map(|(label, choice, on)| Item::act(label, choice).checked(on))
        .collect()
}

impl RepoModel {
    pub(super) fn menu_key(&mut self, key: Key) -> Vec<Effect> {
        if self.branch_state.attach_menu.is_some() {
            return self.attach_key(key);
        }
        if self.finding.finder.is_some() {
            return self.finder_key(key);
        }
        if self.branch_state.pop.is_some() {
            return self.pop_key(key);
        }
        if self.explorer.menu.is_some() {
            return self.explorer_menu_key(key);
        }
        if self.history.menu.is_some() {
            return self.history_menu_key(key);
        }
        if self.changes.changes_menu.is_some() {
            return self.changes_menu_key(key);
        }
        let Some(menu) = &self.menu else {
            return Vec::new();
        };
        let Some(doc) = self.editors.model(&menu.rel) else {
            return Vec::new();
        };
        let items = menu_items(menu.seg, doc);
        match self.menu_nav.key(key, &items) {
            Outcome::Act(choice) => self.pick(choice),
            Outcome::Close => {
                self.menu = None;
                self.menu_nav = Nav::default();
                Vec::new()
            }
            Outcome::Stay => Vec::new(),
        }
    }

    pub(crate) fn focused_file(&self) -> Option<(u32, String)> {
        let group = self.tabs.focus_group();
        let rel = match self.tabs.active()? {
            super::Tab::File(rel) => rel.clone(),
            _ => return None,
        };
        self.editors.model(&rel)?;
        Some((group, rel))
    }

    pub(crate) fn focused_markdown(&self) -> Option<(u32, String, bool)> {
        let group = self.tabs.focus_group();
        match self.tabs.active()? {
            super::Tab::Preview(rel) if super::is_markdown(rel) => Some((group, rel.clone(), true)),
            super::Tab::File(_) => {
                let (group, rel) = self.focused_file()?;
                super::is_markdown(&rel).then_some((group, rel, false))
            }
            _ => None,
        }
    }

    pub(super) fn segment(&mut self, seg: Segment) -> Vec<Effect> {
        let Some((group, rel)) = self.focused_file() else {
            return Vec::new();
        };
        if seg == Segment::Position {
            self.menu = None;
            return self.bar(group, BarAct::Open(BarKind::GoTo));
        }
        let menu = Menu {
            seg,
            group,
            rel,
            at: None,
        };
        self.menu = (self.menu.as_ref() != Some(&menu)).then_some(menu);
        self.menu_nav = Nav::default();
        Vec::new()
    }

    pub(super) fn symbol_menu(
        &mut self,
        group: u32,
        rel: String,
        part: usize,
        at: iced::Point,
    ) -> Vec<Effect> {
        let Some(s) = self.editors.model(&rel).and_then(EditorModel::symbols) else {
            return Vec::new();
        };
        let seg = Segment::Symbol {
            part,
            version: s.version,
            offset: s.offset,
        };
        let same = self
            .menu
            .as_ref()
            .is_some_and(|m| m.seg == seg && m.group == group && m.rel == rel);
        self.menu = (!same).then_some(Menu {
            seg,
            group,
            rel,
            at: Some(at),
        });
        self.menu_nav = Nav::default();
        Vec::new()
    }

    pub(super) fn drop_stale_symbol_menu(&mut self) {
        let stale = self.menu.as_ref().is_some_and(|m| match m.seg {
            Segment::Symbol {
                version, offset, ..
            } => self
                .editors
                .model(&m.rel)
                .and_then(EditorModel::symbols)
                .is_none_or(|s| (s.version, s.offset) != (version, offset)),
            _ => false,
        });
        if stale {
            self.menu = None;
            self.menu_nav = Nav::default();
        }
    }

    fn jump(&mut self, group: u32, rel: &str, (version, pos): (u64, usize)) -> Vec<Effect> {
        let latest = self
            .editors
            .model(rel)
            .is_some_and(|m| m.version() == version);
        if !latest {
            self.set_notice(STALE_JUMP);
            return Vec::new();
        }
        let view = self.editors.view(group, rel);
        let input = EditorInput {
            input: Input::Command(Command::Click(pos, false)),
            rows: view.rows,
            cols: view.cols,
        };
        self.edit(group, rel, input)
    }

    pub(super) fn pick(&mut self, choice: Choice) -> Vec<Effect> {
        let Some(Menu { group, rel, .. }) = self.menu.take() else {
            return Vec::new();
        };
        self.menu_nav = Nav::default();
        if let Choice::Jump { version, pos } = choice {
            return self.jump(group, &rel, (version, pos));
        }
        let Some(super::Doc::Open(m)) = self.editors.docs.get_mut(&rel) else {
            return Vec::new();
        };
        let ok = match choice {
            Choice::Jump { .. } => true,
            Choice::Indent(i) => {
                m.set_indent(i);
                true
            }
            Choice::LineEnding { crlf } => m.set_line_ending(crlf),
            Choice::Encoding(e) => m.set_encoding(e),
            Choice::Language(l) => {
                m.set_lang(l);
                true
            }
        };
        if !ok {
            self.error(super::ErrorCard::plain(
                "Not changed",
                format!("{rel} is read-only: its bytes would not survive a save"),
            ));
        }
        self.editors.jobs(group, &rel)
    }
}

#[cfg(test)]
mod tests;
