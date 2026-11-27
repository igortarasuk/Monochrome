use std::path::PathBuf;

use mono_core::domain::{Repo, RepoMeta};
use mono_core::settings::EnvRow;
use mono_core::store::secrets::{VaultAction, vault_audit_list};

use super::*;
use crate::vault::mock;

const VALUE: &str = "tok-0123456789-value";

struct Rig {
    _tmp: tempfile::TempDir,
    db: PathBuf,
    vault: Vault,
    s: Settings,
}

fn rig() -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    let vault = Vault::open(&db, &mock()).unwrap();
    let s = Settings::open_at(&db).unwrap();
    Rig {
        _tmp: tmp,
        db,
        vault,
        s,
    }
}

impl Rig {
    fn repo(&self, name: &str) -> RepoId {
        let r = Repo {
            id: RepoId::new(),
            name: name.into(),
            path: format!("/src/{name}").into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        self.s
            .with_store(|st| mono_core::store::repos::insert(st.conn(), &r))
            .unwrap();
        r.id
    }

    fn catalog(&self) -> Catalog {
        catalog(Some(&self.vault), "", &self.s).unwrap()
    }

    fn record(&self, name: &str) -> Record {
        self.catalog()
            .records
            .into_iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no record {name}"))
    }

    fn apply(&self, edit: Edit) -> Result<String, String> {
        apply(Some(&self.vault), None, &self.s, edit)
    }

    fn put_env(&self, scope: &Scope, v: EnvVar) {
        EnvSettings::edit(&self.s, scope, EnvOp::Put(v), &|_| Ok(())).unwrap();
    }

    fn rows(&self, scope: &Scope) -> Vec<EnvRow> {
        EnvSettings::rows(&self.s, scope).unwrap()
    }

    fn value(&self, name: &str) -> Option<String> {
        self.vault
            .get(name, VaultActor::Broker)
            .unwrap()
            .map(|v| v.as_str().to_owned())
    }
}

fn var(name: &str, value: EnvValue, kind: EnvKind) -> EnvVar {
    EnvVar {
        name: name.into(),
        value,
        kind,
        branches: Branches::Any,
    }
}

fn new(name: &str, deliver: Deliver) -> New {
    New {
        name: name.into(),
        value: Masked::new(VALUE),
        place: Place::Global,
        approval: SecretApproval::RunOnly,
        deliver,
        note: String::new(),
        profile: None,
    }
}

fn masked_env() -> Deliver {
    Deliver::Env {
        kind: EnvKind::Masked,
        branches: Branches::default_only(),
    }
}

#[test]
fn the_catalog_merges_policies_values_and_every_scope_s_variables() {
    let r = rig();
    let acme = r.repo("acme");
    r.vault
        .set("DEPLOY_TOKEN", VALUE, vec![acme], SecretApproval::Allow)
        .unwrap();
    r.vault
        .set("GONE", VALUE, vec![], SecretApproval::AlwaysAsk)
        .unwrap();
    r.vault.remove("GONE").unwrap();
    r.vault
        .set("linear.token", VALUE, vec![], SecretApproval::AlwaysAsk)
        .unwrap();
    r.put_env(
        &Scope::Global,
        var(
            "TOKEN",
            EnvValue::Vault("DEPLOY_TOKEN".into()),
            EnvKind::Masked,
        ),
    );
    r.put_env(
        &Scope::Repo(acme),
        var("RUST_LOG", EnvValue::Plain("debug".into()), EnvKind::Public),
    );
    r.put_env(
        &Scope::Global,
        var("NOWHERE", EnvValue::Vault("absent".into()), EnvKind::Public),
    );
    let c = r.catalog();
    assert_eq!(c.vault, VaultState::Open);
    let names: Vec<&str> = c.records.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        names,
        ["DEPLOY_TOKEN", "GONE", "RUST_LOG", "absent", "linear.token"]
    );
    let deploy = &c.records[0];
    assert!(matches!(deploy.key, Key::Secret(_)));
    assert_eq!(deploy.place, Place::Repos(vec![acme]));
    assert_eq!(deploy.source, Source::Vault { stored: Some(true) });
    assert_eq!(deploy.delivery, Delivery::Env);
    assert_eq!(deploy.env.len(), 1);
    assert_eq!(
        (deploy.env[0].var.as_str(), deploy.env[0].kind),
        ("TOKEN", EnvKind::Masked)
    );
    assert!(c.records[1].missing(), "a policy without a value");
    assert_eq!(c.records[1].delivery, Delivery::Broker);
    let log = &c.records[2];
    assert_eq!(log.key, Key::Plain(Scope::Repo(acme), "RUST_LOG".into()));
    assert_eq!(
        log.source,
        Source::Plain {
            value: "debug".into()
        }
    );
    assert_eq!(log.place, Place::Repos(vec![acme]));
    let absent = &c.records[3];
    assert_eq!(absent.key, Key::Entry("absent".into()));
    assert!(absent.missing());
    assert_eq!(absent.delivery, Delivery::Env);
    assert!(c.records[4].is_app());
}

