use std::fs;
use std::path::Path;
use std::time::Duration;

use mono_core::domain::{Repo, RepoId, RepoMeta, Skill, SkillId, SkillSource};
use mono_core::events::{Bus, Event};
use mono_core::store::{Store, repos, skills};
use mono_git::run::Git;

use super::stale::{Entry, batch_check};
use super::{Error, check, materialise};

const T: Duration = Duration::from_secs(20);
const CAP: usize = 1 << 20;

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

fn run(g: &Git, dir: &Path, argv: &[&str]) {
    g.run(dir, argv, Duration::from_secs(20)).unwrap();
}

pub(super) fn commit_all(g: &Git, dir: &Path) {
    run(g, dir, &["add", "-A"]);
    run(
        g,
        dir,
        &[
            "-c",
            "user.name=Alice Example",
            "-c",
            "user.email=alice@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "change",
        ],
    );
}

pub(super) struct Fixture {
    pub(super) dir: tempfile::TempDir,
    pub(super) git: Git,
    pub(super) store: Store,
    pub(super) repo: Repo,
}

pub(super) fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let git = git();
    run(&git, dir.path(), &["init", "-q", "-b", "main"]);
    fs::write(dir.path().join("ci.yml"), "stages: [build]\n").unwrap();
    fs::write(dir.path().join("my file.md"), "x\n").unwrap();
    commit_all(&git, dir.path());
    let store = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: dir.path().to_owned(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    Fixture {
        dir,
        git,
        store,
        repo,
    }
}

