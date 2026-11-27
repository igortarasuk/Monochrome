use zeroize::Zeroizing;

use super::*;

const M8: &str = "********";
const M32: &str = "********************************";
const VALUE: &str = "hunter2fake20261q";

fn rule(id: &str, m: Match, action: Action) -> Rule {
    let mut r = Rule::new(id, m);
    r.action = action;
    r
}

fn wide_allow() -> Rule {
    rule(
        "allow-1",
        Match::Pattern("[A-Za-z0-9]{17}".into()),
        Action::Allow,
    )
}

fn vault() -> Vec<Named> {
    vec![("db".to_owned(), Zeroizing::new(VALUE.to_owned()))]
}

#[test]
fn a_vault_value_is_masked_behind_an_allow_placed_first() {
    let list = [
        wide_allow(),
        Rule::new("vault", Match::Vault),
        rule("rel", Match::Pattern("release\\w*".into()), Action::Mask),
    ];
    let rules = Rules::compile(&list, &vault()).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply(&format!("a {VALUE} b release2branch01x"), &Ctx::wire());
    assert_eq!(out.text, format!("a {M32} b release2branch01x"));
    let names: Vec<(&str, Action)> = out
        .hits
        .iter()
        .map(|h| (h.rule.as_str(), h.action))
        .collect();
    assert_eq!(names, [("vault", Action::Mask), ("allow-1", Action::Allow)]);
}

#[test]
fn a_secret_rule_behind_an_allow_still_masks_and_denies() {
    let list = [
        wide_allow(),
        rule("db-deny", Match::Secret("db".into()), Action::Deny),
    ];
    let rules = Rules::compile(&list, &vault()).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply(&format!("x {VALUE}"), &Ctx::wire());
    assert_eq!(out.text, format!("x {M32}"));
    assert_eq!(out.denied.as_deref(), Some("db-deny"));
}

#[test]
fn gateway_rules_are_vault_and_secret_matches_only() {
    assert!(Rule::new("vault", Match::Vault).is_gateway());
    assert!(Rule::new("s", Match::Secret("db".into())).is_gateway());
    for m in [
        Match::Builtin,
        Match::Pattern("x".into()),
        Match::Literal("acme-token-1".into()),
        Match::Plain("acme".into()),
    ] {
        assert!(!Rule::new("x", m).is_gateway());
    }
}

#[test]
fn a_deny_joining_a_vault_span_still_names_it_for_the_refusal() {
    let list = [
        rule("no-db", Match::Literal(VALUE.into()), Action::Deny),
        Rule::new("vault", Match::Vault),
    ];
    let rules = Rules::compile(&list, &vault()).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply(&format!("x {VALUE}"), &Ctx::wire());
    assert_eq!(out.denied.as_deref(), Some("no-db"));
    assert_eq!(out.hits.len(), 1, "{:?}", out.hits);
    assert_eq!(
        (out.hits[0].rule.as_str(), out.hits[0].action),
        ("no-db", Action::Deny)
    );
}

#[test]
fn an_allow_keeps_ruling_inside_its_own_tier() {
    let list = [
        rule("ok", Match::Pattern("ghp_test".into()), Action::Allow),
        rule("p", Match::Pattern("ghp_[a-z]+".into()), Action::Mask),
    ];
    let rules = Rules::compile(&list, &[]).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply("a ghp_test b ghp_real", &Ctx::wire());
    assert_eq!(out.text, format!("a ghp_test b {M8}"));
}

#[test]
fn the_builtin_redaction_is_unchanged_by_the_tiers() {
    let text = "token=abc123 and AKIAIOSFODNN7EXAMPLE at https://bob:pw@example.com";
    let want = format!("token={M8} and {M32} at https://bob:{M8}@example.com");
    assert_eq!(crate::redact::redact_text(text), want);
    let hits = Rules::builtin().apply(text, &Ctx::archive()).hits;
    let names: Vec<&str> = hits.iter().map(|h| h.rule.as_str()).collect();
    assert_eq!(names, ["assign", "aws-key", "url-userinfo"]);
}

