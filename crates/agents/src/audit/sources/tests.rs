use std::path::PathBuf;

use mono_git::run::GitError;

use super::*;
use crate::audit::{Filters, Hit};
use crate::harness::Hunk;

fn ctx() -> Context {
    Context {
        session: Some("s-1".into()),
        repo: Some("acme".into()),
        cwd: Some("/w/acme".into()),
    }
}

#[test]
fn session_events_map_to_their_kinds() {
    let c = ctx();
    let call = SessionEvent::ToolCall {
        id: "toolu_1".into(),
        name: "Bash".into(),
        input: serde_json::json!({"command": "ls"}),
    };
    let e = session_entry(&call, &c).unwrap();
    assert_eq!((e.kind, e.subject.as_str()), (Kind::ToolCall, "Bash"));
    let child = SessionEvent::under(Some("toolu_0"), call);
    let ce = session_entry(&child, &c).unwrap();
    assert_eq!((ce.kind, ce.subject.as_str()), (Kind::ToolCall, "Bash"));
    let task = SessionEvent::Task(Box::new(crate::harness::Task {
        tool_use_id: "toolu_0".into(),
        change: crate::harness::TaskChange::Model("m".into()),
    }));
    assert!(session_entry(&task, &c).is_none());
    assert_eq!(e.source, Source::Transcript);
    assert_eq!(e.payload.as_deref(), Some("{\"command\":\"ls\"}"));
    assert_eq!(
        (e.session.as_deref(), e.cwd.as_deref()),
        (Some("s-1"), Some("/w/acme"))
    );

    let failed = SessionEvent::ToolResult {
        id: "toolu_1".into(),
        content: "no".into(),
        is_error: true,
    };
    assert_eq!(session_entry(&failed, &c).unwrap().outcome, "error");
    let think = SessionEvent::Thinking { text: "hm".into() };
    assert_eq!(session_entry(&think, &c).unwrap().kind, Kind::Thinking);
    let text = SessionEvent::Text { text: "hi".into() };
    assert_eq!(session_entry(&text, &c).unwrap().kind, Kind::Text);
    let diff = SessionEvent::Diff {
        path: "/w/acme/a.rs".into(),
        hunks: vec![Hunk {
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            lines: vec!["-a".into(), "+b".into()],
        }],
    };
    let d = session_entry(&diff, &c).unwrap();
    assert_eq!(
        (d.kind, d.subject.as_str()),
        (Kind::FileWrite, "/w/acme/a.rs")
    );
    assert_eq!(d.payload.as_deref(), Some("-a\n+b"));
    for skipped in [
        SessionEvent::Cost { usd: 1.0 },
        SessionEvent::Done {
            success: true,
            text: String::new(),
        },
        SessionEvent::Error {
            message: String::new(),
        },
        SessionEvent::Started {
            model: String::new(),
            mode: String::new(),
            session: String::new(),
            commands: Vec::new(),
        },
    ] {
        assert!(session_entry(&skipped, &c).is_none());
    }
}

#[test]
fn a_subagents_calls_are_archived_and_linked_like_the_main_threads() {
    const CAPTURED: &str = include_str!("../../../../../tests/fixtures/claude/subagents.jsonl");
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let mut a = SessionAudit::new(store.clone(), ctx());
    let mut turns = crate::harness::claude::Turns::default();
    for e in CAPTURED.lines().filter_map(|l| turns.events(l)).flatten() {
        a.record(&e);
    }
    store.flush().unwrap();
    let hits = AuditStore::search(&store, "", &Filters::default()).unwrap();
    let bash: Vec<_> = hits
        .iter()
        .filter(|h| h.kind == Kind::ToolCall.as_str() && h.subject == "Bash")
        .collect();
    assert_eq!(bash.len(), 3, "a1, a2 and b1, all under a subagent");
    for call in bash {
        assert!(
            hits.iter().any(|h| h.parent == Some(call.id)),
            "each child call has its result linked"
        );
    }
}

