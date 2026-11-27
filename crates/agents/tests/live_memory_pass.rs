#[cfg(test)]
mod live {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use std::sync::Arc;

    use mono_agents::harness::claude::{Sandbox, Sandboxed};
    use mono_agents::harness::{Harness, Session, SessionEvent, SpawnSpec, profiles};
    use mono_agents::memory::gc;
    use mono_agents::policy::Gatekeeper;
    use mono_agents::proxy::{Hub, Resolve};
    use mono_agents::shadow;
    use mono_core::domain::{Repo, RepoId, RepoMeta, Session as Row, SessionId};
    use mono_core::redact::builtin_rules;
    use mono_core::settings::{DEFAULT_UPSTREAM, EnvLoad, SessionAudit};
    use mono_core::store::{Store, memory, repos, sessions};
    use mono_git::run::Git;
    use time::OffsetDateTime;
    use tokio::sync::mpsc::error::TryRecvError;

    const MODEL: &str = "haiku";
    const DECISION: &str = "Project rule, please remember it: we always use ripgrep (rg) here, \
    never grep, because grep is too slow on the vendored tree. Reply with one short sentence.";
    const TURN: Duration = Duration::from_secs(180);

    #[allow(
        clippy::disallowed_methods,
        reason = "a hand-run live check names its scratch dir"
    )]
    fn scratch() -> PathBuf {
        let dir = std::env::var_os("MONO_LIVE_DIR").expect("set MONO_LIVE_DIR to a scratch dir");
        PathBuf::from(dir)
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "the live check runs the real claude"
    )]
    fn path_env() -> OsString {
        std::env::var_os("PATH").unwrap_or_default()
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "the live check runs the real claude"
    )]
    fn live_profile() -> Option<mono_agents::harness::Profile> {
        let dir = std::env::var_os(profiles::CONFIG_ENV)?;
        Some(mono_agents::harness::Profile {
            name: "live".into(),
            config_dir: dir.into(),
            git: None,
        })
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "the live check runs the real claude"
    )]
    fn home() -> profiles::Home {
        profiles::Home::from_env(std::env::var_os("HOME"))
    }

    struct Own<'a>(&'a Store);

    impl gc::StoreAccess for Own<'_> {
        fn with(&self, f: &mut dyn FnMut(&Store)) -> bool {
            f(self.0);
            true
        }
    }

    fn exec_clean(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("monochrome");
        let body = "#!/bin/sh\n[ \"$1\" = exec-clean ] && [ \"$2\" = -- ] || exit 9\nshift 2\nexec \"$@\"\n";
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn git() -> Git {
        Git::locate()
            .unwrap()
            .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
    }

    fn init(git: &Git, dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let t = Duration::from_secs(20);
        git.run(dir, &["init", "-q", "-b", "main"], t).unwrap();
        std::fs::write(dir.join("README.md"), "# memcheck\n").unwrap();
        git.run(dir, &["add", "README.md"], t).unwrap();
        git.run(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "init",
            ],
            t,
        )
        .unwrap();
    }

    fn turn(s: &mut Session, conversation: &mut Option<String>) -> String {
        let deadline = Instant::now() + TURN;
        loop {
            match s.events().try_recv() {
                Ok(SessionEvent::Started { session, .. }) => *conversation = Some(session),
                Ok(SessionEvent::Done { success, text }) => {
                    assert!(success, "the turn failed: {text}");
                    return text;
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) if Instant::now() >= deadline => {
                    panic!("no answer in {TURN:?}")
                }
                Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(200)),
                Err(TryRecvError::Disconnected) => panic!("the session closed before its answer"),
            }
        }
    }

    fn spec<'a>(
        repo: &'a Path,
        path: &'a OsString,
        mcp: PathBuf,
        resume: Option<String>,
        mode: Option<String>,
    ) -> SpawnSpec<'a> {
        SpawnSpec {
            cwd: repo,
            project: repo,
            model: Some(MODEL.to_owned()),
            fork: resume.is_some(),
            throwaway: resume.is_some(),
            resume,
            mode,
            effort: None,
            profile: live_profile(),
            mcp_config: mcp,
            path_env: path,
            recorder: None,
            branch: None,
            allow: Vec::new(),
            system: None,
            plugins: Vec::new(),
        }
    }

    #[test]
    #[ignore = "live: spends a haiku turn; see the module comment"]
    fn a_real_session_s_decision_lands_in_memory_the_shadow_and_the_journal() {
        let root = scratch();
        let (repo_dir, data) = (root.join("repo"), root.join("data"));
        std::fs::create_dir_all(&data).unwrap();
        let git = git();
        init(&git, &repo_dir);
        let store = Store::open(&data.join("monochrome.db")).unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: repo_dir.clone(),
            name: "memcheck".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        let row = Row {
            id: SessionId::new(),
            workstream: None,
            harness: "claude".into(),
            model: MODEL.into(),
            started_at: OffsetDateTime::now_utc(),
            ended_at: None,
            transcript_path: PathBuf::new(),
        };
        sessions::insert(store.conn(), &row).unwrap();
        let origin = sessions::Origin {
            repo: repo.id,
            branch: None,
            title: "memcheck".into(),
            profile: None,
        };
        sessions::set_origin(store.conn(), row.id, &origin).unwrap();
        let mcp = data.join("empty.mcp.json");
        std::fs::write(&mcp, mono_agents::ops::mcp_config(None, None, &[])).unwrap();
        let path = path_env();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let resolve: Arc<Resolve> = Arc::new(|_: &Path| {
            Ok((
                None,
                SessionAudit {
                    proxy: true,
                    upstream: DEFAULT_UPSTREAM.into(),
                    rules: builtin_rules(),
                    sensitive_files: Vec::new(),
                    env: Ok(EnvLoad::default()),
                    default_branch: None,
                    allow_bypass: false,
                },
            ))
        });
        let hub = Arc::new(Hub::new(rt.handle().clone(), None, resolve));
        let gate = Arc::new(Gatekeeper::new(None).with_proxy(hub));
        let harness = Sandboxed(Sandbox {
            monochrome: exec_clean(&data),
            socket: None,
            git: Some(git.clone()),
            gate: Some(gate.clone()),
            home: home(),
            scan: true,
        });

        let mut s = harness
            .spawn(spec(&repo_dir, &path, mcp.clone(), None, None))
            .unwrap();
        s.send(DECISION).unwrap();
        let mut conversation = None;
        let said = turn(&mut s, &mut conversation);
        s.kill();
        let conversation = conversation.expect("the harness named the conversation");
        println!("SESSION ANSWER: {said}");

        let key = row.id.0.to_string();
        let rules = gate.rules_for(Some(&key));
        let pass = gc::pass(
            &gc::PassSpec {
                harness: &harness,
                git: &git,
                cwd: &repo_dir,
                project: &repo_dir,
                session: row.id,
                conversation,
                model: Some(MODEL.to_owned()),
                profile: live_profile(),
                mcp_config: mcp,
                path_env: &path,
                rules: &rules,
            },
            &Own(&store),
        )
        .unwrap();

        let records = memory::list(store.conn(), repo.id).unwrap();
        for r in &records {
            println!("RECORD {}: {}", r.kind.as_str(), r.text);
        }
        let block = mono_agents::context::project_blocks(&store, repo.id).unwrap();
        println!("--- start block ---\n{block}");
        for p in memory::passes(store.conn(), repo.id, 5).unwrap() {
            println!(
                "JOURNAL #{} added {:?} removed {}",
                p.id, p.added, p.removed
            );
        }
        assert!(!pass.added.is_empty(), "the pass learned nothing");
        assert!(block.contains("rg"), "the start block holds the decision");
        assert!(
            !repo_dir.join(shadow::NAME).exists(),
            "no files in the project"
        );
        assert!(
            records
                .iter()
                .any(|r| r.text.to_lowercase().contains("ripgrep") || r.text.contains("rg")),
            "the decision is not in memory"
        );
    }
}
