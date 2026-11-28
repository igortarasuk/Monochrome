use mono_agents::secrets::{Delivery, EnvUse};
use mono_core::domain::{SecretAction, SecretId};
use time::macros::datetime;

use super::*;

const VALUE: &str = "tok-0123456789-value";

fn acme() -> RepoId {
    RepoId::new()
}

fn vault_rec(name: &str, id: SecretId) -> Record {
    Record {
        key: Key::Secret(id),
        name: name.into(),
        place: Place::Global,
        source: Source::Vault { stored: Some(true) },
        approval: Some(SecretApproval::AlwaysAsk),
        delivery: Delivery::Broker,
        env: Vec::new(),
        last_used: None,
        created_at: None,
        note: String::new(),
        allow_shell: false,
        profile: None,
    }
}

fn plain_rec(name: &str) -> Record {
    Record {
        key: Key::Plain(Scope::Global, name.into()),
        name: name.into(),
        place: Place::Global,
        source: Source::Plain {
            value: "debug".into(),
        },
        approval: None,
        delivery: Delivery::Env,
        env: vec![EnvUse {
            scope: Scope::Global,
            var: name.into(),
            kind: EnvKind::Public,
            branches: Branches::Any,
        }],
        last_used: None,
        created_at: None,
        note: String::new(),
        allow_shell: false,
        profile: None,
    }
}

fn catalog(records: Vec<Record>, vault: VaultState) -> Catalog {
    Catalog {
        vault,
        file: None,
        records,
        unreadable: Vec::new(),
    }
}

fn loaded(records: Vec<Record>) -> SecretsModel {
    let mut m = SecretsModel::default();
    read(&mut m, catalog(records, VaultState::Open));
    m
}

fn read(m: &mut SecretsModel, c: Catalog) -> Vec<Effect> {
    let fx = m.update(Msg::Opened);
    let Some(Effect::Read { generation }) = fx.first() else {
        panic!("no read: {fx:?}");
    };
    m.update(Msg::Read {
        generation: *generation,
        result: Ok(c),
    })
}

fn pair() -> (SecretsModel, Key, Key) {
    let id = SecretId::new();
    let m = loaded(vec![vault_rec("acme-token", id), plain_rec("LOG_LEVEL")]);
    (
        m,
        Key::Secret(id),
        Key::Plain(Scope::Global, "LOG_LEVEL".into()),
    )
}

fn said(m: &SecretsModel) -> &str {
    m.notice().map_or("", |n| n.text.as_str())
}

#[test]
fn rows_carry_name_place_delivery_approval_missing_and_the_selection() {
    let project = acme();
    let projects = [Project {
        id: project,
        name: "acme".into(),
    }];
    let mut a = vault_rec("a-token", SecretId::new());
    a.place = Place::Repos(vec![project]);
    a.last_used = Some(datetime!(2026-10-20 09:05 UTC));
    let mut b = vault_rec("b-token", SecretId::new());
    b.source = Source::Vault {
        stored: Some(false),
    };
    let c = catalog(vec![a.clone(), b, plain_rec("LOG")], VaultState::Open);
    let got = rows(&c, &projects, Some(&a.key), &LocalZone::utc());
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].place, "acme");
    assert_eq!(got[0].delivery, "broker");
    assert_eq!(got[0].approval, Some("Always ask"));
    assert_eq!(got[0].last_used.as_deref(), Some("10-20 09:05"));
    assert!(got[0].selected && !got[1].selected);
    assert!(got[1].missing && !got[0].missing);
    assert_eq!(got[1].place, "Global");
    assert_eq!(got[2].delivery, "env");
    assert_eq!(got[2].approval, None);
    assert_eq!(got[2].last_used, None);
}

#[test]
fn places_scopes_and_stamps_read_as_words() {
    let p = acme();
    let projects = [Project {
        id: p,
        name: "acme".into(),
    }];
    let other = acme();
    assert_eq!(place_label(&Place::Global, &projects), "Global");
    assert_eq!(
        place_label(&Place::Repos(vec![p, other]), &projects),
        format!("acme, {}", &other.0.simple().to_string()[..8])
    );
    assert_eq!(scope_label(&Scope::Repo(p), &projects), "acme");
    assert_eq!(scope_label(&Scope::Global, &projects), "Global");
    let at = datetime!(2026-10-20 23:30 UTC);
    assert_eq!(stamp(at, &LocalZone::utc()), "10-20 23:30");
    let plus3 = LocalZone::fixed(time::UtcOffset::from_hms(3, 0, 0).unwrap());
    assert_eq!(stamp(at, &plus3), "10-21 02:30");
}

