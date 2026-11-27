use super::*;
use crate::domain::{Repo, RepoId};
use crate::store::Store;

fn vault(name: &str, entry: &str) -> EnvVar {
    EnvVar {
        name: name.into(),
        value: EnvValue::Vault(entry.into()),
        kind: EnvKind::Public,
        branches: Branches::Any,
    }
}

fn plain(name: &str, value: &str) -> EnvVar {
    EnvVar {
        name: name.into(),
        value: EnvValue::Plain(value.into()),
        kind: EnvKind::Public,
        branches: Branches::Any,
    }
}

fn settings() -> Settings {
    Settings::new(Store::open_in_memory().unwrap())
}

fn repo(s: &Settings, path: &str) -> Repo {
    let r = Repo {
        id: RepoId::new(),
        name: "acme".into(),
        path: path.into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: crate::domain::RepoMeta::default(),
    };
    crate::store::repos::insert(s.store().conn(), &r).unwrap();
    r
}

fn own(s: &Settings, scope: &Scope) -> Vec<EnvVar> {
    stored(s.store().conn(), scope)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e {
            Entry::Valid(v) => Some(v),
            Entry::Invalid(_) => None,
        })
        .collect()
}

const NO_CHECK: &dyn Fn(&EnvVar) -> std::result::Result<(), String> = &|_| Ok(());