#[test]
fn a_shut_vault_still_lists_policies_and_variables_without_knowing_values() {
    let r = rig();
    r.vault
        .set("A", VALUE, vec![], SecretApproval::Allow)
        .unwrap();
    let c = catalog(None, "keyring did not answer", &r.s).unwrap();
    assert_eq!(c.vault, VaultState::Shut("keyring did not answer".into()));
    assert_eq!(c.records[0].source, Source::Vault { stored: None });
    assert!(!c.records[0].missing(), "unknown is not missing");
    assert_eq!(
        apply(
            None,
            None,
            &r.s,
            Edit::Delete {
                key: c.records[0].key.clone()
            }
        ),
        Err(VAULT_SHUT.into())
    );
}

#[test]
fn a_bare_entry_and_an_unreadable_list_are_listed() {
    let r = rig();
    r.vault
        .set("A", VALUE, vec![], SecretApproval::Allow)
        .unwrap();
    let id = r.vault.policy("A").unwrap().unwrap().id;
    r.s.with_store(|st| secrets::delete(st.conn(), id)).unwrap();
    r.s.with_store(|st| {
        mono_core::store::settings::set_text(st.conn(), "global", "agents.env", "\"[\"")
    })
    .unwrap();
    let c = r.catalog();
    assert_eq!(c.records[0].key, Key::Entry("A".into()));
    assert_eq!(c.records[0].approval, None);
    assert_eq!(c.unreadable.len(), 1);
    assert_eq!(c.unreadable[0].0, Scope::Global);
}

#[test]
fn last_used_comes_from_the_secret_audit() {
    let r = rig();
    r.apply(Edit::Create(new("A", Deliver::Broker))).unwrap();
    assert_eq!(r.record("A").last_used, None);
    reveal(Some(&r.vault), None, &r.s, &r.record("A").key, Use::Copy).unwrap();
    assert!(r.record("A").last_used.is_some());
}

#[test]
fn create_with_each_delivery_stores_value_policy_and_variable() {
    let r = rig();
    let acme = r.repo("acme");
    let mut env = new("TOKEN", masked_env());
    env.place = Place::Repos(vec![acme]);
    r.apply(Edit::Create(env)).unwrap();
    r.apply(Edit::Create(new("KUBECONFIG", Deliver::File)))
        .unwrap();
    r.apply(Edit::Create(new("API_KEY", Deliver::Broker)))
        .unwrap();
    let token = r.record("TOKEN");
    assert_eq!(token.delivery, Delivery::Env);
    assert_eq!(token.approval, Some(SecretApproval::RunOnly));
    assert_eq!(token.env[0].scope, Scope::Repo(acme));
    assert_eq!(token.env[0].branches, Branches::default_only());
    assert_eq!(r.value("TOKEN").as_deref(), Some(VALUE));
    assert_eq!(r.record("KUBECONFIG").delivery, Delivery::File);
    assert_eq!(r.record("API_KEY").delivery, Delivery::Broker);
    let again = r.apply(Edit::Create(new("API_KEY", Deliver::Broker)));
    assert_eq!(again, Err("API_KEY is taken".into()));
}

#[test]
fn create_refuses_bad_names_values_and_places_without_writing() {
    let r = rig();
    let bad = |n: New| r.apply(Edit::Create(n)).unwrap_err();
    assert!(bad(new("", Deliver::Broker)).contains("needs a name"));
    assert!(bad(new("two words", Deliver::Broker)).contains("no spaces"));
    assert!(bad(new("linear.token", Deliver::Broker)).contains("app reads"));
    assert!(bad(new("my.dotted", masked_env())).contains("letters, digits"));
    assert!(bad(new("PATH", masked_env())).contains("set by the session"));
    let mut empty = new("E", Deliver::Broker);
    empty.value = Masked::new("");
    assert!(bad(empty).contains("empty"));
    let mut short = new("S", masked_env());
    short.value = Masked::new("short");
    assert!(bad(short).contains("at least 8"));
    assert!(r.catalog().records.is_empty(), "nothing was written");
}

