use std::fs;

use mono_core::domain::{RepoId, RepoMeta, SkillId};
use mono_core::store::repos;

use super::*;

const WORK: &str = "/home/acme/.claude-work";
const HOME: &str = "/home/acme/.claude";

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

struct Fx {
    data: tempfile::TempDir,
    _projects: tempfile::TempDir,
    store: Store,
    a: Repo,
    b: Repo,
}

fn project(root: &Path, name: &str) -> Repo {
    let path = root.join(name);
    fs::create_dir_all(&path).unwrap();
    git()
        .run(
            &path,
            &["init", "-q", "-b", "main"],
            std::time::Duration::from_secs(10),
        )
        .unwrap();
    let origin = format!("git@git.example.org:g/{name}.git");
    git()
        .run(
            &path,
            &["remote", "add", "origin", &origin],
            std::time::Duration::from_secs(10),
        )
        .unwrap();
    Repo {
        id: RepoId::new(),
        path,
        name: name.into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    }
}

fn skill(f: &Fx, repo: Option<&Repo>, name: &str, profile: Option<&str>, stale: bool) -> Skill {
    let k = Skill {
        id: SkillId::new(),
        repo: repo.map(|r| r.id),
        name: name.into(),
        body: format!("How to {name}.\n\nStep one."),
        sources: vec![],
        stale,
    };
    skills::insert_as(f.store.conn(), &k, profile).unwrap();
    k
}

fn fx() -> Fx {
    let (data, projects) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let store = Store::open_in_memory().unwrap();
    let (a, b) = (project(projects.path(), "a"), project(projects.path(), "b"));
    repos::insert(store.conn(), &a).unwrap();
    repos::insert(store.conn(), &b).unwrap();
    let f = Fx {
        data,
        _projects: projects,
        store,
        a,
        b,
    };
    skill(&f, None, "commits", Some(WORK), false);
    skill(&f, Some(&f.a), "deploy", Some(WORK), false);
    skill(&f, Some(&f.b), "elsewhere", Some(WORK), false);
    skill(&f, Some(&f.a), "old", Some(WORK), true);
    skill(&f, None, "blog", Some(HOME), false);
    skill(&f, Some(&f.a), "publish", Some(HOME), false);
    skill(&f, Some(&f.a), "nobody", None, false);
    let held = Skill {
        id: SkillId::new(),
        repo: Some(f.a.id),
        name: "proposed".into(),
        body: "b".into(),
        sources: vec![],
        stale: false,
    };
    skill_review::insert_draft(f.store.conn(), &held, None).unwrap();
    skills::set_profile(f.store.conn(), held.id, Some(WORK)).unwrap();
    f
}

fn listed(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir.join("skills"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[test]
fn a_profile_gets_its_global_and_this_projects_skills_and_nothing_else() {
    let f = fx();
    let work = render(&f.store, f.data.path(), &git(), &f.a, Some(WORK)).unwrap();
    assert_eq!(listed(&work.dir), ["commits", "deploy"]);
    let home = render(&f.store, f.data.path(), &git(), &f.a, Some(HOME)).unwrap();
    assert_eq!(listed(&home.dir), ["blog", "publish"]);
    assert_ne!(work.dir, home.dir);
    let there = render(&f.store, f.data.path(), &git(), &f.b, Some(WORK)).unwrap();
    assert_eq!(listed(&there.dir), ["commits", "elsewhere"]);
    assert!(work.dir.starts_with(f.data.path().join(PLUGINS)));
    let unknown = render(&f.store, f.data.path(), &git(), &f.a, None).unwrap();
    assert_eq!(listed(&unknown.dir), ["nobody"]);
}

#[test]
fn the_folder_is_a_claude_code_plugin_with_read_only_files() {
    let f = fx();
    let r = render(&f.store, f.data.path(), &git(), &f.a, Some(WORK)).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(r.dir.join(MANIFEST)).unwrap()).unwrap();
    assert_eq!(manifest["name"], NAME);
    assert_eq!(manifest["version"], "1.0.0");
    assert_eq!(manifest["author"]["name"], "Monochrome");
    let md = r.dir.join("skills/deploy/SKILL.md");
    assert_eq!(
        fs::read_to_string(&md).unwrap(),
        "---\nname: deploy\ndescription: \"How to deploy.\"\n---\n\nHow to deploy.\n\nStep one.\n"
    );
    let mode = fs::metadata(&md).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, READ_ONLY);
}

#[test]
fn a_render_replaces_local_edits_and_strays() {
    let f = fx();
    let r = render(&f.store, f.data.path(), &git(), &f.a, Some(WORK)).unwrap();
    let md = r.dir.join("skills/deploy/SKILL.md");
    fs::set_permissions(&md, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&md, "edited by hand").unwrap();
    fs::create_dir_all(r.dir.join("skills/stray")).unwrap();
    fs::write(r.dir.join("skills/stray/SKILL.md"), "x").unwrap();
    let again = render(&f.store, f.data.path(), &git(), &f.a, Some(WORK)).unwrap();
    assert_eq!(again.dir, r.dir);
    assert!(
        fs::read_to_string(&md)
            .unwrap()
            .starts_with("---\nname: deploy")
    );
    assert_eq!(listed(&r.dir), ["commits", "deploy"]);
}

#[test]
fn nothing_is_written_under_the_project() {
    let f = fx();
    let names = |p: &Path| -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let before = names(&f.a.path);
    render(&f.store, f.data.path(), &git(), &f.a, Some(WORK)).unwrap();
    assert_eq!(names(&f.a.path), before);
    assert!(!f.data.path().starts_with(&f.a.path));
}

#[test]
fn a_body_with_its_own_front_matter_is_kept_and_a_project_skill_shadows_a_global_one() {
    let f = fx();
    let own = Skill {
        id: SkillId::new(),
        repo: Some(f.a.id),
        name: "commits".into(),
        body: "---\nname: commits\ndescription: project rule\n---\nShort ones.".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert_as(f.store.conn(), &own, Some(WORK)).unwrap();
    let r = render(&f.store, f.data.path(), &git(), &f.a, Some(WORK)).unwrap();
    let text = fs::read_to_string(r.dir.join("skills/commits/SKILL.md")).unwrap();
    assert_eq!(
        text,
        "---\nname: commits\ndescription: project rule\n---\nShort ones.\n"
    );
    assert_eq!(
        r.skipped,
        [("commits".to_owned(), "a project skill has this name")]
    );
}

#[test]
fn a_linked_plugins_folder_is_refused() {
    let f = fx();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), f.data.path().join(PLUGINS)).unwrap();
    let e = render(&f.store, f.data.path(), &git(), &f.a, Some(WORK));
    assert!(matches!(e, Err(Error::Symlink { .. })), "{e:?}");
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}