#[test]
fn names_follow_the_portable_rule_and_session_names_are_refused() {
    for ok in ["DB_URL", "_x", "a1", "Acme_Token"] {
        assert!(check_name(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "1A",
        "A-B",
        "A B",
        "É",
        "PATH",
        "path",
        "LD_PRELOAD",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CONFIG_DIR",
        "MONOCHROME_SESSION",
        "DYLD_X",
        "GIT_TERMINAL_PROMPT",
    ] {
        assert!(check_name(bad).is_err(), "{bad}");
    }
    assert!(check_name(&"A".repeat(129)).is_err());
    assert!(check_name(&"A".repeat(128)).is_ok());
}

#[test]
fn a_masked_plain_value_is_refused_without_quoting_it() {
    let mut v = plain("TOKEN", "s3cr3t-value-here");
    v.kind = EnvKind::Masked;
    let why = check_var(&v).unwrap_err();
    assert!(why.contains("TOKEN") && why.contains("vault"), "{why}");
    assert!(!why.contains("s3cr3t"), "{why}");
}

#[test]
fn values_are_checked_by_their_source() {
    assert!(check_var(&vault("A", " ")).is_err());
    assert!(check_var(&plain("A", &"x".repeat(4097))).is_err());
    assert!(check_var(&plain("A", "a\0b")).is_err());
    assert!(check_var(&plain("A", "")).is_ok());
    let mut m = vault("A", "acme-token");
    m.kind = EnvKind::Masked;
    assert!(check_var(&m).is_ok());
}

#[test]
fn a_list_names_each_variable_once() {
    let why = check_list(&[plain("A", "1"), vault("A", "x")]).unwrap_err();
    assert!(why.contains("named twice"), "{why}");
    assert!(check_list(&[plain("A", "1"), plain("B", "2")]).is_ok());
}

#[test]
fn a_list_that_does_not_parse_names_a_line_never_a_value() {
    let why = parse_env(r#"[{"name":"A","value":{"plain":"hunter22"},"extra":1}]"#).unwrap_err();
    assert!(why.contains("line"), "{why}");
    assert!(!why.contains("hunter22"), "{why}");
    let why =
        parse_env(r#"[{"name":"PATH","value":{"plain":"x"},"kind":"public","branches":"any"}]"#)
            .unwrap_err();
    assert!(why.contains("PATH"), "{why}");
    assert_eq!(parse_env("[]").unwrap(), Vec::new());
}

#[test]
fn debug_prints_names_and_lengths_only() {
    let shown = format!("{:?}", plain("A", "hunter22"));
    assert!(
        !shown.contains("hunter22") && shown.contains("8 chars"),
        "{shown}"
    );
    let shown = format!("{:?}", EnvOp::Put(plain("A", "hunter22")));
    assert!(!shown.contains("hunter22"), "{shown}");
    assert!(format!("{:?}", vault("A", "acme")).contains("acme"));
}

#[test]
fn a_row_shows_a_public_value_and_marks_one_too_short_to_mask() {
    let row = EnvRow::from(&plain("A", "hunter22"));
    assert_eq!(
        (row.vault, row.value.as_deref(), row.short),
        (None, Some("hunter22"), false)
    );
    assert!(EnvRow::from(&plain("A", "abc")).short);
    assert!(
        EnvRow::from(&plain("A", "1234567\n")).short,
        "newline not counted"
    );
    let row = EnvRow::from(&vault("B", "acme"));
    assert_eq!(
        (row.vault.as_deref(), row.value, row.short),
        (Some("acme"), None, false)
    );
}

#[test]
fn env_text_compacts_a_valid_list_and_refuses_a_bad_one() {
    let v = env_text(r#"[ {"name":"A","value":{"plain":"1"},"kind":"public","branches":"any"} ]"#)
        .unwrap();
    assert_eq!(
        v,
        Value::String(
            r#"[{"name":"A","value":{"plain":"1"},"kind":"public","branches":"any"}]"#.into()
        )
    );
    assert!(env_text("{").is_err());
}

#[test]
fn a_policy_allows_its_branches_and_a_detached_checkout_only_when_any() {
    let globs = Branches::Only {
        default: false,
        globs: vec!["main".to_owned(), "release/*".to_owned()],
    };
    assert!(globs.allows(Some("main"), None));
    assert!(globs.allows(Some("release/1.0"), None));
    assert!(!globs.allows(Some("release/1/x"), None), "/ is literal");
    assert!(!globs.allows(Some("ENG-1-fix"), None));
    assert!(!globs.allows(None, Some("main")), "detached is no branch");
    let default = Branches::default_only();
    assert!(default.allows(Some("main"), Some("main")));
    assert!(!default.allows(Some("feat"), Some("main")));
    assert!(
        !default.allows(Some("main"), None),
        "no repository, no default"
    );
    assert!(!default.allows(None, Some("main")));
    assert!(Branches::Any.allows(None, None));
    assert!(Branches::Any.allows(Some("feat"), Some("main")));
}

#[test]
fn a_policy_names_a_branch_glob_or_the_default_and_is_said_in_words() {
    let none = Branches::Only {
        default: false,
        globs: Vec::new(),
    };
    assert!(
        check_var(&EnvVar {
            branches: none,
            ..plain("A", "1")
        })
        .is_err()
    );
    let bad = Branches::Only {
        default: true,
        globs: vec!["[oops".into()],
    };
    let why = check_var(&EnvVar {
        branches: bad,
        ..plain("A", "1")
    })
    .unwrap_err();
    assert!(why.contains("[oops"), "{why}");
    assert_eq!(Branches::Any.describe(), "any branch");
    assert_eq!(Branches::default_only().describe(), "default branch");
    let both = Branches::Only {
        default: true,
        globs: vec!["release/*".into()],
    };
    assert_eq!(both.describe(), "default branch, release/*");
}

#[test]
fn allowing_a_branch_adds_it_by_name_once_and_any_stays_any() {
    let p = Branches::default_only().with_branch("feat/x");
    assert!(p.allows(Some("feat/x"), Some("main")));
    assert!(p.allows(Some("main"), Some("main")));
    assert!(!p.allows(Some("feat/y"), Some("main")));
    assert_eq!(p.with_branch("feat/x"), p, "added once");
    let odd = Branches::default_only().with_branch("a{b,c}*");
    assert!(odd.allows(Some("a{b,c}*"), None));
    assert!(!odd.allows(Some("ab"), None), "a glob character is literal");
    assert_eq!(Branches::Any.with_branch("feat"), Branches::Any);
}

#[test]
fn the_v2_shape_is_read_as_kind_and_branches_and_rewritten_on_the_next_edit() {
    let s = settings();
    store_raw(
        &s,
        &Scope::Global,
        r#"[{"name":"TOKEN","value":{"vault":"acme-token"},"masked":true,"protected":true},
            {"name":"URL","value":{"plain":"https://example.com"},"masked":false,"protected":false},
            {"name":"LOG","value":{"plain":"debug"}}]"#,
    );
    let got = own(&s, &Scope::Global);
    assert_eq!(
        got[0],
        EnvVar {
            name: "TOKEN".into(),
            value: EnvValue::Vault("acme-token".into()),
            kind: EnvKind::Masked,
            branches: Branches::default_only(),
        }
    );
    assert_eq!(got[1], plain("URL", "https://example.com"));
    assert_eq!(got[2], plain("LOG", "debug"));
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Remove("LOG".into()), NO_CHECK).unwrap();
    let text = crate::store::settings::get_text(s.store().conn(), "global", "agents.env")
        .unwrap()
        .unwrap();
    assert!(
        !text.contains("protected") && text.contains(r#"\"kind\":\"masked\""#),
        "{text}"
    );
    assert_eq!(own(&s, &Scope::Global)[..], got[..2]);
}

#[test]
fn ops_put_replace_remove_set_kind_and_allow_a_branch() {
    let mut list = Vec::new();
    apply_op(&mut list, EnvOp::Put(plain("A", "1"))).unwrap();
    apply_op(&mut list, EnvOp::Put(plain("A", "2"))).unwrap();
    assert_eq!(list, [plain("A", "2")]);
    let kind = |name: &str, kind| EnvOp::SetKind {
        name: name.into(),
        kind,
    };
    let why = apply_op(&mut list, kind("A", EnvKind::Masked)).unwrap_err();
    assert!(why.contains("vault"), "masked plain refused: {why}");
    assert!(apply_op(&mut list, EnvOp::Remove("Z".into())).is_err());
    assert!(apply_op(&mut list, kind("Z", EnvKind::Public)).is_err());
    let allow = |name: &str| EnvOp::AllowBranch {
        name: name.into(),
        branch: "feat".into(),
    };
    assert!(apply_op(&mut list, allow("Z")).is_err());
    apply_op(&mut list, EnvOp::Remove("A".into())).unwrap();
    assert!(list.is_empty());
}

#[test]
fn a_kind_op_leaves_the_branches_and_a_branch_op_the_kind() {
    let mut v = vault("TOKEN", "acme-token");
    v.kind = EnvKind::Masked;
    v.branches = Branches::default_only();
    let mut list = vec![v];
    let op = EnvOp::AllowBranch {
        name: "TOKEN".into(),
        branch: "feat".into(),
    };
    apply_op(&mut list, op).unwrap();
    assert_eq!(list[0].kind, EnvKind::Masked);
    assert!(list[0].branches.allows(Some("feat"), Some("main")));
    let op = EnvOp::SetKind {
        name: "TOKEN".into(),
        kind: EnvKind::Public,
    };
    apply_op(&mut list, op).unwrap();
    assert_eq!(list[0].kind, EnvKind::Public);
    assert!(list[0].branches.allows(Some("feat"), Some("main")));
}

#[test]
fn edits_write_the_scope_and_return_its_rows() {
    let s = settings();
    let rows = EnvSettings::edit(
        &s,
        &Scope::Global,
        EnvOp::Put(plain("A", "hunter22")),
        NO_CHECK,
    )
    .unwrap();
    assert_eq!(rows[0].name, "A");
    assert_eq!(own(&s, &Scope::Global), [plain("A", "hunter22")]);
    assert_eq!(EnvSettings::rows(&s, &Scope::Global).unwrap(), rows);
}

#[test]
fn a_masked_variable_is_checked_before_the_write_and_a_refusal_writes_nothing() {
    let s = settings();
    let mut m = vault("TOKEN", "acme");
    m.kind = EnvKind::Masked;
    let refuse: &dyn Fn(&EnvVar) -> std::result::Result<(), String> =
        &|v| Err(format!("{}: too short", v.name));
    let why = EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(m.clone()), refuse).unwrap_err();
    assert!(why.to_string().contains("TOKEN: too short"));
    assert!(own(&s, &Scope::Global).is_empty());
    let seen = std::cell::RefCell::new(Vec::new());
    let note: &dyn Fn(&EnvVar) -> std::result::Result<(), String> = &|v| {
        seen.borrow_mut().push(v.name.clone());
        Ok(())
    };
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(vault("B", "x")), note).unwrap();
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(m), note).unwrap();
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Remove("B".into()), note).unwrap();
    assert_eq!(
        *seen.borrow(),
        ["TOKEN"],
        "only the masked variable an op leaves"
    );
}

