use super::ops::{ClipMode, IgnoreFile, parent};
use crate::widgets::menu::Item;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Folder,
    Root,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub path: String,
    pub kind: Kind,
    pub ignored: bool,
}

impl Target {
    pub(crate) fn root() -> Self {
        Self {
            path: String::new(),
            kind: Kind::Root,
            ignored: false,
        }
    }

    pub(crate) fn dir(&self) -> &str {
        match self.kind {
            Kind::File => parent(&self.path),
            Kind::Folder | Kind::Root => &self.path,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    NewFile,
    NewFolder,
    Reveal,
    OpenDefault,
    OpenTerminal,
    Clip(ClipMode),
    Duplicate,
    Paste,
    CopyPath,
    CopyRelative,
    Ignore(IgnoreFile),
    History,
    Why,
    Rename,
    Trash,
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Open {
    pub target: Target,
    pub at: (f32, f32),
}

pub(crate) const NO_HISTORY: &str = "no history view";

pub(crate) fn items(target: &Target, clip: bool) -> Vec<Item<Act, ()>> {
    let root = target.kind == Kind::Root;
    let entry = |label: &str, act: Act, hint: Option<&str>| {
        let item = Item::act(label, act);
        match (root, hint) {
            (true, _) => item.disabled("not on the root"),
            (false, Some(h)) => item.hint(h),
            (false, None) => item,
        }
    };
    let open = match target.kind {
        Kind::File => Item::act("Open in Default App", Act::OpenDefault),
        Kind::Folder | Kind::Root => {
            Item::act("Open in Default App", Act::OpenDefault).disabled("a folder: reveal it")
        }
    };
    let paste = if clip {
        Item::act("Paste", Act::Paste)
    } else {
        Item::act("Paste", Act::Paste).disabled("nothing cut or copied")
    };
    let ignore = |label: &str, file| {
        if target.ignored {
            Item::act(label, Act::Ignore(file)).disabled("ignored already")
        } else {
            entry(label, Act::Ignore(file), None)
        }
    };
    let why = match target.kind {
        Kind::File => Item::act("Why did this change?", Act::Why),
        Kind::Folder | Kind::Root => {
            Item::act("Why did this change?", Act::Why).disabled("a file only")
        }
    };
    vec![
        Item::act("New File", Act::NewFile).hint(&crate::keymap::keys("Ctrl+N")),
        Item::act("New Folder", Act::NewFolder),
        Item::Sep,
        Item::act("Reveal in File Manager", Act::Reveal),
        open,
        Item::act("Open in Terminal", Act::OpenTerminal),
        Item::Sep,
        entry("Cut", Act::Clip(ClipMode::Cut), None),
        entry("Copy", Act::Clip(ClipMode::Copy), None),
        entry("Duplicate", Act::Duplicate, None),
        paste,
        Item::Sep,
        Item::act("Copy Path", Act::CopyPath),
        entry("Copy Relative Path", Act::CopyRelative, None),
        Item::Sep,
        ignore("Add to .gitignore", IgnoreFile::GitIgnore),
        ignore("Add to .git/info/exclude", IgnoreFile::Exclude),
        Item::act("View History", Act::History).disabled(NO_HISTORY),
        why,
        Item::Sep,
        entry("Rename", Act::Rename, Some("F2")),
        entry("Trash", Act::Trash, Some("Delete")).danger(),
        entry(
            "Delete",
            Act::Delete,
            Some(&crate::keymap::keys("Ctrl+Delete")),
        )
        .danger(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(target: &Target, clip: bool) -> Vec<(String, bool)> {
        items(target, clip)
            .into_iter()
            .filter_map(|i| match i {
                Item::Act { label, enabled, .. } => Some((label, enabled)),
                _ => None,
            })
            .collect()
    }

    fn of(path: &str, kind: Kind) -> Target {
        Target {
            path: path.into(),
            kind,
            ignored: false,
        }
    }

    #[test]
    fn a_file_a_folder_and_the_root_offer_their_rows() {
        let labels = [
            "New File",
            "New Folder",
            "Reveal in File Manager",
            "Open in Default App",
            "Open in Terminal",
            "Cut",
            "Copy",
            "Duplicate",
            "Paste",
            "Copy Path",
            "Copy Relative Path",
            "Add to .gitignore",
            "Add to .git/info/exclude",
            "View History",
            "Why did this change?",
            "Rename",
            "Trash",
            "Delete",
        ];
        let y = true;
        let n = false;
        let file = [y, y, y, y, y, y, y, y, n, y, y, y, y, n, y, y, y, y];
        let folder = [y, y, y, n, y, y, y, y, n, y, y, y, y, n, n, y, y, y];
        let root = [y, y, y, n, y, n, n, n, n, y, n, n, n, n, n, n, n, n];
        for (target, want) in [
            (of("src/a.rs", Kind::File), file),
            (of("src", Kind::Folder), folder),
            (Target::root(), root),
        ] {
            let got = table(&target, false);
            let names: Vec<&str> = got.iter().map(|(l, _)| l.as_str()).collect();
            assert_eq!(names, labels);
            let on: Vec<bool> = got.iter().map(|(_, e)| *e).collect();
            assert_eq!(on, want, "{:?}", target.kind);
        }
        for target in [of("a", Kind::File), of("d", Kind::Folder), Target::root()] {
            assert!(table(&target, true).contains(&("Paste".into(), true)));
        }
        let mut ignored = of("target", Kind::Folder);
        ignored.ignored = true;
        let got = table(&ignored, false);
        assert!(got.contains(&("Add to .gitignore".into(), false)));
        assert!(got.contains(&("Add to .git/info/exclude".into(), false)));
    }

    #[test]
    fn no_row_menu_offers_the_ignored_toggle() {
        for target in [of("a", Kind::File), of("d", Kind::Folder), Target::root()] {
            assert!(
                !table(&target, false)
                    .iter()
                    .any(|(l, _)| l.contains("Ignored")),
                "{:?}",
                target.kind
            );
        }
    }

    #[test]
    fn destructive_rows_are_marked_and_chords_shown() {
        let all = items(&of("a", Kind::File), false);
        let row = |name: &str| {
            all.iter()
                .find_map(|i| match i {
                    Item::Act {
                        label,
                        hint,
                        danger,
                        ..
                    } if label == name => Some((hint.clone(), *danger)),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(row("Trash"), (Some("Delete".into()), true));
        assert_eq!(
            row("Delete"),
            (Some(crate::keymap::keys("Ctrl+Delete")), true)
        );
        assert_eq!(row("Rename"), (Some("F2".into()), false));
        assert_eq!(
            row("New File"),
            (Some(crate::keymap::keys("Ctrl+N")), false)
        );
        assert_eq!(row("Open in Terminal"), (None, false));
        assert_eq!(row("View History"), (Some(NO_HISTORY.into()), false));
    }

    #[test]
    fn new_entries_go_into_the_folder_or_beside_the_file() {
        assert_eq!(of("src/a.rs", Kind::File).dir(), "src");
        assert_eq!(of("top", Kind::File).dir(), "");
        assert_eq!(of("src", Kind::Folder).dir(), "src");
        assert_eq!(Target::root().dir(), "");
    }
}
