use mono_core::redact::builtin_rules;

use super::*;

fn loaded() -> RulesPage {
    let mut p = RulesPage::default();
    let fx = p.open();
    assert_eq!(
        fx,
        [Effect::Load {
            job: 1,
            scope: None
        }]
    );
    let fx = p.update(Msg::Loaded {
        job: 1,
        result: Ok(Listed::clean(builtin_rules(), false)),
    });
    assert!(fx.is_empty());
    p
}

fn ack(p: &mut RulesPage, fx: &[Effect]) -> Vec<Effect> {
    let Effect::Write { job, rules, .. } = &fx[0] else {
        panic!("{fx:?}")
    };
    p.update(Msg::Written {
        job: *job,
        result: Ok(Listed::clean(rules.clone(), false)),
    })
}

fn written(fx: &[Effect]) -> &[Rule] {
    match fx {
        [Effect::Write { rules, .. }] => rules,
        other => panic!("{other:?}"),
    }
}

#[test]
fn opening_reads_once_and_a_scope_reads_its_own_list() {
    let mut p = loaded();
    assert!(p.open().is_empty(), "read already");
    assert_eq!(p.rules().len(), builtin_rules().len());
    let id = RepoId::new();
    let fx = p.update(Msg::Scope(Some(id)));
    assert_eq!(
        fx,
        [Effect::Load {
            job: 2,
            scope: Some(id)
        }]
    );
    let stale = p.update(Msg::Loaded {
        job: 1,
        result: Ok(Listed::clean(Vec::new(), true)),
    });
    assert!(
        stale.is_empty() && p.loaded().is_none(),
        "an old read is dropped"
    );
    let _ = p.update(Msg::Loaded {
        job: 2,
        result: Err("no settings".into()),
    });
    assert_eq!(p.loaded(), Some(&Err("no settings".into())));
}

#[test]
fn built_ins_only_toggle_and_a_saved_rule_goes_first() {
    let mut p = loaded();
    let fx = p.update(Msg::Toggle(1));
    let list = written(&fx);
    assert!(!list[1].enabled, "{} off", list[1].id);
    assert!(ack(&mut p, &fx).is_empty());
    assert!(p.update(Msg::Remove(1)).is_empty(), "a built-in stays");
    assert!(
        p.update(Msg::Down(1)).is_empty(),
        "a built-in keeps its place"
    );
    for m in [
        Msg::Id("acme-token".into()),
        Msg::Value("acme-[0-9]{6}".into()),
        Msg::Action(Action::Deny),
    ] {
        assert!(p.update(m).is_empty());
    }
    let fx = p.update(Msg::Save);
    let list = written(&fx).to_vec();
    assert_eq!(list[0].id, "acme-token");
    assert_eq!(list[0].action, Action::Deny);
    assert_ne!(
        p.form(),
        &Form::default(),
        "the form stays until it is saved"
    );
    let _ = ack(&mut p, &fx);
    assert_eq!(p.form(), &Form::default(), "the form empties");
    assert_eq!(p.status(), Some(&Ok("Saved".into())));
    assert!(p.own_rule(0) && !p.own_rule(1));
    let fx = p.update(Msg::Down(0));
    assert_eq!(written(&fx)[2].id, "acme-token");
    let _ = ack(&mut p, &fx);
    let fx = p.update(Msg::Remove(2));
    assert_eq!(written(&fx).len(), builtin_rules().len());
}