#[test]
fn a_session_variable_in_several_projects_lives_in_each_and_follows_its_place() {
    let r = rig();
    let (a, b, c) = (r.repo("a"), r.repo("b"), r.repo("c"));
    let mut two = new("T", masked_env());
    two.place = Place::Repos(vec![a, b]);
    r.apply(Edit::Create(two)).unwrap();
    let scopes = |r: &Rig| {
        let mut out: Vec<Scope> = r.record("T").env.iter().map(|u| u.scope.clone()).collect();
        out.sort_by_key(|s| format!("{s:?}"));
        out
    };
    let mut want = vec![Scope::Repo(a), Scope::Repo(b)];
    want.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(scopes(&r), want, "one variable per project");
    assert_eq!(r.record("T").place, Place::Repos(vec![a, b]));
    let key = r.record("T").key;
    r.apply(Edit::SetPlace {
        key: key.clone(),
        place: Place::Repos(vec![b, c]),
    })
    .unwrap();
    let mut want = vec![Scope::Repo(b), Scope::Repo(c)];
    want.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(scopes(&r), want, "a left, c joined, b kept");
    assert!(r.rows(&Scope::Repo(a)).is_empty());
    r.apply(Edit::SetPlace {
        key,
        place: Place::Global,
    })
    .unwrap();
    assert_eq!(
        scopes(&r),
        vec![Scope::Global],
        "every project: one global variable"
    );
    assert!(r.rows(&Scope::Repo(b)).is_empty() && r.rows(&Scope::Repo(c)).is_empty());
}

#[test]
fn set_value_rotates_and_keeps_policy_and_masked_length() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", masked_env()))).unwrap();
    let key = r.record("TOKEN").key;
    let short = r.apply(Edit::SetValue {
        key: key.clone(),
        value: Masked::new("short"),
    });
    assert!(short.unwrap_err().contains("at least 8"));
    r.apply(Edit::SetValue {
        key,
        value: Masked::new("rotated-value-2"),
    })
    .unwrap();
    assert_eq!(r.value("TOKEN").as_deref(), Some("rotated-value-2"));
    assert_eq!(r.record("TOKEN").approval, Some(SecretApproval::RunOnly));
}

#[test]
fn a_plain_variable_is_rotated_renamed_moved_and_removed_as_a_variable() {
    let r = rig();
    let acme = r.repo("acme");
    r.put_env(
        &Scope::Global,
        var("RUST_LOG", EnvValue::Plain("debug".into()), EnvKind::Public),
    );
    let key = Key::Plain(Scope::Global, "RUST_LOG".into());
    r.apply(Edit::SetValue {
        key: key.clone(),
        value: Masked::new("info"),
    })
    .unwrap();
    assert_eq!(r.rows(&Scope::Global)[0].value.as_deref(), Some("info"));
    r.apply(Edit::Rename {
        key,
        to: "LOG".into(),
    })
    .unwrap();
    assert_eq!(r.rows(&Scope::Global)[0].name, "LOG");
    let key = Key::Plain(Scope::Global, "LOG".into());
    r.apply(Edit::SetPlace {
        key,
        place: Place::Repos(vec![acme]),
    })
    .unwrap();
    assert!(r.rows(&Scope::Global).is_empty());
    assert_eq!(r.rows(&Scope::Repo(acme))[0].name, "LOG");
    let key = Key::Plain(Scope::Repo(acme), "LOG".into());
    let refused = r.apply(Edit::SetApproval {
        key: key.clone(),
        approval: SecretApproval::Allow,
    });
    assert!(refused.is_err());
    let refused = r.apply(Edit::SetDelivery {
        key: key.clone(),
        deliver: Deliver::Broker,
    });
    assert!(refused.unwrap_err().contains("move it to the vault"));
    r.apply(Edit::Delete { key }).unwrap();
    assert!(r.catalog().records.is_empty());
}

#[test]
fn move_to_vault_keeps_the_variable_and_its_value() {
    let r = rig();
    let acme = r.repo("acme");
    let mut v = var(
        "ENDPOINT",
        EnvValue::Plain("https://api.example.com".into()),
        EnvKind::Public,
    );
    v.branches = Branches::default_only();
    r.put_env(&Scope::Repo(acme), v);
    r.apply(Edit::MoveToVault {
        scope: Scope::Repo(acme),
        var: "ENDPOINT".into(),
    })
    .unwrap();
    assert_eq!(
        r.value("ENDPOINT").as_deref(),
        Some("https://api.example.com")
    );
    let rec = r.record("ENDPOINT");
    assert!(matches!(rec.key, Key::Secret(_)));
    assert_eq!(rec.place, Place::Repos(vec![acme]));
    assert_eq!(rec.approval, Some(SecretApproval::AlwaysAsk));
    assert_eq!(rec.env[0].branches, Branches::default_only(), "kept");
    let row = &r.rows(&Scope::Repo(acme))[0];
    assert_eq!(row.vault.as_deref(), Some("ENDPOINT"));
    assert_eq!(row.value, None, "no plain copy is left");
    let again = r.apply(Edit::MoveToVault {
        scope: Scope::Repo(acme),
        var: "ENDPOINT".into(),
    });
    assert!(again.is_err(), "it is no longer plain");
}