#[test]
fn what_a_record_allows_follows_its_source_and_the_vault() {
    let open = VaultState::Open;
    let shut = VaultState::Shut("locked".into());
    let v = vault_rec("acme-token", SecretId::new());
    let caps = Caps::of(&v, &open);
    assert!(caps.value && caps.set_value && caps.rename && caps.delete);
    assert!(caps.approval && caps.delivery && caps.place && caps.env);
    assert!(!caps.move_to_vault);
    assert_eq!(
        Caps::of(&v, &shut),
        Caps::default(),
        "a shut vault allows nothing"
    );
    let mut missing = v.clone();
    missing.source = Source::Vault {
        stored: Some(false),
    };
    let caps = Caps::of(&missing, &open);
    assert!(
        !caps.value && caps.set_value,
        "a value can be set, none shown"
    );
    let mut app = v;
    app.delivery = Delivery::App;
    let caps = Caps::of(&app, &open);
    assert!(caps.value);
    assert!(!caps.set_value && !caps.rename && !caps.delete && !caps.place);
    assert!(!Caps::of(&app, &shut).value);
    let plain = plain_rec("LOG");
    let caps = Caps::of(&plain, &open);
    assert!(!caps.value, "a plain value is shown as text");
    assert!(caps.set_value && caps.rename && caps.delete && caps.place && caps.move_to_vault);
    assert!(!caps.approval && !caps.delivery && !caps.env);
    assert!(!Caps::of(&plain, &shut).move_to_vault);
    let mut bad = plain;
    bad.source = Source::Invalid { why: "no".into() };
    let caps = Caps::of(&bad, &open);
    assert!(caps.delete && !caps.rename && !caps.set_value);
}

#[test]
fn only_the_latest_read_is_drawn_and_a_press_acts_only_on_it() {
    let mut m = SecretsModel::default();
    assert!(!m.fresh() && m.reading());
    let first = m.update(Msg::Opened);
    let second = m.update(Msg::Opened);
    let (Effect::Read { generation: g1 }, Effect::Read { generation: g2 }) =
        (&first[0], &second[0])
    else {
        panic!("reads expected");
    };
    assert!(g2 > g1);
    let id = SecretId::new();
    let old = catalog(vec![vault_rec("old", id)], VaultState::Open);
    m.update(Msg::Read {
        generation: *g1,
        result: Ok(old),
    });
    assert!(m.catalog().is_none(), "an older read is dropped");
    let new = catalog(vec![vault_rec("new", id)], VaultState::Open);
    m.update(Msg::Read {
        generation: *g2,
        result: Ok(new),
    });
    assert!(m.fresh() && !m.reading());
    m.update(Msg::Select(Key::Secret(id)));
    m.update(Msg::Opened);
    assert!(!m.fresh());
    assert!(m.update(Msg::HoldDown).is_empty());
    assert_eq!(said(&m), STALE);
    assert!(m.update(Msg::Copy).is_empty());
    assert!(
        m.update(Msg::Edit(Op::Approval(SecretApproval::Allow)))
            .is_empty()
    );
    assert!(!m.holding());
}

#[test]
fn a_failed_read_is_shown_as_an_error() {
    let mut m = SecretsModel::default();
    let fx = m.update(Msg::Opened);
    let Effect::Read { generation } = fx[0] else {
        panic!()
    };
    m.update(Msg::Read {
        generation,
        result: Err("the settings are not open".into()),
    });
    assert!(matches!(m.catalog(), Some(Err(_))));
    assert_eq!(said(&m), "the settings are not open");
    assert_eq!(m.notice().unwrap().tone, Tone::Error);
    assert!(m.vault().is_none() && m.record().is_none());
    assert_eq!(m.caps(), Caps::default());
    m.update(Msg::Dismiss);
    assert!(m.notice().is_none());
}

#[test]
fn selecting_reads_the_history_and_a_result_for_another_selection_is_dropped() {
    let (mut m, secret, plain) = pair();
    let fx = m.update(Msg::Select(secret.clone()));
    let Effect::History { generation, key } = fx[0].clone() else {
        panic!("history expected: {fx:?}");
    };
    assert_eq!(key, secret);
    assert_eq!(m.record().unwrap().name, "acme-token");
    assert_eq!(m.draft().rename, "acme-token");
    assert!(
        m.update(Msg::Select(secret.clone())).is_empty(),
        "same row: nothing"
    );
    let fx = m.update(Msg::Select(plain.clone()));
    assert!(matches!(&fx[0], Effect::History { key, .. } if *key == plain));
    m.update(Msg::History {
        generation,
        key: secret,
        result: Ok(Vec::new()),
    });
    assert!(
        m.trail().rows.is_none(),
        "the old selection's history is dropped"
    );
    let Effect::History { generation: g2, .. } = fx[0] else {
        panic!()
    };
    m.update(Msg::History {
        generation: g2,
        key: plain,
        result: Ok(Vec::new()),
    });
    assert!(matches!(m.trail().rows, Some(Ok(_))));
    assert_eq!(m.trail().generation(), g2);
    assert!(m.trail().key().is_some());
    m.update(Msg::CloseDetail);
    assert!(m.selected().is_none() && m.record().is_none());
    assert!(m.trail().rows.is_none());
}