#[test]
fn an_unreadable_stored_list_is_an_error() {
    let s = settings();
    crate::store::settings::set_text(s.store().conn(), "global", "agents.env", "\"[\"").unwrap();
    let why = EnvSettings::rows(&s, &Scope::Global)
        .unwrap_err()
        .to_string();
    assert!(why.contains("clear the list"), "{why}");
    assert!(EnvSettings::session(&s, &Scope::Global).is_err());
    assert!(EnvSettings::edit(&s, &Scope::Global, EnvOp::Remove("A".into()), NO_CHECK).is_err());
    let rows = EnvSettings::edit(&s, &Scope::Global, EnvOp::Clear, NO_CHECK).unwrap();
    assert!(rows.is_empty());
    assert!(EnvSettings::rows(&s, &Scope::Global).unwrap().is_empty());
    assert!(
        EnvSettings::session(&s, &Scope::Global)
            .unwrap()
            .vars
            .is_empty()
    );
}

#[test]
fn a_session_gets_the_merged_list_its_scopes_and_the_default_branch() {
    let s = settings();
    let r = repo(&s, "/srv/acme");
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(plain("A", "g")), NO_CHECK).unwrap();
    EnvSettings::edit(
        &s,
        &Scope::Repo(r.id),
        EnvOp::Put(plain("A", "r")),
        NO_CHECK,
    )
    .unwrap();
    let global = EnvSettings::session(&s, &Scope::Global).unwrap().vars;
    assert_eq!(global, [plain("A", "g")]);
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(plain("B", "g")), NO_CHECK).unwrap();
    let mine = EnvSettings::session(&s, &Scope::Repo(r.id)).unwrap();
    assert_eq!(mine.vars, [plain("B", "g"), plain("A", "r")]);
    assert_eq!(mine.scope_of("A", Some(r.id)), Scope::Repo(r.id));
    assert_eq!(mine.scope_of("B", Some(r.id)), Scope::Global);
    assert_eq!(mine.scope_of("A", None), Scope::Global);
    let (_, audit) = super::super::SessionAudit::for_project(&s, Path::new("/srv/acme")).unwrap();
    assert_eq!(audit.env.unwrap().own, ["A"]);
    assert_eq!(audit.default_branch.as_deref(), Some("main"));
    let (_, other) = super::super::SessionAudit::for_project(&s, Path::new("/srv/other")).unwrap();
    assert_eq!(other.default_branch, None);
    assert!(!audit.allow_bypass);
    crate::settings::AgentSettings::allow_bypass(&s, r.id, true).unwrap();
    let (_, audit) = super::super::SessionAudit::for_project(&s, Path::new("/srv/acme")).unwrap();
    assert!(audit.allow_bypass);
}