#[test]
fn move_to_vault_refuses_a_taken_name_and_keeps_the_plain_variable() {
    let r = rig();
    r.apply(Edit::Create(new("TAKEN", Deliver::Broker)))
        .unwrap();
    r.put_env(
        &Scope::Global,
        var("TAKEN", EnvValue::Plain("x".into()), EnvKind::Public),
    );
    let refused = r.apply(Edit::MoveToVault {
        scope: Scope::Global,
        var: "TAKEN".into(),
    });
    assert_eq!(refused, Err("TAKEN is taken".into()));
    assert_eq!(r.rows(&Scope::Global)[0].value.as_deref(), Some("x"));
}

#[test]
fn rename_moves_the_entry_and_retargets_every_variable() {
    let r = rig();
    let acme = r.repo("acme");
    r.apply(Edit::Create(new("OLD", masked_env()))).unwrap();
    r.put_env(
        &Scope::Repo(acme),
        var("ALSO", EnvValue::Vault("OLD".into()), EnvKind::Public),
    );
    let key = r.record("OLD").key;
    r.apply(Edit::Rename {
        key: key.clone(),
        to: " NEW ".into(),
    })
    .unwrap();
    let rec = r.record("NEW");
    assert_eq!(rec.key, key, "the same policy row");
    assert_eq!(r.value("NEW").as_deref(), Some(VALUE));
    assert_eq!(r.value("OLD"), None);
    let vars: Vec<(String, Option<String>)> = rec
        .env
        .iter()
        .map(|u| (u.var.clone(), Some("NEW".to_owned())))
        .collect();
    assert_eq!(vars.len(), 2, "{vars:?}");
    assert_eq!(r.rows(&Scope::Global)[0].vault.as_deref(), Some("NEW"));
    assert_eq!(r.rows(&Scope::Repo(acme))[0].vault.as_deref(), Some("NEW"));
    let gone = r.apply(Edit::Rename {
        key: Key::Secret(SecretId::new()),
        to: "X".into(),
    });
    assert_eq!(gone, Err(GONE.into()));
}

#[test]
fn delete_removes_value_policy_and_variables() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", masked_env()))).unwrap();
    let key = r.record("TOKEN").key;
    r.apply(Edit::Delete { key }).unwrap();
    assert!(r.catalog().records.is_empty());
    assert!(r.rows(&Scope::Global).is_empty());
    assert_eq!(r.value("TOKEN"), None);
}

#[test]
fn an_app_setting_is_listed_and_revealed_but_never_changed_here() {
    let r = rig();
    r.vault
        .set("linear.token", VALUE, vec![], SecretApproval::AlwaysAsk)
        .unwrap();
    let key = r.record("linear.token").key;
    for edit in [
        Edit::Delete { key: key.clone() },
        Edit::Rename {
            key: key.clone(),
            to: "X".into(),
        },
        Edit::SetApproval {
            key: key.clone(),
            approval: SecretApproval::Allow,
        },
    ] {
        assert!(r.apply(edit).unwrap_err().contains("in Settings"));
    }
    let v = reveal(Some(&r.vault), None, &r.s, &key, Use::Reveal).unwrap();
    assert_eq!(v.expose(), VALUE);
}

#[test]
fn place_approval_and_delivery_edits_write_the_policy_and_move_variables() {
    let r = rig();
    let acme = r.repo("acme");
    r.apply(Edit::Create(new("TOKEN", masked_env()))).unwrap();
    let key = r.record("TOKEN").key;
    r.apply(Edit::SetPlace {
        key: key.clone(),
        place: Place::Repos(vec![acme]),
    })
    .unwrap();
    let rec = r.record("TOKEN");
    assert_eq!(rec.place, Place::Repos(vec![acme]));
    assert_eq!(rec.env[0].scope, Scope::Repo(acme), "the variable moved");
    assert!(r.rows(&Scope::Global).is_empty());
    r.apply(Edit::SetApproval {
        key: key.clone(),
        approval: SecretApproval::Allow,
    })
    .unwrap();
    assert_eq!(r.record("TOKEN").approval, Some(SecretApproval::Allow));
    r.apply(Edit::SetDelivery {
        key: key.clone(),
        deliver: Deliver::File,
    })
    .unwrap();
    let rec = r.record("TOKEN");
    assert_eq!(rec.delivery, Delivery::File);
    assert!(rec.env.is_empty() && r.rows(&Scope::Repo(acme)).is_empty());
    r.apply(Edit::SetDelivery {
        key: key.clone(),
        deliver: masked_env(),
    })
    .unwrap();
    let rec = r.record("TOKEN");
    assert_eq!(rec.delivery, Delivery::Env);
    assert_eq!(rec.env[0].scope, Scope::Repo(acme), "in the secret's place");
    let twice = r.apply(Edit::SetDelivery {
        key: key.clone(),
        deliver: masked_env(),
    });
    assert!(twice.unwrap_err().contains("already"));
    r.apply(Edit::SetDelivery {
        key,
        deliver: Deliver::Broker,
    })
    .unwrap();
    assert_eq!(r.record("TOKEN").delivery, Delivery::Broker);
}