impl Fixture {
    pub(super) fn blob(&self, path: &str) -> String {
        let spec = format!("HEAD:{path}");
        let out = self
            .git
            .run(
                self.dir.path(),
                &["rev-parse", &spec],
                Duration::from_secs(20),
            )
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    pub(super) fn add_skill(&self, name: &str, body: &str, paths: &[&str]) -> Skill {
        let k = Skill {
            id: SkillId::new(),
            repo: Some(self.repo.id),
            name: name.into(),
            body: body.into(),
            sources: paths
                .iter()
                .map(|p| SkillSource {
                    repo: self.repo.id,
                    path: (*p).into(),
                    blob: self.blob(p),
                })
                .collect(),
            stale: false,
        };
        skills::insert(self.store.conn(), &k).unwrap();
        k
    }

    fn stale_flag(&self, k: &Skill) -> bool {
        skills::get(self.store.conn(), k.id).unwrap().unwrap().stale
    }

    fn check(&self, bus: &Bus, generation: u64) -> super::StaleReport {
        check(&self.git, &self.store, bus, &self.repo, generation).unwrap()
    }

    pub(super) fn skill_file(&self, name: &str) -> std::path::PathBuf {
        self.dir
            .path()
            .join(format!(".monochrome/skills/{name}.md"))
    }
}

#[test]
fn batch_check_reports_blobs_missing_paths_and_odd_names() {
    let f = fixture();
    let got = batch_check(
        &f.git,
        f.dir.path(),
        &["ci.yml", "my file.md", "gone", "a\nb"],
        T,
        CAP,
    )
    .unwrap();
    assert_eq!(got.len(), 4);
    assert!(
        matches!(&got[0], Entry::Found { id, kind } if *id == f.blob("ci.yml") && kind == "blob")
    );
    assert!(matches!(&got[1], Entry::Found { .. }));
    assert_eq!(got[2], Entry::Missing);
    assert_eq!(got[3], Entry::Missing);
    assert!(
        batch_check(&f.git, f.dir.path(), &[], T, CAP)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        batch_check(&f.git, f.dir.path(), &["a\nb"], T, CAP).unwrap(),
        vec![Entry::Missing]
    );
}

#[test]
fn editing_a_source_makes_the_skill_stale_and_regenerating_freshens_it() {
    let f = fixture();
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let k = f.add_skill("deploy", "Use ci.yml", &["ci.yml"]);
    let untouched = f.add_skill("other", "Other", &["my file.md"]);

    let r = f.check(&bus, 1);
    assert!(r.stale.is_empty());
    assert!(rx.try_recv().is_err());

    fs::write(f.dir.path().join("ci.yml"), "stages: [build, test]\n").unwrap();
    commit_all(&f.git, f.dir.path());
    let r = f.check(&bus, 7);
    assert_eq!((r.repo, r.generation, r.stale), (f.repo.id, 7, vec![k.id]));
    assert!(f.stale_flag(&k) && !f.stale_flag(&untouched));
    assert!(matches!(
        rx.try_recv(),
        Ok(Event::SkillsStale { generation: 7, count: 1, repo }) if repo == f.repo.id
    ));

    let again = f.check(&bus, 8);
    assert_eq!(again.stale, vec![k.id]);
    assert!(rx.try_recv().is_err());

    let mut regenerated = skills::get(f.store.conn(), k.id).unwrap().unwrap();
    regenerated.sources[0].blob = f.blob("ci.yml");
    regenerated.stale = true;
    skills::update(f.store.conn(), &regenerated).unwrap();
    assert!(f.check(&bus, 9).stale.is_empty());
    assert!(!f.stale_flag(&k));
    assert!(matches!(
        rx.try_recv(),
        Ok(Event::SkillsStale {
            generation: 9,
            count: 0,
            ..
        })
    ));
}

#[test]
fn a_missing_source_is_stale_and_other_repos_are_not_touched() {
    let f = fixture();
    let bus = Bus::new();
    let k = f.add_skill("deploy", "b", &["ci.yml"]);
    let other = RepoId::new();
    let mut other_repo = f.repo.clone();
    other_repo.id = other;
    other_repo.path = "/nonexistent-other".into();
    repos::insert(f.store.conn(), &other_repo).unwrap();
    let foreign = Skill {
        repo: Some(other),
        id: SkillId::new(),
        ..f.add_skill("tmp", "b", &["ci.yml"])
    };
    skills::delete(
        f.store.conn(),
        skills::get_by_name(f.store.conn(), Some(f.repo.id), "tmp")
            .unwrap()
            .unwrap()
            .id,
    )
    .unwrap();
    skills::insert(f.store.conn(), &foreign).unwrap();

    run(&f.git, f.dir.path(), &["rm", "-q", "ci.yml"]);
    commit_all(&f.git, f.dir.path());
    let r = f.check(&bus, 2);
    assert_eq!(r.stale, vec![k.id]);
    assert!(!f.stale_flag(&foreign));
}

#[test]
fn materialise_writes_once_then_nothing_and_removes_deleted_skills() {
    let f = fixture();
    let bus = Bus::new();
    let root = f.dir.path();
    let k = f.add_skill("deploy", "Use ci.yml", &["ci.yml"]);
    let gone = f.add_skill("old", "Old", &["ci.yml"]);

    let r = materialise(&f.git, &f.store, root, f.repo.id).unwrap();
    assert_eq!(r.written, vec!["deploy", "old"]);
    let first = fs::read_to_string(f.skill_file("deploy")).unwrap();
    assert!(first.contains(&format!(
        "<!-- source: ci.yml blob {} -->",
        f.blob("ci.yml")
    )));
    assert!(first.ends_with("Use ci.yml\n"));
    let exclude = fs::read_to_string(root.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.lines().filter(|l| *l == ".monochrome").count(), 1);
    let status = f
        .git
        .run(root, &["status", "--porcelain"], Duration::from_secs(20))
        .unwrap();
    assert!(status.stdout.is_empty());

    let r = materialise(&f.git, &f.store, root, f.repo.id).unwrap();
    assert!(r.written.is_empty() && r.removed.is_empty());
    assert_eq!(r.unchanged, vec!["deploy", "old"]);

    skills::delete(f.store.conn(), gone.id).unwrap();
    let notes = root.join(".monochrome/skills/notes.txt");
    fs::write(&notes, "keep").unwrap();
    let r = materialise(&f.git, &f.store, root, f.repo.id).unwrap();
    assert_eq!(r.removed, vec!["old"]);
    assert!(!f.skill_file("old").exists() && notes.exists());

    fs::write(root.join("ci.yml"), "stages: [build, test]\n").unwrap();
    commit_all(&f.git, root);
    assert_eq!(f.check(&bus, 3).stale, vec![k.id]);
    let r = materialise(&f.git, &f.store, root, f.repo.id).unwrap();
    assert!(r.written.is_empty());
    assert_eq!(fs::read_to_string(f.skill_file("deploy")).unwrap(), first);

    let mut regenerated = skills::get(f.store.conn(), k.id).unwrap().unwrap();
    regenerated.sources[0].blob = f.blob("ci.yml");
    regenerated.body = "Use the new ci.yml".into();
    regenerated.stale = false;
    skills::update(f.store.conn(), &regenerated).unwrap();
    assert!(f.check(&bus, 4).stale.is_empty());
    let r = materialise(&f.git, &f.store, root, f.repo.id).unwrap();
    assert_eq!(r.written, vec!["deploy"]);
    let second = fs::read_to_string(f.skill_file("deploy")).unwrap();
    assert!(second.contains("Use the new ci.yml") && second.contains(&f.blob("ci.yml")));
    assert!(
        materialise(&f.git, &f.store, root, f.repo.id)
            .unwrap()
            .written
            .is_empty()
    );
}

#[test]
fn materialise_skips_unsafe_names_and_keeps_secrets_out() {
    let f = fixture();
    f.add_skill("../escape", "x", &["ci.yml"]);
    f.add_skill("leaky", "password=hunter2hunter2\nok", &["ci.yml"]);
    let r = materialise(&f.git, &f.store, f.dir.path(), f.repo.id).unwrap();
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].0, "../escape");
    assert_eq!(r.written, vec!["leaky"]);
    assert!(
        !fs::read_to_string(f.skill_file("leaky"))
            .unwrap()
            .contains("hunter2hunter2")
    );
    assert!(!f.dir.path().join(".monochrome/escape.md").exists());
}