#[test]
fn the_env_setting_stays_out_of_the_overview() {
    let s = settings();
    EnvSettings::edit(
        &s,
        &Scope::Global,
        EnvOp::Put(plain("A", "hunter22")),
        NO_CHECK,
    )
    .unwrap();
    let o = s.overview().unwrap();
    assert!(!format!("{o:?}").contains("hunter22"));
    assert!(o.global.iter().all(|(k, _)| *k != Setting::SessionEnv));
}

use std::path::Path;

fn store_raw(s: &Settings, scope: &Scope, list: &str) {
    crate::store::settings::set_text(
        s.store().conn(),
        &scope.text(),
        "agents.env",
        &serde_json::to_string(list).unwrap(),
    )
    .unwrap();
}

#[test]
fn names_that_steer_the_engine_proxy_tls_git_or_temp_are_refused() {
    for bad in [
        "NODE_OPTIONS",
        "node_options",
        "NODE_EXTRA_CA_CERTS",
        "NODE_TLS_REJECT_UNAUTHORIZED",
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "NO_PROXY",
        "no_proxy",
        "ALL_PROXY",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_COUNT",
        "GIT_SSH_COMMAND",
        "GIT_EXEC_PATH",
        "XDG_RUNTIME_DIR",
        "TMPDIR",
    ] {
        assert!(check_name(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_stored_entry_that_stops_validating_is_listed_and_removable() {
    let s = settings();
    store_raw(
        &s,
        &Scope::Global,
        r#"[{"name":"A","value":{"plain":"1"}},{"name":"PATH","value":{"plain":"hunter22"}}]"#,
    );
    let rows = EnvSettings::rows(&s, &Scope::Global).unwrap();
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["A", "PATH"]);
    assert!(rows[1].value.is_none(), "an invalid entry shows no value");
    let left =
        EnvSettings::edit(&s, &Scope::Global, EnvOp::Remove("PATH".into()), NO_CHECK).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "A");
}

#[test]
fn session_variables_that_do_not_read_leave_the_audit_rules_loadable() {
    let s = settings();
    store_raw(
        &s,
        &Scope::Global,
        r#"[{"name":"PATH","value":{"plain":"x"}}"#,
    );
    let audit = super::super::SessionAudit::load(&s, &Scope::Global).unwrap();
    assert_eq!(audit.rules, crate::redact::builtin_rules());
}

#[test]
fn concurrent_edits_from_two_connections_lose_no_variable() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let a = Settings::open_at(&db).unwrap();
    let b = Settings::open_at(&db).unwrap();
    std::thread::scope(|t| {
        for (s, tag) in [(&a, "A"), (&b, "B")] {
            t.spawn(move || {
                for i in 0..25 {
                    let v = plain(&format!("{tag}{i}"), "1");
                    EnvSettings::edit(s, &Scope::Global, EnvOp::Put(v), NO_CHECK).unwrap();
                }
            });
        }
    });
    assert_eq!(EnvSettings::rows(&a, &Scope::Global).unwrap().len(), 50);
}

#[test]
fn every_reserved_name_and_family_is_refused_in_any_case() {
    for name in RESERVED {
        assert!(check_name(name).is_err(), "{name}");
        assert!(check_name(&name.to_ascii_lowercase()).is_err(), "{name}");
    }
    for prefix in RESERVED_PREFIXES {
        let name = format!("{prefix}ACME");
        assert!(check_name(&name).is_err(), "{name}");
        assert!(check_name(&name.to_ascii_lowercase()).is_err(), "{name}");
    }
    assert!(check_name("NODEX").is_ok() && check_name("GITLAB_TOKEN").is_ok());
}

#[test]
fn entries_are_read_one_by_one_and_an_invalid_one_says_whether_it_guards() {
    let text = r#"[
        {"name":"A","value":{"plain":"1"}},
        {"name":"PATH","value":{"plain":"hunter22"}},
        {"name":"B","value":{"plain":"x"},"masked":true},
        {"name":"A","value":{"plain":"2"}},
        {"name":"C","value":7,"protected":true},
        42,
        {"name":"D","value":7,"kind":"public","branches":{"only":{"default":true}}},
        {"name":"E","value":7,"kind":"masked","branches":"any"},
        {"name":"F","value":7,"kind":"public","branches":"any"}
    ]"#;
    let got = parse_entries(text).unwrap();
    assert!(matches!(&got[0], Entry::Valid(v) if v.name == "A"));
    let bad: Vec<(&str, bool)> = got[1..]
        .iter()
        .map(|e| match e {
            Entry::Invalid(i) => (i.name.as_str(), i.guarded),
            Entry::Valid(v) => panic!("{v:?}"),
        })
        .collect();
    assert_eq!(
        bad,
        [
            ("PATH", false),
            ("B", true),
            ("A", false),
            ("C", true),
            ("entry 6", true),
            ("D", true),
            ("E", true),
            ("F", false)
        ]
    );
    let shown = format!("{got:?}");
    assert!(!shown.contains("hunter22"), "{shown}");
    let Entry::Invalid(dup) = &got[3] else {
        panic!()
    };
    assert!(dup.why.contains("named twice"), "{}", dup.why);
    let row = got[2].row();
    assert!(row.invalid.is_some() && row.vault.is_none() && row.value.is_none());
    assert!(parse_entries("{").unwrap_err().contains("clear the list"));
    let long = format!(r#"[{{"name":"{}","value":1}}]"#, "N".repeat(300));
    assert_eq!(parse_entries(&long).unwrap()[0].name().len(), 128);
}

#[test]
fn a_session_skips_an_invalid_entry_with_a_notice_and_refuses_a_guarded_one() {
    let s = settings();
    let r = repo(&s, "/srv/acme");
    store_raw(
        &s,
        &Scope::Global,
        r#"[{"name":"A","value":{"plain":"1"}},{"name":"PATH","value":{"plain":"x"}},{"name":"B","value":{"plain":"g"}}]"#,
    );
    store_raw(
        &s,
        &Scope::Repo(r.id),
        r#"[{"name":"B","value":{"plain":"r"},"extra":1}]"#,
    );
    let load = EnvSettings::session(&s, &Scope::Global).unwrap();
    assert_eq!(load.vars, [plain("A", "1"), plain("B", "g")]);
    assert_eq!(
        load.skipped,
        ["session variable skipped: PATH is set by the session itself"]
    );
    let mine = EnvSettings::session(&s, &Scope::Repo(r.id)).unwrap();
    assert_eq!(
        mine.vars,
        [plain("A", "1")],
        "the bad B still hides the global B"
    );
    assert_eq!(mine.skipped.len(), 2);
    store_raw(
        &s,
        &Scope::Repo(r.id),
        r#"[{"name":"NODE_OPTIONS","value":{"vault":"acme"},"masked":true}]"#,
    );
    let why = EnvSettings::session(&s, &Scope::Repo(r.id)).unwrap_err();
    assert!(
        why.contains("NODE_OPTIONS") && why.contains("masked or limited"),
        "{why}"
    );
    assert!(
        EnvSettings::session(&s, &Scope::Global).is_ok(),
        "global is fine"
    );
}

#[test]
fn only_a_removal_or_a_clear_changes_a_list_with_an_invalid_entry() {
    let s = settings();
    store_raw(
        &s,
        &Scope::Global,
        r#"[{"name":"GIT_DIR","value":{"plain":"/x"}}]"#,
    );
    let why = EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(plain("A", "1")), NO_CHECK)
        .unwrap_err()
        .to_string();
    assert!(
        why.contains("GIT_DIR") && why.contains("remove the invalid entry"),
        "{why}"
    );
    let rows = EnvSettings::edit(&s, &Scope::Global, EnvOp::Clear, NO_CHECK).unwrap();
    assert!(rows.is_empty());
    let none = crate::store::settings::get_text(s.store().conn(), "global", "agents.env").unwrap();
    assert_eq!(none, None, "a cleared list leaves no row");
    let mut list = vec![plain("A", "1")];
    apply_op(&mut list, EnvOp::Clear).unwrap();
    assert!(list.is_empty());
}