#[test]
fn a_selection_the_catalog_lost_is_dropped_and_a_renamed_one_follows_its_name() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret.clone()));
    m.update(Msg::Edited {
        after: After::Renamed("beta-token".into()),
        result: Ok("acme-token renamed to beta-token".into()),
    });
    let id = match &secret {
        Key::Secret(id) => *id,
        _ => unreachable!(),
    };
    let fx = read(
        &mut m,
        catalog(vec![vault_rec("beta-token", id)], VaultState::Open),
    );
    assert!(
        matches!(fx[0], Effect::History { .. }),
        "the renamed one is picked again"
    );
    assert_eq!(m.record().unwrap().name, "beta-token");
    assert_eq!(m.draft().rename, "beta-token");
    read(&mut m, catalog(Vec::new(), VaultState::Open));
    assert!(m.selected().is_none() && !m.holding());
}

#[test]
fn a_value_is_drawn_only_while_held_and_each_hold_asks_once() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret.clone()));
    let fx = m.update(Msg::HoldDown);
    let Effect::Reveal { ticket, key } = fx[0].clone() else {
        panic!("reveal expected: {fx:?}");
    };
    assert_eq!(key, secret);
    assert!(
        m.holding() && m.shown().is_none(),
        "nothing drawn until the vault answers"
    );
    let fx = m.update(Msg::Revealed {
        ticket,
        key: secret.clone(),
        result: Ok(Revealed::for_test(VALUE)),
    });
    assert!(
        matches!(fx[0], Effect::History { .. }),
        "the new audit row is read"
    );
    assert_eq!(m.shown().unwrap().expose(), VALUE);
    assert!(m.update(Msg::HoldUp).is_empty());
    assert!(
        m.shown().is_none() && !m.holding(),
        "released: dropped at once"
    );
    let fx = m.update(Msg::HoldDown);
    let Effect::Reveal { ticket: late, .. } = fx[0] else {
        panic!()
    };
    m.update(Msg::HoldUp);
    m.update(Msg::Revealed {
        ticket: late,
        key: secret.clone(),
        result: Ok(Revealed::for_test(VALUE)),
    });
    assert!(m.shown().is_none());
    let fx = m.update(Msg::HoldDown);
    let Effect::Reveal { ticket, .. } = fx[0] else {
        panic!()
    };
    m.update(Msg::Revealed {
        ticket,
        key: secret,
        result: Err("the vault is not open".into()),
    });
    assert!(!m.holding());
    assert_eq!(said(&m), "the vault is not open");
}

#[test]
fn a_selection_change_lets_go_of_the_value() {
    let (mut m, secret, plain) = pair();
    m.update(Msg::Select(secret.clone()));
    let fx = m.update(Msg::HoldDown);
    let Effect::Reveal { ticket, .. } = fx[0] else {
        panic!()
    };
    m.update(Msg::Revealed {
        ticket,
        key: secret,
        result: Ok(Revealed::for_test(VALUE)),
    });
    m.update(Msg::Select(plain));
    assert!(m.shown().is_none() && !m.holding());
}

#[test]
fn no_value_is_asked_where_there_is_none() {
    let (mut m, _, plain) = pair();
    m.update(Msg::Select(plain));
    assert!(m.update(Msg::HoldDown).is_empty());
    assert_eq!(said(&m), "There is no value to reveal");
    assert!(m.update(Msg::Copy).is_empty());
    assert_eq!(said(&m), "There is no value to copy");
    let mut none = SecretsModel::default();
    assert!(none.update(Msg::HoldDown).is_empty());
    assert!(none.update(Msg::Copy).is_empty());
    assert!(none.update(Msg::Edit(Op::Rename)).is_empty());
}

#[test]
fn a_copy_writes_the_clipboard_and_clears_it_only_while_unchanged() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret.clone()));
    let fx = m.update(Msg::Copy);
    assert!(matches!(&fx[0], Effect::Copy { key, name } if *key == secret && name == "acme-token"));
    let fx = m.update(Msg::Copied {
        key: secret,
        name: "acme-token".into(),
        result: Ok(Revealed::for_test(VALUE)),
    });
    let [
        Effect::Write(w),
        Effect::ClearLater(later),
        Effect::History { .. },
    ] = fx.as_slice()
    else {
        panic!("write, clear later, history: {fx:?}");
    };
    assert_eq!(w.expose(), VALUE);
    assert!(said(&m).contains("clears in 30 s"));
    assert!(!said(&m).contains(VALUE));
    let fx = m.update(Msg::ClearDue(later.clone()));
    assert!(matches!(&fx[0], Effect::ClearIfOurs(v) if v.expose() == VALUE));
    assert!(m.update(Msg::Cleared(Cleared::Replaced)).is_empty());
    assert!(!said(&m).contains("Clipboard cleared"));
    assert!(m.update(Msg::Cleared(Cleared::Wiped)).is_empty());
    assert_eq!(said(&m), "Clipboard cleared");
}

