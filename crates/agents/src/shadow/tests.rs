use std::fs;
use std::time::Duration;

use mono_core::domain::{Repo, RepoMeta};
use mono_core::store::profiles::Profiled;
use mono_core::store::repos;
use time::macros::datetime;

use super::*;

const QUERY: Duration = Duration::from_secs(10);

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

fn init(dir: &Path) {
    git()
        .run(dir, &["init", "-q", "-b", "main"], QUERY)
        .unwrap();
}

#[test]
fn ssh_and_https_remotes_of_one_project_read_alike() {
    let want = "git.example.org/group/widget";
    for url in [
        "git@git.example.org:group/widget.git",
        "ssh://git@Git.Example.org/group/widget.git",
        "https://git.example.org/group/widget",
        "https://user@git.example.org/group/widget.git/",
    ] {
        assert_eq!(normal_url(url), want, "{url}");
    }
}

#[test]
fn a_key_is_readable_and_stable_and_names_differ_by_identity() {
    let a = key("git.example.org/group/widget");
    assert_eq!(a, key("git.example.org/group/widget"));
    assert!(
        a.starts_with("widget-") && a.len() == "widget-".len() + HASH_HEX,
        "{a}"
    );
    assert_ne!(a, key("git.example.org/other/widget"));
    assert!(key("path:/tmp/a b").starts_with("a-b-"));
}

#[test]
fn clones_share_a_shadow_by_remote_and_a_bare_repo_falls_back_to_its_first_commit() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for d in [a.path(), b.path()] {
        init(d);
        git()
            .run(
                d,
                &["remote", "add", "origin", "git@git.example.org:g/w.git"],
                QUERY,
            )
            .unwrap();
    }
    assert_eq!(identity(&git(), a.path()), identity(&git(), b.path()));
    let c = tempfile::tempdir().unwrap();
    init(c.path());
    assert!(identity(&git(), c.path()).starts_with("path:"));
    let g = git()
        .with_env("GIT_AUTHOR_NAME", "a")
        .with_env("GIT_AUTHOR_EMAIL", "a@b")
        .with_env("GIT_COMMITTER_NAME", "a")
        .with_env("GIT_COMMITTER_EMAIL", "a@b");
    g.run(
        c.path(),
        &["commit", "-q", "--allow-empty", "-m", "x"],
        QUERY,
    )
    .unwrap();
    assert!(identity(&git(), c.path()).starts_with("commit:"));
}

#[test]
fn the_identity_is_origin_even_when_the_branch_tracks_another_remote() {
    let d = tempfile::tempdir().unwrap();
    init(d.path());
    let run = |argv: &[&str]| {
        git().run(d.path(), argv, QUERY).unwrap();
    };
    run(&["remote", "add", "origin", "git@git.example.org:g/w.git"]);
    let before = identity(&git(), d.path());
    assert_eq!(before, normal_url("git@git.example.org:g/w.git"));
    run(&["remote", "add", "upstream", "git@git.example.org:up/w.git"]);
    run(&["config", "branch.main.remote", "upstream"]);
    run(&["symbolic-ref", "HEAD", "refs/heads/main"]);
    assert_eq!(
        identity(&git(), d.path()),
        before,
        "the branch's remote is not it"
    );
    run(&["remote", "remove", "origin"]);
    assert!(
        identity(&git(), d.path()).starts_with("path:"),
        "no commit yet"
    );
    let g = git()
        .with_env("GIT_AUTHOR_NAME", "a")
        .with_env("GIT_AUTHOR_EMAIL", "a@b")
        .with_env("GIT_COMMITTER_NAME", "a")
        .with_env("GIT_COMMITTER_EMAIL", "a@b");
    g.run(
        d.path(),
        &["commit", "-q", "--allow-empty", "-m", "x"],
        QUERY,
    )
    .unwrap();
    let first = g
        .run(d.path(), &["rev-list", "--max-parents=0", "HEAD"], QUERY)
        .unwrap();
    let first = String::from_utf8_lossy(&first.stdout).trim().to_owned();
    assert_eq!(identity(&git(), d.path()), format!("commit:{first}"));
}

