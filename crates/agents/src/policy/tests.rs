use super::*;

fn keeper(dir: &std::path::Path) -> (Gatekeeper, Arc<AuditStore>) {
    let archive = Arc::new(AuditStore::open(&dir.join("audit.db"), None).unwrap());
    (Gatekeeper::new(Some(archive.clone())), archive)
}

#[test]
fn an_entry_the_closed_archive_refuses_is_dropped_with_no_id() {
    let dir = tempfile::tempdir().unwrap();
    let (g, archive) = keeper(dir.path());
    let entry = || Entry::new(Kind::Command, "engineer", "[]", "allowed");
    assert!(g.append(entry()).is_some());
    assert!(archive.close());
    assert!(g.append(entry()).is_none());
}

fn literal(id: &str, text: &str, action: mono_core::redact::Action) -> Rule {
    let mut r = Rule::new(id, mono_core::redact::Match::Literal(text.into()));
    r.action = action;
    r
}

#[test]
fn a_session_rule_is_added_first_and_gone_with_the_session() {
    use mono_core::redact::{Action as R, Scope as RScope, builtin_rules};
    let dir = tempfile::tempdir().unwrap();
    let (g, _) = keeper(dir.path());
    let mut rule = literal("mine", "curl", R::Deny);
    assert!(
        g.add_session_rule("s-1", rule.clone()).is_err(),
        "not a session rule"
    );
    rule.scope = RScope::Session;
    assert!(
        g.add_session_rule("s-1", rule.clone()).is_err(),
        "no session yet"
    );
    let live = g
        .set_rules("s-1", builtin_rules(), Vec::new(), Vec::new())
        .unwrap();
    let before = live.lock().unwrap().len();
    g.add_session_rule("s-1", rule.clone()).unwrap();
    assert_eq!(live.lock().unwrap().len(), before + 1, "the proxy sees it");
    assert!(g.add_session_rule("s-1", rule).is_err(), "an id twice");
    g.unregister("s-1");
    assert!(
        g.set_rules(
            "s-1",
            vec![literal("p", "", R::Mask)],
            Vec::new(),
            Vec::new()
        )
        .is_err()
    );
}

#[test]
fn protected_session_paths_survive_a_rule_and_a_recompile() {
    use mono_core::redact::{Action as R, Ctx, Scope as RScope, builtin_rules};
    let dir = tempfile::tempdir().unwrap();
    let (g, _) = keeper(dir.path());
    let path = "/home/dev/.monochrome-worktrees/eng-1-q2w7zx99".to_owned();
    assert!(g.keep_whole("s-1", std::slice::from_ref(&path)).is_err());
    let mut rules = builtin_rules();
    rules.insert(0, literal("q", "q2w7zx99", R::Mask));
    let live = g.set_rules("s-1", rules, Vec::new(), Vec::new()).unwrap();
    g.keep_whole("s-1", &[path.clone(), String::new()]).unwrap();
    let text = format!("cd {path} && echo q2w7zx99");
    let masked = || live.lock().unwrap().apply(&text, &Ctx::wire()).text;
    assert_eq!(masked(), format!("cd {path} && echo ********"));
    let mut own = literal("mine", "curl", R::Deny);
    own.scope = RScope::Session;
    g.add_session_rule("s-1", own).unwrap();
    assert_eq!(masked(), format!("cd {path} && echo ********"));
    let before = Arc::as_ptr(&live.lock().unwrap());
    g.keep_whole("s-1", &[path]).unwrap();
    assert_eq!(Arc::as_ptr(&live.lock().unwrap()), before, "nothing new");
}

#[test]
fn the_gatekeeper_hands_out_the_open_vault_of_its_hub() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let plain = Gatekeeper::new(None);
    assert!(plain.vault().is_none(), "no hub, no vault");
    let resolve: Arc<crate::proxy::Resolve> = Arc::new(|_| Err("no settings".into()));
    let slot = crate::broker::VaultSlot::default();
    let hub = crate::proxy::Hub::new(rt.handle().clone(), None, resolve).with_vault(slot.clone());
    let gate = Gatekeeper::new(None).with_proxy(Arc::new(hub));
    assert!(gate.vault().is_none(), "the vault is not open yet");
    let vault = crate::vault::Vault::open(&tmp.path().join("m.db"), &crate::vault::mock()).unwrap();
    slot.set(Arc::new(vault)).unwrap();
    assert!(gate.vault().is_some());
}

#[test]
fn a_step_without_a_session_or_exit_code_is_archived_as_unknown_and_error() {
    let dir = tempfile::tempdir().unwrap();
    let (g, archive) = keeper(dir.path());
    let id = g
        .record_command(&Ran {
            parent: None,
            session: None,
            repo: None,
            argv: vec!["git".into(), "worktree".into(), "add".into()],
            cwd: None,
            exit_code: None,
            stdout: String::new(),
            stderr: "killed".into(),
        })
        .unwrap();
    archive.flush().unwrap();
    let d = archive.detail(id).unwrap().unwrap();
    assert_eq!(d.hit.session, UNKNOWN_SESSION);
    assert_eq!(d.hit.outcome, "error");
}