#[test]
fn kind_and_branches_edit_one_variable_with_the_vault_check() {
    let r = rig();
    r.vault
        .set("SHORT", "abc", vec![], SecretApproval::Allow)
        .unwrap();
    r.put_env(
        &Scope::Global,
        var("S", EnvValue::Vault("SHORT".into()), EnvKind::Public),
    );
    let masked = r.apply(Edit::SetKind {
        scope: Scope::Global,
        var: "S".into(),
        kind: EnvKind::Masked,
    });
    assert!(masked.unwrap_err().contains("at least 8"));
    let only = Branches::Only {
        default: true,
        globs: vec!["release/*".into()],
    };
    let said = r
        .apply(Edit::SetBranches {
            scope: Scope::Global,
            var: "S".into(),
            branches: only.clone(),
        })
        .unwrap();
    assert_eq!(said, "S: default branch, release/*");
    assert_eq!(r.rows(&Scope::Global)[0].branches, only);
}

#[test]
fn reveal_and_copy_each_write_their_audit_rows_and_never_a_value() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", Deliver::Broker)))
        .unwrap();
    let key = r.record("TOKEN").key;
    let archive = AuditStore::open(&r.db.with_file_name("audit.db"), None).unwrap();
    let seen = reveal(Some(&r.vault), Some(&archive), &r.s, &key, Use::Reveal).unwrap();
    assert_eq!(seen.expose(), VALUE);
    assert_eq!(format!("{seen:?}"), "Revealed(..)");
    reveal(Some(&r.vault), Some(&archive), &r.s, &key, Use::Copy).unwrap();
    let Key::Secret(id) = key.clone() else {
        panic!("{key:?}")
    };
    let rows =
        r.s.with_store(|st| secrets::audit_for(st.conn(), id))
            .unwrap();
    let actions: Vec<(SecretAction, Option<_>)> =
        rows.iter().map(|a| (a.action, a.session)).collect();
    assert_eq!(
        actions,
        [(SecretAction::Reveal, None), (SecretAction::Copy, None)]
    );
    let gets =
        r.s.with_store(|st| vault_audit_list(st.conn()))
            .unwrap()
            .into_iter()
            .filter(|a| a.action == VaultAction::Get && a.actor == VaultActor::Engineer)
            .count();
    assert_eq!(gets, 2, "each read is the vault's own row too");
    let hist = history(&r.s, &key).unwrap();
    assert_eq!(hist[0].action, SecretAction::Copy, "newest first");
    archive.flush().unwrap();
    let archived = archive
        .search("", &crate::audit::Filters::default())
        .unwrap();
    assert_eq!(archived.len(), 2);
    assert!(archived.iter().all(|e| e.actor == "engineer"));
    let raw = std::fs::read(r.db.with_file_name("audit.db")).unwrap();
    assert!(
        !raw.windows(VALUE.len()).any(|w| w == VALUE.as_bytes()),
        "no value in the archive"
    );
}

#[test]
fn reveal_refuses_a_plain_key_a_missing_value_and_a_shut_vault() {
    let r = rig();
    let plain = Key::Plain(Scope::Global, "X".into());
    assert!(reveal(Some(&r.vault), None, &r.s, &plain, Use::Reveal).is_err());
    r.vault
        .set("A", VALUE, vec![], SecretApproval::Allow)
        .unwrap();
    r.vault.remove("A").unwrap();
    let key = r.record("A").key;
    let missing = reveal(Some(&r.vault), None, &r.s, &key, Use::Reveal).unwrap_err();
    assert_eq!(missing, "A: no value stored");
    assert_eq!(
        reveal(None, None, &r.s, &key, Use::Reveal).unwrap_err(),
        VAULT_SHUT
    );
    assert!(history(&r.s, &plain).unwrap().is_empty());
}

#[test]
fn no_record_edit_or_source_prints_a_value_in_debug() {
    let r = rig();
    r.put_env(
        &Scope::Global,
        var("PUBLIC", EnvValue::Plain(VALUE.into()), EnvKind::Public),
    );
    let printed = format!("{:?}", r.catalog());
    assert!(!printed.contains(VALUE), "{printed}");
    let edit = Edit::Create(new("A", Deliver::Broker));
    assert!(!format!("{edit:?}").contains(VALUE));
    let edit = Edit::SetValue {
        key: Key::Entry("A".into()),
        value: Masked::new(VALUE),
    };
    assert!(!format!("{edit:?}").contains(VALUE));
}

