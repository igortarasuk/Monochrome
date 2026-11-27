use super::*;
use crate::redact::encode;
use crate::redact::{Ctx, MEMORY_RULE, Match, Rule, Rules, builtin_rules};

fn session() -> Rules {
    Rules::compile(&builtin_rules(), &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering()
}

fn taught_in_bash(pattern: &str) -> Rules {
    let mut q = Rule::new("q", Match::Pattern(pattern.into()));
    q.tool = Some("Bash".into());
    let mut list = builtin_rules();
    list.insert(0, q);
    Rules::compile(&list, &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering()
}

fn bash() -> Ctx<'static> {
    Ctx {
        tool: Some("Bash"),
        ..Ctx::wire()
    }
}

#[test]
fn only_long_mixed_values_are_memorable() {
    let s = Teach::Strong;
    assert!(memorable("hunter22", s));
    assert!(!memorable("hunter", s));
    assert!(!memorable("abcdefghij", s));
    assert!(!memorable("********", s));
    assert!(memorable("eu-west-1", Teach::Vault));
    assert!(
        !memorable("Xq7&kLm2pP", Teach::Guess),
        "a guess never teaches"
    );
    let body = "Ab1+".repeat(100);
    assert!(!memorable(&body, Teach::Strong), "a key body is not kept");
}

#[test]
fn a_value_masked_once_is_masked_everywhere_after_and_in_the_same_text() {
    let r = taught_in_bash("qmzrkxtw[0-9a-z]+");
    let secret = "qmzrkxtw4plovezu";
    let b64 = encode::base64(secret.as_bytes());
    let first = format!("echo {secret} first, then base64 {}", b64.as_str());
    let out = r.apply(&first, &bash());
    assert!(!out.text.contains("kxtw"), "{}", out.text);
    assert!(out.hits.iter().any(|h| h.rule == MEMORY_RULE));
    assert_eq!(r.remembered(), 1);
    let later = format!(
        "the word {secret} alone, and its base64 {}",
        encode::base64(secret.as_bytes()).as_str()
    );
    let out = r.apply(&later, &Ctx::archive());
    assert!(
        !out.text.contains("kxtw") && !out.text.contains(&encode::base64(secret.as_bytes())[..8]),
        "{}",
        out.text
    );
    let plain = Rules::builtin().apply(&format!("word {secret}"), &Ctx::wire());
    assert!(plain.text.contains("kxtw"));
    assert_eq!(Rules::builtin().memory_generation(), 0);
}

#[test]
fn recompiled_rules_adopt_what_the_old_ones_remembered() {
    let old = taught_in_bash("hunter22x");
    let _ = old.apply("password=hunter22x", &bash());
    let new = session().adopt(&old);
    assert_eq!(new.remembered(), 1);
    assert!(
        !new.apply("say hunter22x", &Ctx::wire())
            .text
            .contains("hunter22x")
    );
    let none = Rules::compile(&[], &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .adopt(&old);
    assert_eq!(none.remembered(), 0);
}

#[test]
fn a_long_text_is_decided_once_per_memory_generation() {
    let r = taught_in_bash("abc12345[a-z]+|Other9999[a-z]+");
    let text = format!("{} token=abc12345xyz", "plain words ".repeat(40));
    let a = r.find(&text, &Ctx::wire());
    let g0 = r.memory_generation();
    assert_eq!(r.cached(), 1);
    assert_eq!(r.find(&text, &Ctx::wire()), a);
    assert_eq!(r.memory_generation(), g0);
    let _ = r.find(&text, &Ctx::archive());
    assert_eq!(r.cached(), 2);
    let _ = r.apply("password=Other9999value", &bash());
    let mut c = Cache::default();
    let k = key("x", &Ctx::wire());
    c.put(k, 1, &a);
    assert_eq!(c.get(&k, 1), Some(a.clone()));
    assert_eq!(c.get(&k, 2), None);
    assert_eq!(c.len(), 0);
    assert_ne!(key("x", &Ctx::wire()), key("x", &Ctx::archive()));
}

#[test]
fn memory_finds_on_char_boundaries_only_and_absorbs() {
    let mut m = Memory::default();
    assert!(m.find("anything", false).is_empty());
    assert!(m.learn("Zz9-secret", Teach::Strong));
    assert!(!m.learn("Zz9-secret", Teach::Strong));
    assert_eq!(m.find("a Zz9-secret b", false), [(2, 12, Form::Exact)]);
    let mut n = Memory::default();
    n.absorb(&m);
    assert_eq!((n.len(), n.generation), (1, 1));
    n.absorb(&m);
    assert_eq!(n.generation, 1);
}

#[test]
fn a_value_the_vault_taught_is_masked_reversed_and_upper_case_after() {
    use zeroize::Zeroizing;
    let secret = "qmzrkxtw4plovezu";
    let values = [("db".to_owned(), Zeroizing::new(secret.to_owned()))];
    let old = Rules::compile(&builtin_rules(), &values)
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering();
    let _ = old.apply(&format!("password={secret}"), &Ctx::wire());
    let r = session().adopt(&old);
    let reversed: String = secret.chars().rev().collect();
    let text = format!("rev {reversed} up {}", secret.to_ascii_uppercase());
    let out = r.apply(&text, &Ctx::wire());
    assert!(
        !out.text.contains("zevolp") && !out.text.contains("KXTW"),
        "{}",
        out.text
    );
    let names: Vec<&str> = out.hits.iter().map(|h| h.rule.as_str()).collect();
    assert_eq!(names, ["known-value:reversed", "known-value:case"]);
}

#[test]
fn a_value_the_vault_taught_beats_an_allow_and_a_masked_one_yields() {
    use crate::redact::{Action, Match, Rule};
    use zeroize::Zeroizing;
    let taught = "hunter2-fake-2026";
    let masked = "Quartz9-fake-777";
    let values = [("db".to_owned(), Zeroizing::new(taught.to_owned()))];
    let first = [
        Rule::new("vault", Match::Vault),
        Rule::new("q", Match::Pattern("Quartz9-[a-z0-9-]+".into())),
    ];
    let old = Rules::compile(&first, &values)
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering();
    let _ = old.apply(&format!("{taught} {masked}"), &Ctx::wire());
    assert_eq!(old.remembered(), 2);
    let mut allow = Rule::new("ok", Match::Pattern("[A-Za-z0-9-]{16,17}".into()));
    allow.action = Action::Allow;
    let new = Rules::compile(&[allow, Rule::new("vault", Match::Vault)], &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering()
        .adopt(&old);
    let out = new.apply(&format!("a {taught} b {masked}"), &Ctx::wire());
    assert_eq!(out.text, format!("a {} b {masked}", "*".repeat(32)));
    assert_eq!(out.hits[0].rule, MEMORY_RULE);
}

#[test]
fn a_masked_value_the_vault_names_later_is_upgraded() {
    let mut m = Memory::default();
    assert!(m.learn("Zz9-secret", Teach::Strong));
    assert!(m.find("Zz9-secret", true).is_empty());
    assert!(
        !m.learn("Zz9-secret", Teach::Guess),
        "a guess never teaches"
    );
    assert!(!m.learn("Zz9-secret", Teach::Strong), "never down");
    assert!(m.learn("Zz9-secret", Teach::Vault));
    assert!(!m.learn("Zz9-secret", Teach::Vault));
    assert_eq!(m.find("Zz9-secret", true), [(0, 10, Form::Exact)]);
    assert!(m.find("Zz9-secret", false).is_empty());
    assert_eq!((m.len(), m.generation), (1, 2));
    let mut n = Memory::default();
    assert!(n.learn("Zz9-secret", Teach::Strong));
    n.absorb(&m);
    assert_eq!(n.find("Zz9-secret", true), [(0, 10, Form::Exact)]);
}

#[test]
fn a_vault_value_inside_an_earlier_mask_is_still_the_vaults() {
    use crate::redact::{Action, Match, Rule};
    use zeroize::Zeroizing;
    let value = "hunter2-fake-2026";
    let values = [("db".to_owned(), Zeroizing::new(value.to_owned()))];
    let first = [
        Rule::new("p", Match::Pattern("hunter2-fake-\\d+".into())),
        Rule::new("vault", Match::Vault),
    ];
    let old = Rules::compile(&first, &values)
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering();
    let _ = old.apply(value, &Ctx::wire());
    let mut allow = Rule::new("ok", Match::Pattern("[a-z0-9-]{17}".into()));
    allow.action = Action::Allow;
    let new = Rules::compile(&[allow], &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering()
        .adopt(&old);
    assert_eq!(new.apply(value, &Ctx::wire()).text, "*".repeat(32));
}

#[test]
fn a_guessed_value_is_masked_where_found_and_never_remembered() {
    let r = session();
    let value = "Fake7Zq-acme-2026";
    let out = r.apply(&format!("password={value}"), &Ctx::wire());
    assert!(!out.text.contains("Fake7Zq"), "{}", out.text);
    assert_eq!(r.remembered(), 0);
    let later = format!("echo {value}");
    assert_eq!(r.apply(&later, &Ctx::wire()).text, later);
}

#[test]
fn a_strong_value_is_remembered_in_every_form() {
    let r = taught_in_bash("fake9tok4acme7x[0-9]+");
    let value = "fake9tok4acme7x2026";
    let _ = r.apply(&format!("echo {value}"), &bash());
    assert_eq!(r.remembered(), 1);
    let out = r.apply("got zz9tok4acmezz", &Ctx::wire());
    assert!(!out.text.contains("9tok4acm"), "{}", out.text);
    assert_eq!(out.hits[0].rule, "known-value:window");
    let upper = value.to_ascii_uppercase();
    assert!(!r.apply(&upper, &Ctx::wire()).text.contains(&upper));
    let path = "/home/dev/.monochrome-worktrees/zz9tok4acmezz";
    let kept = taught_in_bash("fake9tok4acme7x[0-9]+").protecting(&[path.into()]);
    let _ = kept.apply(&format!("echo {value}"), &bash());
    assert_eq!(kept.apply(path, &Ctx::wire()).text, path);
}

#[test]
fn a_vault_value_window_is_still_masked() {
    use zeroize::Zeroizing;
    let value = "fake9tok4acme7x2026";
    let values = [("db".to_owned(), Zeroizing::new(value.to_owned()))];
    let old = Rules::compile(&builtin_rules(), &values)
        .unwrap_or_else(|e| panic!("{e}"))
        .remembering();
    let _ = old.apply(value, &Ctx::wire());
    let r = session().adopt(&old);
    let out = r.apply("got zz9tok4acmezz", &Ctx::wire());
    assert!(!out.text.contains("9tok4acm"), "{}", out.text);
    assert_eq!(out.hits[0].rule, "known-value:window");
}

#[test]
fn the_session_paths_and_ids_survive_rules_that_hit_inside_them() {
    let worktree = "/home/dev/.monochrome-worktrees/eng-1-q2w7zx99";
    let runtime = "/run/user/1000/monochrome-sessions/0f3c9a1e-fake-4c2d";
    let r = taught_in_bash("q2w7zx99|9a1e-fake").protecting(&[
        worktree.into(),
        runtime.into(),
        "short".into(),
    ]);
    let text = format!("cd {worktree} && ls {runtime}/bin && echo q2w7zx99");
    let out = r.apply(&text, &bash());
    let want = format!("cd {worktree} && ls {runtime}/bin && echo ********");
    assert_eq!(out.text, want);
    assert_eq!(r.remembered(), 1);
    let wide = taught_in_bash("password=[^ ]+").protecting(&[worktree.into()]);
    let out = wide.apply(&format!("password={worktree}/Zz9x"), &bash());
    let (head, tail) = ("*".repeat(16), "*".repeat(8));
    assert_eq!(out.text, format!("{head}{worktree}{tail}"));
}

#[test]
fn an_exact_vault_value_masks_even_inside_a_session_path() {
    use zeroize::Zeroizing;
    let value = "fake9tok4acme7x2026";
    let values = [("db".to_owned(), Zeroizing::new(value.to_owned()))];
    let path = format!("/home/dev/.monochrome-worktrees/{value}");
    let window = "/home/dev/.monochrome-worktrees/zz9tok4acmezz".to_owned();
    let r = Rules::compile(&builtin_rules(), &values)
        .unwrap_or_else(|e| panic!("{e}"))
        .protecting(&[path.clone(), window.clone()]);
    let out = r.apply(&path, &Ctx::wire());
    assert!(!out.text.contains(value), "{}", out.text);
    assert_eq!(r.apply(&window, &Ctx::wire()).text, window);
}

#[test]
fn a_protected_value_counts_only_as_a_whole_word() {
    let slot = "0a0b0c0d";
    let root = "/srv/acme-widgets";
    let r = session().protecting(&[slot.into(), root.into()]);
    for secret in ["acme-widgets-Pr0d!x", "x0a0b0c0dQz9-fake"] {
        let out = r.apply(&format!("DB_PASSWORD={secret}"), &Ctx::wire());
        assert_eq!(
            out.text,
            format!("DB_PASSWORD={}", "*".repeat(32)),
            "{secret}"
        );
    }
    let path = format!("{root}/.monochrome-worktrees/{slot}/src");
    assert_eq!(r.apply(&path, &Ctx::wire()).text, path);
    assert!(bounded_ok());
}

fn bounded_ok() -> bool {
    let r = Rules::compile(&[Rule::new("q", Match::Pattern("Zq9[a-z]+".into()))], &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .protecting(&["Zq9slotid".into()]);
    let whole = r.apply("at Zq9slotid.", &Ctx::wire()).text == "at Zq9slotid.";
    let inside = r.apply("at xZq9slotid", &Ctx::wire()).text != "at xZq9slotid";
    whole && inside
}

#[test]
fn a_guess_never_teaches_an_api_id_or_uuid() {
    let ids = [
        "toolu_01AcmeBash0000000000001",
        "srvtoolu_01AcmeSearch000000000001",
        "msg_01AcmeMessage000000000001",
        "req_011CAcmeRequest00000000001",
        "123e4567-e89b-12d3-a456-426614174000",
    ];
    for id in ids {
        let rules = session();
        let archived = format!("{{\"tool_use_id\":\"{id}\",\"uuid\":\"{id}\"}} {id}");
        let _ = rules.apply(&archived, &Ctx::archive());
        let wire = format!(r#"{{"tool_use_ids":["{id}"]}}"#);
        let out = rules.apply(&wire, &Ctx::wire());
        assert_eq!(out.text, wire, "{id} was taught: {:?}", out.hits);
        assert_eq!(rules.memory_generation(), 0, "{id} remembered");
    }
}

#[test]
fn a_guess_masks_where_it_found_a_value_and_memory_never_spreads_it() {
    let rules = session();
    let read = Ctx {
        tool: Some("Read"),
        path: Some("group_vars/all/vault.yaml"),
        ..Ctx::wire()
    };
    let file = "proxy_name: \"zbx-an23-po32\"\ndb_password: \"Xq7kLm2pP9wR\"\n";
    let out = rules.apply(file, &read);
    assert!(
        !out.text.contains("zbx-an23-po32"),
        "file-values still masks the file"
    );
    assert!(!out.text.contains("Xq7kLm2pP9wR"));
    let cmd = "tsh ssh zbx-an23-po32.acme.dev 'docker logs app'; echo Xq7kLm2pP9wR";
    let later = rules.apply(cmd, &bash());
    assert!(
        later.text.contains("zbx-an23-po32.acme.dev"),
        "{}",
        later.text
    );
    assert!(
        later.hits.iter().all(|h| h.rule != MEMORY_RULE),
        "nothing a guess found is learned: {:?}",
        later.hits
    );
    assert_eq!(rules.remembered(), 0);
}

#[test]
fn hosts_addresses_and_paths_stay_visible_and_a_password_beside_them_does_not() {
    let read = Ctx {
        tool: Some("Read"),
        path: Some("group_vars/all/vault.yaml"),
        ..Ctx::wire()
    };
    let file = concat!(
        "proxy_hostname: \"zbx-an23-po32\"\n",
        "proxy_host_ip: \"10.20.30.40\"\n",
        "admin_email: ops@acme.dev\n",
        "db_host_password: \"Zq9mXv2Lp7Rk\"\n",
        "db_password: \"Xq7kLm2pP9wR\"\n",
    );
    let cmds = [
        "tsh ssh zbx-an23-po32.acme.dev 'docker logs app'",
        "cd ~/Work/zabbix-prod/roles/db && ls",
    ];
    let creds = "git clone https://user:Tok3nAbc9Zq@git.acme.dev/x.git";
    let mut early = builtin_rules();
    let allows: Vec<Rule> = early
        .iter()
        .filter(|r| r.action == crate::redact::Action::Allow)
        .cloned()
        .collect();
    early.retain(|r| r.action != crate::redact::Action::Allow);
    for (k, r) in allows.into_iter().enumerate() {
        early.insert(k, r);
    }
    for list in [builtin_rules(), early] {
        let rules = Rules::compile(&list, &[])
            .unwrap_or_else(|e| panic!("{e}"))
            .remembering();
        let out = rules.apply(file, &read).text;
        for kept in ["zbx-an23-po32", "10.20.30.40", "ops@acme.dev"] {
            assert!(out.contains(kept), "{kept}: {out}");
        }
        for gone in ["Zq9mXv2Lp7Rk", "Xq7kLm2pP9wR"] {
            assert!(!out.contains(gone), "{gone}: {out}");
        }
        for cmd in cmds {
            assert_eq!(rules.apply(cmd, &bash()).text, cmd);
        }
        let out = rules.apply(creds, &bash()).text;
        assert!(
            !out.contains("Tok3nAbc9Zq"),
            "an allow never opens a credential: {out}"
        );
        assert!(out.contains("git.acme.dev"), "{out}");
    }
}
