use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use mono_core::domain::{Repo, RepoId, mute_for, valid_mute};
use mono_core::settings::{AgentSettings, GeneralSettings, RepositorySettings, Settings, Shelf};
use mono_core::store::repos::Meta;
use mono_core::zone::LocalZone;
use mono_git::run::Git;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::menu::MuteFor;
use super::model::{Loaded, Project, ShelfEdit, Write};
use crate::views::repo::editor;
use crate::views::repo::jobs::git_from;

fn open(db: Option<&Path>) -> Result<Settings, String> {
    let db = db.ok_or("no settings database: set MONOCHROME_DB or HOME")?;
    Settings::open_at(db).map_err(|e| format!("{}: {e:#}", db.display()))
}

fn git(settings: &Settings, search: &OsStr) -> Result<Git, String> {
    git_from(Some(settings), search).map_err(|e| format!("{}: {}", e.title, e.detail))
}

fn project(r: Repo) -> Project {
    Project {
        id: r.id,
        name: r.name,
        path: r.path,
        meta: r.meta,
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

pub(crate) fn load(
    db: Option<&Path>,
    search: &OsStr,
    register: &[PathBuf],
    shelf: Option<&str>,
) -> Result<Loaded, String> {
    let settings = open(db)?;
    let mut out = Loaded::default();
    if !register.is_empty() {
        let git = git(&settings, search)?;
        for path in register {
            match register_with(&settings, &git, path, shelf) {
                Ok(id) => out.registered.push(id),
                Err(e) => out.errors.push(e),
            }
        }
    }
    match AgentSettings::profiles(&settings) {
        Ok(lines) => out.profiles = lines.into_iter().map(|l| l.name).collect(),
        Err(e) => out.errors.push(format!("profiles: {e}")),
    }
    let keys = std::iter::once(String::new()).chain(out.profiles.iter().cloned());
    for name in keys {
        match RepositorySettings::shelf(&settings, &name) {
            Ok(s) => {
                out.shelves.insert(name.clone(), s);
            }
            Err(e) => out.errors.push(format!("projects of {name:?}: {e}")),
        }
    }
    out.projects = RepositorySettings::list(&settings)
        .map_err(mono_core::err::text)?
        .into_iter()
        .map(project)
        .collect();
    match GeneralSettings::editors(&settings) {
        Ok(editors) => out.editors = editors,
        Err(e) => out.errors.push(format!("editors: {e}")),
    }
    out.now = now_unix();
    Ok(out)
}

pub(crate) fn register(
    db: Option<&Path>,
    search: &OsStr,
    path: &Path,
    shelf: Option<&str>,
) -> Result<RepoId, String> {
    let settings = open(db)?;
    let git = git(&settings, search)?;
    register_with(&settings, &git, path, shelf)
}

fn project_root(git: &Git, path: &Path) -> PathBuf {
    match mono_git::read::toplevel(git, path) {
        Ok(top) if !top.as_os_str().is_empty() => top,
        _ => path.to_owned(),
    }
}

fn register_with(
    settings: &Settings,
    git: &Git,
    path: &Path,
    shelf: Option<&str>,
) -> Result<RepoId, String> {
    if !path.is_dir() {
        return Err(format!("{}: not a directory", path.display()));
    }
    let root = project_root(git, path);
    let name = match root.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => root.display().to_string(),
    };
    let id = RepositorySettings::register(settings, &root, &name)
        .map(|r| r.id)
        .map_err(|e| format!("{}: {e}", root.display()))?;
    if let Some(profile) = shelf {
        RepositorySettings::shelve(settings, profile, id).map_err(mono_core::err::text)?;
    }
    Ok(id)
}

fn leave(
    settings: &Settings,
    profile: &str,
    (id, others): (RepoId, &[String]),
    purge: Option<&Path>,
) -> Result<(), String> {
    let text = |e: mono_core::settings::Error| e.to_string();
    let mut held = false;
    for other in others.iter().filter(|o| *o != profile) {
        held |= RepositorySettings::shelf(settings, other)
            .map_err(text)?
            .members
            .contains_key(&id);
    }
    if let (Some(data), false) = (purge, held) {
        purge_sessions(data, id)?;
    }
    RepositorySettings::unshelve(settings, profile, id).map_err(text)?;
    if !held {
        RepositorySettings::unregister(settings, id).map_err(text)?;
    }
    Ok(())
}

fn purge_sessions(db: &Path, id: RepoId) -> Result<(), String> {
    use mono_agents::session_checkout::{Claims, Solo, purge_repo};
    let store = crate::views::repo::jobs::open_store_at(db).ok_or("the store cannot be opened")?;
    let data = db.parent().ok_or("the store directory is not known")?;
    let repo = mono_core::store::repos::get(store.conn(), id)
        .map_err(mono_core::err::text)?
        .ok_or("the project is not registered")?;
    let git = mono_git::run::Git::locate().map_err(|e| format!("git: {e}"))?;
    let solo = Solo {
        store: &store,
        claims: Claims::default(),
    };
    purge_repo(&git, &solo, &repo, data).map(drop)
}

fn shelf_write(
    settings: &Settings,
    profile: &str,
    edit: &ShelfEdit,
    db: Option<&Path>,
) -> Result<(), String> {
    let text = |e: mono_core::settings::Error| e.to_string();
    let change = |f: &dyn Fn(&mut Shelf) -> mono_core::settings::Result<()>| {
        RepositorySettings::edit_shelf(settings, profile, f).map_err(text)
    };
    match edit {
        ShelfEdit::Group(id, g) => change(&|s| s.set_group(*id, g)),
        ShelfEdit::Colour(g, c) => change(&|s| s.set_colour(g, c.as_deref())),
        ShelfEdit::Glyph(g, c) => change(&|s| s.set_glyph(g, c.as_deref())),
        ShelfEdit::Collapsed(names, on) => change(&|s| {
            s.set_collapsed(names, *on);
            Ok(())
        }),
        ShelfEdit::Rename(old, new) => change(&|s| s.rename_group(old, new)),
        ShelfEdit::Delete(g) => change(&|s| {
            s.delete_group(g);
            Ok(())
        }),
        ShelfEdit::Member(id, true) => {
            RepositorySettings::shelve(settings, profile, *id).map_err(text)
        }
        ShelfEdit::Member(id, false) => {
            RepositorySettings::unshelve(settings, profile, *id).map_err(text)
        }
        ShelfEdit::Leave(id, others) => leave(settings, profile, (*id, others), None),
        ShelfEdit::LeaveWithSessions(id, others) => {
            let db = db.ok_or("the store is not known")?;
            leave(settings, profile, (*id, others), Some(db))
        }
    }
}

pub(crate) fn editors(db: Option<&Path>) -> Result<Vec<String>, String> {
    GeneralSettings::editors(&open(db)?).map_err(mono_core::err::text)
}

pub(crate) fn write(
    db: Option<&Path>,
    w: &Write,
    search_path: Option<&OsStr>,
    zone: &LocalZone,
) -> Result<(), String> {
    let settings = || open(db);
    let text = |e: mono_core::settings::Error| e.to_string();
    match w {
        Write::Meta(id, m) => RepositorySettings::set_meta(&settings()?, *id, m).map_err(text),
        Write::Rename(id, name) => {
            RepositorySettings::rename(&settings()?, *id, name).map_err(text)
        }
        Write::Mute(id, how) => {
            let until = mute_text(*how, now_unix(), zone)?;
            RepositorySettings::set_meta(&settings()?, *id, &Meta::MutedUntil(until)).map_err(text)
        }
        Write::Shelf(profile, edit) => shelf_write(&settings()?, profile, edit, db),
        Write::OpenFolder(dir) => open_folder(dir, search_path).map(drop),
        Write::OpenEditor { path, command } => {
            editor::start_dir(command, path, search_path).map(drop)
        }
    }
}

fn mute_text(how: MuteFor, now: i64, zone: &LocalZone) -> Result<Option<String>, String> {
    match how {
        MuteFor::Hour => mute_for(now, 3600)
            .map(Some)
            .ok_or_else(|| "the time is out of range".to_owned()),
        MuteFor::Tomorrow => midnight_text(now, zone).map(Some),
        MuteFor::Forever => Ok(Some(mono_core::domain::MUTE_FOREVER.to_owned())),
        MuteFor::Off => Ok(None),
    }
}

fn midnight_text(now: i64, zone: &LocalZone) -> Result<String, String> {
    let at = OffsetDateTime::from_unix_timestamp(now)
        .map_err(|_| "the time is out of range".to_owned())?;
    let text = zone
        .midnight_after(at)
        .format(&Rfc3339)
        .map_err(|e| format!("local midnight: {e}"))?;
    if valid_mute(&text) {
        Ok(text)
    } else {
        Err(format!("local midnight: unexpected value {text:?}"))
    }
}

pub(crate) fn open_folder(
    dir: &Path,
    path_var: Option<&OsStr>,
) -> Result<std::thread::JoinHandle<Option<std::process::ExitStatus>>, String> {
    let binary = editor::find_program(editor::OPENER, path_var, &mono_core::process::is_executable)
        .ok_or(format!("`{}` not found on PATH", editor::OPENER))?;
    mono_core::process::spawn_detached(&binary, &[dir.display().to_string()])
        .map_err(|e| format!("{}: {e}", binary.display()))
}

pub(crate) fn pick_image() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Choose a PNG image")
        .add_filter("PNG image", &["png"])
        .pick_file()
}