#[test]
fn a_failed_copy_is_said_and_writes_nothing() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret.clone()));
    let fx = m.update(Msg::Copied {
        key: secret,
        name: "acme-token".into(),
        result: Err("acme-token: no value stored".into()),
    });
    assert!(
        fx.iter()
            .all(|e| !matches!(e, Effect::Write(_) | Effect::ClearLater(_)))
    );
    assert_eq!(said(&m), "acme-token: no value stored");
}

#[test]
fn the_clear_period_is_thirty_seconds() {
    assert_eq!(CLEAR_AFTER, Duration::from_secs(30));
}

#[test]
fn an_edit_is_built_from_the_selected_record_and_what_was_typed() {
    let (mut m, secret, plain) = pair();
    m.update(Msg::Select(secret.clone()));
    m.update(Msg::Value(Masked::new("n3w-value-0123")));
    let fx = m.update(Msg::Edit(Op::SetValue));
    let [Effect::Apply { edit, after }] = fx.as_slice() else {
        panic!("{fx:?}")
    };
    assert_eq!(
        *edit,
        Edit::SetValue {
            key: secret.clone(),
            value: Masked::new("n3w-value-0123")
        }
    );
    assert_eq!(*after, After::Valued);
    m.update(Msg::RenameText(" beta ".into()));
    let fx = m.update(Msg::Edit(Op::Rename));
    assert!(matches!(
        fx.as_slice(),
        [Effect::Apply { edit: Edit::Rename { to, .. }, after: After::Renamed(n) }] if to == "beta" && n == "beta"
    ));
    for (op, want) in [
        (
            Op::Approval(SecretApproval::Allow),
            Edit::SetApproval {
                key: secret.clone(),
                approval: SecretApproval::Allow,
            },
        ),
        (
            Op::Way(Way::File),
            Edit::SetDelivery {
                key: secret.clone(),
                deliver: Deliver::File,
            },
        ),
        (
            Op::Way(Way::Env),
            Edit::SetDelivery {
                key: secret.clone(),
                deliver: Deliver::Env {
                    kind: EnvKind::Masked,
                    branches: Branches::default_only(),
                },
            },
        ),
        (
            Op::Place(None),
            Edit::SetPlace {
                key: secret,
                place: Place::Global,
            },
        ),
        (
            Op::Kind {
                scope: Scope::Global,
                var: "T".into(),
                kind: EnvKind::Public,
            },
            Edit::SetKind {
                scope: Scope::Global,
                var: "T".into(),
                kind: EnvKind::Public,
            },
        ),
        (
            Op::Branches {
                scope: Scope::Global,
                var: "T".into(),
                any: true,
            },
            Edit::SetBranches {
                scope: Scope::Global,
                var: "T".into(),
                branches: Branches::Any,
            },
        ),
        (
            Op::Branches {
                scope: Scope::Global,
                var: "T".into(),
                any: false,
            },
            Edit::SetBranches {
                scope: Scope::Global,
                var: "T".into(),
                branches: Branches::default_only(),
            },
        ),
    ] {
        let fx = m.update(Msg::Edit(op));
        assert!(
            matches!(fx.as_slice(), [Effect::Apply { edit, .. }] if *edit == want),
            "{want:?}"
        );
    }
    let project = acme();
    let fx = m.update(Msg::Edit(Op::Place(Some(project))));
    assert!(matches!(
        fx.as_slice(),
        [Effect::Apply { edit: Edit::SetPlace { place: Place::Repos(r), .. }, .. }] if *r == [project]
    ));
    m.update(Msg::Select(plain));
    let fx = m.update(Msg::Edit(Op::MoveToVault));
    assert!(matches!(
        fx.as_slice(),
        [Effect::Apply { edit: Edit::MoveToVault { var, .. }, .. }] if var == "LOG_LEVEL"
    ));
    assert!(
        m.update(Msg::Edit(Op::Approval(SecretApproval::Allow)))
            .is_empty()
    );
    assert!(said(&m).contains("not available here"));
}