fn session(id: &str, m: Match, action: Action) -> Rule {
    let mut r = rule(id, m, action);
    r.scope = Scope::Session;
    r
}

#[test]
fn a_composer_literal_is_masked_behind_a_session_allow() {
    let list = [
        session(
            "allow-session-1",
            Match::Pattern("[A-Za-z0-9]{17}".into()),
            Action::Allow,
        ),
        session("composer-c1", Match::Literal(VALUE.into()), Action::Mask),
    ];
    let rules = Rules::compile(&list, &[]).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply(&format!("x {VALUE}"), &Ctx::wire());
    assert_eq!(out.text, format!("x {M32}"));
    assert!(list[1].is_gateway() && !list[0].is_gateway());
    let plain = session("env-URL", Match::Plain(VALUE.into()), Action::Mask);
    assert!(!plain.is_gateway(), "a public env value is no vault value");
    let stored = rule("lit", Match::Literal(VALUE.into()), Action::Mask);
    assert!(!stored.is_gateway(), "only a session literal");
}

#[test]
fn an_allow_is_refused_on_vault_and_secret_matches() {
    for m in [Match::Secret("db".into()), Match::Vault] {
        let id = if m == Match::Vault { "vault" } else { "s" };
        let r = rule(id, m, Action::Allow);
        assert!(
            check_one(&r).is_err_and(|e| e.reason.contains("allow")),
            "{id}"
        );
        assert!(!r.is_gateway());
    }
    let lit = session("l", Match::Literal(VALUE.into()), Action::Allow);
    assert!(!lit.is_gateway(), "a session allow stays in tier 1");
}

#[test]
fn a_deny_below_the_vault_names_the_joined_span_it_refuses() {
    let list = [
        Rule::new("vault", Match::Vault),
        rule("no-db", Match::Pattern("x hunter2".into()), Action::Deny),
    ];
    let rules = Rules::compile(&list, &vault()).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply(&format!("x {VALUE}"), &Ctx::wire());
    assert_eq!(out.denied.as_deref(), Some("no-db"));
    assert_eq!(out.hits.len(), 1, "{:?}", out.hits);
    assert_eq!(
        (out.hits[0].rule.as_str(), out.hits[0].action),
        ("no-db", Action::Deny)
    );
}

#[test]
fn an_allow_partly_over_a_vault_value_is_refused() {
    let list = [
        rule("ok", Match::Pattern("b hunter2".into()), Action::Allow),
        Rule::new("vault", Match::Vault),
    ];
    let rules = Rules::compile(&list, &vault()).unwrap_or_else(|e| panic!("{e}"));
    let out = rules.apply(&format!("b {VALUE}"), &Ctx::wire());
    assert_eq!(out.text, format!("b {M32}"));
}

#[test]
fn faults_mark_every_bad_rule_and_validate_refuses_the_first() {
    let mut list = builtin_rules();
    list.insert(
        0,
        rule("db-allow", Match::Secret("db".into()), Action::Allow),
    );
    list.push(rule("p", Match::Pattern("(".into()), Action::Mask));
    list.push(rule("p", Match::Pattern("ok".into()), Action::Mask));
    let found = faults(&list);
    let at: Vec<(usize, &str)> = found.iter().map(|(ix, f)| (*ix, f.id.as_str())).collect();
    let n = list.len();
    assert_eq!(at, [(0, "db-allow"), (n - 2, "p"), (n - 1, "p")]);
    assert!(found[0].1.reason.contains("allow"), "{}", found[0].1);
    assert!(found[2].1.reason.contains("twice"), "{}", found[2].1);
    assert_eq!(validate(&list), Err(found[0].1.clone()));
    assert!(faults(&builtin_rules()).is_empty());
    let without: Vec<Rule> = builtin_rules().into_iter().skip(1).collect();
    assert!(
        faults(&without).is_empty(),
        "a missing built-in is list-level"
    );
    assert!(validate(&without).is_err());
}