pub(crate) fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Add project")
        .pick_folder()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn load(
        db: Option<&Path>,
        register: &[PathBuf],
        shelf: Option<&str>,
    ) -> Result<Loaded, String> {
        super::load(db, &crate::testing::git_search(), register, shelf)
    }

    fn register(db: Option<&Path>, path: &Path, shelf: Option<&str>) -> Result<RepoId, String> {
        super::register(db, &crate::testing::git_search(), path, shelf)
    }

    #[test]
    fn a_profile_shelves_what_it_registers_and_a_delete_leaves_it_alone() {
        use mono_core::settings::ProfileLine;
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("m.db");
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let settings = Settings::open_at(&db).unwrap();
        let line = |name: &str| ProfileLine {
            name: name.into(),
            config_dir: tmp.path().join(name),
            git: None,
        };
        AgentSettings::set_profiles(&settings, &[line("Personal"), line("Work")]).unwrap();
        drop(settings);
        let l = load(Some(&db), std::slice::from_ref(&a), Some("Personal")).unwrap();
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.profiles, ["Personal", "Work"]);
        let ida = l.registered[0];
        assert!(l.shelves["Personal"].members.contains_key(&ida));
        assert!(l.shelves["Work"].members.is_empty());
        let idb = register(Some(&db), &b, Some("Work")).unwrap();
        let again = register(Some(&db), &a, Some("Work")).unwrap();
        assert_eq!(
            again, ida,
            "a known folder joins the profile, not the registry"
        );
        let go = |w: Write| write(Some(&db), &w, None, &LocalZone::utc()).unwrap();
        go(Write::Shelf(
            "Work".into(),
            ShelfEdit::Group(idb, "Ops".into()),
        ));
        go(Write::Shelf(
            "Work".into(),
            ShelfEdit::Colour("Ops".into(), Some("teal".into())),
        ));
        let l = load(Some(&db), &[], None).unwrap();
        assert_eq!(l.shelves["Work"].members[&idb], "Ops");
        assert!(l.shelves[""].members.is_empty(), "the profile-less shelf");
        let leave = |p: &str, id, others: &[&str]| {
            let others = others.iter().map(|o| (*o).to_owned()).collect();
            go(Write::Shelf(p.into(), ShelfEdit::Leave(id, others)));
        };
        leave("Work", ida, &["Personal"]);
        let l = load(Some(&db), &[], None).unwrap();
        let known = |l: &Loaded, id| l.projects.iter().any(|p| p.id == id);
        assert!(known(&l, ida), "Personal still holds it");
        assert!(!l.shelves["Work"].members.contains_key(&ida));
        leave("Work", idb, &["Personal"]);
        let l = load(Some(&db), &[], None).unwrap();
        assert!(!known(&l, idb), "no profile held it: unregistered");
        go(Write::Shelf("Work".into(), ShelfEdit::Member(ida, true)));
        go(Write::Shelf(
            "Personal".into(),
            ShelfEdit::Member(ida, false),
        ));
        let l = load(Some(&db), &[], None).unwrap();
        assert!(l.shelves["Work"].members.contains_key(&ida));
        assert!(l.shelves["Personal"].members.is_empty());
        let refused = write(
            Some(&db),
            &Write::Shelf("Work".into(), ShelfEdit::Group(idb, "X".into())),
            None,
            &LocalZone::utc(),
        );
        assert!(refused.is_err(), "a project outside the profile");
    }

    fn repo(git: &Git, dir: &Path) {
        git.raw(dir, &["init", "-q", "-b", "main"], Duration::from_secs(10))
            .unwrap();
    }

    #[test]
    fn load_registers_working_trees_and_plain_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("m.db");
        let work = tmp.path().join("acme");
        std::fs::create_dir_all(work.join("sub")).unwrap();
        let plain = tmp.path().join("plain");
        std::fs::create_dir(&plain).unwrap();
        let git = Git::locate().unwrap();
        repo(&git, &work);
        let loaded = load(Some(&db), &[work.join("sub"), plain], Some("")).unwrap();
        assert_eq!(loaded.registered.len(), 2);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let names: Vec<&str> = loaded.projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["acme", "plain"],
            "the folder without git stays a project"
        );
        let out = register(Some(&db), &db, None).unwrap_err();
        assert!(out.contains("not a directory"), "{out}");
        let p = &loaded.projects[0];
        assert_eq!((p.id, p.name.as_str()), (loaded.registered[0], "acme"));
        assert_eq!(loaded.shelves[""].members.len(), 2, "both on the shelf");
        let id = register(Some(&db), &work, None).unwrap();
        assert_eq!(id, p.id);
        let group = Write::Shelf(String::new(), ShelfEdit::Group(id, "Wombat".into()));
        write(Some(&db), &group, None, &LocalZone::utc()).unwrap();
        let again = load(Some(&db), &[], None).unwrap();
        assert_eq!(again.shelves[""].members[&id], "Wombat");
    }

    #[test]
    #[cfg_attr(target_os = "macos", ignore = "APFS refuses non-UTF-8 file names")]
    fn a_working_tree_whose_path_is_not_utf8_is_refused_not_mangled() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("m.db");
        let work = tmp.path().join(std::ffi::OsStr::from_bytes(b"acme-\xff"));
        std::fs::create_dir(&work).unwrap();
        repo(&Git::locate().unwrap(), &work);
        let e = register(Some(&db), &work, None).unwrap_err();
        assert!(e.contains("not valid UTF-8"), "{e}");
        assert!(load(Some(&db), &[], None).unwrap().projects.is_empty());
    }

    #[test]
    fn unreadable_settings_stop_registration_with_the_reason() {
        let tmp0 = tempfile::tempdir().unwrap();
        let broken = tmp0.path().join("registry.db");
        crate::testing::corrupt_registry(&broken);
        assert!(
            load(Some(&broken), &[], None)
                .unwrap_err()
                .contains("invalid")
        );

        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("bad.db");
        crate::testing::corrupt_settings(&db);
        let e = load(Some(&db), &[tmp.path().to_owned()], None).unwrap_err();
        assert!(
            e.starts_with("Cannot open the repository: git settings:"),
            "{e}"
        );
    }

    #[test]
    fn without_a_database_nothing_loads() {
        assert!(
            load(None, &[], None)
                .unwrap_err()
                .contains("no settings database")
        );
        assert!(register(None, Path::new("/"), None).is_err());
        let tmp = tempfile::tempdir().unwrap();
        let file = tempfile::NamedTempFile::new_in(tmp.path()).unwrap();
        let bad = file.path().join("m.db");
        assert!(load(Some(&bad), &[], None).is_err());
    }

    fn one_repo(dir: &Path) -> (PathBuf, RepoId) {
        let db = dir.join("m.db");
        let settings = Settings::open_at(&db).unwrap();
        let id = RepositorySettings::register(&settings, Path::new("/src/acme"), "acme")
            .unwrap()
            .id;
        (db, id)
    }

    #[test]
    fn a_delete_with_sessions_removes_their_rows_and_transcripts_a_plain_one_keeps_them() {
        use mono_core::domain::{Session, SessionId};
        use mono_core::store::{Store, sessions};
        let tmp = tempfile::tempdir().unwrap();
        let (db, _) = one_repo(tmp.path());
        let session_of = |id: RepoId| {
            let store = Store::open(&db).unwrap();
            let sid = SessionId::new();
            let path = sessions::transcript_path(tmp.path(), sid);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            crate::testing::put(&path, "{}");
            let s = Session {
                id: sid,
                workstream: None,
                harness: "claude".into(),
                model: "model-a".into(),
                started_at: time::OffsetDateTime::UNIX_EPOCH,
                ended_at: None,
                transcript_path: path.clone(),
            };
            sessions::insert(store.conn(), &s).unwrap();
            let o = sessions::Origin {
                repo: id,
                branch: None,
                title: "Session on main".into(),
                profile: None,
            };
            sessions::set_origin(store.conn(), sid, &o).unwrap();
            (sid, path)
        };
        let settings = Settings::open_at(&db).unwrap();
        let other = RepositorySettings::register(&settings, Path::new("/src/rock"), "rock")
            .unwrap()
            .id;
        drop(settings);
        let all = load(Some(&db), &[], None).unwrap();
        let acme = all.projects.iter().find(|p| p.name == "acme").unwrap().id;
        let (gone, gone_path) = session_of(acme);
        let (kept, kept_path) = session_of(other);
        let go = |e: ShelfEdit| {
            write(
                Some(&db),
                &Write::Shelf(String::new(), e),
                None,
                &LocalZone::utc(),
            )
        };
        go(ShelfEdit::LeaveWithSessions(acme, Vec::new())).unwrap();
        go(ShelfEdit::Leave(other, Vec::new())).unwrap();
        let store = Store::open(&db).unwrap();
        assert!(sessions::get(store.conn(), gone).unwrap().is_none());
        assert!(!gone_path.exists());
        assert!(
            sessions::get(store.conn(), kept).unwrap().is_some(),
            "a plain delete keeps it"
        );
        assert!(kept_path.exists());
        assert!(load(Some(&db), &[], None).unwrap().projects.is_empty());
    }

    #[test]
    fn a_mute_until_tomorrow_needs_no_program_and_is_stored_as_the_zones_midnight() {
        let tmp = tempfile::tempdir().unwrap();
        let (db, id) = one_repo(tmp.path());
        let nowhere = OsStr::new("/nonexistent/empty-path");
        let w = Write::Mute(id, MuteFor::Tomorrow);
        write(Some(db.as_path()), &w, Some(nowhere), &kyiv()).unwrap();
        let l = load(Some(&db), &[], None).unwrap();
        let until = l.projects[0].meta.muted_until.clone().unwrap();
        assert!(valid_mute(&until), "{until}");
        assert!(until.contains("T00:00:00+0"), "{until}");
    }

    #[test]
    fn every_write_reaches_the_database_and_the_next_load_shows_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (db, id) = one_repo(tmp.path());
        let db = Some(db.as_path());
        let go = |w: Write| write(db, &w, None, &LocalZone::utc()).unwrap();
        let shelf = |e: ShelfEdit| Write::Shelf(String::new(), e);
        go(shelf(ShelfEdit::Member(id, true)));
        go(Write::Meta(id, Meta::Pinned(true)));
        go(Write::Meta(id, Meta::Colour(Some("tag".into()))));
        go(Write::Rename(id, "Acme".into()));
        go(shelf(ShelfEdit::Group(id, "Wombat".into())));
        go(shelf(ShelfEdit::Colour(
            "Wombat".into(),
            Some("lane1".into()),
        )));
        go(shelf(ShelfEdit::Glyph("Wombat".into(), Some("owl".into()))));
        go(Write::Meta(id, Meta::Glyph(Some("fox".into()))));
        go(shelf(ShelfEdit::Collapsed(vec!["Wombat".into()], true)));
        go(Write::Mute(id, MuteFor::Forever));
        let l = load(db, &[], None).unwrap();
        assert_eq!(l.projects[0].name, "Acme");
        assert_eq!(l.shelves[""].members[&id], "Wombat");
        let m = &l.projects[0].meta;
        assert!(m.pinned && m.muted_at(l.now));
        assert_eq!(m.colour.as_deref(), Some("tag"));
        let g = &l.shelves[""].groups["Wombat"];
        assert_eq!((g.colour.as_deref(), g.collapsed), (Some("lane1"), true));
        assert_eq!(g.glyph.as_deref(), Some("owl"), "the group's avatar");
        assert_eq!(m.glyph.as_deref(), Some("fox"), "the project's avatar");
        let refused = write(
            db,
            &shelf(ShelfEdit::Glyph("Wombat".into(), Some("crab".into()))),
            None,
            &LocalZone::utc(),
        );
        assert!(refused.is_err(), "an old mascot is not an avatar");
        assert!(l.now > 1_700_000_000);
        go(Write::Mute(id, MuteFor::Off));
        go(Write::Mute(id, MuteFor::Hour));
        let m = &load(db, &[], None).unwrap().projects[0].meta;
        assert!(m.muted_at(now_unix()) && !m.muted_at(now_unix() + 7200));
        go(shelf(ShelfEdit::Rename(
            "Wombat".into(),
            "Monitoring".into(),
        )));
        let l = load(db, &[], None).unwrap();
        assert_eq!(l.shelves[""].members[&id], "Monitoring");
        go(shelf(ShelfEdit::Delete("Monitoring".into())));
        let l = load(db, &[], None).unwrap();
        assert!(l.shelves[""].members[&id].is_empty() && l.shelves[""].groups.is_empty());
        go(shelf(ShelfEdit::Leave(id, Vec::new())));
        assert!(load(db, &[], None).unwrap().projects.is_empty());
        assert!(write(db, &Write::Rename(id, "x".into()), None, &LocalZone::utc()).is_err());
        assert!(
            write(
                None,
                &Write::Meta(id, Meta::Pinned(true)),
                None,
                &LocalZone::utc()
            )
            .is_err()
        );
    }

    const KYIV: &str = "EET-2EEST,M3.5.0/3,M10.5.0/4";

    fn kyiv() -> LocalZone {
        LocalZone::posix(KYIV).unwrap()
    }

    fn unix(at: OffsetDateTime) -> i64 {
        at.unix_timestamp()
    }

    #[test]
    fn mute_durations_become_stored_values() {
        use time::macros::datetime;
        let zone = kyiv();
        assert_eq!(
            mute_text(MuteFor::Hour, 1_792_184_400, &zone)
                .unwrap()
                .as_deref(),
            Some("2026-10-16T22:00:00Z")
        );
        assert_eq!(
            mute_text(MuteFor::Forever, 0, &zone).unwrap().as_deref(),
            Some("forever")
        );
        assert_eq!(mute_text(MuteFor::Off, 0, &zone).unwrap(), None);
        let noon = unix(datetime!(2026-10-16 09:00 UTC));
        assert_eq!(
            mute_text(MuteFor::Tomorrow, noon, &zone)
                .unwrap()
                .as_deref(),
            Some("2026-10-17T00:00:00+03:00")
        );
        assert!(mute_text(MuteFor::Hour, i64::MAX, &zone).is_err());
        assert!(mute_text(MuteFor::Tomorrow, i64::MAX, &zone).is_err());
    }

    #[test]
    fn tomorrow_is_the_next_local_midnight_with_its_own_offset_across_a_switch() {
        use time::macros::datetime;
        let zone = kyiv();
        let tomorrow = |at| {
            mute_text(MuteFor::Tomorrow, unix(at), &zone)
                .unwrap()
                .unwrap()
        };
        assert_eq!(
            tomorrow(datetime!(2026-03-28 12:00 UTC)),
            "2026-03-29T00:00:00+02:00",
            "the night before the spring switch ends in winter time"
        );
        assert_eq!(
            tomorrow(datetime!(2026-03-29 12:00 UTC)),
            "2026-03-30T00:00:00+03:00"
        );
        assert_eq!(
            tomorrow(datetime!(2026-10-24 12:00 UTC)),
            "2026-10-25T00:00:00+03:00"
        );
        assert_eq!(
            tomorrow(datetime!(2026-10-25 12:00 UTC)),
            "2026-10-26T00:00:00+02:00"
        );
        assert_eq!(
            tomorrow(datetime!(2026-07-15 20:59:59 UTC)),
            "2026-07-16T00:00:00+03:00",
            "one second before local midnight it is still today"
        );
        assert_eq!(
            tomorrow(datetime!(2026-07-15 21:00 UTC)),
            "2026-07-17T00:00:00+03:00",
            "at local midnight tomorrow is the day after"
        );
    }

    #[test]
    fn local_midnight_is_ahead_and_within_a_day() {
        use time::macros::datetime;
        let zone = kyiv();
        let now = unix(datetime!(2026-10-24 20:00 UTC));
        let text = mute_text(MuteFor::Tomorrow, now, &zone).unwrap().unwrap();
        assert!(valid_mute(&text), "{text}");
        let meta = mono_core::domain::RepoMeta {
            muted_until: Some(text),
            ..Default::default()
        };
        assert!(meta.muted_at(now), "midnight is ahead");
        assert!(
            !meta.muted_at(now + 25 * 3600 + 60),
            "and within a day (DST: 25 h)"
        );
    }

    #[test]
    fn the_folder_opens_through_xdg_open_by_argv_and_is_reaped() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("argv");
        let bin = tmp.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let fake = bin.join(editor::OPENER);
        crate::testing::put(
            &fake,
            format!("#!/bin/sh\necho \"$#:$1\" > '{}'\nexit 7\n", out.display()),
        );
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let dir = Path::new("/src/acme corp; rm -rf x");
        let reaper = open_folder(dir, Some(bin.as_os_str())).unwrap();
        assert_eq!(reaper.join().unwrap().and_then(|s| s.code()), Some(7));
        assert_eq!(
            crate::testing::read(&out).unwrap().trim(),
            "1:/src/acme corp; rm -rf x",
            "one argument, no shell"
        );
        let e = open_folder(dir, Some(OsStr::new(""))).unwrap_err();
        assert!(e.contains(editor::OPENER), "{e}");
    }

    #[test]
    fn an_editor_command_opens_the_project_and_a_bad_one_explains() {
        let e = write(
            None,
            &Write::OpenEditor {
                path: "/src/acme".into(),
                command: "/no/such/editor --x".into(),
            },
            Some(OsStr::new("")),
            &LocalZone::utc(),
        )
        .unwrap_err();
        assert!(e.contains("not found"), "{e}");
    }

    #[test]
    fn a_project_load_carries_the_editors_and_the_time() {
        let tmp = tempfile::tempdir().unwrap();
        let (db, _) = one_repo(tmp.path());
        let settings = Settings::open_at(&db).unwrap();
        GeneralSettings {
            editor: "code -n".into(),
            ..GeneralSettings::load(&settings).unwrap()
        }
        .save(&settings)
        .unwrap();
        let l = load(Some(&db), &[], None).unwrap();
        assert_eq!(l.editors, ["code -n"]);
    }

    #[test]
    fn a_folder_opener_that_cannot_start_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join(editor::OPENER);
        crate::testing::put(&fake, [0u8, 1, 2, 3]);
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let opened = open_folder(Path::new("/src"), Some(tmp.path().as_os_str()));
        if cfg!(target_os = "macos") {
            let status = opened.unwrap().join().unwrap();
            assert!(status.is_some_and(|s| !s.success()), "{status:?}");
        } else {
            let e = opened.unwrap_err();
            assert!(e.contains(editor::OPENER), "{e}");
        }
    }

    #[test]
    fn unreadable_group_data_or_editors_are_reported_not_hidden() {
        use mono_core::settings::{Setting, plant_shelf};
        use mono_core::store::Store;
        let tmp = tempfile::tempdir().unwrap();
        let (db, _) = one_repo(tmp.path());
        let store = Store::open(&db).unwrap();
        Setting::Editor.plant(store.conn(), "5").unwrap();
        let l = load(Some(&db), &[], None).unwrap();
        assert!(l.editors.is_empty());
        assert!(
            l.errors.iter().any(|e| e.starts_with("editors:")),
            "{:?}",
            l.errors
        );
        assert!(editors(Some(&db)).is_err());
        plant_shelf(store.conn(), "", "not json").unwrap();
        let l = load(Some(&db), &[], None).unwrap();
        assert!(
            l.errors.iter().any(|e| e.starts_with("projects of \"\"")),
            "{:?}",
            l.errors
        );
        assert!(!l.shelves.contains_key(""));
        assert_eq!(l.projects.len(), 1, "the projects still load");
    }
}