#[test]
fn a_move_to_the_vault_is_refused_for_a_vault_entry_and_a_shut_vault_blocks_edits() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret));
    assert!(m.update(Msg::Edit(Op::MoveToVault)).is_empty());
    let id = SecretId::new();
    let mut shut = SecretsModel::default();
    read(
        &mut shut,
        catalog(vec![vault_rec("t", id)], VaultState::Shut("locked".into())),
    );
    shut.update(Msg::Select(Key::Secret(id)));
    assert!(shut.update(Msg::Edit(Op::Rename)).is_empty());
    assert!(shut.update(Msg::HoldDown).is_empty());
    assert!(shut.update(Msg::Copy).is_empty());
    assert!(matches!(shut.vault(), Some(VaultState::Shut(_))));
}

#[test]
fn delete_asks_first_and_cancel_forgets() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret.clone()));
    assert!(m.update(Msg::Edit(Op::AskDelete)).is_empty());
    assert!(m.draft().confirm_delete);
    assert!(m.update(Msg::Edit(Op::CancelDelete)).is_empty());
    assert!(!m.draft().confirm_delete);
    m.update(Msg::Edit(Op::AskDelete));
    let fx = m.update(Msg::Edit(Op::ConfirmDelete));
    assert!(matches!(
        fx.as_slice(),
        [Effect::Apply { edit: Edit::Delete { key }, after: After::Nothing }] if *key == secret
    ));
    assert!(!m.draft().confirm_delete);
    let _ = m
        .build(Op::AskDelete, &secret, "t", Caps::default())
        .unwrap_err();
}

#[test]
fn every_edit_result_is_said_and_read_again() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret));
    m.update(Msg::Value(Masked::new("typed-value-123")));
    let fx = m.update(Msg::Edited {
        after: After::Valued,
        result: Ok("acme-token: value replaced".into()),
    });
    assert!(matches!(fx[0], Effect::Read { .. }));
    assert_eq!(said(&m), "acme-token: value replaced");
    assert_eq!(m.notice().unwrap().tone, Tone::Info);
    assert!(
        m.draft().value.is_empty(),
        "the typed value is forgotten once applied"
    );
    m.update(Msg::Value(Masked::new("typed-value-123")));
    let fx = m.update(Msg::Edited {
        after: After::Valued,
        result: Err("acme-token: the value is empty".into()),
    });
    assert!(
        matches!(fx[0], Effect::Read { .. }),
        "an error reads again too"
    );
    assert_eq!(m.notice().unwrap().tone, Tone::Error);
    assert!(
        !m.draft().value.is_empty(),
        "a failed edit keeps what was typed"
    );
    assert!(!m.fresh(), "the answer is not drawn until it is read");
}

#[test]
fn the_new_secret_form_makes_a_create_edit_and_closes_on_success() {
    let mut m = loaded(Vec::new());
    m.update(Msg::NewOpen);
    assert_eq!(m.new_form(), Some(&NewForm::default()));
    assert!(
        m.update(Msg::NewCreate).is_empty(),
        "an empty form makes nothing"
    );
    assert!(said(&m).contains("needs a name and a value"));
    let project = acme();
    m.update(Msg::NewName(" acme-token ".into()));
    m.update(Msg::NewValue(Masked::new(VALUE)));
    m.update(Msg::NewPlace(Some(project)));
    m.update(Msg::NewApproval(SecretApproval::RunOnly));
    m.update(Msg::NewWay(Way::Env));
    m.update(Msg::NewKind(EnvKind::Public));
    m.update(Msg::NewNote(" deploys acme ".into()));
    let f = m.new_form().unwrap();
    assert!(f.ready());
    let fx = m.update(Msg::NewCreate);
    let [Effect::Apply { edit, after }] = fx.as_slice() else {
        panic!("{fx:?}")
    };
    assert_eq!(*after, After::Created("acme-token".into()));
    assert_eq!(
        *edit,
        Edit::Create(New {
            name: "acme-token".into(),
            value: Masked::new(VALUE),
            place: Place::Repos(vec![project]),
            approval: SecretApproval::RunOnly,
            deliver: Deliver::Env {
                kind: EnvKind::Public,
                branches: Branches::default_only()
            },
            note: "deploys acme".into(),
            profile: None,
        })
    );
    m.update(Msg::Edited {
        after: after.clone(),
        result: Ok("acme-token added".into()),
    });
    assert!(m.new_form().is_none(), "created: the form closes");
    let id = SecretId::new();
    let fx = read(
        &mut m,
        catalog(vec![vault_rec("acme-token", id)], VaultState::Open),
    );
    assert!(matches!(fx[0], Effect::History { .. }));
    assert_eq!(
        m.selected(),
        Some(&Key::Secret(id)),
        "and the new secret is picked"
    );
    m.update(Msg::NewOpen);
    m.update(Msg::NewCancel);
    assert!(m.new_form().is_none());
    m.update(Msg::NewOpen);
    m.update(Msg::Edited {
        after: After::Created("x".into()),
        result: Err("x is taken".into()),
    });
    assert!(m.new_form().is_some());
    m.update(Msg::Select(Key::Secret(id)));
    assert!(m.new_form().is_none(), "picking a row leaves the form");
}