#[test]
fn words_name_every_policy_kind_and_delivery() {
    assert_eq!(approval_word(SecretApproval::Allow), "Allow");
    assert_eq!(approval_word(SecretApproval::RunOnly), "Run only");
    assert_eq!(approval_word(SecretApproval::AlwaysAsk), "Always ask");
    assert_eq!(kind_word(EnvKind::Public), "public");
    assert_eq!(kind_word(EnvKind::Masked), "masked");
    let words: Vec<&str> = [
        Delivery::Env,
        Delivery::Broker,
        Delivery::File,
        Delivery::App,
    ]
    .into_iter()
    .map(Delivery::word)
    .collect();
    assert_eq!(words, ["env", "broker", "file", "app"]);
    assert_eq!(Revealed::for_test("x").expose(), "x");
}

#[test]
fn a_note_is_created_saved_trimmed_and_refused_when_long_or_multiline() {
    let r = rig();
    let mut n = new("TOKEN", Deliver::Broker);
    n.note = "  deploys acme  ".into();
    r.apply(Edit::Create(n)).unwrap();
    assert_eq!(r.record("TOKEN").note, "deploys acme");
    let key = r.record("TOKEN").key;
    let saved = r.apply(Edit::SetNote {
        key: key.clone(),
        note: " reads the ENG-1 tracker ".into(),
    });
    assert_eq!(saved, Ok("TOKEN: note saved".into()));
    assert_eq!(r.record("TOKEN").note, "reads the ENG-1 tracker");
    let long = r.apply(Edit::SetNote {
        key: key.clone(),
        note: "x".repeat(NOTE_MAX + 1),
    });
    assert!(long.unwrap_err().contains("at most"));
    let lines = r.apply(Edit::SetNote {
        key,
        note: "one\ntwo".into(),
    });
    assert!(lines.unwrap_err().contains("one line"));
    let mut bad = new("OTHER", Deliver::Broker);
    bad.note = "a\tb".into();
    assert!(r.apply(Edit::Create(bad)).unwrap_err().contains("one line"));
    assert_eq!(r.record("TOKEN").note, "reads the ENG-1 tracker");
}

#[test]
fn the_shell_flag_starts_refused_is_saved_and_needs_a_policy() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", Deliver::Broker)))
        .unwrap();
    assert!(!r.record("TOKEN").allow_shell, "refused by default");
    let key = r.record("TOKEN").key;
    let on = r.apply(Edit::SetAllowShell {
        key: key.clone(),
        allow: true,
    });
    assert_eq!(on, Ok("TOKEN: shells allowed in secret_run argv".into()));
    assert!(r.record("TOKEN").allow_shell);
    let off = r.apply(Edit::SetAllowShell { key, allow: false });
    assert_eq!(off, Ok("TOKEN: shells refused in secret_run argv".into()));
    assert!(!r.record("TOKEN").allow_shell);
    let plain = Key::Plain(Scope::Global, "LOG_LEVEL".into());
    let refused = r.apply(Edit::SetAllowShell {
        key: plain,
        allow: true,
    });
    assert!(refused.is_err());
    let shut = apply(
        None,
        None,
        &r.s,
        Edit::SetAllowShell {
            key: r.record("TOKEN").key,
            allow: true,
        },
    );
    assert_eq!(shut, Err(VAULT_SHUT.to_owned()));
}

#[test]
fn a_failing_audit_append_leaves_the_shell_flag_unchanged() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", Deliver::Broker)))
        .unwrap();
    let key = r.record("TOKEN").key;
    r.s.with_store(|st| st.conn().execute_batch("DROP TABLE secret_audit"))
        .unwrap();
    let Key::Secret(id) = key.clone() else {
        panic!("{key:?}")
    };
    let edit = Edit::SetAllowShell { key, allow: true };
    assert!(apply(Some(&r.vault), None, &r.s, edit).is_err());
    let policy = r.s.with_store(|st| secrets::get(st.conn(), id));
    assert!(!policy.unwrap().unwrap().allow_shell, "no row, no flip");
}

#[test]
fn a_failing_flag_update_leaves_no_audit_row() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", Deliver::Broker)))
        .unwrap();
    let key = r.record("TOKEN").key;
    let Key::Secret(id) = key.clone() else {
        panic!("{key:?}")
    };
    r.s.with_store(|st| {
        st.conn().execute_batch(
            "CREATE TRIGGER no_update BEFORE UPDATE ON secret \
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
    })
    .unwrap();
    let edit = Edit::SetAllowShell { key, allow: true };
    assert!(apply(Some(&r.vault), None, &r.s, edit).is_err());
    let rows = r.s.with_store(|st| secrets::audit_for(st.conn(), id));
    assert!(rows.unwrap().is_empty(), "no flag change, no row");
}