#[test]
fn a_refused_list_may_only_be_replaced_by_one_with_fewer_faults() {
    let allow = |id: &str| rule(id, Match::Secret(id.to_uppercase()), Action::Allow);
    let mut two = builtin_rules();
    two.insert(0, allow("a"));
    two.insert(1, allow("b"));
    let one = two[1..].to_vec();
    assert_eq!(shrinks(&two, &one), Ok(()), "one fault goes");
    assert_eq!(shrinks(&one, &builtin_rules()), Ok(()), "the last goes");
    assert_eq!(shrinks(&builtin_rules(), &builtin_rules()), Ok(()));
    let same = shrinks(&two, &two).unwrap_err();
    assert!(same.reason.contains("marked rule first"), "{same}");
    let mut toggled = two.clone();
    toggled[0].enabled = false;
    assert!(shrinks(&two, &toggled).is_err(), "the faults are the same");
    let mut swapped = one.clone();
    swapped.insert(0, allow("c"));
    assert_eq!(shrinks(&two, &swapped).unwrap_err().id, "c", "a new fault");
    let mut fixed = two.clone();
    fixed[0].action = Action::Mask;
    assert_eq!(shrinks(&two, &fixed), Ok(()), "fixed in place");
    let no_vault: Vec<Rule> = one.iter().filter(|r| r.id != "vault").cloned().collect();
    assert_eq!(shrinks(&two, &no_vault).unwrap_err().id, "vault");
    let bad = vec![rule("x", Match::Pattern("(".into()), Action::Mask)];
    assert!(
        shrinks(&builtin_rules(), &bad).is_err(),
        "a sound list stays strict"
    );
}

#[test]
fn only_rules_that_know_a_value_teach_every_form() {
    use crate::redact::memory::Teach;
    let teaches = |id: &str, m: Match| Rule::new(id, m).teaches();
    let strong = Some(Teach::Strong);
    assert_eq!(teaches("vault", Match::Vault), strong);
    assert_eq!(teaches("s", Match::Secret("db".into())), strong);
    assert_eq!(teaches("l", Match::Literal("Zz9-fake".into())), strong);
    assert_eq!(teaches("p", Match::Pattern("x".into())), strong);
    assert_eq!(teaches("e", Match::Plain("acme".into())), None);
    let entropy = Match::Entropy {
        threshold: 4.0,
        min_len: 8,
        globs: Vec::new(),
    };
    assert_eq!(teaches("h", entropy), Some(Teach::Guess));
    let guesses = [
        "file-values",
        "pass-arg",
        "assign",
        "long-word",
        "password-like",
        "gitleaks:generic-api-key",
    ];
    for id in builtin::all_ids().iter().filter(|id| *id != "vault") {
        let want = if id.starts_with("allow-") {
            None
        } else if guesses.contains(&id.as_str()) {
            Some(Teach::Guess)
        } else {
            Some(Teach::Strong)
        };
        assert_eq!(teaches(id, Match::Builtin), want, "{id}");
    }
}

#[test]
fn a_guarded_span_keeps_out_of_structural_values() {
    let keep = [(5, 10), (8, 12), (20, 25)];
    assert_eq!(
        guarded(&keep, 0, 30, None, false),
        [(0, 5), (12, 20), (25, 30)]
    );
    assert!(guarded(&keep, 6, 9, Some(Form::Exact), false).is_empty());
    assert_eq!(guarded(&keep, 13, 15, None, false), [(13, 15)]);
    let window = Some(Form::Window);
    assert!(guarded(&keep, 6, 9, window, true).is_empty());
    assert_eq!(guarded(&keep, 6, 9, Some(Form::Exact), true), [(6, 9)]);
    assert_eq!(guarded(&keep, 0, 9, window, true), [(0, 9)]);
}

const RECORD: &str = include_str!("../../../../../tests/fixtures/redact/home-path-record.txt");