#[test]
fn materialise_with_no_skills_leaves_the_repository_alone() {
    let f = fixture();
    let r = materialise(&f.git, &f.store, f.dir.path(), f.repo.id).unwrap();
    assert_eq!(r, super::Report::default());
    assert!(!f.dir.path().join(".monochrome").exists());
}

fn script(dir: &Path, body: &str) -> Git {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fake-git");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    Git::new(path)
}

#[test]
fn a_hung_git_times_out_and_a_chatty_one_hits_the_cap() {
    let d = tempfile::tempdir().unwrap();
    let hung = script(d.path(), "exec /bin/sleep 30");
    let e = batch_check(&hung, d.path(), &["a"], Duration::from_millis(200), CAP);
    assert!(matches!(
        e,
        Err(Error::Git(mono_git::run::GitError::Timeout { .. }))
    ));
    let chatty = script(d.path(), "head -c 100000 /dev/zero");
    let e = batch_check(&chatty, d.path(), &["a"], T, 1000);
    assert!(matches!(
        e,
        Err(Error::Git(mono_git::run::GitError::OutputLimit { .. }))
    ));
    let failing = script(d.path(), "echo fatal >&2; exit 3");
    let e = batch_check(&failing, d.path(), &["a"], T, CAP);
    assert!(matches!(
        e,
        Err(Error::Git(mono_git::run::GitError::Failed {
            code: Some(3),
            ..
        }))
    ));
    let missing = Git::new("/nonexistent/git".into());
    let e = batch_check(&missing, d.path(), &["a"], T, CAP);
    assert!(matches!(
        e,
        Err(Error::Git(mono_git::run::GitError::Io { .. }))
    ));
}