#[test]
fn a_shell_flag_change_is_audited_as_the_engineer_s_policy_row() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", Deliver::Broker)))
        .unwrap();
    let key = r.record("TOKEN").key;
    let archive = AuditStore::open(&r.db.with_file_name("audit.db"), None).unwrap();
    for allow in [true, false] {
        let edit = Edit::SetAllowShell {
            key: key.clone(),
            allow,
        };
        apply(Some(&r.vault), Some(&archive), &r.s, edit).unwrap();
    }
    let Key::Secret(id) = key.clone() else {
        panic!("{key:?}")
    };
    let rows =
        r.s.with_store(|st| secrets::audit_for(st.conn(), id))
            .unwrap();
    let got: Vec<_> = rows
        .iter()
        .map(|a| (a.action, a.session, a.argv.clone(), a.reason.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            (SecretAction::Policy, None, None, Some("allow_shell: on")),
            (SecretAction::Policy, None, None, Some("allow_shell: off")),
        ]
    );
    assert_eq!(
        r.record("TOKEN").last_used,
        None,
        "a policy change is no use"
    );
    archive.flush().unwrap();
    let archived = archive
        .search("TOKEN", &crate::audit::Filters::default())
        .unwrap();
    let mut seen: Vec<_> = archived
        .iter()
        .map(|e| {
            (
                e.actor.as_str(),
                e.outcome.as_str(),
                e.policy_rule.as_deref(),
            )
        })
        .collect();
    seen.sort_unstable();
    assert_eq!(
        seen,
        [
            ("engineer", "allowed", Some("policy: allow_shell: off")),
            ("engineer", "allowed", Some("policy: allow_shell: on")),
        ]
    );
}

#[test]
fn usage_says_how_an_agent_gets_each_delivery() {
    let r = rig();
    r.apply(Edit::Create(new("TOKEN", masked_env()))).unwrap();
    r.apply(Edit::Create(new("KUBECONFIG", Deliver::File)))
        .unwrap();
    r.apply(Edit::Create(new("API_KEY", Deliver::Broker)))
        .unwrap();
    assert!(usage(&r.record("TOKEN")).contains("$TOKEN"));
    assert!(usage(&r.record("KUBECONFIG")).contains("as_file=true"));
    let broker = usage(&r.record("API_KEY"));
    assert!(broker.contains("secret_run(name=\"API_KEY\"") && !broker.contains("as_file"));
    let mut bare = r.record("TOKEN");
    bare.env.clear();
    assert!(usage(&bare).contains("no session gets it yet"));
    r.put_env(
        &Scope::Global,
        var("DEBUG", EnvValue::Plain("1".into()), EnvKind::Public),
    );
    assert!(usage(&r.record("DEBUG")).contains("not a secret"));
    let mut app = r.record("API_KEY");
    app.delivery = Delivery::App;
    assert!(usage(&app).contains("agents never get it"));
}

#[test]
fn the_catalog_names_the_vault_file_only_while_it_is_open() {
    let r = rig();
    let file = r.catalog().file.unwrap();
    assert_eq!(file.file_name().unwrap(), "secrets.vault");
    let dir = r.db.parent().map(|d| d.canonicalize().unwrap());
    assert_eq!(file.parent(), dir.as_deref());
    assert!(catalog(None, "shut", &r.s).unwrap().file.is_none());
    assert!(KEY_PLACE.contains("keyring"));
}

#[test]
fn edits_name_the_bad_new_name_the_missing_entry_and_a_vanished_record() {
    let r = rig();
    r.apply(Edit::Create(new("my.dotted", Deliver::Broker)))
        .unwrap();
    let key = r.record("my.dotted").key;
    r.put_env(
        &Scope::Global,
        var("DEBUG", EnvValue::Plain("1".into()), EnvKind::Public),
    );
    let renamed = r.apply(Edit::Rename {
        key: r.record("DEBUG").key,
        to: "two words".into(),
    });
    assert!(renamed.unwrap_err().starts_with("two words: "));
    let env = r.apply(Edit::SetDelivery {
        key,
        deliver: masked_env(),
    });
    assert!(env.unwrap_err().ends_with("rename it first"));
    r.put_env(
        &Scope::Global,
        var(
            "LOST",
            EnvValue::Vault("gone-entry".into()),
            EnvKind::Public,
        ),
    );
    let masked = r.apply(Edit::SetKind {
        scope: Scope::Global,
        var: "LOST".into(),
        kind: EnvKind::Masked,
    });
    assert_eq!(
        masked,
        Err("variable LOST: no vault entry gone-entry".into())
    );
    assert_eq!(gone(), GONE);
}