const WORK: &str = "/home/acme/.claude-work";

struct Old {
    data: tempfile::TempDir,
    project: tempfile::TempDir,
    store: Store,
    repo: Repo,
    shadow: PathBuf,
}

fn old_shadow() -> Old {
    let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    init(project.path());
    git()
        .run(
            project.path(),
            &["remote", "add", "origin", "git@git.example.org:g/w.git"],
            QUERY,
        )
        .unwrap();
    let store = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: project.path().to_owned(),
        name: "w".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let root = root(data.path(), &git(), project.path());
    let shadow = root.join(NAME);
    fs::create_dir_all(shadow.join("skills/release")).unwrap();
    let generated = Skill {
        id: SkillId::new(),
        repo: Some(repo.id),
        name: "deploy".into(),
        body: "run the deploy job".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert(store.conn(), &generated).unwrap();
    crate::skills::materialise(&git(), &store, &root, repo.id).unwrap();
    let owned = |title: &str| format!("# {title}\n\n{OWNED}\n\n## Conventions\n\n- use rg\n");
    fs::write(shadow.join("rules.md"), owned("Project rules")).unwrap();
    fs::write(shadow.join("model.md"), owned("Project model")).unwrap();
    fs::write(
        shadow.join("skills/release/SKILL.md"),
        "Tag, then push the tag.\n",
    )
    .unwrap();
    fs::write(
        shadow.join("skills/rollback.md"),
        "Revert the merge commit.\n",
    )
    .unwrap();
    fs::write(shadow.join("infra.md"), "The runner is ci-01.\n").unwrap();
    fs::write(shadow.join("memory.md"), "# Project memory\n").unwrap();
    fs::write(shadow.join("notes.txt"), "kept").unwrap();
    std::os::unix::fs::symlink(&shadow, project.path().join(NAME)).unwrap();
    let slot = project.path().join(mono_git::worktree::DIR).join("eng-1");
    fs::create_dir_all(&slot).unwrap();
    std::os::unix::fs::symlink(&shadow, slot.join(NAME)).unwrap();
    Old {
        data,
        project,
        store,
        repo,
        shadow,
    }
}

#[test]
fn an_old_shadow_is_imported_once_into_the_profile_and_its_links_and_files_go() {
    let o = old_shadow();
    assert!(
        fs::read_to_string(o.shadow.join("skills/deploy.md"))
            .unwrap()
            .starts_with(GENERATED)
    );
    let r = Retire {
        data: o.data.path(),
        git: &git(),
        project: o.project.path(),
        repo: o.repo.id,
        profile: Some(WORK),
    };
    let at = datetime!(2026-11-14 12:00 UTC);
    let done = retire(&o.store, &r, at).unwrap();
    assert_eq!(done.links, 2);
    assert_eq!(done.removed, 6);
    let mut imported = done.skills.clone();
    imported.sort();
    assert_eq!(imported, ["release", "rollback"]);
    assert_eq!(done.notes, ["infra.md"]);
    assert!(fs::symlink_metadata(o.project.path().join(NAME)).is_err());
    let slot = o.project.path().join(mono_git::worktree::DIR).join("eng-1");
    assert!(fs::symlink_metadata(slot.join(NAME)).is_err());
    let left: Vec<String> = fs::read_dir(&o.shadow)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(
        left,
        ["memory.md", "notes.txt"],
        "a by-hand export and other files stay"
    );
    let c = o.store.conn();
    let work = Profiled::Only(Some(WORK.into()));
    let release = skills::get_by_name_as(c, Some(o.repo.id), &work, "release").unwrap();
    assert_eq!(release.unwrap().body, "Tag, then push the tag.\n");
    let mine: Vec<String> = skills::list_as(c, &work)
        .unwrap()
        .into_iter()
        .map(|k| k.name)
        .collect();
    assert_eq!(mine, ["release", "rollback"]);
    let filed = notes::list_as(c, o.repo.id, &work, &notes::Filter::default()).unwrap();
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].title, "infra.md");
    assert!(filed[0].body.contains("ci-01"));
    fs::write(
        o.shadow.join("later.md"),
        "written by hand after the import",
    )
    .unwrap();
    assert_eq!(
        retire(&o.store, &r, at).unwrap(),
        Retired::default(),
        "once"
    );
    assert!(o.shadow.join("later.md").exists());
}

