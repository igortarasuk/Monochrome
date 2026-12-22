use super::menu::{self, Act, Kind, Target};
use super::ops::{ClipMode, FsDone, FsError, FsOp, moved, parent, within};
use super::{Effect, ExplorerId, RepoModel};
use crate::tabs::Tab;
use crate::views::repo::model::Doc;
use crate::views::repo::model::Explorer;
use crate::views::repo::model::{Focus, WorkspaceTab};
use crate::widgets::menu::{Key, Nav, Outcome};
use crate::widgets::tree::Row;
use mono_core::editor::EditorModel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExplorerKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Rename,
    Trash,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromptKind {
    NewFile,
    NewFolder,
    Rename,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub kind: PromptKind,
    pub dir: String,
    pub target: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Row(usize),
    Prompt { depth: usize },
}

pub(crate) fn lines(rows: &[Row<ExplorerId>], prompt: Option<&Prompt>) -> Vec<Line> {
    let mut out: Vec<Line> = (0..rows.len()).map(Line::Row).collect();
    let Some(p) = prompt.filter(|p| p.kind != PromptKind::Rename) else {
        return out;
    };
    if p.dir.is_empty() {
        out.insert(0, Line::Prompt { depth: 0 });
    } else if let Some(ix) = rows.iter().position(|r| r.id.path == p.dir) {
        out.insert(
            ix + 1,
            Line::Prompt {
                depth: rows[ix].depth + 1,
            },
        );
    }
    out
}

impl RepoModel {
    pub(crate) fn explorer_takes_keys(&self) -> bool {
        let x = &self.explorer;
        self.workspace == WorkspaceTab::Explorer
            && x.focused
            && x.prompt.is_none()
            && x.menu.is_none()
            && x.confirm_delete.is_none()
    }

    pub(in crate::views::repo::model) fn pin_file(&mut self, rel: String) -> Vec<Effect> {
        if self.live_row(&rel).is_none_or(|r| r.id.dir) {
            return Vec::new();
        }
        self.explorer.selected = Some(rel.clone());
        let tab = Tab::File(rel);
        self.tabs.open(tab.clone());
        self.tabs.pin(&tab);
        self.activated()
    }

    pub(in crate::views::repo::model) fn explorer_key(&mut self, key: ExplorerKey) -> Vec<Effect> {
        if !self.explorer_takes_keys() {
            return Vec::new();
        }
        let rows = self.explorer.shown_rows();
        let at = self
            .explorer
            .selected
            .as_ref()
            .and_then(|s| rows.iter().position(|r| r.id.path == *s));
        let path_at = |ix: usize| rows.get(ix).map(|r| r.id.path.clone());
        let Some(ix) = at else {
            if matches!(key, ExplorerKey::Up | ExplorerKey::Down) {
                self.explorer.selected = path_at(0);
            }
            return Vec::new();
        };
        let r = &rows[ix];
        let open = r.id.dir && self.explorer.expanded.contains(&r.id.path);
        let (path, dir) = (r.id.path.clone(), r.id.dir);
        let up = path_at(ix.saturating_sub(1));
        let down = path_at((ix + 1).min(rows.len() - 1));
        let child = rows
            .get(ix + 1)
            .filter(|c| open && c.depth > r.depth)
            .map(|c| c.id.path.clone());
        match key {
            ExplorerKey::Up => {
                self.explorer.selected = up;
                Vec::new()
            }
            ExplorerKey::Down => {
                self.explorer.selected = down;
                Vec::new()
            }
            ExplorerKey::Left if dir && open => self.expand_dir(&path),
            ExplorerKey::Left => {
                let up = parent(&path);
                if !up.is_empty() {
                    self.explorer.selected = Some(up.to_owned());
                }
                Vec::new()
            }
            ExplorerKey::Right if dir && !open => self.expand_dir(&path),
            ExplorerKey::Right => {
                if child.is_some() {
                    self.explorer.selected = child;
                }
                Vec::new()
            }
            ExplorerKey::Enter if dir => self.expand_dir(&path),
            ExplorerKey::Enter => self.pin_file(path),
            ExplorerKey::Rename => self.explorer_act(Act::Rename, self.target_of(&path)),
            ExplorerKey::Trash => self.explorer_act(Act::Trash, self.target_of(&path)),
            ExplorerKey::Delete => self.explorer_act(Act::Delete, self.target_of(&path)),
        }
    }

    fn target_of(&self, path: &str) -> Option<Target> {
        let r = self.live_row(path)?;
        Some(Target {
            path: path.to_owned(),
            kind: if r.id.dir { Kind::Folder } else { Kind::File },
            ignored: r.id.ignored,
        })
    }

    pub(in crate::views::repo::model) fn open_explorer_menu(
        &mut self,
        path: Option<String>,
        at: (f32, f32),
    ) -> Vec<Effect> {
        let target = match path {
            Some(p) => match self.target_of(&p) {
                Some(t) => t,
                None => return Vec::new(),
            },
            None if self.explorer_live() => Target::root(),
            None => return Vec::new(),
        };
        if target.kind != Kind::Root {
            self.explorer.selected = Some(target.path.clone());
        }
        self.explorer.focused = true;
        self.explorer.notice = None;
        self.explorer.menu = Some(menu::Open { target, at });
        self.menu_nav = Nav::default();
        Vec::new()
    }