#[test]
fn a_subagents_events_hang_under_its_agent_call_and_calls_keep_their_ids() {
    const CAPTURED: &str = include_str!("../../../../../tests/fixtures/claude/subagents.jsonl");
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let mut a = SessionAudit::new(store.clone(), ctx());
    let mut turns = crate::harness::claude::Turns::default();
    for e in CAPTURED.lines().filter_map(|l| turns.events(l)).flatten() {
        a.record(&e);
    }
    store.flush().unwrap();
    let hits = AuditStore::search(&store, "", &Filters::default()).unwrap();
    let calls = |name: &str| -> Vec<&Hit> {
        hits.iter()
            .filter(|h| h.kind == Kind::ToolCall.as_str() && h.subject == name)
            .collect()
    };
    let agents: Vec<i64> = calls("Agent").iter().map(|h| h.id).collect();
    assert_eq!(agents.len(), 2);
    for bash in calls("Bash") {
        assert!(bash.parent.is_some_and(|p| agents.contains(&p)), "{bash:?}");
    }
    assert!(
        hits.iter()
            .filter(|h| h.kind == Kind::ToolCall.as_str())
            .all(|h| h.tool_use_id.is_some())
    );
}

#[test]
fn a_tool_result_links_to_its_call() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let mut a = SessionAudit::new(store.clone(), ctx());
    let call = a
        .record(&SessionEvent::ToolCall {
            id: "toolu_9".into(),
            name: "Read".into(),
            input: serde_json::json!({}),
        })
        .unwrap();
    let result = a
        .record(&SessionEvent::ToolResult {
            id: "toolu_9".into(),
            content: "body".into(),
            is_error: false,
        })
        .unwrap();
    assert!(a.record(&SessionEvent::Cost { usd: 0.1 }).is_none());
    store.flush().unwrap();
    let hits = store.search("", &Filters::default()).unwrap();
    let got = hits.iter().find(|h| h.id == result).unwrap();
    assert_eq!(got.parent, Some(call));
    store.close();
    let text = SessionEvent::Text {
        text: "late".into(),
    };
    assert!(
        a.record(&text).is_none(),
        "a closed store is logged, not fatal"
    );
}

#[test]
fn engineer_operations_name_the_op_and_keep_the_commit_message() {
    let ok = engineer_op(
        Some("acme"),
        &PathBuf::from("/w/acme"),
        &OpRequest::Commit {
            message: "Fix the thing".into(),
        },
        &Ok(OpOutcome::Done),
    );
    assert_eq!(ok.subject, "[\"git\",\"commit\",\"Fix the thing\"]");
    assert_eq!(
        (ok.actor.as_str(), ok.outcome.as_str()),
        ("engineer", "allowed")
    );
    assert_eq!(ok.payload.as_deref(), Some("Fix the thing"));
    let failed = engineer_op(
        None,
        &PathBuf::from("/w/acme"),
        &OpRequest::Fetch,
        &Err(ops::Error::Git(GitError::NotFound)),
    );
    assert_eq!(failed.outcome, "error");
    assert_eq!(failed.payload.as_deref(), Some("git not found on PATH"));
    let refused = engineer_op(
        None,
        &PathBuf::from("/w/acme"),
        &OpRequest::Commit {
            message: "Fix it".into(),
        },
        &Err(ops::Error::Git(GitError::NotFound)),
    );
    assert_eq!(
        refused.payload.as_deref(),
        Some("Fix it\ngit not found on PATH")
    );
    let denied = engineer_op(
        None,
        &PathBuf::from("/w/acme"),
        &OpRequest::Push {
            remote: "origin".into(),
            confirmed: false,
        },
        &Err(ops::Error::ConfirmRequired),
    );
    assert_eq!(denied.subject, "[\"git\",\"push\",\"origin\"]");
    assert_eq!(denied.outcome, "denied");
    let write = engineer_write(Some("acme"), "settings", "git.push");
    assert_eq!(write.subject, "[\"monochrome\",\"settings\",\"git.push\"]");
    assert_eq!(write.repo.as_deref(), Some("acme"));
    assert_eq!(
        (ok.source, write.source),
        (Source::Engineer, Source::Engineer)
    );
}