#[test]
fn a_masked_variable_changed_between_its_check_and_the_write_is_refused() {
    let s = settings();
    let racing: &dyn Fn(&EnvVar) -> std::result::Result<(), String> = &|_| {
        store_raw(
            &s,
            &Scope::Global,
            r#"[{"name":"TOKEN","value":{"vault":"other"},"masked":true}]"#,
        );
        Ok(())
    };
    let op = EnvOp::SetKind {
        name: "TOKEN".into(),
        kind: EnvKind::Masked,
    };
    store_raw(
        &s,
        &Scope::Global,
        r#"[{"name":"TOKEN","value":{"vault":"acme-token"}}]"#,
    );
    let why = EnvSettings::edit(&s, &Scope::Global, op, racing)
        .unwrap_err()
        .to_string();
    assert!(why.contains("changed meanwhile"), "{why}");
    assert_eq!(
        own(&s, &Scope::Global)[0].value,
        EnvValue::Vault("other".into()),
        "nothing written over it"
    );
}

#[test]
fn set_branches_replaces_only_the_branches() {
    let s = settings();
    let mut token = vault("TOKEN", "acme-token");
    token.kind = EnvKind::Masked;
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(token), NO_CHECK).unwrap();
    let only = Branches::Only {
        default: false,
        globs: vec!["release/*".into()],
    };
    let op = EnvOp::SetBranches {
        name: "TOKEN".into(),
        branches: only.clone(),
    };
    EnvSettings::edit(&s, &Scope::Global, op, NO_CHECK).unwrap();
    let got = own(&s, &Scope::Global);
    assert_eq!((got[0].kind, &got[0].branches), (EnvKind::Masked, &only));
    let none = EnvOp::SetBranches {
        name: "TOKEN".into(),
        branches: Branches::Only {
            default: false,
            globs: Vec::new(),
        },
    };
    assert!(
        EnvSettings::edit(&s, &Scope::Global, none, NO_CHECK).is_err(),
        "no branch"
    );
    let gone = EnvOp::SetBranches {
        name: "NOPE".into(),
        branches: Branches::Any,
    };
    assert!(EnvSettings::edit(&s, &Scope::Global, gone, NO_CHECK).is_err());
}