#[test]
fn creating_needs_an_open_vault_and_the_latest_list() {
    let mut shut = SecretsModel::default();
    read(
        &mut shut,
        catalog(Vec::new(), VaultState::Shut("locked".into())),
    );
    shut.update(Msg::NewOpen);
    shut.update(Msg::NewName("a".into()));
    shut.update(Msg::NewValue(Masked::new("v")));
    assert!(shut.update(Msg::NewCreate).is_empty());
    assert_eq!(said(&shut), mono_agents::secrets::VAULT_SHUT);
    let mut m = loaded(Vec::new());
    m.update(Msg::NewOpen);
    m.update(Msg::NewName("a".into()));
    m.update(Msg::NewValue(Masked::new("v")));
    m.update(Msg::Opened);
    assert!(m.update(Msg::NewCreate).is_empty());
    assert_eq!(said(&m), STALE);
    let mut none = SecretsModel::default();
    assert!(none.update(Msg::NewCreate).is_empty());
    assert!(
        none.update(Msg::NewName("x".into())).is_empty(),
        "no form, no edit"
    );
}

#[test]
fn ways_map_to_the_backend_and_back() {
    assert_eq!(Way::ALL.map(Way::word), ["broker", "file", "env"]);
    assert_eq!(Way::of(Delivery::Env), Some(Way::Env));
    assert_eq!(Way::of(Delivery::Broker), Some(Way::Broker));
    assert_eq!(Way::of(Delivery::File), Some(Way::File));
    assert_eq!(Way::of(Delivery::App), None);
    assert_eq!(Way::Broker.deliver(EnvKind::Public), Deliver::Broker);
    assert_eq!(Way::File.deliver(EnvKind::Public), Deliver::File);
    assert_eq!(
        Way::Env.deliver(EnvKind::Public),
        Deliver::Env {
            kind: EnvKind::Public,
            branches: Branches::default_only()
        }
    );
}

#[test]
fn the_form_starts_on_the_broker_and_only_env_carries_the_hint() {
    assert_eq!(NewForm::default().way, Way::Broker);
    assert_eq!(Way::ALL[0], Way::Broker, "the unreadable way first");
    assert_eq!(Way::hint(Some(Way::Env)), Some(ENV_HINT));
    for other in [Some(Way::Broker), Some(Way::File), None] {
        assert_eq!(Way::hint(other), None, "{other:?}");
    }
    assert_eq!(env_note(Delivery::Env), Some(ENV_NOTE));
    for other in [Delivery::Broker, Delivery::File, Delivery::App] {
        assert_eq!(env_note(other), None, "{other:?}");
    }
}

#[test]
fn the_shell_flag_is_an_edit_of_a_secret_only() {
    let (mut m, secret, plain) = pair();
    m.update(Msg::Select(secret.clone()));
    for allow in [true, false] {
        let fx = m.update(Msg::Edit(Op::AllowShell(allow)));
        let [Effect::Apply { edit, after }] = fx.as_slice() else {
            panic!("{fx:?}")
        };
        let want = Edit::SetAllowShell {
            key: secret.clone(),
            allow,
        };
        assert_eq!((edit, after), (&want, &After::Nothing));
    }
    m.update(Msg::Select(plain));
    let fx = m.update(Msg::Edit(Op::AllowShell(true)));
    assert!(fx.is_empty(), "{fx:?}");
    assert!(said(&m).contains("the shell rule"), "{}", said(&m));
}

#[test]
fn the_history_reads_as_when_what_and_how_it_ended() {
    let a = SecretAudit {
        id: 1,
        secret: SecretId::new(),
        session: None,
        action: SecretAction::Run,
        argv: Some("curl https://example.com".into()),
        at: datetime!(2026-10-20 09:05 UTC),
        exit_code: Some(2),
        reason: Some("failed".into()),
    };
    assert_eq!(
        history_line(&a, &LocalZone::utc()),
        "10-20 09:05 · run · exit 2 · failed · curl https://example.com"
    );
    let b = SecretAudit {
        action: SecretAction::Copy,
        argv: None,
        exit_code: None,
        reason: None,
        ..a
    };
    assert_eq!(history_line(&b, &LocalZone::utc()), "10-20 09:05 · copy");
    for (action, word) in [
        (SecretAction::Reveal, "reveal"),
        (SecretAction::Denied, "denied"),
        (SecretAction::Env, "session variable"),
        (SecretAction::Policy, "policy"),
    ] {
        let c = SecretAudit {
            action,
            ..b.clone()
        };
        assert!(history_line(&c, &LocalZone::utc()).ends_with(word));
    }
}

