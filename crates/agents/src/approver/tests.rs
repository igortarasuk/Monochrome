use mono_core::domain::SecretAction;

use super::*;

const LONG: Duration = Duration::from_secs(10);

fn card(session: Option<SessionId>) -> Card {
    Card {
        secret: "acme-token".into(),
        action: SecretAction::Run,
        argv: vec!["deploy".into()],
        env_var: Some("TOKEN".into()),
        as_file: false,
        shell: None,
        note: "acme deploys".into(),
        scope: Vec::new(),
        session,
        repo: None,
    }
}

fn reader(mut inbox: Inbox, answer: fn(Pending)) -> std::thread::JoinHandle<Inbox> {
    std::thread::spawn(move || {
        if let Some(Note::Asked(p)) = inbox.blocking_recv() {
            answer(*p);
        }
        inbox
    })
}

#[test]
fn each_answer_reaches_the_waiting_asker() {
    let (approver, mut inbox) = Approver::new();
    let cases: [(fn(Pending), Decision); 4] = [
        (|p| assert!(p.answer(true), "delivered"), Decision::Approved),
        (|p| assert!(p.answer(false), "delivered"), Decision::Refused),
        (Pending::unshown, Decision::Unshown),
        (Pending::end_run, Decision::RunEnded),
    ];
    for (answer, want) in cases {
        let t = reader(inbox, answer);
        assert_eq!(ApprovalSink::ask(&approver, &card(None), LONG), want);
        inbox = t.join().unwrap();
    }
}

#[test]
fn silence_times_out_and_closes_the_card_in_the_inbox() {
    let (approver, mut inbox) = Approver::new();
    let short = Duration::from_millis(30);
    assert_eq!(
        ApprovalSink::ask(&approver, &card(None), short),
        Decision::TimedOut
    );
    let Some(Note::Asked(p)) = inbox.blocking_recv() else {
        panic!("the card came first");
    };
    assert_eq!((p.timeout, &p.asked), (short, &Asked::Secret(card(None))));
    let id = p.id;
    assert!(matches!(inbox.blocking_recv(), Some(Note::Closed(c)) if c == id));
    assert!(!p.answer(true), "a late answer reaches nobody");
}

#[test]
fn a_dropped_card_is_closed_and_a_dropped_inbox_is_unavailable() {
    let (approver, inbox) = Approver::new();
    let t = reader(inbox, drop);
    assert_eq!(
        ApprovalSink::ask(&approver, &card(None), LONG),
        Decision::Closed
    );
    drop(t.join().unwrap());
    assert_eq!(
        ApprovalSink::ask(&approver, &card(None), LONG),
        Decision::Unavailable
    );
}

#[test]
fn the_asking_session_is_read_from_either_card() {
    let id = SessionId::new();
    assert_eq!(Asked::Secret(card(Some(id))).session(), Some(id));
}
