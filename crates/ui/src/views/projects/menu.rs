use std::sync::Arc;

use mono_core::domain::RepoId;

use crate::widgets::menu::{Item, Nav};
use crate::widgets::pixmap::Pixmap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Project(RepoId),
    Group(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Name,
    NewGroup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MuteFor {
    Hour,
    Tomorrow,
    Forever,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Edit(Field, String),
    Submit(Field),
    PickLogo,
    ClearLogo,
    PickBackground,
    ClearBackground,
    Colour(Option<&'static str>),
    Glyph(Option<&'static str>),
    MoveTo(String),
    Shelve(String),
    Pin,
    OpenFolder,
    OpenEditor(usize),
    Mute(MuteFor),
    Notifications,
    ProjectSettings,
    Archive,
    Unarchive,
    Delete,
    CollapseAll,
    ExpandAll,
    DeleteGroup,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Slot {
    Header {
        draft: String,
        picture: Option<Arc<Pixmap>>,
    },
    Colours {
        current: Option<String>,
    },
    Glyphs {
        current: Option<String>,
        colour: Option<u32>,
        auto: &'static str,
    },
    NewGroup {
        draft: String,
    },
}

pub(crate) type Items = Vec<Item<Act, Slot>>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Menu {
    pub(crate) target: Target,
    pub(crate) at: (f32, f32),
    pub(crate) nav: Nav,
    pub(crate) name: String,
    pub(crate) new_group: String,
}

impl Menu {
    pub(crate) fn new(target: Target, at: (f32, f32), name: String) -> Self {
        Self {
            target,
            at,
            nav: Nav::default(),
            name,
            new_group: String::new(),
        }
    }
}

pub(crate) const HEADER_H: f32 = 44.0;
pub(crate) const COLOURS_H: f32 = 30.0;
pub(crate) const GLYPHS_H: f32 = 72.0;
pub(crate) const FIELD_H: f32 = 30.0;