#[test]
fn an_edit_replaces_the_rule_in_place_and_bad_input_is_refused() {
    let mut p = loaded();
    let mut mine = Rule::new("acme", Match::Secret("deploy-key".into()));
    mine.action = Action::Deny;
    let mut list = builtin_rules();
    list.insert(2, mine);
    let _ = p.update(Msg::Loaded {
        job: 1,
        result: Ok(Listed::clean(list, true)),
    });
    let _ = p.update(Msg::Edit(2));
    assert_eq!(p.form().matcher, Matcher::Secret);
    assert_eq!(p.form().value, "deploy-key");
    let _ = p.update(Msg::Value("ops-key".into()));
    let fx = p.update(Msg::Save);
    let list = written(&fx);
    assert_eq!(list[2].matcher, Match::Secret("ops-key".into()));
    assert_eq!(list[2].action, Action::Deny);
    let _ = ack(&mut p, &fx);
    for (id, value, why) in [("", "a", "name the rule"), ("y", "", "type a pattern")] {
        let _ = p.update(Msg::Id(id.into()));
        let _ = p.update(Msg::Value(value.into()));
        let _ = p.update(Msg::Matcher(Matcher::Pattern));
        assert!(p.update(Msg::Save).is_empty(), "{id:?} {value:?}");
        let said = p.status().unwrap().as_ref().unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    let _ = p.update(Msg::Matcher(Matcher::Secret));
    let _ = p.update(Msg::Value("ops-key".into()));
    let _ = p.update(Msg::Action(Action::Allow));
    assert!(p.update(Msg::Save).is_empty(), "a secret is never an allow");
    assert_eq!(p.status(), Some(&Err(NO_SECRET_ALLOW.into())));
    let _ = p.update(Msg::Clear);
    assert_eq!(p.form(), &Form::default());
    let _ = p.update(Msg::Edit(0));
    assert_eq!(p.form(), &Form::default(), "a built-in is not edited");
}

#[test]
fn the_test_box_asks_for_the_current_list_and_keeps_only_the_last_answer() {
    let mut p = loaded();
    let fx = p.update(Msg::Test("token=ab12cd34ef56".into()));
    let [
        Effect::Test {
            ticket,
            rules,
            text,
        },
    ] = fx.as_slice()
    else {
        panic!("{fx:?}")
    };
    assert_eq!(
        (*ticket, rules.len(), text.as_str()),
        (2, builtin_rules().len(), "token=ab12cd34ef56")
    );
    let _ = p.update(Msg::Test("token=ab12cd34ef5".into()));
    let _ = p.update(Msg::Tested {
        ticket: 2,
        result: Ok(Tested::default()),
    });
    assert!(p.tested().is_none(), "an old answer is dropped");
    let _ = p.update(Msg::Tested {
        ticket: 3,
        result: Ok(Tested {
            text: "token=****".into(),
            ..Tested::default()
        }),
    });
    assert_eq!(p.tested().unwrap().as_ref().unwrap().text, "token=****");
    assert!(p.update(Msg::Test(String::new())).is_empty());
    assert!(p.tested().is_none());
}

#[test]
fn a_literal_is_never_shown_and_matches_read_as_words() {
    let lit = Rule::new("s", Match::Literal("hunter2".into()));
    assert_eq!(match_text(&lit), "•••••••");
    let plain = Rule::new("p", Match::Plain("hunter2".into()));
    assert_eq!(match_text(&plain), "•••••••");
    assert_eq!(match_text(&builtin_rules()[0]), "every vault value");
    assert_eq!(match_text(&builtin_rules()[1]), "built-in finder");
    assert_eq!(RulesPage::scope_label(Scope::Project), "project");
    assert_eq!(action_label(Action::Allow), "Allow");
    assert_eq!(Matcher::Secret.label(), "Vault secret");
}

#[test]
fn two_quick_changes_write_one_at_a_time_and_the_last_wins() {
    let mut p = loaded();
    let first = p.update(Msg::Toggle(1));
    assert_eq!(first.len(), 1, "the first change writes at once");
    let second = p.update(Msg::Toggle(2));
    assert!(second.is_empty(), "one write per document in flight");
    assert!(
        !p.rules()[1].enabled && !p.rules()[2].enabled,
        "both changes show at once"
    );
    let Effect::Write { job, .. } = &first[0] else {
        panic!("{first:?}")
    };
    let mut disk = builtin_rules();
    disk[1].enabled = false;
    let next = p.update(Msg::Written {
        job: *job,
        result: Ok(Listed::clean(disk, false)),
    });
    let list = written(&next);
    assert!(
        !list[1].enabled && !list[2].enabled,
        "the queued write carries both"
    );
    assert!(
        !p.rules()[2].enabled,
        "a read-back older than the edit does not undo it"
    );
    let Effect::Write { job: final_job, .. } = &next[0] else {
        panic!("{next:?}")
    };
    let done = p.update(Msg::Written {
        job: *final_job,
        result: Ok(Listed::clean(list.to_vec(), false)),
    });
    assert!(done.is_empty());
    assert!(!p.rules()[1].enabled && !p.rules()[2].enabled);
}

#[test]
fn a_bad_pattern_is_refused_by_the_write_not_by_the_page() {
    let mut p = loaded();
    for m in [Msg::Id("x".into()), Msg::Value("(".into())] {
        let _ = p.update(m);
    }
    let fx = p.update(Msg::Save);
    let Effect::Write { job, .. } = &fx[0] else {
        panic!("the page compiles nothing: {fx:?}")
    };
    let back = p.update(Msg::Written {
        job: *job,
        result: Err("x: does not compile".into()),
    });
    assert!(
        matches!(back.as_slice(), [Effect::Load { .. }]),
        "the list is read again: {back:?}"
    );
    assert!(p.rules().iter().all(|r| r.id != "x") || p.status().is_some());
    assert_eq!(p.form().id, "x", "the form keeps what was typed");
    assert!(p.status().unwrap().is_err());
}

#[test]
fn one_re_mask_runs_at_a_time_and_its_answer_is_kept() {
    let mut p = loaded();
    assert_eq!(p.update(Msg::Remask), [Effect::Remask]);
    assert!(p.remasking() && p.remasked().is_none());
    assert!(p.update(Msg::Remask).is_empty(), "one at a time");
    assert!(p.update(Msg::Remasked(Ok("done".into()))).is_empty());
    assert!(!p.remasking());
    assert_eq!(p.remasked(), Some(&Ok("done".to_owned())));
    assert_eq!(p.update(Msg::Remask), [Effect::Remask]);
    assert!(p.remasked().is_none());
}

#[test]
fn a_projects_page_changes_only_its_own_rules_and_names_them() {
    let mut p = loaded();
    let id = RepoId::new();
    let _ = p.update(Msg::Scope(Some(id)));
    let _ = p.update(Msg::Loaded {
        job: 2,
        result: Ok(Listed::clean(builtin_rules(), false)),
    });
    assert!(p.update(Msg::Toggle(1)).is_empty(), "a global rule stays");
    assert!(!p.editable(1));
    for m in [Msg::Id("acme".into()), Msg::Value("acme-[0-9]{4}".into())] {
        let _ = p.update(m);
    }
    let fx = p.update(Msg::Save);
    let [
        Effect::Write {
            base, rules, scope, ..
        },
    ] = fx.as_slice()
    else {
        panic!("{fx:?}")
    };
    assert_eq!(*scope, Some(id));
    assert_eq!(base, &builtin_rules(), "the list it was made from");
    assert_eq!(rules[0].project, Some(project_key(id)), "the project's own");
    assert_eq!(rules[0].scope, Scope::Project);
    let _ = ack(&mut p, &fx);
    assert!(p.own_rule(0) && p.editable(0));
    assert!(p.update(Msg::Down(0)).is_empty(), "not below a global rule");
    let fx = p.update(Msg::Toggle(0));
    assert!(!written(&fx)[0].enabled);
}

#[test]
fn a_change_queued_behind_a_write_is_based_on_that_write() {
    let mut p = loaded();
    let first = p.update(Msg::Toggle(1));
    let mut after = builtin_rules();
    after[1].enabled = false;
    let _ = p.update(Msg::Toggle(2));
    let _ = p.update(Msg::Toggle(3));
    let next = p.update(Msg::Written {
        job: 1,
        result: Ok(Listed::clean(after.clone(), false)),
    });
    assert_eq!(first.len(), 1);
    let [Effect::Write { base, .. }] = next.as_slice() else {
        panic!("{next:?}")
    };
    assert_eq!(base, &after, "the first write's list, not the read");
}

fn with_gateway() -> RulesPage {
    let mut p = loaded();
    let mut allow = Rule::new("allow-1", Match::Pattern("[A-Za-z0-9]{17}".into()));
    allow.action = Action::Allow;
    let mut list = vec![allow];
    list.extend(builtin_rules());
    list.push(Rule::new("db-mask", Match::Secret("db".into())));
    list.push(Rule::new("acme", Match::Pattern("acme-[0-9]{4}".into())));
    let _ = p.update(Msg::Loaded {
        job: 1,
        result: Ok(Listed::clean(list, false)),
    });
    p
}

#[test]
fn gateway_rules_are_drawn_first_and_never_move() {
    let mut p = with_gateway();
    let n = p.rules().len();
    let (secret, acme) = (n - 2, n - 1);
    let vault = p.rules().iter().position(|r| r.id == "vault").unwrap();
    let drawn: Vec<usize> = (0..n).map(|row| p.shown(row)).collect();
    assert_eq!(drawn[..3], [vault, secret, 0], "pinned, then list order");
    assert!(p.pinned(secret) && p.own_rule(secret) && !p.movable(secret));
    assert!(p.movable(acme) && !p.pinned(0));
    assert!(p.update(Msg::Up(secret)).is_empty(), "a pinned rule stays");
    assert!(p.update(Msg::Down(secret)).is_empty());
    let fx = p.update(Msg::Up(acme));
    let list = written(&fx);
    assert_eq!(
        (list[n - 3].id.as_str(), list[n - 2].id.as_str()),
        ("acme", "db-mask")
    );
    assert_eq!(p.shown(1), n - 2, "the secret rule is still drawn second");
    let _ = ack(&mut p, &fx);
    let fx = p.update(Msg::Remove(n - 2));
    assert!(written(&fx).iter().all(|r| r.id != "db-mask"), "removable");
}

#[test]
fn a_refused_stored_rule_is_marked_and_its_removal_clears_the_mark() {
    let mut p = RulesPage::default();
    let _ = p.open();
    let mut bad = Rule::new("db-allow", Match::Secret("ACME_DB".into()));
    bad.action = Action::Allow;
    let mut list = builtin_rules();
    list.push(bad);
    let at = list.len() - 1;
    let fault = mark(&list, at, "a vault value is never an allow");
    let _ = p.update(Msg::Loaded {
        job: 1,
        result: Ok(Listed {
            rules: list.clone(),
            own: false,
            faults: vec![fault.clone()],
        }),
    });
    assert_eq!(p.loaded(), Some(&Ok(())), "the list is shown");
    assert_eq!(p.faults(), [fault]);
    assert_eq!(p.fault(at), Some("a vault value is never an allow"));
    assert_eq!(p.fault(0), None, "a sound rule is not marked");
    assert_eq!(p.fault(at + 1), None);
    let fx = p.update(Msg::Remove(at));
    assert_eq!(written(&fx), &list[..at], "the rule goes, the rest stays");
    let _ = ack(&mut p, &fx);
    assert!(p.faults().is_empty(), "the read-back validates");
}

fn mark(list: &[Rule], ix: usize, reason: &str) -> Mark {
    let rule = list[ix].clone();
    Mark {
        nth: list[..ix].iter().filter(|r| **r == rule).count(),
        error: RuleError {
            id: rule.id.clone(),
            reason: reason.into(),
        },
        rule,
    }
}

fn refused(list: &[Rule], marks: Vec<Mark>) -> RulesPage {
    let mut p = RulesPage::default();
    let _ = p.open();
    let _ = p.update(Msg::Loaded {
        job: 1,
        result: Ok(Listed {
            rules: list.to_vec(),
            own: false,
            faults: marks,
        }),
    });
    p
}

#[test]
fn a_duplicate_id_marks_only_the_later_copy() {
    let first = Rule::new("acme", Match::Pattern("acme-[0-9]{4}".into()));
    let other = Rule::new("acme", Match::Pattern("acme-[a-z]{4}".into()));
    let mut list = vec![first.clone(), other];
    list.extend(builtin_rules());
    let p = refused(&list, vec![mark(&list, 1, "the id is used twice")]);
    assert_eq!(p.fault(0), None, "the sound copy keeps its place");
    assert_eq!(p.fault(1), Some("the id is used twice"));
    let mut same = vec![first.clone(), first];
    same.extend(builtin_rules());
    let p = refused(&same, vec![mark(&same, 1, "the id is used twice")]);
    assert_eq!((p.fault(0), p.fault(1).is_some()), (None, true), "nth copy");
}

#[test]
fn a_refused_built_in_is_restored_as_shipped_keeping_its_switch() {
    let mut list = builtin_rules();
    let vault = list.iter().position(|r| r.id == "vault").unwrap();
    list[vault].action = Action::Allow;
    list[vault].enabled = false;
    let mut p = refused(&list, vec![mark(&list, vault, "never an allow")]);
    assert!(p.restorable(vault));
    assert!(
        !p.restorable(vault + 1),
        "a sound built-in has nothing to restore"
    );
    assert!(p.update(Msg::Remove(vault)).is_empty(), "a built-in stays");
    let fx = p.update(Msg::Restore(vault));
    let mut want = builtin_rules();
    want[vault].enabled = false;
    assert_eq!(written(&fx), want, "the shipped copy, switched off");
    assert!(p.update(Msg::Restore(vault + 1)).is_empty(), "not marked");
    let id = RepoId::new();
    let mut p = refused(&list, vec![mark(&list, vault, "never an allow")]);
    let _ = p.update(Msg::Scope(Some(id)));
    let _ = p.update(Msg::Loaded {
        job: 2,
        result: Ok(Listed {
            rules: list.clone(),
            own: false,
            faults: vec![mark(&list, vault, "never an allow")],
        }),
    });
    assert!(!p.restorable(vault), "a project does not change built-ins");
}