    pub(in crate::views::repo::model) fn explorer_menu_key(&mut self, key: Key) -> Vec<Effect> {
        let Some(items) = self.explorer.explorer_menu_items() else {
            return Vec::new();
        };
        match self.menu_nav.key(key, &items) {
            Outcome::Act(act) => self.explorer_pick(act),
            Outcome::Close => {
                self.explorer.menu = None;
                self.menu_nav = Nav::default();
                Vec::new()
            }
            Outcome::Stay => Vec::new(),
        }
    }

    pub(in crate::views::repo::model) fn explorer_pick(&mut self, act: Act) -> Vec<Effect> {
        let Some(open) = self.explorer.menu.take() else {
            return Vec::new();
        };
        self.menu_nav = Nav::default();
        let enabled = menu::items(
            &open.target,
            self.explorer.clipboard.is_some(),
        )
            .iter()
            .any(|i| matches!(i, crate::widgets::menu::Item::Act { act: a, enabled: true, .. } if *a == act));
        if !enabled {
            return Vec::new();
        }
        let target = match open.target.kind {
            Kind::Root => Some(open.target),
            _ => self.target_of(&open.target.path),
        };
        self.explorer_act(act, target)
    }

    fn explorer_act(&mut self, act: Act, target: Option<Target>) -> Vec<Effect> {
        let Some(t) = target else {
            self.explorer.notice = Some("the tree changed underneath: look again".into());
            return Vec::new();
        };
        self.explorer.notice = None;
        let root = t.kind == Kind::Root;
        match act {
            Act::NewFile => self.prompt(PromptKind::NewFile, t.dir().to_owned()),
            Act::NewFolder => self.prompt(PromptKind::NewFolder, t.dir().to_owned()),
            Act::Reveal => {
                let dir = if root { "" } else { parent(&t.path) };
                vec![Effect::OpenPath(dir.to_owned())]
            }
            Act::OpenDefault if t.kind == Kind::File => vec![Effect::OpenPath(t.path)],
            Act::OpenTerminal => vec![Effect::OpenTerminal(t.dir().to_owned())],
            Act::Clip(mode) if !root => {
                self.explorer.clipboard = Some((mode, vec![t.path]));
                Vec::new()
            }
            Act::Duplicate if !root => self.fs(FsOp::Duplicate { path: t.path }),
            Act::Paste => match self.explorer.clipboard.clone() {
                Some((mode, paths)) => self.fs(FsOp::Paste {
                    paths,
                    into: t.dir().to_owned(),
                    mode,
                }),
                None => Vec::new(),
            },
            Act::CopyPath => vec![Effect::Copy(t.path)],
            Act::CopyRelative if !root => vec![Effect::CopyText(t.path)],
            Act::Why if t.kind == Kind::File => vec![Effect::Why(t.path)],
            Act::Ignore(file) if !root && !t.ignored => self.fs(FsOp::Ignore {
                path: t.path,
                dir: t.kind == Kind::Folder,
                file,
            }),
            Act::Rename if !root => {
                let name = t.path.rsplit('/').next().unwrap_or(&t.path).to_owned();
                self.explorer.prompt = Some(Prompt {
                    kind: PromptKind::Rename,
                    dir: parent(&t.path).to_owned(),
                    target: t.path,
                    text: name,
                });
                vec![Effect::Focus(Focus::Prompt)]
            }
            Act::Trash if !root => self.fs(FsOp::Trash { path: t.path }),
            Act::Delete if !root => {
                self.explorer.confirm_delete = Some(t.path);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn prompt(&mut self, kind: PromptKind, dir: String) -> Vec<Effect> {
        let mut fx = Vec::new();
        if !dir.is_empty() && !self.explorer.expanded.contains(&dir) {
            fx.extend(self.expand_dir(&dir));
        }
        self.explorer.prompt = Some(Prompt {
            kind,
            dir,
            target: String::new(),
            text: String::new(),
        });
        fx.push(Effect::Focus(Focus::Prompt));
        fx
    }

    pub(in crate::views::repo::model) fn new_file(&mut self) -> Vec<Effect> {
        if self.snapshot.is_none() {
            return Vec::new();
        }
        self.workspace = WorkspaceTab::Explorer;
        self.explorer.notice = None;
        let dir = self.explorer.current_dir();
        self.prompt(PromptKind::NewFile, dir)
    }

    pub(in crate::views::repo::model) fn prompt_submit(&mut self) -> Vec<Effect> {
        let Some(p) = self.explorer.prompt.take() else {
            return Vec::new();
        };
        let op = match p.kind {
            PromptKind::NewFile => FsOp::NewFile {
                dir: p.dir,
                name: p.text,
            },
            PromptKind::NewFolder => FsOp::NewFolder {
                dir: p.dir,
                name: p.text,
            },
            PromptKind::Rename => FsOp::Rename {
                from: p.target,
                name: p.text,
            },
        };
        self.fs(op)
    }

    pub(in crate::views::repo::model) fn confirm_delete(&mut self, yes: bool) -> Vec<Effect> {
        match self.explorer.confirm_delete.take() {
            Some(path) if yes => self.fs(FsOp::Delete { path }),
            _ => Vec::new(),
        }
    }

    pub(in crate::views::repo::model) fn explorer_escape(&mut self) -> bool {
        let x = &mut self.explorer;
        if x.menu.take().is_some() {
            self.menu_nav = Nav::default();
            return true;
        }
        x.prompt.take().is_some() || x.confirm_delete.take().is_some()
    }

    fn fs(&mut self, op: FsOp) -> Vec<Effect> {
        if self.snapshot.is_none() {
            return Vec::new();
        }
        vec![Effect::Fs(op)]
    }

    pub(in crate::views::repo::model) fn fs_done(
        &mut self,
        op: &FsOp,
        result: Result<FsDone, FsError>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        for d in op.dirs() {
            if self.explorer.expanded.contains(&d) {
                fx.push(self.list(d));
            }
        }
        let done = match result {
            Ok(done) => done,
            Err(e) => {
                if let FsError::Partway { moved, .. } = &e {
                    let targets = op.cut_targets();
                    for (from, to) in targets.iter().take(*moved) {
                        self.retarget(from, to);
                    }
                    self.explorer.spend(op, *moved);
                }
                self.explorer.notice = Some(e.to_string());
                return fx;
            }
        };
        match op {
            FsOp::Paste {
                paths,
                mode: ClipMode::Cut,
                ..
            } => {
                for (from, to) in op.cut_targets() {
                    self.retarget(&from, &to);
                }
                self.explorer.spend(op, paths.len());
            }
            FsOp::Rename { from, .. } => {
                if let Some(to) = &done.made {
                    self.retarget(from, to);
                }
            }
            FsOp::Trash { path } | FsOp::Delete { path } => {
                let next = self.explorer.neighbour(path);
                fx.extend(self.forget(path));
                let sel = self.explorer.selected.as_deref();
                if sel.is_none_or(|s| within(s, path)) {
                    self.explorer.selected = next;
                }
                return fx;
            }
            _ => {}
        }
        if let Some(made) = done.made {
            if done.open {
                let tab = Tab::File(made.clone());
                self.tabs.open(tab.clone());
                self.tabs.pin(&tab);
                fx.extend(self.activated());
            }
            self.explorer.selected = Some(made);
        }
        fx
    }

    fn retarget(&mut self, from: &str, to: &str) {
        let map = |p: &str| moved(p, from, to);
        self.tabs.rename(|t| match t {
            Tab::File(p) => map(p).map(Tab::File),
            Tab::Preview(p) => map(p).map(Tab::Preview),
            _ => None,
        });
        self.previews.rename(map);
        let e = &mut self.editors;
        e.docs = std::mem::take(&mut e.docs)
            .into_iter()
            .map(|(k, d)| (map(&k).unwrap_or(k), d))
            .collect();
        e.views = std::mem::take(&mut e.views)
            .into_iter()
            .map(|((g, k), v)| ((g, map(&k).unwrap_or(k)), v))
            .collect();
        e.pdfs = std::mem::take(&mut e.pdfs)
            .into_iter()
            .map(|(k, d)| (map(&k).unwrap_or(k), d))
            .collect();
        e.blames.rekey(map);
        let x = &mut self.explorer;
        x.expanded = std::mem::take(&mut x.expanded)
            .into_iter()
            .map(|d| map(&d).unwrap_or(d))
            .collect();
        x.listings = std::mem::take(&mut x.listings)
            .into_iter()
            .map(|(d, l)| (map(&d).unwrap_or(d), l))
            .collect();
        let e = &mut self.editors;
        for bar in e.bars.values_mut() {
            if let Some((rel, _)) = &mut bar.found
                && let Some(new) = map(rel)
            {
                *rel = new;
            }
        }
    }

    fn forget(&mut self, gone: &str) -> Vec<Effect> {
        let before = self.tabs.active().cloned();
        let clean: Vec<String> = self
            .tabs
            .layout()
            .groups()
            .iter()
            .flat_map(|g| g.tabs.iter())
            .filter_map(|t| match t {
                Tab::File(p) | Tab::Preview(p) if within(p, gone) => Some(p.clone()),
                _ => None,
            })
            .filter(|p| !self.editors.model(p).is_some_and(EditorModel::is_dirty))
            .collect();
        self.tabs
            .retain(|t| !matches!(t, Tab::File(p) | Tab::Preview(p) if clean.contains(p)));
        for p in &clean {
            self.drop_unshown(p);
        }
        let latest = self.latest();
        let mut fx: Vec<Effect> = self
            .editors
            .docs
            .iter_mut()
            .filter(|(rel, _)| within(rel, gone))
            .filter_map(|(rel, doc)| match doc {
                Doc::Open(m) => Some(Effect::Check(rel.clone(), m.check_job(latest, false))),
                _ => None,
            })
            .collect();
        if self.tabs.active() != before.as_ref() {
            fx.extend(self.activated());
        }
        fx
    }
}

impl Explorer {
    pub(crate) fn current_dir(&self) -> String {
        let Some(sel) = &self.selected else {
            return String::new();
        };
        match self.shown_rows().iter().find(|r| r.id.path == *sel) {
            Some(r) if r.id.dir => sel.clone(),
            Some(_) => parent(sel).to_owned(),
            None => String::new(),
        }
    }

    fn neighbour(&self, gone: &str) -> Option<String> {
        let rows = self.shown_rows();
        let ix = rows.iter().position(|r| r.id.path == gone)?;
        let depth = rows[ix].depth;
        rows[ix + 1..]
            .iter()
            .find(|r| r.depth <= depth)
            .or_else(|| ix.checked_sub(1).and_then(|i| rows.get(i)))
            .map(|r| r.id.path.clone())
    }
}

impl Explorer {
    fn shown_rows(&self) -> &[Row<ExplorerId>] {
        self.doc.get().map_or(&[], |d| d.rows.as_slice())
    }

    pub(in crate::views::repo::model) fn toggle_ignored(&mut self) -> Vec<Effect> {
        vec![Effect::ShowIgnored(!self.show_ignored)]
    }

    pub(crate) fn explorer_menu_items(&self) -> Option<Vec<crate::widgets::menu::Item<Act, ()>>> {
        let open = self.menu.as_ref()?;
        Some(menu::items(&open.target, self.clipboard.is_some()))
    }

    pub(in crate::views::repo::model) fn prompt_edit(&mut self, text: String) {
        if let Some(p) = &mut self.prompt {
            p.text = text;
        }
    }

    fn spend(&mut self, op: &FsOp, n: usize) {
        let FsOp::Paste {
            paths,
            mode: ClipMode::Cut,
            ..
        } = op
        else {
            return;
        };
        if self.clipboard != Some((ClipMode::Cut, paths.clone())) {
            return;
        }
        self.clipboard = paths
            .get(n..)
            .filter(|rest| !rest.is_empty())
            .map(|rest| (ClipMode::Cut, rest.to_vec()));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::super::Msg;
    use super::super::super::fixtures::{at, kinds};
    use super::super::tests::explored;
    use super::*;
    use crate::views::repo::model::explorer_ops::IgnoreFile;
    use crate::views::repo::model::{EditorInput, Input};
    use mono_core::editor::Command;

    fn file(p: &str) -> Tab {
        Tab::File(p.into())
    }

    fn selected(m: &RepoModel) -> Option<&str> {
        m.explorer.selected.as_deref()
    }

    #[test]
    fn a_single_press_previews_and_the_next_one_replaces_it() {
        let mut m = explored();
        m.update(Msg::OpenFile("src/a.rs".into()));
        assert!(m.tabs.is_preview(&file("src/a.rs")));
        assert_eq!(selected(&m), Some("src/a.rs"));
        assert!(m.explorer.focused, "the press gave the Explorer the keys");
        m.update(Msg::OpenFile("c.txt".into()));
        assert!(!m.tabs.shows(&file("src/a.rs")), "replaced");
        assert!(!m.editors.docs.contains_key("src/a.rs"), "and forgotten");
        let fx = m.update(Msg::PinFile("c.txt".into()));
        assert!(kinds(&fx).is_empty(), "already read");
        assert!(!m.tabs.is_preview(&file("c.txt")));
        m.update(Msg::OpenFile("notes.txt".into()));
        assert!(m.tabs.shows(&file("c.txt")) && m.tabs.is_preview(&file("notes.txt")));
        assert!(m.update(Msg::PinFile("src".into())).is_empty());
        m.update(Msg::Changed(at(2)));
        assert!(m.update(Msg::PinFile("notes.txt".into())).is_empty());
    }

    #[test]
    fn an_edit_pins_the_preview_tab() {
        let mut m = explored();
        m.update(Msg::OpenFile("c.txt".into()));
        m.update(Msg::DocLoaded(
            "c.txt".into(),
            Ok(Arc::new(crate::testing::editor_model("c.txt", "a\n"))),
        ));
        let edit = |input| Msg::Edit {
            group: 0,
            rel: "c.txt".into(),
            input: EditorInput {
                input,
                rows: 10,
                cols: 40,
            },
        };
        m.update(edit(Input::Command(Command::Move(
            mono_core::editor::document::Motion::Right,
            false,
        ))));
        assert!(m.tabs.is_preview(&file("c.txt")));
        assert!(!m.explorer.focused);
        m.update(edit(Input::Command(Command::Type("x".into()))));
        assert!(!m.tabs.is_preview(&file("c.txt")), "typed: pinned");
    }

    #[test]
    fn keys_move_the_selection_and_open_or_fold() {
        let mut m = explored();
        m.workspace = WorkspaceTab::Explorer;
        let key = |m: &mut RepoModel, k| m.update(Msg::ExplorerKey(k));
        assert!(!m.explorer_takes_keys());
        m.explorer.focused = true;
        key(&mut m, ExplorerKey::Down);
        assert_eq!(selected(&m), Some("src"), "the first row");
        key(&mut m, ExplorerKey::Right);
        assert_eq!(selected(&m), Some("src/a.rs"), "into the open folder");
        key(&mut m, ExplorerKey::Down);
        assert_eq!(selected(&m), Some("src/lib.rs"));
        key(&mut m, ExplorerKey::Left);
        assert_eq!(selected(&m), Some("src"), "to the parent");
        let fx = key(&mut m, ExplorerKey::Left);
        assert_eq!(kinds(&fx), ["layout"], "folded");
        assert!(!m.explorer.expanded.contains("src"));
        let fx = key(&mut m, ExplorerKey::Right);
        assert_eq!(kinds(&fx), ["layout"], "unfolded");
        key(&mut m, ExplorerKey::Up);
        assert_eq!(selected(&m), Some("src"), "stays at the top");
        m.explorer.selected = Some("c.txt".into());
        key(&mut m, ExplorerKey::Enter);
        assert!(m.tabs.shows(&file("c.txt")) && !m.tabs.is_preview(&file("c.txt")));
        key(&mut m, ExplorerKey::Rename);
        assert_eq!(
            m.explorer
                .prompt
                .as_ref()
                .map(|p| (p.kind, p.text.as_str())),
            Some((PromptKind::Rename, "c.txt"))
        );
        assert!(!m.explorer_takes_keys(), "the prompt has them");
        m.update(Msg::Escape);
        assert!(m.explorer.prompt.is_none());
        let fx = key(&mut m, ExplorerKey::Trash);
        assert!(matches!(&fx[..], [Effect::Fs(FsOp::Trash { path })] if path == "c.txt"));
        key(&mut m, ExplorerKey::Delete);
        assert_eq!(m.explorer.confirm_delete.as_deref(), Some("c.txt"));
        assert!(m.update(Msg::ConfirmDelete(false)).is_empty());
        key(&mut m, ExplorerKey::Delete);
        let fx = m.update(Msg::ConfirmDelete(true));
        assert!(matches!(&fx[..], [Effect::Fs(FsOp::Delete { path })] if path == "c.txt"));
        m.workspace = WorkspaceTab::Changes;
        assert!(key(&mut m, ExplorerKey::Down).is_empty());
    }

    #[test]
    fn the_menu_opens_on_live_rows_and_its_rows_act() {
        let mut m = explored();
        let open = |m: &mut RepoModel, path: Option<&str>| {
            m.update(Msg::ExplorerMenu {
                path: path.map(Into::into),
                at: (10.0, 20.0),
            })
        };
        open(&mut m, Some("src/a.rs"));
        assert!(m.takes_keys(), "the menu takes the arrows");
        assert_eq!(selected(&m), Some("src/a.rs"));
        let items = m.explorer.explorer_menu_items().unwrap();
        assert!(!items.is_empty());
        m.update(Msg::ExplorerPick(Act::Clip(ClipMode::Copy)));
        assert!(m.explorer.menu.is_none(), "a pick closes it");
        open(&mut m, None);
        let fx = m.update(Msg::ExplorerPick(Act::Paste));
        assert!(matches!(
            &fx[..],
            [Effect::Fs(FsOp::Paste { paths, into, mode: ClipMode::Copy })]
                if paths == &["src/a.rs".to_owned()] && into.is_empty()
        ));
        assert!(m.explorer.clipboard.is_some(), "a copy can be pasted again");
        open(&mut m, Some("c.txt"));
        m.update(Msg::ExplorerPick(Act::Clip(ClipMode::Cut)));
        open(&mut m, Some("src"));
        let fx = m.update(Msg::ExplorerPick(Act::Paste));
        assert!(matches!(&fx[..], [Effect::Fs(FsOp::Paste { into, .. })] if into == "src"));
        assert!(m.explorer.clipboard.is_some());
        for (act, want) in [
            (Act::CopyPath, "copy"),
            (Act::CopyRelative, "copy-text"),
            (Act::OpenDefault, "open-path"),
            (Act::Reveal, "open-path"),
            (Act::Duplicate, "fs"),
            (Act::Ignore(IgnoreFile::GitIgnore), "fs"),
            (Act::Trash, "fs"),
        ] {
            open(&mut m, Some("c.txt"));
            assert_eq!(kinds(&m.update(Msg::ExplorerPick(act))), [want], "{act:?}");
        }
        open(&mut m, Some("src/a.rs"));
        let fx = m.update(Msg::ExplorerPick(Act::Reveal));
        assert!(
            matches!(&fx[..], [Effect::OpenPath(p)] if p == "src"),
            "its folder"
        );
        open(&mut m, Some("src/a.rs"));
        let fx = m.update(Msg::ExplorerPick(Act::OpenTerminal));
        assert!(matches!(&fx[..], [Effect::OpenTerminal(p)] if p == "src"));
        open(&mut m, Some("src"));
        let fx = m.update(Msg::ExplorerPick(Act::OpenTerminal));
        assert!(matches!(&fx[..], [Effect::OpenTerminal(p)] if p == "src"));
        open(&mut m, None);
        assert!(m.update(Msg::ExplorerPick(Act::Rename)).is_empty());
        assert!(m.explorer.prompt.is_none());
        open(&mut m, Some("c.txt"));
        m.update(Msg::MenuKey(crate::widgets::menu::Key::Down));
        let fx = m.update(Msg::MenuKey(crate::widgets::menu::Key::Enter));
        assert!(
            m.explorer.prompt.is_some(),
            "New File, the first row: {fx:?}"
        );
        m.update(Msg::Escape);
        open(&mut m, Some("c.txt"));
        m.update(Msg::Escape);
        assert!(m.explorer.menu.is_none());
        assert!(open(&mut m, Some("nope")).is_empty());
        assert!(m.explorer.menu.is_none());
        m.update(Msg::Changed(at(2)));
        open(&mut m, Some("c.txt"));
        open(&mut m, None);
        assert!(m.explorer.menu.is_none());
    }

    #[test]
    fn a_row_gone_before_the_pick_is_refused_with_a_notice() {
        let mut m = explored();
        m.update(Msg::ExplorerMenu {
            path: Some("c.txt".into()),
            at: (0.0, 0.0),
        });
        m.update(Msg::Changed(at(2)));
        assert!(m.update(Msg::ExplorerPick(Act::Trash)).is_empty());
        assert!(m.explorer.notice.is_some());
    }

    #[test]
    fn the_prompt_makes_entries_in_the_current_folder() {
        let mut m = explored();
        m.explorer.selected = Some("src/a.rs".into());
        assert_eq!(m.explorer.current_dir(), "src");
        let fx = m.update(Msg::NewFile);
        assert_eq!(kinds(&fx), ["focus"]);
        assert_eq!(m.workspace, WorkspaceTab::Explorer);
        m.update(Msg::PromptEdit("b.rs".into()));
        let fx = m.update(Msg::PromptSubmit);
        assert!(matches!(
            &fx[..],
            [Effect::Fs(FsOp::NewFile { dir, name })] if dir == "src" && name == "b.rs"
        ));
        assert!(m.explorer.prompt.is_none());
        m.explorer.expanded.remove("src");
        m.explorer.selected = Some("src".into());
        m.update(Msg::ExplorerMenu {
            path: Some("src".into()),
            at: (0.0, 0.0),
        });
        let fx = m.update(Msg::ExplorerPick(Act::NewFolder));
        assert!(kinds(&fx).contains(&"layout") && kinds(&fx).contains(&"focus"));
        assert!(m.explorer.expanded.contains("src"));
        m.update(Msg::Escape);
        m.explorer.selected = None;
        assert_eq!(m.explorer.current_dir(), "");
        m.update(Msg::NewFile);
        assert_eq!(m.explorer.prompt.as_ref().map(|p| p.dir.as_str()), Some(""));
        m.explorer.prompt = Some(Prompt {
            kind: PromptKind::Rename,
            dir: "src".into(),
            target: "src/a.rs".into(),
            text: "z.rs".into(),
        });
        let fx = m.update(Msg::PromptSubmit);
        assert!(matches!(
            &fx[..],
            [Effect::Fs(FsOp::Rename { from, name })] if from == "src/a.rs" && name == "z.rs"
        ));
        let mut none = RepoModel::default();
        assert!(none.update(Msg::NewFile).is_empty());
    }

    #[test]
    fn a_finished_operation_lists_its_folders_and_opens_a_new_file() {
        let mut m = explored();
        let done = FsDone {
            made: Some("src/b.rs".into()),
            open: true,
        };
        let op = FsOp::Paste {
            paths: vec!["closed/b.rs".into()],
            into: "src".into(),
            mode: ClipMode::Cut,
        };
        let fx = m.update(Msg::FsDone(op, Ok(done)));
        let k = kinds(&fx);
        assert_eq!(
            k.iter().filter(|k| **k == "list").count(),
            1,
            "open folders only"
        );
        assert!(k.contains(&"load-doc"), "the new file is read");
        assert!(m.tabs.shows(&file("src/b.rs")) && !m.tabs.is_preview(&file("src/b.rs")));
        assert_eq!(selected(&m), Some("src/b.rs"));
        let op = FsOp::NewFile {
            dir: "closed".into(),
            name: "b.rs".into(),
        };
        let fx = m.update(Msg::FsDone(op, Err(FsError::Exists("src/b.rs".into()))));
        assert!(fx.is_empty(), "a closed folder is not listed");
        assert_eq!(
            m.explorer.notice.as_deref(),
            Some("src/b.rs already exists")
        );
        m.update(Msg::ExplorerMenu {
            path: None,
            at: (0.0, 0.0),
        });
        assert!(m.explorer.notice.is_none());
    }

    #[test]
    fn the_prompt_line_sits_under_its_folder() {
        let m = explored();
        let rows = &m.explorer.doc.get().unwrap().rows;
        let prompt = |kind, dir: &str| Prompt {
            kind,
            dir: dir.into(),
            target: String::new(),
            text: String::new(),
        };
        assert_eq!(lines(rows, None).len(), rows.len());
        let at_root = lines(rows, Some(&prompt(PromptKind::NewFile, "")));
        assert_eq!(at_root[0], Line::Prompt { depth: 0 });
        let in_src = lines(rows, Some(&prompt(PromptKind::NewFolder, "src")));
        assert_eq!(in_src[0], Line::Row(0));
        assert_eq!(in_src[1], Line::Prompt { depth: 1 });
        assert_eq!(in_src.len(), rows.len() + 1);
        let rename = lines(rows, Some(&prompt(PromptKind::Rename, "src")));
        assert_eq!(rename.len(), rows.len(), "a rename stays in its row");
        let lost = lines(rows, Some(&prompt(PromptKind::NewFile, "gone")));
        assert_eq!(lost.len(), rows.len(), "a folder not shown: no line");
    }

    fn previewing() -> RepoModel {
        let mut m = explored();
        m.update(Msg::OpenFile("c.txt".into()));
        m.update(Msg::DocLoaded(
            "c.txt".into(),
            Ok(Arc::new(crate::testing::editor_model("c.txt", "a\n"))),
        ));
        assert!(m.tabs.is_preview(&file("c.txt")));
        m
    }

    #[test]
    fn replace_all_pins_the_preview_tab() {
        use crate::views::repo::model::{BarAct, BarKind};
        let mut m = previewing();
        let bar = |m: &mut RepoModel, act| m.update(Msg::Bar { group: 0, act });
        bar(&mut m, BarAct::Open(BarKind::Replace));
        bar(&mut m, BarAct::Replacement("b".into()));
        for e in bar(&mut m, BarAct::Query("a".into())) {
            if let Effect::Find(group, rel, job) = e {
                let found = Arc::new(job.run());
                m.update(Msg::Found { group, rel, found });
            }
        }
        bar(&mut m, BarAct::ReplaceAll);
        assert!(m.editors.model("c.txt").unwrap().is_dirty(), "replaced");
        assert!(!m.tabs.is_preview(&file("c.txt")), "an edit pins");
        m.update(Msg::OpenFile("notes.txt".into()));
        assert!(m.tabs.shows(&file("c.txt")), "never closed with edits");
    }

    #[test]
    fn a_dirty_preview_is_pinned_rather_than_replaced() {
        let mut m = previewing();
        if let Some(crate::views::repo::model::Doc::Open(d)) = m.editors.docs.get_mut("c.txt") {
            d.command(Command::Type("x".into()));
        }
        assert!(m.tabs.is_preview(&file("c.txt")));
        m.update(Msg::OpenFile("notes.txt".into()));
        assert!(m.tabs.shows(&file("c.txt")), "the unsaved file stays");
        assert!(m.editors.model("c.txt").unwrap().is_dirty());
        assert!(m.tabs.is_preview(&file("notes.txt")));
    }

    fn done(made: Option<&str>) -> FsDone {
        FsDone {
            made: made.map(Into::into),
            open: false,
        }
    }

    #[test]
    fn a_refused_paste_lists_its_folders_and_keeps_the_cut() {
        let mut m = explored();
        m.explorer.clipboard = Some((ClipMode::Cut, vec!["c.txt".into()]));
        m.update(Msg::ExplorerMenu {
            path: Some("src".into()),
            at: (0.0, 0.0),
        });
        let fx = m.update(Msg::ExplorerPick(Act::Paste));
        let [Effect::Fs(op)] = &fx[..] else {
            panic!("{fx:?}")
        };
        let op = op.clone();
        assert!(m.explorer.clipboard.is_some(), "kept until it is done");
        let refused = Err(FsError::Exists("src/c.txt".into()));
        let fx = m.update(Msg::FsDone(op.clone(), refused));
        assert_eq!(kinds(&fx), ["list", "list"], "root and src, partly moved");
        assert!(
            m.explorer.clipboard.is_some(),
            "a refused paste keeps the cut"
        );
        m.update(Msg::FsDone(op, Ok(done(Some("src/c.txt")))));
        assert!(m.explorer.clipboard.is_none(), "moved: the cut is spent");
    }

    #[test]
    fn a_rename_takes_the_open_tab_and_its_document_along() {
        let mut m = previewing();
        let op = FsOp::Rename {
            from: "c.txt".into(),
            name: "d.txt".into(),
        };
        m.update(Msg::FsDone(op, Ok(done(Some("d.txt")))));
        assert!(m.tabs.shows(&file("d.txt")) && !m.tabs.shows(&file("c.txt")));
        assert!(m.tabs.is_preview(&file("d.txt")), "still the preview");
        assert!(m.editors.model("d.txt").is_some());
        assert!(m.editors.model("c.txt").is_none());
        assert_eq!(m.tabs.active(), Some(&file("d.txt")));
    }

    #[test]
    fn a_folder_rename_takes_every_tab_below_it_along() {
        let mut m = explored();
        m.update(Msg::PinFile("src/a.rs".into()));
        let doc = crate::testing::editor_model("src/a.rs", "fn a() {}\n");
        m.update(Msg::DocLoaded("src/a.rs".into(), Ok(Arc::new(doc))));
        m.update(Msg::PinFile("c.txt".into()));
        let op = FsOp::Rename {
            from: "src".into(),
            name: "lib".into(),
        };
        m.update(Msg::FsDone(op, Ok(done(Some("lib")))));
        assert!(m.tabs.shows(&file("lib/a.rs")) && !m.tabs.shows(&file("src/a.rs")));
        assert!(m.editors.model("lib/a.rs").is_some());
        assert!(m.editors.views.keys().all(|(_, r)| !r.starts_with("src/")));
        assert!(m.tabs.shows(&file("c.txt")), "others untouched");
        assert_eq!(selected(&m), Some("lib"));
    }

    #[test]
    fn a_delete_closes_clean_tabs_keeps_dirty_ones_and_selects_a_neighbour() {
        let mut m = previewing();
        m.explorer.selected = Some("c.txt".into());
        let gone = FsOp::Delete {
            path: "c.txt".into(),
        };
        let fx = m.update(Msg::FsDone(gone, Ok(done(None))));
        assert!(!m.tabs.shows(&file("c.txt")), "a clean tab closes");
        assert!(m.editors.model("c.txt").is_none());
        assert_eq!(selected(&m), Some("notes.txt"), "the next row");
        assert!(!kinds(&fx).contains(&"check"));
        let mut m = previewing();
        if let Some(crate::views::repo::model::Doc::Open(d)) = m.editors.docs.get_mut("c.txt") {
            d.command(Command::Type("x".into()));
        }
        m.explorer.selected = Some("notes.txt".into());
        let trash = FsOp::Trash {
            path: "c.txt".into(),
        };
        let fx = m.update(Msg::FsDone(trash, Ok(done(None))));
        assert!(m.tabs.shows(&file("c.txt")), "kept with its edits");
        assert!(kinds(&fx).contains(&"check"), "{fx:?}");
        assert_eq!(selected(&m), Some("notes.txt"), "another selection stays");
        let mut m = explored();
        m.update(Msg::PinFile("src/lib.rs".into()));
        m.explorer.selected = Some("src".into());
        let folder = FsOp::Trash { path: "src".into() };
        m.update(Msg::FsDone(folder, Ok(done(None))));
        assert!(!m.tabs.shows(&file("src/lib.rs")));
        assert_eq!(selected(&m), Some("target"), "the row after the folder");
        m.explorer.selected = Some("notes.txt".into());
        let last = FsOp::Delete {
            path: "notes.txt".into(),
        };
        m.update(Msg::FsDone(last, Ok(done(None))));
        assert_eq!(selected(&m), Some("c.txt"), "the row before");
    }

    #[test]
    fn a_listing_asked_before_an_operation_never_overwrites_the_relist() {
        let mut m = explored();
        let ask = |fx: Vec<Effect>| {
            fx.into_iter()
                .find_map(|e| match e {
                    Effect::ListDir(g, seq, dir) if dir == "src" => Some((g, seq)),
                    _ => None,
                })
                .unwrap()
        };
        m.update(Msg::ExpandDir("src".into()));
        let mut stale = m.explorer.listings["src"].clone();
        stale.generation = 0;
        m.explorer.listings.insert("src".into(), stale);
        let old = ask(m.update(Msg::ExpandDir("src".into())));
        let op = FsOp::NewFile {
            dir: "src".into(),
            name: "b.rs".into(),
        };
        let new = ask(m.update(Msg::FsDone(op, Ok(done(Some("src/b.rs"))))));
        assert_eq!(old.0, new.0, "the same generation");
        assert!(new.1 > old.1, "a later request");
        let entry = |name: &str| mono_git::read::DirEntry {
            name: name.into(),
            dir: false,
            ignored: false,
            lossy: false,
        };
        let listed = |m: &mut RepoModel, (g, seq): (u64, u64), names: &[&str]| {
            let entries = names.iter().map(|n| entry(n)).collect();
            m.update(Msg::Listed(
                g,
                seq,
                "src".into(),
                Ok(Some(Arc::new(entries))),
            ));
        };
        listed(&mut m, new, &["a.rs", "b.rs"]);
        listed(&mut m, old, &["a.rs"]);
        let names: Vec<&str> = m.explorer.listings["src"]
            .entries
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names, ["a.rs", "b.rs"], "the older answer is dropped");
        m.update(Msg::Listed(old.0, old.1, "src".into(), Ok(None)));
        assert!(m.explorer.expanded.contains("src"));
    }
}