#[test]
fn an_imported_skill_never_replaces_one_the_profile_already_has() {
    let o = old_shadow();
    let mine = Skill {
        id: SkillId::new(),
        repo: Some(o.repo.id),
        name: "rollback".into(),
        body: "from the database".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert(o.store.conn(), &mine).unwrap();
    skills::set_profile(o.store.conn(), mine.id, Some(WORK)).unwrap();
    let r = Retire {
        data: o.data.path(),
        git: &git(),
        project: o.project.path(),
        repo: o.repo.id,
        profile: Some(WORK),
    };
    let done = retire(&o.store, &r, datetime!(2026-11-14 12:00 UTC)).unwrap();
    assert_eq!(done.skills, ["release"]);
    let work = Profiled::Only(Some(WORK.into()));
    let kept = skills::get_by_name_as(o.store.conn(), Some(o.repo.id), &work, "rollback")
        .unwrap()
        .unwrap();
    assert_eq!(kept.body, "from the database");
    assert_eq!(done.notes, ["infra.md", "skills/rollback.md"]);
    let filed =
        notes::list_as(o.store.conn(), o.repo.id, &work, &notes::Filter::default()).unwrap();
    let edited = filed
        .iter()
        .find(|n| n.title == "skills/rollback.md")
        .unwrap();
    assert_eq!(
        edited.body, "Revert the merge commit.\n",
        "the edit is kept as a note"
    );
    assert!(!o.shadow.join("skills/rollback.md").exists());
}

#[test]
fn a_project_without_a_shadow_is_marked_and_left_alone() {
    let project = tempfile::tempdir().unwrap();
    init(project.path());
    let data = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let r = Retire {
        data: data.path(),
        git: &git(),
        project: project.path(),
        repo: RepoId::new(),
        profile: None,
    };
    assert_eq!(
        retire(&store, &r, datetime!(2026-11-14 12:00 UTC)).unwrap(),
        Retired::default()
    );
    let key = key(&identity(&git(), project.path()));
    assert!(profiles::retired(store.conn(), &key).unwrap());
    assert!(!data.path().join(SHADOWS).exists(), "nothing created");
}

#[test]
fn exports_go_to_the_data_folder_per_profile_and_project_never_into_the_project() {
    let o = old_shadow();
    let c = o.store.conn();
    let plain = export_root(&o.store, o.data.path(), &git(), &o.repo).unwrap();
    assert!(plain.starts_with(o.data.path().join(EXPORTS).join("default")));
    assert!(!plain.starts_with(o.project.path()));
    c.execute(
        "INSERT INTO repo_profile (repo, profile) VALUES (?1, ?2)",
        rusqlite::params![o.repo.id.0.to_string(), WORK],
    )
    .unwrap();
    let mine = export_root(&o.store, o.data.path(), &git(), &o.repo).unwrap();
    assert_eq!(
        mine,
        export_dir(o.data.path(), Some(WORK), &git(), o.project.path())
    );
    assert_ne!(mine, plain, "one profile on the project names its folder");
    assert!(
        mine.parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("-claude-work-")
    );
    c.execute(
        "INSERT INTO repo_profile (repo, profile) VALUES (?1, '/home/acme/.claude')",
        rusqlite::params![o.repo.id.0.to_string()],
    )
    .unwrap();
    assert_eq!(
        export_root(&o.store, o.data.path(), &git(), &o.repo).unwrap(),
        plain
    );
    let before: Vec<_> = fs::read_dir(o.project.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    crate::skills::materialise(&git(), &o.store, &mine, o.repo.id).unwrap();
    assert!(mine.join(".monochrome/skills/deploy.md").exists());
    let after: Vec<_> = fs::read_dir(o.project.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before, after, "the project is untouched");
}
