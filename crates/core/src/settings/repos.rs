use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::domain::{AVATAR_NAMES, Repo, RepoId, RepoMeta, valid_mute};
use crate::store::repos::{self, Meta};

use super::{Error, Result, Scope, Setting, Settings, immediate};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMeta {
    #[serde(default)]
    pub colour: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub glyph: Option<String>,
}

const NAME_MAX: usize = 80;
const GROUP_MAX: usize = 40;
const SHELF_PREFIX: &str = "projects.shelf.";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shelf {
    #[serde(default)]
    pub members: HashMap<RepoId, String>,
    #[serde(default)]
    pub groups: BTreeMap<String, GroupMeta>,
}

fn group_label(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("a group needs a name".into()));
    }
    if name.chars().count() > GROUP_MAX {
        return Err(Error::Invalid(format!("at most {GROUP_MAX} characters")));
    }
    if name.chars().any(char::is_control) {
        return Err(Error::Invalid("no control characters".into()));
    }
    Ok(name.to_owned())
}

impl Shelf {
    pub fn set_group(&mut self, id: RepoId, name: &str) -> Result<()> {
        let name = if name.trim().is_empty() {
            String::new()
        } else {
            group_label(name)?
        };
        let Some(group) = self.members.get_mut(&id) else {
            return Err(Error::Invalid("the project is not in this profile".into()));
        };
        *group = name;
        self.prune();
        Ok(())
    }

    fn meta(&mut self, name: &str) -> Result<&mut GroupMeta> {
        let name = group_label(name)?;
        Ok(self.groups.entry(name).or_default())
    }

    pub fn set_colour(&mut self, name: &str, colour: Option<&str>) -> Result<()> {
        if let Some(c) = colour {
            token(c, "colour")?;
        }
        self.meta(name)?.colour = colour.map(str::to_owned);
        Ok(())
    }

    pub fn set_glyph(&mut self, name: &str, glyph: Option<&str>) -> Result<()> {
        if let Some(g) = glyph {
            avatar(g)?;
        }
        self.meta(name)?.glyph = glyph.map(str::to_owned);
        Ok(())
    }

    pub fn set_collapsed(&mut self, names: &[String], collapsed: bool) {
        for name in names {
            self.groups.entry(name.clone()).or_default().collapsed = collapsed;
        }
    }

    pub fn rename_group(&mut self, old: &str, new: &str) -> Result<()> {
        let new = group_label(new)?;
        for group in self.members.values_mut().filter(|g| *g == old) {
            group.clone_from(&new);
        }
        if let Some(meta) = self.groups.remove(old) {
            self.groups.entry(new).or_insert(meta);
        }
        Ok(())
    }

    pub fn delete_group(&mut self, name: &str) {
        for group in self.members.values_mut().filter(|g| *g == name) {
            group.clear();
        }
        self.groups.remove(name);
    }

    fn prune(&mut self) {
        let used: std::collections::HashSet<&String> = self.members.values().collect();
        self.groups.retain(|name, _| used.contains(name));
    }
}

fn shelf_key(profile: &str) -> String {
    format!("{SHELF_PREFIX}{profile}")
}

fn read_shelf(conn: &rusqlite::Connection, profile: &str) -> Result<Shelf> {
    match crate::store::settings::get_text(conn, "global", &shelf_key(profile))? {
        Some(t) => Ok(serde_json::from_str(&t)?),
        None => Ok(Shelf::default()),
    }
}

fn write_shelf(conn: &rusqlite::Connection, profile: &str, shelf: &Shelf) -> Result<()> {
    Ok(crate::store::settings::set_text(
        conn,
        "global",
        &shelf_key(profile),
        &serde_json::to_string(shelf)?,
    )?)
}

/// For tests of how a reader treats a shelf row that stopped parsing.
#[cfg(any(test, feature = "test-support"))]
pub fn plant_shelf(
    conn: &rusqlite::Connection,
    profile: &str,
    text: &str,
) -> crate::store::Result<()> {
    crate::store::settings::set_text(conn, "global", &shelf_key(profile), text)
}

fn token(t: &str, what: &str) -> Result<()> {
    let ok = !t.is_empty()
        && t.len() <= 24
        && t.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    ok.then_some(())
        .ok_or_else(|| Error::Invalid(format!("{what} must be 1 to 24 of a-z, 0-9, _")))
}