#[test]
fn secret_uses_carry_the_name_and_outcome_only() {
    let base = SecretUse {
        session: Some("s-1"),
        repo: None,
        cwd: Some(Path::new("/w")),
        secret: "acme-token",
        action: "run",
        exit_code: Some(0),
        reason: None,
        engineer: false,
        shell: None,
    };
    let ran = secret_use(base);
    assert_eq!(ran.source, Source::Secret);
    assert_eq!(
        (ran.kind, ran.subject.as_str()),
        (Kind::SecretUse, "acme-token")
    );
    assert_eq!(
        (ran.actor.as_str(), ran.outcome.as_str()),
        ("agent", "exit:0")
    );
    assert!(ran.payload.is_none());
    let denied = secret_use(SecretUse {
        session: None,
        action: "denied",
        exit_code: None,
        reason: Some("reveal: approval refused"),
        ..base
    });
    assert_eq!(
        (denied.actor.as_str(), denied.outcome.as_str()),
        ("engineer", "denied")
    );
    assert_eq!(
        denied.policy_rule.as_deref(),
        Some("denied: reveal: approval refused")
    );
    let timed = secret_use(SecretUse {
        exit_code: None,
        reason: Some("timed out"),
        ..base
    });
    assert_eq!(timed.outcome, "error");
    let shown = secret_use(SecretUse {
        action: "reveal",
        exit_code: None,
        ..base
    });
    assert_eq!(shown.outcome, "allowed");
    let answered = secret_use(SecretUse {
        engineer: true,
        ..base
    });
    assert_eq!(
        answered.actor, "engineer",
        "a card answer is the engineer's"
    );
    assert_eq!(ran.policy_rule, None, "no shell, no rule");
}

#[test]
fn a_shell_in_argv_is_a_field_of_the_rule() {
    let base = SecretUse {
        session: Some("s-1"),
        repo: None,
        cwd: None,
        secret: "acme-token",
        action: "run",
        exit_code: Some(0),
        reason: None,
        engineer: false,
        shell: Some("allowed:bash"),
    };
    let ran = secret_use(base);
    assert_eq!(ran.policy_rule.as_deref(), Some("shell=allowed:bash"));
    let refused = secret_use(SecretUse {
        action: "denied",
        exit_code: None,
        reason: Some("run: shell in argv (sh): allow shells"),
        shell: Some("refused:sh"),
        ..base
    });
    assert_eq!(
        refused.policy_rule.as_deref(),
        Some("denied: run: shell in argv (sh): allow shells; shell=refused:sh")
    );
    assert_eq!(with_shell("approved: run".into(), None), "approved: run");
}

#[test]
fn a_policy_change_is_the_engineer_s_allowed_row_naming_the_change() {
    let changed = secret_use(SecretUse {
        session: None,
        repo: None,
        cwd: None,
        secret: "acme-token",
        action: "policy",
        exit_code: None,
        reason: Some("allow_shell: on"),
        engineer: true,
        shell: None,
    });
    assert_eq!(
        (changed.actor.as_str(), changed.outcome.as_str()),
        ("engineer", "allowed"),
        "a reason here is no error"
    );
    assert_eq!(
        changed.policy_rule.as_deref(),
        Some("policy: allow_shell: on")
    );
}

#[test]
fn an_attached_image_is_a_mark_in_the_row_which_says_it_was_not_masked() {
    let image = crate::harness::Attachment {
        media_type: "image/png".into(),
        bytes: vec![0; 2048],
    };
    let one = engineer_message_with(&ctx(), "look", std::slice::from_ref(&image));
    assert_eq!(one.subject, "message + 1 unmasked image");
    let payload = one.payload.unwrap_or_default();
    assert_eq!(payload, format!("{}\nlook", image.mark()));
    assert!(payload.contains("2048 bytes"), "{payload}");
    let two = engineer_message_with(&ctx(), "look", &[image.clone(), image]);
    assert_eq!(two.subject, "message + 2 unmasked images");
    let none = engineer_message_with(&ctx(), "plain", &[]);
    assert_eq!(none.subject, "message");
    assert_eq!(none.payload.as_deref(), Some("plain"));
}

#[test]
fn an_engineer_message_is_found_by_the_engineer_actor_filter() {
    let dir = tempfile::tempdir().unwrap();
    let store = AuditStore::open(&dir.path().join("audit.db"), None).expect("store");
    let entry = engineer_message(&ctx(), "please fix the build");
    assert_eq!(entry.actor, "engineer");
    assert_eq!(entry.source, Source::Engineer);
    store.append(entry).expect("append");
    store.flush().expect("flush");
    let f = Filters {
        actor: Some("engineer".to_owned()),
        ..Filters::default()
    };
    let hits = store.search("", &f).expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, "text");
    assert_eq!(hits[0].session, "s-1");
}