#[test]
fn input_and_output_beyond_the_pipe_buffer_do_not_deadlock() {
    let f = fixture();
    let names: Vec<String> = (0..4000)
        .map(|i| format!("dir/missing-file-{i}.md"))
        .collect();
    let paths: Vec<&str> = names.iter().map(String::as_str).collect();
    let got = batch_check(&f.git, f.dir.path(), &paths, T, CAP).unwrap();
    assert_eq!(got.len(), 4000);
    assert!(got.iter().all(|e| *e == Entry::Missing));
}

#[test]
fn a_symlinked_cache_directory_is_refused_and_nothing_outside_is_touched() {
    use std::os::unix::fs::symlink;
    let f = fixture();
    f.add_skill("deploy", "b", &["ci.yml"]);
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("old.md"), "precious").unwrap();
    let root = f.dir.path();

    symlink(outside.path(), root.join(".monochrome")).unwrap();
    let e = materialise(&f.git, &f.store, root, f.repo.id);
    assert!(matches!(e, Err(Error::Symlink { .. })));
    fs::remove_file(root.join(".monochrome")).unwrap();

    fs::create_dir(root.join(".monochrome")).unwrap();
    symlink(outside.path(), root.join(".monochrome/skills")).unwrap();
    let e = materialise(&f.git, &f.store, root, f.repo.id);
    assert!(matches!(e, Err(Error::Symlink { .. })));
    let names: Vec<_> = fs::read_dir(outside.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("old.md")]);
    assert_eq!(
        fs::read_to_string(outside.path().join("old.md")).unwrap(),
        "precious"
    );
}

#[test]
fn a_linked_worktree_gets_the_exclude_line_in_the_shared_git_dir() {
    let f = fixture();
    let wt_parent = tempfile::tempdir().unwrap();
    let wt = wt_parent.path().join("wt");
    run(
        &f.git,
        f.dir.path(),
        &["worktree", "add", "-q", wt.to_str().unwrap()],
    );
    assert!(wt.join(".git").is_file());
    f.add_skill("deploy", "b", &["ci.yml"]);
    let r = materialise(&f.git, &f.store, &wt, f.repo.id).unwrap();
    assert_eq!(r.written, vec!["deploy"]);
    let exclude = fs::read_to_string(f.dir.path().join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.lines().filter(|l| *l == ".monochrome").count(), 1);
    materialise(&f.git, &f.store, &wt, f.repo.id).unwrap();
    let again = fs::read_to_string(f.dir.path().join(".git/info/exclude")).unwrap();
    assert_eq!(again, exclude);
}

#[test]
fn a_git_that_cannot_locate_the_exclude_file_leaves_materialising_working() {
    let f = fixture();
    let bad = Git::new("/nonexistent/git".into());
    let wt = tempfile::tempdir().unwrap();
    fs::write(wt.path().join(".git"), "gitdir: /nonexistent\n").unwrap();
    f.add_skill("deploy", "b", &["ci.yml"]);
    let r = materialise(&bad, &f.store, wt.path(), f.repo.id).unwrap();
    assert_eq!(r.written, vec!["deploy"]);
}

#[test]
fn case_colliding_names_skip_the_later_one_and_stale_temp_files_go() {
    let f = fixture();
    f.add_skill("A", "upper", &["ci.yml"]);
    f.add_skill("a", "lower", &["ci.yml"]);
    let dir = f.dir.path().join(".monochrome/skills");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".deploy.md.tmp"), "half").unwrap();
    let r = materialise(&f.git, &f.store, f.dir.path(), f.repo.id).unwrap();
    assert_eq!(r.written, vec!["A"]);
    assert_eq!(
        r.skipped,
        vec![("a".to_owned(), "name differs only by case")]
    );
    assert!(!dir.join(".deploy.md.tmp").exists());
}
