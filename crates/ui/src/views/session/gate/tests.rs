use mono_core::domain::{RepoId, SessionId};

use super::*;
use crate::theme::Look;

fn run_card() -> Card {
    Card {
        secret: "acme-token".into(),
        action: SecretAction::Run,
        argv: vec!["deploy".into(), "--env".into(), "staging".into()],
        env_var: Some("TOKEN".into()),
        as_file: false,
        shell: None,
        note: "acme deploys".into(),
        scope: Vec::new(),
        session: None,
        repo: None,
    }
}

#[test]
fn a_secret_card_names_the_secret_command_variable_scope_and_deadline() {
    let (p, asker) = asked(Asked::Secret(run_card()));
    let c = card(4, p, false);
    assert_eq!(c.title(), "Run a command with secret acme-token");
    assert_eq!((c.run, c.request_id.as_str()), (4, "gate-1"));
    assert_eq!(c.input, "deploy --env staging");
    assert_eq!(c.description, "acme deploys");
    assert_eq!(
        texts(&c.details),
        [
            "TOKEN gets the value",
            "Scope: every repository",
            "Denied after 20 s without an answer"
        ]
    );
    assert!(c.gate.as_ref().unwrap().own);
    drop(c);
    assert_eq!(asker.join().unwrap(), Decision::Closed, "a dropped card");
}

#[test]
fn a_file_secret_a_reveal_and_another_session_read_so() {
    let session = SessionId::new();
    let file = Card {
        as_file: true,
        session: Some(session),
        ..run_card()
    };
    let (p, asker) = asked(Asked::Secret(file));
    let c = card(1, p, true);
    assert_eq!(
        c.details[0].text,
        "TOKEN gets the path of a private file holding it"
    );
    let tail = session.0.simple().to_string()[24..].to_owned();
    let title = format!("Run a command with secret acme-token, asked by another session …{tail}");
    assert_eq!(c.title(), title);
    let gate = c.gate.unwrap();
    assert!(!gate.own);
    assert_eq!(gate.answer(true), Some(true));
    assert_eq!(asker.join().unwrap(), Decision::Approved);
    let reveal = Card {
        action: SecretAction::Reveal,
        argv: Vec::new(),
        env_var: None,
        ..run_card()
    };
    let (title, input, _, details) = secret(&reveal);
    assert_eq!(title, "Reveal secret acme-token to the agent");
    assert_eq!(input, "The value itself goes to the agent");
    assert_eq!(texts(&details), ["Scope: every repository"]);
}

fn texts(details: &[Detail]) -> Vec<&str> {
    details.iter().map(|d| d.text.as_str()).collect()
}

#[test]
fn an_allowed_shell_is_an_alert_detail_and_the_others_stay_muted() {
    let shell = Card {
        shell: Some("bash".into()),
        env_var: Some(format!("{SHELL_DETAIL}X")),
        ..run_card()
    };
    let (.., details) = secret(&shell);
    let lines: Vec<(&str, Tone)> = details.iter().map(|d| (d.text.as_str(), d.tone)).collect();
    assert_eq!(
        lines,
        [
            ("shell in argv: X gets the value", Tone::Muted),
            ("shell in argv: bash", Tone::Alert),
            ("Scope: every repository", Tone::Muted)
        ],
        "the tone is the field, not the text"
    );
    let (p, asker) = asked(Asked::Secret(shell));
    let c = card(1, p, false);
    let colours: Vec<u32> = c
        .details
        .iter()
        .map(|d| d.tone.colour(Look::DEFAULT))
        .collect();
    let (muted, red) = (crate::theme::TEXT_MUTED, crate::theme::REMOVED);
    assert_eq!(colours, [muted, red, muted, muted], "deadline last");
    drop(c);
    assert_eq!(asker.join().unwrap(), Decision::Closed);
    let (.., plain) = secret(&run_card());
    assert!(plain.iter().all(|d| d.tone == Tone::Muted));
}

#[test]
fn the_scope_is_worded_against_the_asking_repository() {
    let (here, a, b) = (RepoId::new(), RepoId::new(), RepoId::new());
    let worded = |scope: Vec<RepoId>, repo: Option<RepoId>| {
        scope_of(&Card {
            scope,
            repo,
            ..run_card()
        })
    };
    assert_eq!(worded(vec![], Some(here)), "Scope: every repository");
    assert_eq!(worded(vec![here], Some(here)), "Scope: this repository");
    assert_eq!(
        worded(vec![here, a, b], Some(here)),
        "Scope: this and 2 more repositories"
    );
    assert_eq!(worded(vec![a], Some(here)), "Scope: 1 other repository");
    assert_eq!(worded(vec![a, b], None), "Scope: 2 other repositories");
}

#[test]
fn argv_words_keep_their_boundaries_and_hidden_characters_show() {
    let words = |argv: &[&str]| {
        let c = Card {
            argv: argv.iter().map(|w| (*w).to_owned()).collect(),
            ..run_card()
        };
        secret(&c).1
    };
    assert_eq!(words(&["sh", "-c", "a; b"]), "sh -c 'a; b'");
    assert_eq!(words(&["sh", "-c", "a;", "b"]), "sh -c 'a;' b");
    assert_eq!(words(&["echo", "it's", ""]), r"echo 'it'\''s' ''");
    let trojan = words(&["rm", "safe\u{202e}txt.sh", "a\nb"]);
    assert_eq!(trojan, r"rm 'safe\u{202e}txt.sh' 'a\u{a}b'");
}

#[test]
fn an_ended_run_denies_its_card_by_name() {
    let (p, asker) = asked(Asked::Secret(run_card()));
    let gate = card(1, p, false).gate.unwrap();
    gate.end_run();
    assert_eq!(gate.answer(true), None);
    assert_eq!(asker.join().unwrap(), Decision::RunEnded);
}

#[test]
fn deadlines_are_whole_seconds() {
    assert_eq!(
        deadline(Duration::from_secs(60)),
        "Denied after 60 s without an answer"
    );
}

#[test]
fn a_post_card_shows_the_exact_message_and_where_it_goes_and_allow_sends_it() {
    let post = PostCard {
        service: "Slack".into(),
        place: "channel C024BE91L, reply in the thread of 1733900000.000100".into(),
        text: "Done: read only on analytics".into(),
        session: None,
    };
    let (p, asker) = asked(Asked::Post(post));
    let c = card(2, p, false);
    assert_eq!(c.title(), "Post to Slack as you");
    assert_eq!(c.input, "Done: read only on analytics");
    assert_eq!(c.description, POST_NOTE);
    assert_eq!(
        texts(&c.details),
        [
            "Where: channel C024BE91L, reply in the thread of 1733900000.000100",
            "Denied after 20 s without an answer"
        ]
    );
    assert_eq!(c.gate.as_ref().unwrap().answer(true), Some(true));
    assert_eq!(asker.join().unwrap(), Decision::Approved);
}