#[test]
fn an_env_use_reads_as_scope_and_variable_and_projects_are_kept() {
    let p = acme();
    let u = EnvUse {
        scope: Scope::Repo(p),
        var: "TOKEN".into(),
        kind: EnvKind::Masked,
        branches: Branches::Any,
    };
    let projects = vec![Project {
        id: p,
        name: "acme".into(),
    }];
    assert_eq!(env_line(&u, &projects), "acme · TOKEN");
    let mut m = SecretsModel::default();
    m.set_projects(projects.clone());
    assert_eq!(m.projects(), projects.as_slice());
}

#[test]
fn no_message_effect_or_state_prints_a_value() {
    let (mut m, secret, _) = pair();
    m.update(Msg::Select(secret.clone()));
    let fx = m.update(Msg::HoldDown);
    let Effect::Reveal { ticket, .. } = fx[0] else {
        panic!()
    };
    let revealed = Msg::Revealed {
        ticket,
        key: secret.clone(),
        result: Ok(Revealed::for_test(VALUE)),
    };
    let copied = Msg::Copied {
        key: secret.clone(),
        name: "acme-token".into(),
        result: Ok(Revealed::for_test(VALUE)),
    };
    let due = Msg::ClearDue(Revealed::for_test(VALUE));
    let seen = Msg::Cleared(Cleared::Failed("no data-control".into()));
    let typed = Msg::Value(Masked::new(VALUE));
    let created = Msg::NewValue(Masked::new(VALUE));
    let edit = Effect::Apply {
        edit: Edit::SetValue {
            key: secret,
            value: Masked::new(VALUE),
        },
        after: After::Valued,
    };
    let write = Effect::Write(Revealed::for_test(VALUE));
    let mut printed = vec![
        format!("{revealed:?}"),
        format!("{copied:?}"),
        format!("{due:?}"),
        format!("{seen:?}"),
        format!("{typed:?}"),
        format!("{created:?}"),
        format!("{edit:?}"),
        format!("{write:?}"),
    ];
    m.update(revealed);
    m.update(Msg::Value(Masked::new(VALUE)));
    m.update(Msg::NewOpen);
    m.update(Msg::NewValue(Masked::new(VALUE)));
    assert!(m.new_form().is_some());
    printed.push(format!("{m:?}"));
    printed.push(format!("{:?}", m.new_form()));
    printed.push(format!("{:?}", m.draft()));
    for text in printed {
        assert!(!text.contains(VALUE), "a value is printed: {text}");
    }
}

#[test]
fn a_value_that_answers_after_a_selection_change_is_never_kept() {
    let (mut m, secret, plain) = pair();
    m.update(Msg::Select(secret.clone()));
    let fx = m.update(Msg::HoldDown);
    let Effect::Reveal { ticket, .. } = fx[0] else {
        panic!()
    };
    m.update(Msg::Select(plain));
    m.update(Msg::Revealed {
        ticket,
        key: secret,
        result: Ok(Revealed::for_test(VALUE)),
    });
    assert!(m.shown().is_none());
}

#[test]
fn a_note_is_drafted_from_the_record_and_saved_only_for_a_secret() {
    let id = SecretId::new();
    let mut rec = vault_rec("acme-token", id);
    rec.note = "deploys acme".into();
    let mut m = loaded(vec![rec, plain_rec("LOG_LEVEL")]);
    m.update(Msg::Select(Key::Secret(id)));
    assert_eq!(m.draft().note, "deploys acme");
    m.update(Msg::NoteText(" reads ENG-1 ".into()));
    let fx = m.update(Msg::Edit(Op::SaveNote));
    let [Effect::Apply { edit, after }] = fx.as_slice() else {
        panic!("{fx:?}")
    };
    assert_eq!(
        *edit,
        Edit::SetNote {
            key: Key::Secret(id),
            note: "reads ENG-1".into()
        }
    );
    assert_eq!(*after, After::Nothing);
    m.update(Msg::Select(Key::Plain(Scope::Global, "LOG_LEVEL".into())));
    assert_eq!(m.draft().note, "", "a plain variable has no note");
    let fx = m.update(Msg::Edit(Op::SaveNote));
    assert!(fx.iter().all(|e| !matches!(e, Effect::Apply { .. })));
    assert!(said(&m).contains("a note"), "{}", said(&m));
}

#[test]
fn an_unreadable_clipboard_at_clear_time_is_said_not_kept_silently() {
    let (mut m, _, _) = pair();
    let fx = m.update(Msg::Cleared(Cleared::Failed(
        "client doesn't have focus".into(),
    )));
    assert!(fx.is_empty());
    let n = m.notice().expect("a silent keep is the bug");
    assert_eq!(n.tone, Tone::Error);
    assert!(n.text.contains("not cleared"), "{}", n.text);
    assert!(n.text.contains("by hand"), "{}", n.text);
}