#[test]
fn an_op_subject_names_a_branch_or_a_count_never_contents() {
    let subject = |req: OpRequest| engineer_op(None, Path::new("/w"), &req, &Ok(OpOutcome::Done));
    let paths = vec!["a.rs".to_owned(), "secret.env".to_owned()];
    let staged = subject(OpRequest::Stage { paths });
    assert_eq!(staged.subject, "[\"git\",\"add\",\"2 paths\"]");
    assert_eq!(staged.payload, None);
    let hunk = subject(OpRequest::StagePatch {
        patch: b"+password=hunter2".to_vec(),
    });
    assert_eq!(hunk.subject, "[\"git\",\"apply --cached\",\"1 hunk\"]");
    assert_eq!(hunk.payload, None);
    let amend = subject(OpRequest::Amend {
        message: "Retitle\n\nlong body".into(),
    });
    assert_eq!(amend.subject, "[\"git\",\"commit --amend\",\"Retitle\"]");
    assert_eq!(amend.payload.as_deref(), Some("Retitle\n\nlong body"));
    let rows = [
        (OpRequest::Fetch, "[\"git\",\"fetch\"]"),
        (
            OpRequest::SwitchBranch {
                name: "feat/x".into(),
            },
            "[\"git\",\"switch\",\"feat/x\"]",
        ),
        (
            OpRequest::CreateBranchForTask {
                name: "ENG-1".into(),
                from: None,
            },
            "[\"git\",\"switch -c\",\"ENG-1\"]",
        ),
        (OpRequest::Pull { remote: None }, "[\"git\",\"pull\"]"),
        (
            OpRequest::Checkout {
                target: "abc".into(),
            },
            "[\"git\",\"checkout\",\"abc\"]",
        ),
        (
            OpRequest::DeleteMergedBranch {
                name: "old".into(),
                oid: "1".into(),
            },
            "[\"git\",\"branch -d\",\"old\"]",
        ),
        (
            OpRequest::FastForward {
                to: "0123456789abcdef".into(),
            },
            "[\"git\",\"merge --ff-only\",\"0123456789ab\"]",
        ),
        (
            OpRequest::CherryPick {
                oids: vec!["a".into()],
            },
            "[\"git\",\"cherry-pick\",\"1 commit\"]",
        ),
        (OpRequest::RebaseAbort, "[\"git\",\"rebase --abort\"]"),
        (
            OpRequest::Unstage { paths: vec![] },
            "[\"git\",\"reset\",\"0 paths\"]",
        ),
        (
            OpRequest::Discard {
                paths: vec!["a".into()],
            },
            "[\"git\",\"restore\",\"1 path\"]",
        ),
        (
            OpRequest::DiscardAll {
                paths: vec!["a".into(), "b".into()],
            },
            "[\"git\",\"restore\",\"2 paths\"]",
        ),
    ];
    for (req, want) in rows {
        assert_eq!(subject(req).subject, want);
    }
    assert!(!runs_git(&OpRequest::ResolveConflicts));
    assert!(runs_git(&OpRequest::Fetch));
}

#[test]
fn every_verb_is_named() {
    let reqs = [
        OpRequest::UnstagePatch { patch: vec![] },
        OpRequest::MergeContinue,
        OpRequest::MergeAbort,
        OpRequest::RebaseContinue,
        OpRequest::RebaseSkip,
        OpRequest::AmAbort,
        OpRequest::CherryPickContinue,
        OpRequest::CherryPickAbort,
        OpRequest::RevertContinue,
        OpRequest::RevertAbort,
        OpRequest::BisectReset,
        OpRequest::ResolveConflicts,
    ];
    for r in &reqs {
        assert!(!verb(r).is_empty());
    }
}