#[test]
fn retarget_points_every_variable_of_an_entry_at_the_new_name() {
    let s = settings();
    for v in [
        vault("A", "old"),
        vault("B", "old"),
        vault("C", "other"),
        plain("D", "old"),
    ] {
        EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(v), NO_CHECK).unwrap();
    }
    let op = EnvOp::Retarget {
        from: "old".into(),
        to: "new".into(),
    };
    EnvSettings::edit(&s, &Scope::Global, op.clone(), NO_CHECK).unwrap();
    let values: Vec<EnvValue> = own(&s, &Scope::Global)
        .into_iter()
        .map(|v| v.value)
        .collect();
    assert_eq!(
        values,
        [
            EnvValue::Vault("new".into()),
            EnvValue::Vault("new".into()),
            EnvValue::Vault("other".into()),
            EnvValue::Plain("old".into()),
        ]
    );
    let r = repo(&s, "/src/acme");
    let empty = EnvSettings::edit(&s, &Scope::Repo(r.id), op, NO_CHECK).unwrap();
    assert!(empty.is_empty(), "nothing to retarget is no error");
}

#[test]
fn everywhere_lists_global_first_then_each_stored_repository() {
    let s = settings();
    assert!(EnvSettings::everywhere(&s).unwrap().is_empty());
    let r = repo(&s, "/src/acme");
    EnvSettings::edit(
        &s,
        &Scope::Repo(r.id),
        EnvOp::Put(plain("R", "1")),
        NO_CHECK,
    )
    .unwrap();
    EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(plain("G", "2")), NO_CHECK).unwrap();
    let all = EnvSettings::everywhere(&s).unwrap();
    let names: Vec<(Scope, String)> = all
        .iter()
        .map(|(sc, rows)| (sc.clone(), rows.as_ref().unwrap()[0].name.clone()))
        .collect();
    assert_eq!(
        names,
        [
            (Scope::Global, "G".to_owned()),
            (Scope::Repo(r.id), "R".to_owned())
        ]
    );
    crate::store::settings::set_text(s.store().conn(), "global", ENV.name, "\"nope\"").unwrap();
    let all = EnvSettings::everywhere(&s).unwrap();
    assert!(all[0].1.is_err(), "a list that does not read is its error");
}