fn homed(home: &str) -> Rules {
    Rules::compile(&builtin_rules(), &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .with_home(&Home::new(home))
}

#[test]
fn the_home_folder_of_a_live_record_becomes_a_tilde_on_both_surfaces() {
    let rules = homed("/Users/acme");
    for ctx in [Ctx::wire(), Ctx::archive()] {
        let out = rules.apply(RECORD, &ctx);
        assert!(!out.text.contains("/Users/acme"), "{}", out.text);
        assert!(
            out.text.contains("under ~/.claude-work/projects/"),
            "{}",
            out.text
        );
        assert!(
            out.text.ends_with("set it to ~/.claude-work.\n"),
            "{}",
            out.text
        );
        let homes: Vec<&Hit> = out.hits.iter().filter(|h| h.rule == HOME_RULE).collect();
        assert_eq!(homes.len(), 2);
        assert!(homes.iter().all(|h| h.len == 1 && h.class == 1));
        assert!(out.changed());
    }
    assert_eq!(
        rules.home().mask(RECORD),
        rules.apply(RECORD, &Ctx::archive()).text
    );
}

#[test]
fn only_the_home_folder_itself_is_a_home() {
    let home = Home::new("/home/acme/");
    assert_eq!(home.path(), Some("/home/acme"));
    let cases = [
        ("/home/acme", "~"),
        ("cd /home/acme/x", "cd ~/x"),
        ("\"/home/acme\"", "\"~\""),
        ("file:///home/acme/a.rs", "file://~/a.rs"),
        ("it lives in /home/acme.", "it lives in ~."),
        ("HOME=/home/acme:", "HOME=~:"),
        ("/home/acme2/x", "/home/acme2/x"),
        ("/home/acme-old/x", "/home/acme-old/x"),
        ("/home/acme.bak/x", "/home/acme.bak/x"),
        ("/srv/home/acme/x", "/srv/home/acme/x"),
        ("backup/home/acme", "backup/home/acme"),
    ];
    for (text, want) in cases {
        assert_eq!(home.mask(text), want, "{text}");
    }
    for unusable in ["", "/", "//", "home/acme"] {
        assert_eq!(Home::new(unusable), Home::default(), "{unusable:?}");
        assert_eq!(Home::new(unusable).mask("/home/acme/x"), "/home/acme/x");
    }
}

#[test]
fn a_secret_over_the_home_folder_stays_stars() {
    let list = [rule(
        "tok",
        Match::Pattern("/home/acme/tok[0-9]+".into()),
        Action::Mask,
    )];
    let rules = Rules::compile(&list, &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .with_home(&Home::new("/home/acme"));
    let out = rules.apply("a /home/acme/tok123 b /home/acme/c", &Ctx::wire());
    assert_eq!(out.text, format!("a {} b ~/c", "*".repeat(32)));
    let rules: Vec<&str> = out.hits.iter().map(|h| h.rule.as_str()).collect();
    assert_eq!(rules, ["tok", HOME_RULE]);
}

#[test]
fn an_allow_over_the_home_folder_keeps_it() {
    let list = [rule(
        "mine",
        Match::Pattern("/home/acme/keep".into()),
        Action::Allow,
    )];
    let rules = Rules::compile(&list, &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .with_home(&Home::new("/home/acme"));
    let out = rules.apply("/home/acme/keep /home/acme/x", &Ctx::wire());
    assert_eq!(out.text, "/home/acme/keep ~/x");
}

#[test]
fn the_session_folders_keep_their_home_and_the_home_teaches_nothing() {
    let project = "/home/acme/Personal/shop";
    let cwd = "/home/acme/Personal/shop/.monochrome-worktrees/eng-1-q2w7zx99";
    let rules = homed("/home/acme")
        .protecting(&[project.into(), cwd.into()])
        .remembering();
    let text = format!("cd {cwd} && cat {project}/src/a.rs /home/acme/.claude-work/projects/x.md");
    let out = rules.apply(&text, &Ctx::wire());
    let want = format!("cd {cwd} && cat {project}/src/a.rs ~/.claude-work/projects/x.md");
    assert_eq!(out.text, want);
    assert_eq!(rules.remembered(), 0);
    assert_eq!(rules.apply("/home/acme", &Ctx::archive()).text, "~");
}

#[test]
fn rules_without_a_home_leave_home_paths_alone() {
    let out = Rules::builtin().apply(RECORD, &Ctx::wire());
    assert!(out.text.contains("/Users/acme/.claude-work"));
    assert!(out.hits.iter().all(|h| h.rule != HOME_RULE));
    assert_eq!(Rules::builtin().home(), &Home::default());
}