#[test]
fn a_conflicted_op_is_allowed_with_a_count() {
    let out = Ok(OpOutcome::Conflicted(Vec::new()));
    let e = engineer_op(None, Path::new("/w"), &OpRequest::MergeContinue, &out);
    assert_eq!(e.outcome, "allowed");
    assert_eq!(e.payload.as_deref(), Some("0 conflicted paths"));
}

#[test]
fn a_discard_all_that_left_paths_says_how_many() {
    let out = Ok(OpOutcome::Skipped(vec!["nested/".into()]));
    let req = OpRequest::DiscardAll {
        paths: vec!["a".into(), "nested/".into()],
    };
    let e = engineer_op(None, Path::new("/w"), &req, &out);
    assert_eq!(e.outcome, "allowed");
    assert_eq!(e.payload.as_deref(), Some("paths left alone: 1"));
}

#[test]
fn a_stash_action_is_a_git_stash_command_with_its_error() {
    let ok = engineer_stash(
        Some("acme"),
        Path::new("/w"),
        "push",
        Some("wip\nmore"),
        None,
    );
    assert_eq!(ok.subject, "[\"git\",\"stash\",\"push\",\"wip\"]");
    assert_eq!((ok.outcome.as_str(), ok.payload), ("allowed", None));
    let bad = engineer_stash(None, Path::new("/w"), "pop", None, Some("stale"));
    assert_eq!(bad.subject, "[\"git\",\"stash\",\"pop\"]");
    assert_eq!(bad.outcome, "error");
    assert_eq!(bad.payload.as_deref(), Some("stale"));
}

#[test]
fn a_git_call_given_as_argv_keeps_its_cwd_and_error() {
    let argv = ["git", "update-ref", "refs/heads/main"].map(str::to_owned);
    let ok = engineer_git(Some("acme"), Path::new("/w"), &argv, None);
    assert_eq!(ok.subject, "[\"git\",\"update-ref\",\"refs/heads/main\"]");
    assert_eq!(
        (ok.outcome.as_str(), ok.cwd.as_deref()),
        ("allowed", Some("/w"))
    );
    let bad = engineer_git(None, Path::new("/w"), &argv, Some("moved"));
    assert_eq!(
        (bad.outcome.as_str(), bad.payload.as_deref()),
        ("error", Some("moved"))
    );
    assert_eq!(bad.repo, None);
}

#[test]
fn an_engineer_permission_names_the_decision_tool_and_summary() {
    let e = engineer_permission(&ctx(), true, true, "Bash", "touch marker.txt", "{}");
    assert_eq!(e.subject, "allowed Bash: touch marker.txt");
    assert_eq!(
        (e.outcome.as_str(), e.actor.as_str()),
        ("allowed", "engineer")
    );
    assert_eq!(e.source, Source::Engineer);
    assert_eq!(e.session, ctx().session);
    assert_eq!(e.payload.as_deref(), Some("{}"));
    let d = engineer_permission(&ctx(), false, true, "Bash", "rm x", "{}");
    assert_eq!(
        (d.subject.as_str(), d.outcome.as_str()),
        ("denied Bash: rm x", "denied")
    );
    let lost = engineer_permission(&ctx(), true, false, "Bash", "ls", "{}");
    assert_eq!(lost.outcome, "error", "an answer that never arrived");
    assert!(lost.payload.unwrap().starts_with("not delivered"));
}

fn named(pairs: &[(&str, &str)]) -> Vec<Named> {
    pairs
        .iter()
        .map(|(n, v)| ((*n).to_owned(), (*v).to_owned().into()))
        .collect()
}

#[test]
fn a_vault_value_is_named_in_every_form_and_place() {
    let values = named(&[
        ("TEST_DB_PASSWORD", "hunter2-fake-2026"),
        ("ACME_PIN", "hunter2-fake"),
    ]);
    let hex = "68756e746572322d66616b652d32303236";
    let typed = format!("use hunter2-fake-2026 or {hex}, then hunter2-fake. ünï");
    let sent = named_values(&typed, &values);
    assert_eq!(
        sent, "use ${TEST_DB_PASSWORD} or ${TEST_DB_PASSWORD}, then ${ACME_PIN}. ünï",
        "the longest form wins"
    );
    assert_eq!(
        named_values("hunter2-fake-2026abc", &values),
        "${TEST_DB_PASSWORD}abc",
        "the name ends where the value did"
    );
    let b64 = "aHVudGVyMi1mYWtlLTIwMjY=";
    assert_eq!(
        named_values(&format!("{b64} and {}", b64.trim_end_matches('=')), &values),
        "${TEST_DB_PASSWORD} and ${TEST_DB_PASSWORD}"
    );
    let url = named(&[("ACME_PASS", "acme pass/2026")]);
    assert_eq!(
        named_values("a=acme%20pass%2F2026&b=acme%20pass%2f2026", &url),
        "a=${ACME_PASS}&b=${ACME_PASS}",
        "either case of an escape"
    );
    assert_eq!(
        named_values("short abc", &named(&[("X", "abc")])),
        "short abc"
    );
    assert_eq!(named_values("plain", &[]), "plain");
}