#[test]
fn the_page_lists_this_profile_s_and_every_profile_s_secrets_and_creates_for_this_one() {
    let mut m = SecretsModel::default();
    assert!(m.set_who(Some("/dev/work".into())));
    assert!(
        !m.set_who(Some("/dev/work".into())),
        "the same profile changes nothing"
    );
    let mut work = vault_rec("work", SecretId::new());
    work.profile = Some("/dev/work".into());
    let mut home = vault_rec("home", SecretId::new());
    home.profile = Some("/dev/home".into());
    let shared = vault_rec("shared", SecretId::new());
    read(&mut m, catalog(vec![work, home, shared], VaultState::Open));
    let c = m.catalog().unwrap().as_ref().unwrap();
    let names: Vec<&str> = c.records.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["work", "shared"]);
    m.update(Msg::NewOpen);
    m.update(Msg::NewName("token".into()));
    m.update(Msg::NewValue(Masked::new(VALUE)));
    let profile_of = |fx: Vec<Effect>| match fx.as_slice() {
        [
            Effect::Apply {
                edit: Edit::Create(n),
                ..
            },
        ] => n.profile.clone(),
        other => panic!("{other:?}"),
    };
    let fx = m.update(Msg::NewCreate);
    assert_eq!(profile_of(fx), Some("/dev/work".into()));
    m.update(Msg::NewEveryProfile(true));
    let fx = m.update(Msg::NewCreate);
    assert_eq!(profile_of(fx), None);
}

#[test]
fn every_profile_toggles_the_selected_secret_between_this_profile_and_all() {
    let mut m = SecretsModel::default();
    m.set_who(Some("/dev/work".into()));
    let id = SecretId::new();
    read(
        &mut m,
        catalog(vec![vault_rec("acme-token", id)], VaultState::Open),
    );
    m.update(Msg::Select(Key::Secret(id)));
    let edit_of = |fx: Vec<Effect>| match fx.as_slice() {
        [Effect::Apply { edit, .. }] => edit.clone(),
        other => panic!("{other:?}"),
    };
    let fx = m.update(Msg::Edit(Op::EveryProfile(false)));
    assert_eq!(
        edit_of(fx),
        Edit::SetProfile {
            key: Key::Secret(id),
            profile: Some("/dev/work".into())
        }
    );
}

#[test]
fn twins_show_one_name_and_the_filter_keeps_a_project_s_and_global_ones() {
    let (a, b) = (acme(), acme());
    let mut mine = vault_rec("GITLAB_TOKEN~1a2b3c4d", SecretId::new());
    mine.place = Place::Repos(vec![a]);
    let mut theirs = vault_rec("GITLAB_TOKEN~5e6f7a8b", SecretId::new());
    theirs.place = Place::Repos(vec![b]);
    let global = vault_rec("CONSUL", SecretId::new());
    let c = catalog(vec![mine, theirs, global], VaultState::Open);
    let projects = [
        Project {
            id: a,
            name: "ansible".into(),
        },
        Project {
            id: b,
            name: "mono".into(),
        },
    ];
    let names = |f: &Filter| {
        rows_where(&c, &projects, None, &LocalZone::utc(), f)
            .into_iter()
            .map(|r| (r.name, r.place))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&Filter::default()),
        [
            ("GITLAB_TOKEN".to_owned(), "ansible".to_owned()),
            ("GITLAB_TOKEN".to_owned(), "mono".to_owned()),
            ("CONSUL".to_owned(), "Global".to_owned()),
        ]
    );
    let only_a = Filter {
        project: Some(a),
        text: String::new(),
    };
    assert_eq!(
        names(&only_a),
        [
            ("GITLAB_TOKEN".to_owned(), "ansible".to_owned()),
            ("CONSUL".to_owned(), "Global".to_owned()),
        ]
    );
    let typed = Filter {
        project: None,
        text: " gitlab ".into(),
    };
    assert_eq!(names(&typed).len(), 2, "the hidden mark is not matched");
    let mark = Filter {
        project: None,
        text: "1a2b".into(),
    };
    assert!(names(&mark).is_empty());
}

#[test]
fn the_filter_messages_set_the_project_and_the_text() {
    let mut m = loaded(Vec::new());
    let a = acme();
    m.update(Msg::FilterProject(Some(a)));
    m.update(Msg::FilterText("tok".into()));
    assert_eq!(
        m.filter(),
        &Filter {
            project: Some(a),
            text: "tok".into()
        }
    );
}

#[test]
fn a_stamp_wears_the_offset_of_its_own_side_of_a_switch() {
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    assert_eq!(stamp(datetime!(2026-07-15 12:00 UTC), &kyiv), "07-15 15:00");
    assert_eq!(stamp(datetime!(2026-01-15 12:00 UTC), &kyiv), "01-15 14:00");
}