fn avatar(name: &str) -> Result<()> {
    AVATAR_NAMES
        .contains(&name)
        .then_some(())
        .ok_or_else(|| Error::Invalid(format!("avatar must be one of {}", AVATAR_NAMES.join(", "))))
}

fn check(meta: &Meta) -> Result<()> {
    match meta {
        Meta::Colour(Some(c)) => token(c, "colour"),
        Meta::Glyph(Some(g)) => avatar(g),
        Meta::LogoPath(Some(p)) | Meta::BackgroundPath(Some(p)) if !p.is_absolute() => {
            Err(Error::Invalid("an image path must be absolute".into()))
        }
        Meta::MutedUntil(Some(m)) if !valid_mute(m) => Err(Error::Invalid(
            "muted until: forever or an RFC 3339 time".into(),
        )),
        _ => Ok(()),
    }
}

pub struct RepositorySettings;

impl RepositorySettings {
    pub fn list(settings: &Settings) -> Result<Vec<Repo>> {
        Ok(repos::list(settings.store().conn())?)
    }

    pub fn set_default_branch(settings: &Settings, id: RepoId, branch: &str) -> Result<()> {
        let value = Setting::DefaultBranch
            .parse(branch)
            .map_err(Error::Invalid)?;
        settings.write(&Scope::Repo(id), Setting::DefaultBranch, &value)
    }

    pub fn set_allow_direct_commits(settings: &Settings, id: RepoId, allow: bool) -> Result<()> {
        let value = Setting::AllowDirectCommits
            .parse(&allow.to_string())
            .map_err(Error::Invalid)?;
        settings.write(&Scope::Repo(id), Setting::AllowDirectCommits, &value)
    }

    pub fn set_meta(settings: &Settings, id: RepoId, meta: &Meta) -> Result<()> {
        check(meta)?;
        if repos::set_meta(settings.store().conn(), id, meta)? {
            Ok(())
        } else {
            Err(Error::Invalid("unknown repository".into()))
        }
    }

    pub fn rename(settings: &Settings, id: RepoId, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("the name cannot be empty".into()));
        }
        if name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
            return Err(Error::Invalid(format!(
                "at most {NAME_MAX} characters, no control characters"
            )));
        }
        if repos::set_name(settings.store().conn(), id, name)? {
            Ok(())
        } else {
            Err(Error::Invalid("unknown repository".into()))
        }
    }

    pub fn register(settings: &Settings, path: &Path, name: &str) -> Result<Repo> {
        let store = settings.store();
        if let Some(existing) = repos::get_by_path(store.conn(), path)? {
            return Ok(existing);
        }
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("the repository name cannot be empty".into()));
        }
        let repo = Repo {
            id: RepoId::new(),
            path: path.to_owned(),
            name: name.to_owned(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo)?;
        Ok(repo)
    }

    pub fn shelf(settings: &Settings, profile: &str) -> Result<Shelf> {
        read_shelf(settings.store().conn(), profile)
    }

    pub fn edit_shelf(
        settings: &Settings,
        profile: &str,
        f: impl FnOnce(&mut Shelf) -> Result<()>,
    ) -> Result<()> {
        immediate(settings, |conn| {
            let mut shelf = read_shelf(conn, profile)?;
            f(&mut shelf)?;
            write_shelf(conn, profile, &shelf)
        })
    }

    pub fn shelve(settings: &Settings, profile: &str, id: RepoId) -> Result<()> {
        if repos::get(settings.store().conn(), id)?.is_none() {
            return Err(Error::Invalid("unknown repository".into()));
        }
        Self::edit_shelf(settings, profile, |s| {
            s.members.entry(id).or_default();
            Ok(())
        })
    }

    pub fn unshelve(settings: &Settings, profile: &str, id: RepoId) -> Result<()> {
        Self::edit_shelf(settings, profile, |s| {
            s.members.remove(&id);
            s.prune();
            Ok(())
        })
    }

    pub fn unregister(settings: &Settings, id: RepoId) -> Result<bool> {
        let scope = Scope::Repo(id);
        let had = immediate(settings, |conn| {
            let had = repos::delete(conn, id)?;
            if had {
                crate::store::settings::delete_scope(conn, &scope.text())?;
            }
            Ok(had)
        })?;
        Ok(had)
    }
}