#[test]
fn as_sent_reads_the_sessions_values_and_composer_secrets() {
    use crate::policy::Gatekeeper;
    use mono_core::redact::{Match, Rule, Scope, builtin_rules};
    let gate = Gatekeeper::new(None);
    let values = named(&[("TEST_DB_PASSWORD", "hunter2-fake-2026")]);
    gate.set_rules("s-1", builtin_rules(), values, Vec::new())
        .unwrap();
    let mut rule = Rule::new(
        "composer-COMPOSER_SECRET_1",
        Match::Literal("acme-pin-Zq81".into()),
    );
    rule.scope = Scope::Session;
    gate.add_session_rule("s-1", rule).unwrap();
    let typed = "db hunter2-fake-2026 pin acme-pin-Zq81";
    assert_eq!(
        as_sent(&gate, Some("s-1"), typed),
        "db ${TEST_DB_PASSWORD} pin ${COMPOSER_SECRET_1}"
    );
    assert_eq!(as_sent(&gate, Some("s-2"), typed), typed, "no vault wired");
    assert_eq!(as_sent(&gate, None, typed), typed);
}

fn gate_with_vault(
    dir: &std::path::Path,
    rt: &tokio::runtime::Runtime,
) -> (crate::policy::Gatekeeper, PathBuf) {
    use crate::broker::VaultSlot;
    use crate::vault::{Vault, mock};
    let db = dir.join("m.db");
    let vault = Arc::new(Vault::open(&db, &mock()).unwrap());
    vault
        .set(
            "TEST_DB_PASSWORD",
            "hunter2-fake-2026",
            Vec::new(),
            mono_core::domain::SecretApproval::AlwaysAsk,
        )
        .unwrap();
    let slot = VaultSlot::default();
    slot.set(vault).unwrap();
    let resolve: Arc<crate::proxy::Resolve> = Arc::new(|_: &std::path::Path| Err("unused".into()));
    let hub = crate::proxy::Hub::new(rt.handle().clone(), None, resolve).with_vault(slot);
    let gate = crate::policy::Gatekeeper::new(None).with_proxy(Arc::new(hub));
    (gate, db)
}

#[test]
fn a_session_spawned_with_the_vault_shut_still_names_a_value() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (gate, _) = gate_with_vault(dir.path(), &rt);
    gate.set_rules(
        "s-1",
        mono_core::redact::builtin_rules(),
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let sent = as_sent(&gate, Some("s-1"), "log in with hunter2-fake-2026");
    assert!(!sent.contains("hunter2-fake-2026"), "{sent}");
    assert!(sent.contains("TEST_DB_PASSWORD"), "{sent}");
}

#[test]
fn without_registered_rules_the_app_reads_the_vault_and_says_so() {
    use mono_core::store::secrets::{VaultAction, VaultActor, vault_audit_list};
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (gate, db) = gate_with_vault(dir.path(), &rt);
    let sent = as_sent(&gate, None, "log in with hunter2-fake-2026");
    assert_eq!(sent, "log in with ${TEST_DB_PASSWORD}");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let gets: Vec<(Option<String>, VaultActor)> = vault_audit_list(&conn)
        .unwrap()
        .into_iter()
        .filter(|a| a.action == VaultAction::Get)
        .map(|a| (a.name, a.actor))
        .collect();
    assert_eq!(
        gets,
        [(Some("TEST_DB_PASSWORD".to_owned()), VaultActor::App)],
        "one row per name, the app's"
    );
}
