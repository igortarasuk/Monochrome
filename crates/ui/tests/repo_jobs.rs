#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use mono_core::domain::{
        Repo, RepoId, Stage, Task, TaskId, TaskSource, Workstream, WorkstreamId,
    };
    use mono_core::events::Bus;
    use mono_core::store::{Store, repos, tasks, workstreams};
    use mono_git::ops::{OpRequest, Policy};
    use mono_git::run::Git;
    use mono_git::state::{HeadState, Snapshot};
    use mono_ui::repo::diff::{self, DiffKey, HunkOp};
    use mono_ui::repo::jobs::{
        Session, SessionRef, branches, diff, draw_pdf, expand, head_text, hunk, keep_pdfs,
        list_dir, list_files, log, numstat, op, open_doc, open_pdf, panel_op, read_policy, start,
    };
    use mono_ui::repo::model::{Binding, Card, OpEnd, PanelKind, Section, panel_state};

    fn git(home: &Path) -> Git {
        let mut g = Git::locate()
            .unwrap()
            .with_env("HOME", home)
            .with_env("XDG_CONFIG_HOME", home)
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
            .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
        for (k, v) in [
            ("GIT_AUTHOR_NAME", "Acme Dev"),
            ("GIT_AUTHOR_EMAIL", "dev@example.com"),
            ("GIT_COMMITTER_NAME", "Acme Dev"),
            ("GIT_COMMITTER_EMAIL", "dev@example.com"),
        ] {
            g = g.with_env(k, v);
        }
        g
    }

    fn letters(upper: &[u8]) -> String {
        (b'a'..=b't')
            .flat_map(|c| {
                let c = if upper.contains(&c) {
                    c.to_ascii_uppercase()
                } else {
                    c
                };
                [char::from(c), '\n']
            })
            .collect()
    }

    struct Fixture {
        _home: tempfile::TempDir,
        dir: tempfile::TempDir,
        root: PathBuf,
        git: Git,
    }

    fn fixture() -> Fixture {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let g = git(home.path());
        let run = |argv: &[&str]| {
            g.raw(&root, argv, Duration::from_secs(30))
                .unwrap_or_else(|e| panic!("{e}"));
        };
        let write = |f: &str, body: &str| std::fs::write(root.join(f), body).unwrap();
        run(&["init", "-q", "-b", "main"]);
        write("l.txt", &letters(&[]));
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "base"]);
        run(&["branch", "done"]);
        run(&["switch", "-q", "-c", "wip"]);
        write("w.txt", "w\n");
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "wip work"]);
        run(&["switch", "-q", "main"]);
        write("l.txt", &letters(b"b"));
        run(&["add", "l.txt"]);
        write("l.txt", &letters(b"bp"));
        write("new.txt", "fresh\n");
        std::fs::create_dir(root.join("sub")).unwrap();
        Fixture {
            _home: home,
            dir,
            root,
            git: g,
        }
    }

    fn store_with(root: &Path, bound: Option<&str>) -> (Store, Repo) {
        let store = Store::open_in_memory().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: root.to_owned(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: mono_core::domain::RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        if let Some(branch) = bound {
            let task = Task {
                id: TaskId::new(),
                parent: None,
                source: TaskSource::Local,
                title: "ENG-1 fix the thing".into(),
                purpose: String::new(),
                stage: Stage::Doing,
                tags: vec![],
                blocked_by: vec![],
            };
            tasks::insert(store.conn(), &task).unwrap();
            let w = Workstream {
                id: WorkstreamId::new(),
                task: task.id,
                repo: repo.id,
                branch: branch.into(),
                merge_request: None,
                stage: Stage::Doing,
            };
            workstreams::insert(store.conn(), &w).unwrap();
        }
        (store, repo)
    }

    fn session(f: &Fixture, store: Option<Store>) -> Arc<Session> {
        start(
            &f.root.join("sub"),
            Bus::new(),
            store,
            None,
            Git::locate().unwrap(),
            None,
        )
        .unwrap()
        .0
    }

    #[test]
    fn start_finds_the_root_and_the_registered_repo() {
        let f = fixture();
        let (store, repo) = store_with(&f.root, None);
        let s = session(&f, Some(store));
        assert_eq!(s.root, f.root);
        assert_eq!(s.repo_row.as_ref().map(|r| r.id), Some(repo.id));
        assert_eq!(s.handle.id(), repo.id);
        assert_eq!(s.handle.latest().generation, 1);
        assert!(s.watch_error.is_none());
        assert!(format!("{:?}", SessionRef(s)).starts_with("Session("));
        assert!(session(&f, None).repo_row.is_none());
    }

    #[test]
    fn the_given_project_id_tags_the_snapshots() {
        let f = fixture();
        let id = RepoId::new();
        let s = start(
            &f.root,
            Bus::new(),
            None,
            None,
            Git::locate().unwrap(),
            Some(id),
        )
        .unwrap()
        .0;
        assert_eq!(s.handle.id(), id);
    }

    #[test]
    fn the_settings_give_the_editor() {
        use mono_core::settings::{GeneralSettings, Settings};
        let f = fixture();
        let settings = Settings::new(Store::open_in_memory().unwrap());
        let mut general = GeneralSettings::load(&settings).unwrap();
        general.editor = "/usr/bin/kate -n".into();
        general.save(&settings).unwrap();
        let s = start(
            &f.root,
            Bus::new(),
            None,
            Some(settings),
            Git::locate().unwrap(),
            None,
        )
        .unwrap()
        .0;
        assert_eq!(s.policy.default_branch, "main");
        assert!(!read_policy(&s).direct_commits_allowed);
    }

    #[test]
    fn explorer_jobs_list_read_and_count() {
        let f = fixture();
        let s = session(&f, None);
        let names: Vec<String> = list_dir(&s, "")
            .unwrap()
            .unwrap()
            .iter()
            .map(|e| e.name.clone())
            .collect();
        assert!(names.contains(&"l.txt".to_owned()) && names.contains(&"sub".to_owned()));
        assert!(!names.contains(&".git".to_owned()));
        assert!(list_dir(&s, "missing").unwrap().is_none());
        assert!(list_dir(&s, "l.txt").unwrap().is_none(), "a file now");
        assert!(list_dir(&s, "../x").is_err());
        let mono_core::editor::Opened::Text { model, rest } = open_doc(&s, "new.txt").unwrap()
        else {
            panic!("text expected");
        };
        assert!(rest.is_none(), "one chunk is the whole file");
        assert_eq!(model.doc().text().to_string(), "fresh\n");
        assert_eq!(
            open_doc(&s, "missing").unwrap_err().title,
            "Cannot open the file"
        );
        assert!(open_doc(&s, "../outside").is_err());
        assert!(
            open_doc(&s, "sub")
                .unwrap_err()
                .detail
                .contains("not a regular file")
        );
        let (added, deleted) = numstat(&s).unwrap();
        assert!(added + deleted > 0, "l.txt differs from HEAD");
    }

    #[test]
    fn the_head_side_of_a_file_is_read_through_git() {
        let f = fixture();
        let s = session(&f, None);
        assert_eq!(
            head_text(&s, "l.txt").as_deref(),
            Some(letters(&[]).as_str())
        );
        assert_eq!(
            head_text(&s, "new.txt").as_deref(),
            Some(""),
            "not at HEAD: all new"
        );
        assert_eq!(head_text(&s, "../outside"), None);
    }

    #[test]
    fn a_folder_without_a_repository_opens_as_a_project_that_says_so() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("notes.md"), "hello").unwrap();
        let s = start(
            d.path(),
            Bus::new(),
            None,
            None,
            Git::locate().unwrap(),
            None,
        )
        .unwrap()
        .0;
        assert_eq!(s.root, d.path());
        assert!(!s.handle.tracked(), "no repository was found");
        let snap = s.handle.latest();
        assert_eq!(snap.head, HeadState::NoRepo);
        assert!(snap.staged.is_empty() && snap.untracked.is_empty());
        let files = list_files(&s).unwrap();
        assert_eq!(files.as_slice(), [std::path::PathBuf::from("notes.md")]);
    }

    #[test]
    fn start_on_something_that_is_not_a_directory_is_a_git_card() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("f.txt");
        std::fs::write(&f, "x").unwrap();
        let e = start(&f, Bus::new(), None, None, Git::locate().unwrap(), None).unwrap_err();
        assert_eq!(e.argv.as_deref(), Some("git rev-parse --show-toplevel"));
    }

    fn key(section: Section, path: &str) -> DiffKey {
        DiffKey::Path {
            section,
            path: path.into(),
        }
    }

    #[test]
    fn diff_for_every_section_and_a_commit() {
        let f = fixture();
        let s = session(&f, None);
        let unstaged = diff(&s, &key(Section::Unstaged, "l.txt")).unwrap();
        assert_eq!(unstaged.hunk_op, HunkOp::Stage);
        assert!(unstaged.lines.iter().any(|l| l.text == "P"));
        let staged = diff(&s, &key(Section::Staged, "l.txt")).unwrap();
        assert_eq!(staged.hunk_op, HunkOp::Unstage);
        assert!(staged.lines.iter().any(|l| l.text == "B"));
        let untracked = diff(&s, &key(Section::Untracked, "new.txt")).unwrap();
        assert_eq!(untracked.hunk_op, HunkOp::None);
        assert_eq!(untracked.lines[0].text, "fresh");
        let conflicted = diff(&s, &key(Section::Conflicted, "new.txt")).unwrap();
        assert!(
            conflicted
                .rows(diff::Mode::Stacked)
                .iter()
                .all(|r| !matches!(
                    r,
                    diff::Row::Line {
                        kind: mono_git::parse::diff::LineKind::Added,
                        ..
                    }
                ))
        );
        let head = log(&s, mono_git::read::RefScope::Standard).unwrap().commits[0]
            .id
            .clone();
        let commit = diff(&s, &DiffKey::Commit(head)).unwrap();
        assert!(commit.card.is_some());
        let e = diff(&s, &DiffKey::Commit("not-hex".into())).unwrap_err();
        assert_eq!(e.title, "Cannot read the diff");
        assert!(diff(&s, &key(Section::Untracked, "missing")).is_err());
    }

    #[test]
    fn log_reads_every_branch() {
        let f = fixture();
        let s = session(&f, None);
        let l = log(&s, mono_git::read::RefScope::Standard).unwrap();
        assert_eq!(l.commits.len(), 2);
        assert!(l.commits.iter().any(|c| c.subject == "wip work"));
    }

    fn by<'a>(cards: &'a [Card], name: &str) -> &'a Card {
        cards.iter().find(|c| c.name == name).unwrap()
    }

    #[test]
    fn a_policy_change_in_the_store_reaches_the_next_branch_read() {
        let f = fixture();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("policy.db");
        let store = Store::open(&db).unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: f.root.clone(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: mono_core::domain::RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        mono_agents::forge::mode::shared().push_refused(repo.id);
        let s = session(&f, Some(store));
        let snap = s.handle.latest();
        let before = branches(&s, &snap).unwrap();
        assert_eq!(before.policy.default_branch, "main");
        assert!(!before.policy.direct_commits_allowed);
        assert_eq!(read_policy(&s), before.policy);

        let other = Store::open(&db).unwrap();
        repos::set_allow_direct_commits(other.conn(), repo.id, true).unwrap();
        repos::set_default_branch(other.conn(), repo.id, "done").unwrap();
        let after = branches(&s, &snap).unwrap();
        assert_eq!(after.policy.default_branch, "done");
        assert!(after.policy.direct_commits_allowed);
        assert_eq!(read_policy(&s), after.policy);
    }

    fn hold(store: &Store, repo: &Repo, branch: &str) {
        let row = mono_core::domain::Session {
            id: mono_core::domain::SessionId::new(),
            workstream: None,
            harness: "fake".into(),
            model: String::new(),
            started_at: time::OffsetDateTime::now_utc(),
            ended_at: None,
            transcript_path: "/data/t.jsonl".into(),
        };
        let c = store.conn();
        mono_core::store::sessions::insert(c, &row).unwrap();
        let o = mono_core::store::sessions::Origin {
            repo: repo.id,
            branch: None,
            title: "t".into(),
            profile: None,
        };
        mono_core::store::sessions::set_origin(c, row.id, &o).unwrap();
        let wt = repo.path.join(".monochrome-worktrees/0a0b0c0d");
        mono_core::store::sessions::set_worktree(c, row.id, &wt, Some(branch)).unwrap();
    }

    #[test]
    fn a_branch_an_open_session_worktree_holds_binds_to_the_session() {
        let f = fixture();
        let (store, repo) = store_with(&f.root, Some("wip"));
        hold(&store, &repo, "done");
        hold(&store, &repo, "wip");
        let s = session(&f, Some(store));
        let b = branches(&s, &s.handle.latest()).unwrap();
        let done = by(&b.cards, "done");
        assert_eq!(done.binding, Binding::Session);
        assert!(!done.offer_attach, "a session's branch is not attached");
        assert!(!done.offer_delete, "nor deleted under its worktree");
        assert!(
            !b.orphans.iter().any(|o| o.branch == "done"),
            "held branches are no orphans"
        );
        let wip = by(&b.cards, "wip");
        assert!(matches!(wip.binding, Binding::Task { .. }), "a task wins");
        assert_eq!(by(&b.cards, "main").binding, Binding::Orphan);
    }

    #[test]
    fn a_branch_a_worktree_without_a_session_row_holds_is_never_offered_for_delete() {
        let f = fixture();
        let (store, _) = store_with(&f.root, None);
        let away = tempfile::tempdir().unwrap();
        let wt = away.path().join("kept");
        let wt_arg = wt.to_str().unwrap();
        run(&f, &["worktree", "add", "-q", wt_arg, "done"]);
        let s = session(&f, Some(store));
        let b = branches(&s, &s.handle.latest()).unwrap();
        let done = by(&b.cards, "done");
        assert!(done.merged, "merged into main");
        assert!(!done.offer_delete, "checked out in a kept worktree");
        let row = b.orphans.iter().find(|o| o.branch == "done").unwrap();
        assert!(row.delete_blocked.is_some(), "{row:?}");
        let at = row.checked_out.as_deref().unwrap_or_default();
        assert!(at.ends_with("kept"), "{row:?}");
    }

    #[test]
    fn branches_bind_tasks_and_offer_delete_only_when_merged() {
        let f = fixture();
        let (store, _) = store_with(&f.root, Some("wip"));
        let s = session(&f, Some(store));
        let snap = s.handle.latest();
        let b = branches(&s, &snap).unwrap();
        assert_eq!(
            branches(&s, &snap).unwrap(),
            b,
            "a second read sees the same store"
        );
        assert!(!b.no_store);
        assert_eq!(b.policy.default_branch, "main");
        let wip = by(&b.cards, "wip");
        let Binding::Task {
            identifier,
            title,
            stage,
            mr,
            ..
        } = &wip.binding
        else {
            panic!("wip is bound: {:?}", wip.binding);
        };
        assert_eq!(identifier, &None, "a local task has no Linear identifier");
        assert_eq!(
            (title.as_str(), stage.as_str()),
            ("ENG-1 fix the thing", "doing")
        );
        assert_eq!(mr, &None);
        assert!(!wip.offer_delete && !wip.offer_attach);
        let done = by(&b.cards, "done");
        assert_eq!(done.binding, Binding::Orphan);
        assert!(done.offer_delete && done.offer_attach);
        let main = by(&b.cards, "main");
        assert!(main.current && main.default && !main.offer_delete);
        assert_eq!(b.names.len(), 2);
        assert!(b.registered && b.orphan_error.is_none());
        let rows: Vec<_> = b.orphans.iter().map(|o| o.branch.as_str()).collect();
        assert_eq!(rows, ["done"]);
        assert_eq!(b.orphans[0].oid, done.oid);
        assert!(b.orphans[0].merged && b.orphans[0].delete_blocked.is_none());
        let roots: Vec<_> = b.roots.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(roots, ["ENG-1 fix the thing"]);

        let none = branches(&session(&f, None), &snap).unwrap();
        assert!(none.no_store);
        assert!(none.cards.iter().all(|c| c.binding == Binding::NoStore));
        assert!(none.orphans.is_empty() && none.roots.is_empty() && !none.registered);
        let empty = Store::open_in_memory().unwrap();
        let orphans = branches(&session(&f, Some(empty)), &snap).unwrap();
        assert!(orphans.cards.iter().all(|c| c.binding == Binding::Orphan));
        assert!(!orphans.registered, "no row: nothing to attach to");
        assert!(orphans.orphans.is_empty());
    }

    #[test]
    fn hunk_and_op_go_through_apply() {
        let f = fixture();
        let s = session(&f, None);
        let snap = s.handle.latest();
        let policy = Policy {
            default_branch: "main".into(),
            direct_commits_allowed: false,
            ..Policy::default()
        };
        let doc = diff(&s, &key(Section::Unstaged, "l.txt")).unwrap();
        hunk(&s, &snap, &policy, &doc, 0, 0).unwrap();
        let after = mono_git::snapshot::snapshot(&f.git, &f.root, 9).unwrap();
        assert!(after.unstaged.is_empty() && !after.staged.is_empty());
        assert_eq!(
            hunk(&s, &snap, &policy, &doc, 0, 5).unwrap_err().detail,
            "no such hunk"
        );
        let commit = diff(
            &s,
            &DiffKey::Commit(
                log(&s, mono_git::read::RefScope::Standard).unwrap().commits[0]
                    .id
                    .clone(),
            ),
        )
        .unwrap();
        assert!(hunk(&s, &snap, &policy, &commit, 0, 0).is_err());
        let refused = op(
            &s,
            &snap,
            &policy,
            OpRequest::DeleteMergedBranch {
                name: "wip".into(),
                oid: "a".repeat(40),
            },
        )
        .unwrap_err();
        assert_eq!(refused.title, "DeleteBranch failed");
        let detached = Snapshot {
            head: HeadState::Detached {
                commit: "c0ffee".into(),
            },
            ..(*snap).clone()
        };
        assert!(
            op(
                &s,
                &detached,
                &policy,
                OpRequest::Stage {
                    paths: vec!["l.txt".into()]
                }
            )
            .is_err()
        );
        assert!(f.dir.path().exists());
    }

    #[test]
    fn the_policy_comes_from_the_row_then_origin_head_then_main() {
        let f = fixture();
        assert_eq!(session(&f, None).policy.default_branch, "main");
        let (store, _) = store_with(&f.root, None);
        let s = session(&f, Some(store));
        assert_eq!(s.policy.default_branch, "main");
        assert!(s.policy.direct_commits_allowed);
        f.git
            .raw(
                &f.root,
                &[
                    "symbolic-ref",
                    "refs/remotes/origin/HEAD",
                    "refs/remotes/origin/trunk",
                ],
                Duration::from_secs(30),
            )
            .unwrap();
        let s = session(&f, None);
        assert_eq!(s.policy.default_branch, "trunk");
        assert!(!s.policy.direct_commits_allowed);
        let (store, _) = store_with(&f.root, None);
        assert_eq!(session(&f, Some(store)).policy.default_branch, "main");
    }

    fn run(f: &Fixture, argv: &[&str]) {
        f.git
            .raw(&f.root, argv, Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("{e}"));
    }

    fn policy() -> Policy {
        Policy {
            default_branch: "main".into(),
            direct_commits_allowed: false,
            ..Policy::default()
        }
    }

    #[test]
    fn a_push_the_server_refuses_flips_the_project_to_merge_requests() {
        use mono_agents::forge::mode::shared;
        let f = fixture();
        let bare = f.dir.path().join("remote.git");
        std::fs::create_dir(&bare).unwrap();
        run(
            &f,
            &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
        );
        let hook = bare.join("hooks/pre-receive");
        std::fs::write(
            &hook,
            "#!/bin/sh\necho 'GitLab: You are not allowed to push code to protected branches on this project.' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        run(&f, &["remote", "add", "origin", bare.to_str().unwrap()]);
        let s = session(&f, None);
        let id = s.handle.id();
        let snap = s.handle.latest();
        let direct = Policy {
            default_branch: "main".into(),
            direct_commits_allowed: true,
            ..Policy::default()
        };
        let push = OpRequest::Push {
            remote: "origin".into(),
            confirmed: true,
        };
        assert!(shared().direct_allowed(id, false), "direct until refused");
        let OpEnd::Failed(_) = panel_op(&s, &snap, &direct, push) else {
            panic!("the hook refuses the push");
        };
        assert!(!shared().direct_allowed(id, false), "flipped to MR");
    }

    #[test]
    fn panel_op_classifies_done_stale_and_refused() {
        let f = fixture();
        run(&f, &["switch", "-q", "wip"]);
        run(&f, &["add", "-A"]);
        let s = session(&f, None);
        let snap = s.handle.latest();
        let commit = || OpRequest::Commit {
            message: "work".into(),
        };
        assert_eq!(panel_op(&s, &snap, &policy(), commit()), OpEnd::Done);
        let OpEnd::Failed(card) = panel_op(&s, &snap, &policy(), commit()) else {
            panic!("a second commit of a stale snapshot must fail");
        };
        assert_eq!(card.title, "Commit failed");
        assert!(card.argv.as_deref().unwrap_or_default().contains("commit"));
        let stale = Snapshot {
            head: HeadState::Detached {
                commit: "c0ffee".into(),
            },
            ..(*snap).clone()
        };
        assert_eq!(
            panel_op(
                &s,
                &stale,
                &policy(),
                OpRequest::Checkout {
                    target: "main".into()
                }
            ),
            OpEnd::Stale
        );
        assert!(matches!(
            panel_op(&s, &snap, &policy(), OpRequest::RebaseAbort),
            OpEnd::Failed(_)
        ));
    }

    fn rebase_conflict(f: &Fixture) {
        run(f, &["add", "-A"]);
        run(f, &["commit", "-q", "-m", "main edit"]);
        run(f, &["switch", "-q", "-c", "topic", "done"]);
        std::fs::write(f.root.join("l.txt"), letters(b"c")).unwrap();
        run(f, &["commit", "-q", "-am", "topic edit"]);
        let r = f
            .git
            .raw(&f.root, &["rebase", "main"], Duration::from_secs(30));
        assert!(r.is_err(), "the rebase must stop on a conflict");
    }

    #[test]
    fn a_real_rebase_shows_its_panel_and_the_way_out_works() {
        let f = fixture();
        rebase_conflict(&f);
        let s = session(&f, None);
        let snap = s.handle.latest();
        let p = panel_state(&snap, &policy(), &std::collections::HashMap::new());
        assert_eq!(p.kind, PanelKind::Rebase);
        assert_eq!(p.title, "Rebasing topic");
        assert_eq!(p.conflicts.len(), 1);
        assert_eq!(p.conflicts[0].label, "both modified");
        let ops: Vec<_> = p.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(ops, ["Skip", "Abort rebase"]);
        std::fs::write(f.root.join("l.txt"), letters(b"bc")).unwrap();
        let stage = OpRequest::Stage {
            paths: vec!["l.txt".into()],
        };
        assert_eq!(panel_op(&s, &snap, &policy(), stage), OpEnd::Done);
        let snap = Arc::new(mono_git::snapshot::snapshot(&f.git, &f.root, 9).unwrap());
        let p = panel_state(&snap, &policy(), &std::collections::HashMap::new());
        assert!(p.has_button(mono_git::state::Op::RebaseContinue));
        assert_eq!(
            panel_op(&s, &snap, &policy(), OpRequest::RebaseContinue),
            OpEnd::Done
        );
        let after = mono_git::snapshot::snapshot(&f.git, &f.root, 10).unwrap();
        assert!(matches!(after.head, HeadState::OnBranch { .. }));
    }

    #[test]
    fn aborting_a_real_rebase_returns_to_the_branch() {
        let f = fixture();
        rebase_conflict(&f);
        let s = session(&f, None);
        let snap = s.handle.latest();
        assert_eq!(
            panel_op(&s, &snap, &policy(), OpRequest::RebaseAbort),
            OpEnd::Done
        );
        let after = mono_git::snapshot::snapshot(&f.git, &f.root, 9).unwrap();
        assert!(matches!(&after.head, HeadState::OnBranch { name } if name == "topic"));
    }

    #[test]
    fn a_panel_op_is_always_followed_by_a_newer_snapshot() {
        let f = fixture();
        run(&f, &["switch", "-q", "wip"]);
        run(&f, &["add", "-A"]);
        let s = session(&f, None);
        let snap = s.handle.latest();
        let end = panel_op(
            &s,
            &snap,
            &policy(),
            OpRequest::Commit {
                message: "work".into(),
            },
        );
        assert_eq!(end, OpEnd::Done);
        let now = s.handle.latest();
        assert!(now.generation > snap.generation);
        assert!(now.staged.is_empty(), "the snapshot shows the commit");
    }

    #[test]
    fn a_commit_carries_the_window_profiles_identity_over_git_config() {
        let f = fixture();
        run(&f, &["switch", "-q", "wip"]);
        run(&f, &["add", "-A"]);
        let s = session(&f, None);
        let who = mono_core::settings::GitIdentity::parse("Ann Lee <ann@users.noreply.example>");
        s.set_who(Some(who.unwrap()));
        let snap = s.handle.latest();
        let message = "signed".into();
        let end = panel_op(&s, &snap, &policy(), OpRequest::Commit { message });
        assert_eq!(end, OpEnd::Done);
        let out = f
            .git
            .raw(
                &f.root,
                &["log", "-1", "--format=%an <%ae>|%cn <%ce>"],
                Duration::from_secs(30),
            )
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "Ann Lee <ann@users.noreply.example>|Ann Lee <ann@users.noreply.example>"
        );
    }

    fn context(doc: &diff::DiffDoc) -> Vec<String> {
        doc.files[0].hunks[0]
            .lines
            .iter()
            .filter(|l| l.kind == mono_git::parse::diff::LineKind::Context)
            .map(|l| l.text().into_owned())
            .collect()
    }

    #[test]
    fn excerpts_grow_from_the_work_tree_the_index_and_a_commit() {
        use diff::Side;
        let f = fixture();
        let s = session(&f, None);
        let unstaged = diff(&s, &key(Section::Unstaged, "l.txt")).unwrap();
        assert_eq!(unstaged.files[0].hunks[0].new_start, 13);
        let up = expand(&s, &unstaged, 0, 0, Side::Top).unwrap();
        assert_eq!(up.files[0].hunks[0].new_start, 3);
        let down = expand(&s, &up, 0, 0, Side::Bottom).unwrap();
        assert_eq!(down.ends, [Some(20)]);
        assert_eq!(context(&down).last().map(String::as_str), Some("t"));
        let snap = s.handle.latest();
        let policy = Policy {
            default_branch: "main".into(),
            direct_commits_allowed: true,
            ..Policy::default()
        };
        hunk(&s, &snap, &policy, &down, 0, 0).unwrap();
        let after = mono_git::snapshot::snapshot(&f.git, &f.root, 9).unwrap();
        assert!(after.unstaged.is_empty(), "the whole change was staged");
        let staged = diff(&s, &key(Section::Staged, "l.txt")).unwrap();
        assert_eq!(staged.files[0].hunks.len(), 2);
        let more = expand(&s, &staged, 0, 0, Side::Bottom).unwrap();
        assert_eq!(more.files[0].hunks.len(), 1);
        assert_eq!(more.files[0].hunks[0].new_lines, 19);
        let run = |argv: &[&str]| f.git.raw(&f.root, argv, Duration::from_secs(30)).unwrap();
        run(&[
            "commit",
            "-q",
            "-m",
            "Stage the letters",
            "-m",
            "Why: ENG-1.",
        ]);
        let head = log(&s, mono_git::read::RefScope::Standard).unwrap().commits[0]
            .id
            .clone();
        let commit = diff(&s, &DiffKey::Commit(head)).unwrap();
        let card = commit.card.clone().unwrap();
        assert_eq!(card.email, "dev@example.com");
        assert_eq!(card.body, ["Why: ENG-1."]);
        let grown = expand(&s, &commit, 0, 0, Side::Bottom).unwrap();
        assert!(grown.files[0].hunks[0].new_lines > commit.files[0].hunks[0].new_lines);
        let untracked = diff(&s, &key(Section::Untracked, "new.txt")).unwrap();
        let e = expand(&s, &untracked, 0, 0, Side::Top).unwrap_err();
        assert_eq!(e.detail, "this diff shows the whole file");
        assert!(
            expand(&s, &staged, 0, 7, Side::Top).is_err(),
            "no such hunk"
        );
    }

    #[test]
    fn a_users_diff_context_does_not_hide_the_rest_of_the_file() {
        let f = fixture();
        f.git
            .raw(
                &f.root,
                &["config", "diff.context", "1"],
                Duration::from_secs(30),
            )
            .unwrap();
        let s = session(&f, None);
        let unstaged = diff(&s, &key(Section::Unstaged, "l.txt")).unwrap();
        assert_eq!(unstaged.ends, [None], "line 16 of 20: the file goes on");
        let edge = diff::Row::ExcerptEdge {
            file: 0,
            hunk: 0,
            side: diff::Side::Bottom,
            more: 10,
        };
        assert!(unstaged.rows(diff::Mode::Mirror).contains(&edge));
    }

    #[test]
    fn a_pdf_in_the_work_tree_is_parsed_once_and_drawn_page_by_page() {
        let f = fixture();
        let s = session(&f, None);
        let pdf = include_bytes!("../../../tests/fixtures/pdf/shapes.pdf");
        std::fs::write(f.root.join("report.pdf"), pdf).unwrap();
        let sizes = open_pdf(&s, "report.pdf").unwrap();
        assert_eq!(sizes.len(), 2);
        assert!((sizes[0].w - 595.0).abs() < 1.0, "A4 in points: {sizes:?}");
        let scale = mono_ui::pdf::fit(sizes[0].w, 600.0);
        let one = draw_pdf(&s, "report.pdf", 0, scale).unwrap();
        assert!((600 - i64::from(one.w)).abs() <= 2, "{one:?}");
        let two = draw_pdf(&s, "report.pdf", 1, scale).unwrap();
        assert_ne!(two.rgba, one.rgba);
        let big = draw_pdf(&s, "report.pdf", 0, scale * 2.0).unwrap();
        assert!(
            (i64::from(big.w) - 2 * i64::from(one.w)).abs() <= 2,
            "{big:?}"
        );
        assert_eq!(
            draw_pdf(&s, "report.pdf", 5, scale)
                .map(|_| ())
                .unwrap_err(),
            "no such page"
        );
        let outside = open_pdf(&s, "../report.pdf").map(|_| ()).unwrap_err();
        assert!(outside.contains("not inside the work tree"), "{outside}");
        std::fs::write(f.root.join("broken.pdf"), b"%PDF-1.4 nope").unwrap();
        let broken = open_pdf(&s, "broken.pdf").map(|_| ()).unwrap_err();
        assert!(broken.contains("broken.pdf"), "{broken}");
        assert_eq!(keep_pdfs(&s, &std::collections::HashSet::new()), 0);
    }

    #[test]
    fn a_work_tree_file_that_turned_binary_is_a_card_not_an_empty_file() {
        let f = fixture();
        let s = session(&f, None);
        let unstaged = diff(&s, &key(Section::Unstaged, "l.txt")).unwrap();
        std::fs::write(f.root.join("l.txt"), b"a\0b\n").unwrap();
        let e = expand(&s, &unstaged, 0, 0, diff::Side::Bottom).unwrap_err();
        assert_eq!(e.detail, "l.txt: binary or over 8 MiB");
    }
}