#[test]
fn a_secret_is_created_for_one_profile_and_can_be_given_to_every_one() {
    let r = rig();
    let mut work = new("WORK_TOKEN", Deliver::Broker);
    work.profile = Some("/dev/work".into());
    r.apply(Edit::Create(work)).unwrap();
    r.apply(Edit::Create(new("SHARED", Deliver::Broker)))
        .unwrap();
    assert_eq!(r.record("WORK_TOKEN").profile.as_deref(), Some("/dev/work"));
    assert_eq!(r.record("SHARED").profile, None);
    let key = r.record("WORK_TOKEN").key;
    let said = r
        .apply(Edit::SetProfile {
            key: key.clone(),
            profile: None,
        })
        .unwrap();
    assert_eq!(said, "WORK_TOKEN: every profile");
    assert_eq!(r.record("WORK_TOKEN").profile, None);
    r.apply(Edit::SetProfile {
        key,
        profile: Some("/dev/home".into()),
    })
    .unwrap();
    assert_eq!(r.record("WORK_TOKEN").profile.as_deref(), Some("/dev/home"));
}

#[test]
fn one_name_lives_in_projects_that_do_not_meet_and_is_refused_where_they_do() {
    let r = rig();
    let (a, b, c) = (r.repo("a"), r.repo("b"), r.repo("c"));
    let in_place = |place: Place| {
        let mut n = new("GITLAB_TOKEN", masked_env());
        n.place = place;
        n
    };
    r.apply(Edit::Create(in_place(Place::Repos(vec![a]))))
        .unwrap();
    r.apply(Edit::Create(in_place(Place::Repos(vec![b]))))
        .unwrap();
    r.apply(Edit::Create(in_place(Place::Global))).unwrap();
    let clash = r.apply(Edit::Create(in_place(Place::Repos(vec![b, c]))));
    assert_eq!(clash, Err("GITLAB_TOKEN is taken".into()));
    let again = r.apply(Edit::Create(in_place(Place::Global)));
    assert_eq!(again, Err("GITLAB_TOKEN is taken".into()));
    let cat = r.catalog();
    let mine: Vec<&Record> = cat
        .records
        .iter()
        .filter(|x| mono_core::domain::secret_logical(&x.name) == "GITLAB_TOKEN")
        .collect();
    assert_eq!(mine.len(), 3);
    let stored: BTreeSet<&str> = mine.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(stored.len(), 3, "each one is kept apart: {stored:?}");
    for x in &mine {
        assert_eq!(x.env.len(), 1, "{}", x.name);
        assert_eq!(r.value(&x.name).as_deref(), Some(VALUE));
    }
    let var_of = |scope: Scope| {
        let rows = r.rows(&scope);
        assert_eq!(rows.len(), 1);
        (rows[0].name.clone(), rows[0].vault.clone().unwrap())
    };
    let (va, ea) = var_of(Scope::Repo(a));
    let (vb, eb) = var_of(Scope::Repo(b));
    assert_eq!((va.as_str(), vb.as_str()), ("GITLAB_TOKEN", "GITLAB_TOKEN"));
    assert_ne!(ea, eb, "each project's variable reads its own entry");
}

#[test]
fn a_twin_cannot_be_moved_or_renamed_into_a_place_its_name_is_taken() {
    let r = rig();
    let (a, b) = (r.repo("a"), r.repo("b"));
    let mut one = new("TOKEN", Deliver::Broker);
    one.place = Place::Repos(vec![a]);
    r.apply(Edit::Create(one)).unwrap();
    let mut two = new("TOKEN", Deliver::Broker);
    two.place = Place::Repos(vec![b]);
    r.apply(Edit::Create(two)).unwrap();
    let cat = r.catalog();
    let twin = cat
        .records
        .iter()
        .find(|x| x.place == Place::Repos(vec![b]))
        .unwrap();
    let moved = r.apply(Edit::SetPlace {
        key: twin.key.clone(),
        place: Place::Repos(vec![a, b]),
    });
    assert!(moved.unwrap_err().contains("taken there"));
    r.apply(Edit::Create(new("OTHER", Deliver::Broker)))
        .unwrap();
    let other = r.record("OTHER").key;
    let renamed = r
        .apply(Edit::Rename {
            key: other,
            to: "TOKEN".into(),
        })
        .unwrap();
    assert_eq!(
        renamed, "OTHER renamed to TOKEN",
        "global does not meet a project"
    );
    let bad = r.apply(Edit::Create(new("A~B", Deliver::Broker)));
    assert!(bad.unwrap_err().contains('~'));
}