#[test]
fn plain_value_and_var_read_one_stored_variable() {
    let s = settings();
    for v in [plain("RUST_LOG", "debug"), vault("TOKEN", "acme-token")] {
        EnvSettings::edit(&s, &Scope::Global, EnvOp::Put(v), NO_CHECK).unwrap();
    }
    let g = Scope::Global;
    assert_eq!(
        EnvSettings::plain_value(&s, &g, "RUST_LOG")
            .unwrap()
            .as_deref(),
        Some("debug")
    );
    assert_eq!(EnvSettings::plain_value(&s, &g, "TOKEN").unwrap(), None);
    assert_eq!(EnvSettings::plain_value(&s, &g, "NOPE").unwrap(), None);
    assert_eq!(
        EnvSettings::var(&s, &g, "TOKEN").unwrap(),
        Some(vault("TOKEN", "acme-token"))
    );
    assert_eq!(EnvSettings::var(&s, &g, "NOPE").unwrap(), None);
}

#[test]
fn rows_in_reads_one_scope_on_a_connection_of_the_same_file() {
    let s = settings();
    EnvSettings::edit(
        &s,
        &Scope::Global,
        EnvOp::Put(vault("TOKEN", "acme-token")),
        NO_CHECK,
    )
    .unwrap();
    let rows = s.with_store(|st| EnvSettings::rows_in(st.conn(), &Scope::Global).unwrap());
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].name.as_str(), rows[0].vault.as_deref()),
        ("TOKEN", Some("acme-token"))
    );
    let r = repo(&s, "/src/acme");
    let none = s.with_store(|st| EnvSettings::rows_in(st.conn(), &Scope::Repo(r.id)).unwrap());
    assert!(none.is_empty());
}

#[test]
fn removing_an_absent_variable_and_an_unreadable_list_are_errors() {
    let s = settings();
    assert_eq!(
        s.get(&Scope::Global, &ENV).unwrap(),
        "[]",
        "the default list"
    );
    let gone = EnvSettings::edit(&s, &Scope::Global, EnvOp::Remove("NOPE".into()), NO_CHECK);
    assert!(
        gone.unwrap_err()
            .to_string()
            .contains("NOPE is not set here")
    );
    s.with_store(|st| {
        crate::store::settings::set_text(st.conn(), &Scope::Global.text(), ENV.name, "5")
    })
    .unwrap();
    let err = EnvSettings::rows(&s, &Scope::Global).unwrap_err();
    assert!(err.to_string().contains(UNREADABLE), "{err}");
}
