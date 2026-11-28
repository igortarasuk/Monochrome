use crate::wiring::Trust;
use std::sync::Arc;

use mono_agents::audit::{AuditStore, Entry, Kind, Source};
use time::macros::datetime;

use super::model::{Msg as M, Query};
use super::*;
use crate::testing::{drain, simulator};

fn store(dir: &std::path::Path) -> Arc<AuditStore> {
    Arc::new(AuditStore::open(&dir.join("audit.db"), None).unwrap())
}

fn add(s: &AuditStore, subject: &str, payload: Option<&str>) -> i64 {
    let mut e = Entry::new(Kind::Command, "agent", subject, "allowed").with_source(Source::Shim);
    e.session = Some("0192f0a0-0000-7000-8000-000000000000".into());
    e.payload = payload.map(str::to_owned);
    s.append(e).unwrap()
}

fn page(store: Option<Arc<AuditStore>>) -> (AuditView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::audited(store),
        None,
        LocalZone::utc(),
    );
    (v, rt)
}

fn settle(v: &mut AuditView, task: Task<Msg>) -> Vec<Act> {
    let mut acts = Vec::new();
    let mut queue = drain(task);
    while let Some(m) = queue.pop() {
        let (t, a) = v.update(m);
        acts.extend(a);
        queue.extend(drain(t));
    }
    acts
}

fn open(v: &mut AuditView) {
    let (t, _) = v.apply(M::Opened);
    settle(v, t);
}

#[test]
fn the_jobs_read_the_stream_a_path_what_arrived_and_one_event() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let a = add(&s, "/w/acme/src/a.rs", Some("token=abcdef123456 wrote it"));
    let b = add(&s, "ls", None);
    s.flush().unwrap();
    let now = datetime!(2026-10-20 12:00 UTC);
    let all = jobs::query(Some(&s), &Query::default(), None, now, &LocalZone::utc()).unwrap();
    assert_eq!(all.iter().map(|h| h.id).collect::<Vec<_>>(), [b, a]);
    let why = Query {
        path: Some("/w/acme/src/a.rs".into()),
        ..Query::default()
    };
    let hits = jobs::query(Some(&s), &why, None, now, &LocalZone::utc()).unwrap();
    assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [a]);
    let since = jobs::live(Some(&s), &Query::default(), a, now, &LocalZone::utc()).unwrap();
    assert_eq!(since.iter().map(|h| h.id).collect::<Vec<_>>(), [b]);
    let d = jobs::detail(Some(&s), a).unwrap().unwrap();
    assert!(
        !d.payload.unwrap().contains("abcdef123456"),
        "as stored: redacted"
    );
    assert_eq!(
        jobs::query(None, &Query::default(), None, now, &LocalZone::utc()),
        Err(jobs::NO_ARCHIVE.into())
    );
    assert_eq!(jobs::detail(None, 1), Err(jobs::NO_ARCHIVE.into()));
    assert!(jobs::live(None, &Query::default(), 0, now, &LocalZone::utc()).is_err());
}

#[test]
fn the_commit_after_an_event_is_the_earliest_later_one() {
    use mono_git::parse::log::Commit;
    let at = |t| Commit {
        id: format!("id-{t}"),
        parents: Vec::new(),
        author: "Acme Dev".into(),
        time: datetime!(2026-10-20 10:00 UTC) + time::Duration::minutes(t),
        subject: format!("s{t}"),
        refs: Vec::new(),
    };
    let log = vec![at(30), at(5), at(-5)];
    let got = jobs::after(&log, datetime!(2026-10-20 10:00 UTC)).unwrap();
    assert_eq!((got.id.as_str(), got.subject.as_str()), ("id-5", "s5"));
    assert_eq!(jobs::after(&log, datetime!(2026-10-20 11:00 UTC)), None);
    let repo = crate::testing::temp_repo();
    let git = crate::testing::isolated_git(&repo.path().join("home"));
    let root = repo.path().join("repo");
    let before = datetime!(2000-01-01 00:00 UTC);
    let found = jobs::commit_with(&git, &root, None, before)
        .unwrap()
        .unwrap();
    assert_eq!((found.subject.as_str(), found.of_file), ("base", false));
    let a = root.join("a.txt").display().to_string();
    let of_file = jobs::commit_with(&git, &root, Some(&a), before)
        .unwrap()
        .unwrap();
    assert_eq!((of_file.subject.as_str(), of_file.of_file), ("base", true));
    let none = root.join("never.txt").display().to_string();
    assert_eq!(
        jobs::commit_with(&git, &root, Some(&none), before).unwrap(),
        None
    );
    assert!(
        jobs::commit(
            None,
            &crate::testing::git_search(),
            &root,
            None,
            "yesterday"
        )
        .is_err(),
        "a bad stamp"
    );
}

#[test]
fn opening_reads_the_store_in_the_pool_and_a_new_event_is_appended() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    add(&s, "one", None);
    add(&s, "two", None);
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s.clone()));
    open(&mut v);
    let subjects = |v: &AuditView| -> Vec<String> {
        v.model.rows().iter().map(|h| h.subject.clone()).collect()
    };
    assert_eq!(subjects(&v), ["two", "one"], "newest first");
    add(&s, "three", None);
    s.flush().unwrap();
    let (t, _) = v.apply(M::Arrived);
    settle(&mut v, t);
    assert_eq!(subjects(&v), ["three", "two", "one"], "a new one on top");
    let n = v.model.rows().len();
    assert!(v.stream.visible(n).contains(&0), "the newest is in view");
}

#[test]
fn a_press_reads_the_detail_and_links_hand_their_acts_up() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    add(&s, "ssh prod-db", Some("stdout:\nok"));
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s));
    open(&mut v);
    let (t, _) = v.apply(M::Press(1));
    settle(&mut v, t);
    let sel = v.model.selected().unwrap();
    assert!(matches!(&sel.detail, Some(Ok(d)) if d.hit.subject == "ssh prod-db"));
    let sent = &sel.facts().unwrap().sent;
    assert_eq!(sent.line(0), "ssh prod-db");
    assert_eq!(
        &sent.text[sent.lines[2].0..],
        "ok",
        "the call, then its payload"
    );
    let (t, acts) = v.apply(M::CopyCommit);
    assert!(
        acts.is_empty() && drain(t).is_empty(),
        "no commit: nothing to copy"
    );
}

#[test]
fn without_an_archive_the_page_says_so() {
    let (mut v, _rt) = page(None);
    open(&mut v);
    assert_eq!(v.model.error(), Some(jobs::NO_ARCHIVE));
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find(jobs::NO_ARCHIVE).is_ok());
}

#[test]
fn typing_settles_before_the_read() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    add(&s, "curl example.com", None);
    add(&s, "ls", None);
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s));
    open(&mut v);
    let (_, _) = v.apply(M::Text("curl".into()));
    assert!(v.model.rows().is_empty(), "nothing read before the pause");
    let ticket = v.model.generation();
    let (t, _) = v.apply(M::Settled(ticket));
    settle(&mut v, t);
    let subjects: Vec<&str> = v.model.rows().iter().map(|h| h.subject.as_str()).collect();
    assert_eq!(subjects, ["curl example.com"]);
}

#[test]
fn the_filters_are_drawn_top_to_bottom_and_send_their_messages() {
    let (mut v, _rt) = page(None);
    let _ = v.update(Msg::Pane(
        0,
        crate::widgets::virtual_list::Port {
            offset: 0.0,
            height: 100.0,
            width: 100.0,
            content: 100.0,
        },
    ));
    v.model.set_projects(vec![Project {
        id: mono_core::domain::RepoId::new(),
        name: "acme".into(),
        root: "/w/acme".into(),
    }]);
    let mut ui = simulator(v.view(Look::DEFAULT));
    for label in [
        "Gateway API",
        "Command",
        "Rules",
        "Session id",
        "Project",
        "Has hits",
        "Kind",
        "Actor",
        "Outcome",
        "Since",
        "Today",
        "7 days",
        "Every kind",
        "file_write",
    ] {
        assert!(ui.find(label).is_ok(), "{label}");
    }
    let follow = crate::testing::ph(crate::icons::ui::Ui::ArrowLineUp);
    for (label, want) in [
        ("Engineer", "Actor(Engineer)"),
        ("Denied", "Outcome(Denied)"),
        ("7 days", "Since(Week)"),
        ("file_write", "Kind(Some(FileWrite))"),
        ("Every kind", "Kind(None)"),
        ("Has hits", "HasHits"),
        ("Gateway API", "Section(Gateway)"),
        (follow.as_str(), "Follow"),
    ] {
        let mut ui = simulator(v.view(Look::DEFAULT));
        ui.click(label).unwrap();
        let got: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(got.iter().any(|m| m.contains(want)), "{label}: {got:?}");
    }
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click("Session id").unwrap();
    ui.typewrite("s-1");
    let typed: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        typed.iter().any(|m| m.contains("Session(\"s-1\")")),
        "{typed:?}"
    );
}

#[test]
fn rows_the_detail_and_the_path_chip_are_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    add(&s, "/w/acme/src/a.rs", Some("first\nsecond"));
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s));
    let (t, _) = v.apply(M::Why("/w/acme/src/a.rs".into()));
    settle(&mut v, t);
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Path /w/acme/src/a.rs").is_ok());
    let x = crate::testing::ph(crate::icons::ui::Ui::X);
    let l = Look::DEFAULT;
    let square = ui.find(iced::widget::Id::new(CLEAR_ID)).unwrap().bounds();
    assert!((square.width - l.chip()).abs() < 0.5, "{square:?}");
    assert!((square.height - l.chip()).abs() < 0.5, "{square:?}");
    ui.click(x.as_str()).unwrap();
    let cleared: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        cleared.iter().any(|m| m.contains("ClearPath")),
        "{cleared:?}"
    );
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find("1 events · newest first").is_ok());
    ui.click("/w/acme/src/a.rs").unwrap();
    let pressed: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        pressed.iter().any(|m| m.contains("Press(1)")),
        "{pressed:?}"
    );
    let (t, _) = v.apply(M::Press(1));
    settle(&mut v, t);
    let mut ui = simulator(v.view(Look::DEFAULT));
    for label in [
        "command · allowed",
        "Open session",
        "Make a rule",
        "Why it ran",
        "Command",
        "Changed",
        "Console out",
        "Policy log",
        "first",
        "second",
        "No response is linked to this call",
        "No output stored for this call",
    ] {
        assert!(ui.find(label).is_ok(), "{label}");
    }
    ui.click("second").unwrap();
    let picked: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        picked.iter().any(|m| m.contains("Pick(Sent, 2)")),
        "{picked:?}"
    );
}

#[test]
fn a_burst_larger_than_a_page_arrives_whole() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    add(&s, "before", None);
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s.clone()));
    open(&mut v);
    for i in 0..450 {
        add(&s, &format!("burst {i:03}"), None);
    }
    s.flush().unwrap();
    let (t, _) = v.apply(M::Arrived);
    settle(&mut v, t);
    let rows = v.model.rows();
    assert_eq!(rows.len(), 451, "none lost");
    assert_eq!(rows[0].subject, "burst 449");
    assert_eq!(rows[449].subject, "burst 000");
    assert_eq!(rows[450].subject, "before");
    assert!(rows.windows(2).all(|w| w[0].id > w[1].id));
}

#[test]
fn the_stream_and_the_detail_share_the_main_area_in_halves() {
    use crate::kit::line::HAIRLINE;
    let (alone, none) = widths(900.0, false);
    assert!((alone - 900.0).abs() < f32::EPSILON && none.abs() < f32::EPSILON);
    let (stream, detail) = widths(900.0, true);
    assert!((stream + HAIRLINE + detail - 900.0).abs() < 0.5);
    assert!((stream - detail).abs() <= 1.0, "{stream} {detail}");
    assert_eq!(widths(0.5, true), (0.0, 0.0), "never negative");
    for ui in [13.0, 16.0] {
        let l = Look {
            ui,
            mono: ui + 1.0,
            ..Look::DEFAULT
        };
        let nav = nav_width(l);
        for s in super::shape::Section::ALL {
            let w = crate::views::repo::chrome::ui_width(s.label(), l.ui);
            assert!(w + 2.0 * crate::kit::row::PAD <= nav, "{ui}: {s:?} whole");
        }
        let gateway = super::shape::Section::Gateway;
        let pair = [model::Pane::Sent, model::Pane::Changed];
        assert!(pair_side(l, gateway, pair, 900.0));
        assert!(!pair_side(l, gateway, pair, 200.0), "narrow: stacked");
        assert_eq!(
            pane_title(gateway, model::Pane::Sent),
            "Text pushed to Claude"
        );
    }
}

#[test]
fn the_detail_names_the_rule_that_decided() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let mut e = Entry::new(Kind::Command, "agent", "rm -rf build", "denied");
    e.policy_rule = Some("no-rm".into());
    s.append(e).unwrap();
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s));
    open(&mut v);
    let (t, _) = v.apply(M::Press(1));
    settle(&mut v, t);
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find("command · denied").is_ok());
    let meta = ui.find(|c: iced_test::selector::Candidate<'_>| match c {
        iced_test::selector::Candidate::Text {
            content, bounds, ..
        } if content.contains("rule no-rm") => Some(bounds),
        _ => None,
    });
    assert!(meta.is_ok(), "the meta line names the rule");
}

#[test]
fn a_pause_in_typing_ends_with_the_settle_message_itself() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_time()
        .build()
        .unwrap();
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        None,
        LocalZone::utc(),
    );
    let _guard = rt.enter();
    let (t, _) = v.apply(M::Text("curl".into()));
    let ticket = v.model.generation();
    let said = format!("{:?}", drain(t));
    assert!(said.contains("Settled"), "{said}");
    assert!(said.contains(&ticket.to_string()), "{said}");
}

fn broken(dir: &std::path::Path) -> Arc<AuditStore> {
    let s = store(dir);
    let other = mono_core::store::Store::open_in_memory().unwrap();
    let sql = format!(
        "ATTACH DATABASE '{}' AS a; DROP TABLE a.audit_event",
        dir.join("audit.db").display()
    );
    other.conn().execute_batch(&sql).unwrap();
    s
}

#[test]
fn a_broken_archive_fails_every_read_with_the_stores_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = broken(dir.path());
    let now = datetime!(2026-10-20 12:00 UTC);
    let by_path = Query {
        path: Some("/w/acme/a.rs".into()),
        ..Query::default()
    };
    for q in [Query::default(), by_path] {
        assert!(jobs::query(Some(&s), &q, None, now, &LocalZone::utc()).is_err());
        assert!(jobs::live(Some(&s), &q, 0, now, &LocalZone::utc()).is_err());
    }
    assert!(jobs::detail(Some(&s), 1).is_err());
}

#[test]
fn a_directory_that_is_no_repository_has_no_commit_to_offer() {
    let repo = crate::testing::temp_repo();
    let git = crate::testing::isolated_git(&repo.path().join("home"));
    let plain = tempfile::tempdir().unwrap();
    let at = datetime!(2026-10-20 12:00 UTC);
    assert!(jobs::commit_with(&git, plain.path(), None, at).is_err());
    assert!(jobs::commit_with(&git, plain.path(), Some("a.txt"), at).is_err());
}

#[test]
fn a_press_on_an_event_of_a_known_project_looks_for_its_commit() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let repo = mono_core::domain::RepoId::new();
    let mut e = Entry::new(Kind::Command, "agent", "ls", "allowed").with_source(Source::Shim);
    e.repo = Some(repo.0.to_string());
    s.append(e).unwrap();
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s));
    v.model.set_projects(vec![Project {
        id: repo,
        name: "acme".into(),
        root: "/nonexistent/acme".into(),
    }]);
    open(&mut v);
    let (t, _) = v.apply(M::Press(1));
    settle(&mut v, t);
    let sel = v.model.selected().unwrap();
    assert!(matches!(sel.commit, Some(Err(_))), "{:?}", sel.commit);
}

#[test]
fn a_pool_that_is_gone_ends_every_effect_with_its_own_words() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let pool = Pool::new(rt.handle().clone());
    drop(rt);
    let mut v = AuditView::new(pool, Trust::default(), None, LocalZone::utc());
    let effects = [
        Effect::Query {
            generation: 1,
            query: Query::default(),
        },
        Effect::Live {
            generation: 1,
            query: Query::default(),
            after: 0,
        },
        Effect::Detail {
            generation: 1,
            id: 1,
        },
        Effect::Commit {
            generation: 1,
            id: 1,
            root: "/nonexistent/acme".into(),
            path: None,
            at: "2026-10-20T12:00:00Z".into(),
        },
        Effect::Facts {
            generation: 1,
            id: 1,
        },
        Effect::Traffic {
            generation: 1,
            session: "s-1".into(),
        },
        Effect::Preview {
            id: 1,
            ticket: 1,
            rule: mono_core::redact::Rule::new("r", mono_core::redact::Match::Pattern("a".into())),
            texts: vec![Arc::from("a")],
        },
        Effect::SaveRule {
            id: 1,
            ticket: 1,
            target: model::Target::Global,
            rule: mono_core::redact::Rule::new("r", mono_core::redact::Match::Pattern("a".into())),
        },
        Effect::Rules(super::rules::Effect::Load {
            job: 1,
            scope: None,
        }),
        Effect::Rules(super::rules::Effect::Write {
            job: 1,
            scope: None,
            base: Vec::new(),
            rules: Vec::new(),
        }),
        Effect::Rules(super::rules::Effect::Test {
            ticket: 1,
            rules: Vec::new(),
            text: "a".into(),
        }),
        Effect::Rules(super::rules::Effect::Remask),
    ];
    for e in effects {
        let seen = format!("{:?}", drain(v.effect(e)));
        assert!(seen.contains("the job died"), "{seen}");
    }
    let seen = format!("{:?}", drain(v.effect(Effect::Upstream)));
    assert!(seen.contains("Upstream(None)"), "{seen}");
    assert_eq!(died::<u8>(), Err("the job died".to_owned()));
}

#[test]
fn typing_in_the_search_box_making_a_rule_and_opening_the_session_send_their_messages() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    let repo = mono_core::domain::RepoId::new();
    let mut e = Entry::new(Kind::Command, "agent", "ls", "allowed").with_source(Source::Shim);
    e.session = Some("0192f0a0-0000-7000-8000-000000000000".into());
    e.repo = Some(repo.0.to_string());
    e.payload = Some("first\nsecond".into());
    s.append(e).unwrap();
    s.flush().unwrap();
    let (mut v, _rt) = page(Some(s));
    v.model.set_projects(vec![Project {
        id: repo,
        name: "acme".into(),
        root: "/nonexistent/acme".into(),
    }]);
    open(&mut v);
    let (t, _) = v.apply(M::Press(1));
    settle(&mut v, t);
    let said = |ui: iced_test::Simulator<'_, Msg>| -> String {
        format!("{:?}", ui.into_messages().collect::<Vec<_>>())
    };
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click("Search subjects and payloads").unwrap();
    ui.typewrite("curl");
    assert!(said(ui).contains("Text(\"c"));
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click("Make a rule").unwrap();
    assert!(said(ui).contains("MakeRule"));
    let (t, _) = v.apply(M::MakeRule);
    settle(&mut v, t);
    let (t, _) = v.apply(M::RuleText(String::new()));
    settle(&mut v, t);
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click("Text the rule is made from").unwrap();
    ui.typewrite("t");
    assert!(said(ui).contains("RuleText(\"t\")"));
    for (k, clear, hint, want) in [
        (
            super::model::Matching::Pattern,
            M::RulePattern(String::new()),
            "Regular expression",
            "RulePattern(\"p\")",
        ),
        (
            super::model::Matching::Secret,
            M::RuleSecret(String::new()),
            "Vault entry name",
            "RuleSecret(\"p\")",
        ),
    ] {
        let (t, _) = v.apply(M::RuleMatching(k));
        settle(&mut v, t);
        let (t, _) = v.apply(clear);
        settle(&mut v, t);
        let mut ui = simulator(v.view(Look::DEFAULT));
        ui.click(hint).unwrap_or_else(|_| panic!("{hint}"));
        ui.typewrite("p");
        assert!(said(ui).contains(want), "{want}");
    }
    let (t, _) = v.apply(M::CloseRule);
    settle(&mut v, t);
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click("Open session").unwrap();
    assert!(said(ui).contains("OpenSession"));
}

fn request_with(planted: &str) -> String {
    let body = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/proxy/messages-tools.json"
    ));
    let mark = "Fixtures use example.com and acme placeholders.";
    assert!(body.contains(mark), "the fixture changed");
    body.replacen(mark, &format!("{mark} {planted}"), 1)
}

fn read_message(c: &mut std::net::TcpStream) -> (String, Vec<u8>) {
    use std::io::Read as _;
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if c.read(&mut byte).unwrap() == 0 {
            break;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    let mut body = vec![0; len];
    c.read_exact(&mut body).unwrap();
    (head, body)
}

fn fake_upstream() -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::Write as _;
    let sse = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/proxy/sse-text.bin"
    ));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            c.set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let (_, body) = read_message(&mut c);
            let _ = tx.send(String::from_utf8_lossy(&body).into_owned());
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n",
                sse.len()
            );
            let _ = c.write_all(head.as_bytes());
            let _ = c.write_all(sse);
        }
    });
    (url, rx)
}

fn post(base: &str, body: &str) -> String {
    use std::io::{Read as _, Write as _};
    let rest = base.strip_prefix("http://").unwrap();
    let (addr, prefix) = rest.split_once('/').unwrap();
    let mut c = std::net::TcpStream::connect(addr).unwrap();
    c.set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    let head = format!(
        "POST /{prefix}/v1/messages HTTP/1.1\r\nhost: {addr}\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n",
        body.len()
    );
    c.write_all(head.as_bytes()).unwrap();
    c.write_all(body.as_bytes()).unwrap();
    let mut answer = Vec::new();
    let _ = c.read_to_end(&mut answer);
    String::from_utf8_lossy(&answer).into_owned()
}

fn stored_request(s: &AuditStore, after: i64) -> mono_agents::audit::Hit {
    let f = mono_agents::audit::Filters {
        kind: Some("request".into()),
        after: Some(after),
        ..mono_agents::audit::Filters::default()
    };
    let start = std::time::Instant::now();
    loop {
        s.flush().unwrap();
        if let Some(h) = s.search("", &f).unwrap().into_iter().next() {
            return h;
        }
        assert!(
            start.elapsed().as_secs() < 20,
            "the proxy stored no request"
        );
        std::thread::yield_now();
    }
}

fn compiled(db: &std::path::Path) -> mono_core::redact::Rules {
    let settings = mono_core::settings::Settings::open_at(db).unwrap();
    let scope = mono_core::settings::Scope::Global;
    let rules = mono_core::settings::SessionAudit::load(&settings, &scope)
        .unwrap()
        .rules;
    mono_core::redact::Rules::compile(&rules, &[]).unwrap()
}

#[test]
fn a_rule_made_from_a_stored_request_masks_the_next_one_through_the_proxy() {
    use mono_agents::proxy::{Hub, Setup};
    let planted = "Deploy word quokka-AB12CD.";
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let s = store(dir.path());
    let live = Arc::new(std::sync::Mutex::new(Arc::new(compiled(&db))));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let hub = Hub::new(
        rt.handle().clone(),
        Some(s.clone()),
        Arc::new(
            |_: &std::path::Path| -> Result<(Option<String>, mono_core::settings::SessionAudit), String> {
                Err("not used".to_owned())
            },
        ),
    );
    let (upstream, seen) = fake_upstream();
    let running = hub
        .start(Setup {
            session: "0192f0a0-0000-7000-8000-000000000000".into(),
            repo: None,
            upstream,
            rules: live.clone(),
        })
        .unwrap();
    let body = request_with(planted);
    assert!(post(&running.base_url(), &body).starts_with("HTTP/1.1 200"));
    let first = seen
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert!(
        first.contains("quokka-AB12CD"),
        "no rule yet: it went upstream"
    );
    let row = stored_request(&s, 0);
    let (mut v, _page_rt) = {
        let page_rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let v = AuditView::new(
            Pool::new(page_rt.handle().clone()),
            Trust::audited(Some(s.clone())),
            Some(db.clone()),
            LocalZone::utc(),
        );
        (v, page_rt)
    };
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Gateway));
    settle(&mut v, t);
    let (t, _) = v.apply(M::Press(row.id));
    settle(&mut v, t);
    let facts = v.model.selected().unwrap().facts().unwrap().clone();
    let ix = facts
        .doc(model::Pane::Sent)
        .rows
        .iter()
        .position(|r| r.text.contains("quokka-AB12CD"))
        .expect("the planted line is shown as sent");
    for m in [
        M::Pick(model::Pane::Sent, ix),
        M::MakeRule,
        M::RuleText("quokka-AB12CD".into()),
        M::RuleScope(mono_core::redact::Scope::All),
    ] {
        let (t, _) = v.apply(m);
        settle(&mut v, t);
    }
    let draft = v.model.selected().unwrap().draft.clone().unwrap();
    assert_eq!(draft.pattern, "quokka-[A-Za-z0-9]{6}");
    assert_eq!(draft.preview, Some(Ok(1)), "found once in this request");
    let (t, _) = v.apply(M::SaveRule);
    settle(&mut v, t);
    let draft = v.model.selected().unwrap().draft.clone().unwrap();
    assert_eq!(
        draft.saved,
        Some(Ok(
            "Saved as mask-1 for every project; sessions started now use it".into()
        ))
    );
    *live.lock().unwrap() = Arc::new(compiled(&db));
    assert!(post(&running.base_url(), &body).starts_with("HTTP/1.1 200"));
    let second = seen
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert!(!second.contains("quokka-AB12CD"), "the new rule masked it");
    assert!(second.contains("Deploy word ****"), "a length-class mask");
    let again = stored_request(&s, row.id);
    let payload = s.payload(again.id).unwrap().unwrap();
    assert!(!payload.contains("quokka-AB12CD"));
    assert!(
        payload.contains("\"rule\":\"mask-1\""),
        "the hit names the rule"
    );
    drop(running);
}

#[test]
fn a_session_rule_goes_to_the_running_sessions_own_rules() {
    use mono_agents::policy::Gatekeeper;
    use mono_core::redact::{Ctx, Match, Rule, Scope, builtin_rules};
    let gate = Arc::new(Gatekeeper::new(None));
    let live = gate
        .set_rules("s-1", builtin_rules(), Vec::new(), Vec::new())
        .unwrap();
    let mut rule = Rule::new("draft", Match::Literal("hunter-two".into()));
    rule.scope = Scope::Session;
    let target = model::Target::Session("s-1".into());
    let said = jobs::save_rule(None, Some(&gate), &target, rule.clone()).unwrap();
    assert_eq!(said, "Saved as mask-session-1 for this session");
    let again = jobs::save_rule(None, Some(&gate), &target, rule.clone()).unwrap();
    assert_eq!(
        again, "Saved as mask-session-2 for this session",
        "a free id"
    );
    let now = live.lock().unwrap().clone();
    let out = now.apply("pass hunter-two here", &Ctx::wire());
    assert!(!out.text.contains("hunter-two"), "{}", out.text);
    assert_eq!(out.hits[0].rule, "mask-session-2", "the newest goes first");
    let gone = model::Target::Session("s-2".into());
    assert!(jobs::save_rule(None, Some(&gate), &gone, rule.clone()).is_err());
    assert!(jobs::save_rule(None, None, &target, rule.clone()).is_err());
    let (v, _rt) = page(None);
    let _ = v.with_gate(gate);
    let global = jobs::save_rule(None, None, &model::Target::Global, rule);
    assert_eq!(global, Err("the settings are not open".into()));
}

#[test]
fn a_refused_stored_rule_list_reads_marked_and_saves_without_the_rule() {
    use mono_core::redact::{Action, Match, Rule, builtin_rules};
    use mono_core::settings::{Scope, SessionAudit, Settings};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let mut bad = Rule::new("db-allow", Match::Secret("ACME_DB".into()));
    bad.action = Action::Allow;
    let mut stored = builtin_rules();
    stored.insert(0, bad);
    let text = serde_json::to_string(&serde_json::to_string(&stored).unwrap()).unwrap();
    let store = mono_core::store::Store::open(&db).unwrap();
    mono_core::settings::Setting::AuditRules
        .plant(store.conn(), &text)
        .unwrap();
    drop(store);
    let settings = Settings::open_at(&db).unwrap();
    assert!(SessionAudit::load(&settings, &Scope::Global).is_err());
    let read = jobs::load_rules(Some(&db), None).unwrap();
    assert_eq!(read.rules, stored, "the whole list is shown");
    let ids: Vec<&str> = read.faults.iter().map(|m| m.error.id.as_str()).collect();
    assert_eq!(ids, ["db-allow"]);
    let mut toggled = stored.clone();
    toggled[0].enabled = false;
    let still = jobs::save_rules(Some(&db), None, &stored, &toggled).unwrap_err();
    assert!(still.contains("db-allow"), "{still}");
    let fixed = stored[1..].to_vec();
    let back = jobs::save_rules(Some(&db), None, &stored, &fixed).unwrap();
    assert_eq!(back, rules::Listed::clean(fixed, false));
    assert!(
        SessionAudit::load(&settings, &Scope::Global).is_ok(),
        "sessions start"
    );
}

#[test]
fn the_rules_jobs_read_write_and_test_the_settings_list() {
    use mono_core::redact::{Action, Match, Rule, builtin_rules};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let rules::Listed { rules, own, .. } = jobs::load_rules(Some(&db), None).unwrap();
    assert_eq!((rules.len(), own), (builtin_rules().len(), false));
    let mut mine = Rule::new("acme-key", Match::Pattern("acme-[0-9]{4}".into()));
    mine.action = Action::Deny;
    let mut list = rules.clone();
    list.insert(0, mine);
    let rules::Listed { rules: back, .. } =
        jobs::save_rules(Some(&db), None, &rules, &list).unwrap();
    assert_eq!(back[0].id, "acme-key");
    let t = jobs::test_rules(&back, "use acme-1234 now").unwrap();
    assert_eq!(
        t.text,
        format!("use {} now", "*".repeat(16)),
        "a class of 16"
    );
    assert_eq!(t.denied.as_deref(), Some("acme-key"));
    assert_eq!(t.hits[0].rule, "acme-key");
    let bad = vec![Rule::new("x", Match::Pattern("(".into()))];
    assert!(jobs::save_rules(Some(&db), None, &back, &bad).is_err());
    assert!(jobs::load_rules(None, None).is_err());
    let (acme, other) = (repo_at(&db, "acme"), repo_at(&db, "other"));
    let rules::Listed {
        rules: seen, own, ..
    } = jobs::load_rules(Some(&db), Some(acme)).unwrap();
    assert_eq!(
        (seen.clone(), own),
        (back.clone(), false),
        "the global list"
    );
    let mut toggled = seen.clone();
    toggled[1].enabled = !toggled[1].enabled;
    let refused = jobs::save_rules(Some(&db), Some(acme), &seen, &toggled);
    assert!(
        refused.is_err(),
        "a global rule does not change in a project"
    );
    let mut theirs = Rule::new("acme-only", Match::Pattern("acme-[a-z]{8}".into()));
    mono_core::settings::pin_to_project(&mut theirs, acme);
    let mut with = vec![theirs];
    with.extend(seen.iter().cloned());
    let rules::Listed {
        rules: now, own, ..
    } = jobs::save_rules(Some(&db), Some(acme), &seen, &with).unwrap();
    assert!(own, "the project has a rule of its own now");
    assert_eq!(now, with);
    let rules::Listed { rules: global, .. } = jobs::load_rules(Some(&db), None).unwrap();
    assert_eq!(global, back, "the global list is untouched");
    let rules::Listed {
        rules: theirs, own, ..
    } = jobs::load_rules(Some(&db), Some(other)).unwrap();
    assert_eq!(
        (theirs, own),
        (back, false),
        "another project reads the global list"
    );
    let host = jobs::upstream(Some(&db));
    let default = super::shape::host_of(mono_core::settings::DEFAULT_UPSTREAM);
    assert_eq!(host, default, "the default upstream's host");
    assert_eq!(jobs::upstream(None), None);
}

#[test]
fn the_rules_page_shows_the_list_and_its_form_sends_what_is_typed() {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("settings.db");
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        Some(db),
        LocalZone::utc(),
    );
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Rules));
    settle(&mut v, t);
    let said = |ui: iced_test::Simulator<'_, Msg>| -> String {
        format!("{:?}", ui.into_messages().collect::<Vec<_>>())
    };
    let mut ui = simulator(v.view(Look::DEFAULT));
    for label in ["vault", "pk-block", "Add a rule", "Test a string", "Save"] {
        assert!(ui.find(label).is_ok(), "{label}");
    }
    ui.click("Rule id, e.g. acme-token").unwrap();
    ui.typewrite("acme");
    assert!(said(ui).contains("Id(\"a"));
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click("e.g. acme-token-[0-9a-f]{32}").unwrap();
    ui.typewrite("q");
    assert!(said(ui).contains("Value(\"q\")"));
    assert!(
        simulator(v.view(Look::DEFAULT))
            .snapshot(&Look::DEFAULT.iced_theme())
            .is_ok()
    );
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click("Text to run through the rules").unwrap();
    ui.typewrite("x");
    assert!(said(ui).contains("Test(\"x\")"));
    let (t, _) = v.apply(M::Rules(super::rules::Msg::Test(
        "token=ab12cd34ef56gh78".into(),
    )));
    settle(&mut v, t);
    let tested = v.model.rules().tested().unwrap().clone().unwrap();
    assert!(!tested.text.contains("ab12cd34ef56gh78"), "{}", tested.text);
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find(tested.text.as_str()).is_ok());
}

#[test]
fn the_pool_refuses_a_bad_pattern_and_says_it_cannot_test_vault_rules() {
    use mono_core::redact::{Match, Rule, builtin_rules};
    let bad = Rule::new("x", Match::Pattern("(".into()));
    let said = jobs::preview(&bad, &[]).unwrap_err();
    assert!(said.contains("compile"), "{said}");
    let said = jobs::save_rule(None, None, &model::Target::Global, bad).unwrap_err();
    assert!(said.contains("compile"), "{said}");
    let t = jobs::test_rules(&builtin_rules(), "plain text").unwrap();
    assert!(t.hits.is_empty());
    assert!(super::rules::VAULT_NOTE.contains("Vault rules are not tested"));
}

#[test]
fn rule_writes_from_two_threads_never_lose_one() {
    use mono_core::redact::{Match, Rule, builtin_rules};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let handles: Vec<_> = (0..6)
        .map(|n| {
            let db = db.clone();
            std::thread::spawn(move || {
                let rule = Rule::new("draft", Match::Pattern(format!("acme-[0-9]{{{}}}", n + 1)));
                jobs::save_rule(Some(&db), None, &model::Target::Global, rule).unwrap();
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let rules::Listed { rules, .. } = jobs::load_rules(Some(&db), None).unwrap();
    assert_eq!(rules.len(), builtin_rules().len() + 6, "every rule is kept");
}

fn repo_at(db: &std::path::Path, name: &str) -> mono_core::domain::RepoId {
    let r = mono_core::domain::Repo {
        id: mono_core::domain::RepoId::new(),
        name: name.into(),
        path: format!("/src/{name}").into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    mono_core::settings::Settings::open_at(db)
        .unwrap()
        .with_store(|st| mono_core::store::repos::insert(st.conn(), &r))
        .unwrap();
    r.id
}

fn session_rules(db: &std::path::Path, root: &str) -> Vec<mono_core::redact::Rule> {
    let settings = mono_core::settings::Settings::open_at(db).unwrap();
    let path = std::path::Path::new(root);
    mono_core::settings::SessionAudit::for_project(&settings, path)
        .unwrap()
        .1
        .rules
}

#[test]
fn a_global_rule_saved_after_a_project_rule_reaches_that_project() {
    use mono_core::redact::{Match, Rule, Scope};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let acme = repo_at(&db, "acme");
    let mut r1 = Rule::new("draft", Match::Pattern("acme-[0-9]{4}".into()));
    r1.scope = Scope::Project;
    let said = jobs::save_rule(Some(&db), None, &model::Target::Repo(acme), r1).unwrap();
    assert!(said.contains("for this project"), "{said}");
    let r2 = Rule::new("draft", Match::Pattern("quokka-[0-9]{4}".into()));
    let said = jobs::save_rule(Some(&db), None, &model::Target::Global, r2).unwrap();
    assert!(said.contains("for every project"), "{said}");
    let rules = session_rules(&db, "/src/acme");
    let has = |p: &str| rules.iter().any(|r| r.matcher == Match::Pattern(p.into()));
    assert!(has("acme-[0-9]{4}"), "the project's own rule");
    assert!(has("quokka-[0-9]{4}"), "the later global rule reaches it");
    let other = session_rules(&db, "/src/other");
    assert!(
        !other
            .iter()
            .any(|r| r.matcher == Match::Pattern("acme-[0-9]{4}".into())),
        "a project rule stays in its project"
    );
}

#[test]
fn a_page_write_made_before_a_stream_save_is_refused_and_keeps_that_rule() {
    use mono_core::redact::{Match, Rule};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let rules::Listed { rules: base, .. } = jobs::load_rules(Some(&db), None).unwrap();
    let streamed = Rule::new("draft", Match::Pattern("quokka-[0-9]{4}".into()));
    jobs::save_rule(Some(&db), None, &model::Target::Global, streamed).unwrap();
    let mut toggled = base.clone();
    toggled[0].enabled = !toggled[0].enabled;
    let said = jobs::save_rules(Some(&db), None, &base, &toggled).unwrap_err();
    assert_eq!(said, jobs::STALE);
    let rules::Listed { rules: now, .. } = jobs::load_rules(Some(&db), None).unwrap();
    assert_eq!(now[0].id, "mask-1", "the stream's rule is still there");
    assert_eq!(now.len(), base.len() + 1);
}

#[test]
fn the_merge_keeps_other_projects_rules_and_refuses_a_foreign_change() {
    use mono_core::redact::{Match, Rule, builtin_rules};
    let (a, b) = (
        mono_core::domain::RepoId::new(),
        mono_core::domain::RepoId::new(),
    );
    let pinned = |id, to| {
        let mut r = Rule::new(id, Match::Pattern("x-[0-9]{4}".into()));
        mono_core::settings::pin_to_project(&mut r, to);
        r
    };
    let mut all = vec![pinned("ra", a), pinned("rb", b)];
    all.extend(builtin_rules());
    let global = jobs::merged(&all, None, &builtin_rules()).unwrap();
    assert_eq!(global, all, "the global part replaced in place");
    assert!(jobs::merged(&all, None, &all).is_err(), "no project rule");
    let mut view = vec![pinned("ra2", a)];
    view.extend(builtin_rules());
    let out = jobs::merged(&all, Some(a), &view).unwrap();
    let ids: Vec<&str> = out.iter().take(2).map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["ra2", "rb"], "b's rule stays");
    assert_eq!(out.len(), all.len());
}

#[test]
fn a_global_mask_rule_reaches_a_project_with_its_own_rule_through_the_proxy() {
    use mono_agents::proxy::{Hub, Setup};
    use mono_core::redact::{Match, Rule, Scope};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let acme = repo_at(&db, "acme");
    let mut own = Rule::new("draft", Match::Pattern("acme-[0-9]{4}".into()));
    own.scope = Scope::Project;
    jobs::save_rule(Some(&db), None, &model::Target::Repo(acme), own).unwrap();
    let later = Rule::new("draft", Match::Pattern("quokka-[A-Za-z0-9]{6}".into()));
    jobs::save_rule(Some(&db), None, &model::Target::Global, later).unwrap();
    let s = store(dir.path());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let hub = Hub::new(
        rt.handle().clone(),
        Some(s),
        Arc::new(
            |_: &std::path::Path| -> Result<(Option<String>, mono_core::settings::SessionAudit), String> {
                Err("not used".to_owned())
            },
        ),
    );
    let settings = mono_core::settings::Settings::open_at(&db).unwrap();
    let root = std::path::Path::new("/src/acme");
    let (id, audit) = mono_core::settings::SessionAudit::for_project(&settings, root).unwrap();
    let repo = id.map(|r| r.0.to_string());
    assert!(repo.is_some(), "the project is known");
    let compiled = mono_core::redact::Rules::compile(&audit.rules, &[]).unwrap();
    let (upstream, seen) = fake_upstream();
    let running = hub
        .start(Setup {
            session: "0192f0a0-0000-7000-8000-000000000001".into(),
            repo,
            upstream,
            rules: Arc::new(std::sync::Mutex::new(Arc::new(compiled))),
        })
        .unwrap();
    let body = request_with("Deploy acme-1234 and quokka-AB12CD.");
    assert!(post(&running.base_url(), &body).starts_with("HTTP/1.1 200"));
    let sent = seen
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert!(!sent.contains("acme-1234"), "the project's own rule masks");
    assert!(
        !sent.contains("quokka-AB12CD"),
        "the later global rule masks"
    );
    drop(running);
}

#[test]
fn the_test_hits_are_a_virtual_list_and_only_the_visible_rows_are_built() {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("settings.db");
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        Some(db),
        LocalZone::utc(),
    );
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Rules));
    settle(&mut v, t);
    let text = (0..400)
        .map(|n| format!("token=ab12cd34ef{n:04}"))
        .collect::<Vec<_>>()
        .join(" ");
    let (t, _) = v.apply(M::Rules(super::rules::Msg::Test(text)));
    settle(&mut v, t);
    let hits = v
        .model
        .rules()
        .tested()
        .unwrap()
        .clone()
        .unwrap()
        .hits
        .len();
    assert!(hits > 100, "{hits}");
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Test a string").is_ok());
    let shown = v.model.rules().tested().unwrap().clone().unwrap();
    let first = super::rules::hit_line(&shown.hits[0], &shown.text);
    let last = super::rules::hit_line(&shown.hits[hits - 1], &shown.text);
    assert!(ui.find(first.as_str()).is_ok(), "the first hit is drawn");
    assert!(ui.find(last.as_str()).is_err(), "the last is not built");
}

#[test]
fn the_rules_page_re_masks_the_archive_off_the_ui_thread_and_says_what_changed() {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("monochrome.db");
    let s = store(dir.path());
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::audited(Some(s)),
        Some(db),
        LocalZone::utc(),
    );
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Rules));
    settle(&mut v, t);
    {
        let mut ui = simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Archive").is_ok());
        assert!(ui.find(super::rules_view::REMASK_NOTE).is_ok());
    }
    let (t, _) = v.apply(M::Rules(super::rules::Msg::Remask));
    assert!(v.model.rules().remasking());
    {
        let mut ui = simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Re-masking…").is_ok());
    }
    settle(&mut v, t);
    let said = v.model.rules().remasked().unwrap().clone().unwrap();
    assert!(said.starts_with("Re-masked 0 of"), "{said}");
    assert!(said.contains("transcripts"), "{said}");
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find(said.as_str()).is_ok());
    assert!(ui.find("Re-mask archive").is_ok());
    assert_eq!(
        jobs::remask_archive(None, None, None),
        Err(jobs::NO_ARCHIVE.to_owned())
    );
}

fn rules_page() -> (AuditView, tokio::runtime::Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("settings.db");
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        Some(db),
        LocalZone::utc(),
    );
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Rules));
    settle(&mut v, t);
    (v, rt, dir)
}

#[test]
fn the_rules_guidance_wraps_in_a_narrow_pane_at_both_sizes() {
    const PANE: f32 = 400.0;
    for ui_px in [13.0, 16.0] {
        let l = Look {
            ui: ui_px,
            mono: ui_px + 1.0,
            ..Look::DEFAULT
        };
        let (mut v, _rt, _dir) = rules_page();
        let (t, _) = v.apply(M::Rules(super::rules::Msg::Test("password".into())));
        settle(&mut v, t);
        let mut ui = simulator(v.rules_view(l, PANE));
        let mut texts = vec![
            "Add a rule",
            "Test a string",
            super::rules::TEST_NOTE,
            super::rules::NO_HIT,
            "e.g. acme-token-[0-9a-f]{32}",
            "Rule id, e.g. acme-token",
            "Save",
        ];
        texts.extend(super::rules::EXAMPLES.map(|(label, ..)| label));
        for text in texts {
            let b = ui
                .find(text)
                .unwrap_or_else(|_| panic!("{ui_px}: {text}"))
                .bounds();
            assert!(
                b.x >= 0.0 && b.x + b.width <= PANE + 0.5,
                "{ui_px}: {text} {b:?}"
            );
            assert!(b.height > 0.0, "{ui_px}: {text}");
        }
    }
}

#[test]
fn each_example_chip_fills_the_test_box_and_hits_its_rule() {
    for (label, text, rule) in super::rules::EXAMPLES {
        let (mut v, _rt, _dir) = rules_page();
        let mut ui = simulator(v.rules_view(Look::DEFAULT, 900.0));
        ui.click(label).unwrap();
        let sent = format!("{:?}", ui.into_messages().collect::<Vec<_>>());
        assert!(sent.contains(&format!("Test({text:?})")), "{label}: {sent}");
        let (t, _) = v.apply(M::Rules(super::rules::Msg::Test(text.into())));
        settle(&mut v, t);
        let tested = v.model.rules().tested().unwrap().clone().unwrap();
        let hit = tested.hits.iter().find(|h| h.rule == rule);
        assert!(hit.is_some(), "{label}: {:?}", tested.hits);
        let line = super::rules::hit_line(hit.unwrap(), &tested.text);
        assert!(
            line.starts_with(rule) && line.contains("characters"),
            "{line}"
        );
        let mut ui = simulator(v.rules_view(Look::DEFAULT, 900.0));
        let room = crate::kit::row::text_room(widths(900.0, true).1 - crate::kit::row::SCROLLBAR);
        let drawn = crate::layout::elide_to(&line, room, &|t: &str| {
            crate::views::repo::chrome::ui_width(t, Look::DEFAULT.ui)
        });
        assert!(ui.find(drawn.as_str()).is_ok(), "{label}: {drawn} is drawn");
    }
}

#[test]
fn a_bare_word_says_why_no_rule_hits_it() {
    let (mut v, _rt, _dir) = rules_page();
    let (t, _) = v.apply(M::Rules(super::rules::Msg::Test("password".into())));
    settle(&mut v, t);
    let mut ui = simulator(v.rules_view(Look::DEFAULT, 900.0));
    assert!(ui.find(super::rules::NO_HIT).is_ok());
    assert!(super::rules::NO_HIT.contains("a bare word is not a secret"));
}

fn pressed_unread() -> (AuditView, tokio::runtime::Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    add(&s, "ls", Some("first\nsecond"));
    s.flush().unwrap();
    let (mut v, rt) = page(Some(s));
    open(&mut v);
    let _ = v.apply(M::Press(1));
    (v, rt, dir)
}

fn pressed_read() -> (AuditView, tokio::runtime::Runtime, tempfile::TempDir) {
    let (mut v, rt, dir) = pressed_unread();
    let (t, _) = v.apply(M::Press(1));
    settle(&mut v, t);
    (v, rt, dir)
}

fn facts_arrive(v: &mut AuditView, facts: super::model::Facts) {
    let generation = v.model.generation();
    let _ = v.apply(M::Facted {
        generation,
        id: 1,
        result: Ok(Box::new(facts.shaped())),
    });
}

fn said(v: &AuditView, label: &str) -> bool {
    simulator(v.view(Look::DEFAULT)).find(label).is_ok()
}

#[test]
fn the_detail_says_it_is_reading_until_the_event_and_its_blocks_arrive() {
    let (v, _rt, _dir) = pressed_unread();
    assert!(said(&v, "Reading the event…"));
    assert!(said(&v, "Reading the event's blocks…"));
}

#[test]
fn a_failed_detail_and_failed_blocks_are_said_where_they_would_have_been() {
    let (mut v, _rt, _dir) = pressed_unread();
    let generation = v.model.generation();
    let _ = v.apply(M::Detailed {
        generation,
        id: 1,
        result: Err("the event is gone".into()),
    });
    let _ = v.apply(M::Facted {
        generation,
        id: 1,
        result: Err("the blocks could not be read".into()),
    });
    assert!(said(&v, "the event is gone"));
    assert!(said(&v, "the blocks could not be read"));
}

#[test]
fn an_empty_request_and_an_empty_call_each_say_what_is_missing() {
    let (mut v, _rt, _dir) = pressed_read();
    facts_arrive(
        &mut v,
        super::model::Facts {
            section: super::shape::Section::Gateway,
            ..Default::default()
        },
    );
    assert!(said(&v, "No request body stored"));
    facts_arrive(
        &mut v,
        super::model::Facts {
            section: super::shape::Section::Command,
            ..Default::default()
        },
    );
    assert!(said(&v, "No call stored"));
}

#[test]
fn a_gateway_body_that_does_not_parse_says_not_json_beside_its_title() {
    let (mut v, _rt, _dir) = pressed_read();
    facts_arrive(
        &mut v,
        super::model::Facts {
            section: super::shape::Section::Gateway,
            sent: super::shape::Block::plain("plain words, no braces", &[]),
            ..Default::default()
        },
    );
    assert!(said(&v, "Text pushed to Claude"));
    assert!(said(&v, "not JSON"));
}

#[test]
fn the_response_link_names_a_guess_and_the_commit_can_be_copied() {
    let (mut v, _rt, _dir) = pressed_read();
    let why = |inferred| super::model::Facts {
        section: super::shape::Section::Gateway,
        why: Some(super::model::WhyLink {
            response: 7,
            inferred,
        }),
        ..Default::default()
    };
    facts_arrive(&mut v, why(true));
    assert!(said(&v, "Open the response (inferred)"));
    facts_arrive(&mut v, why(false));
    assert!(said(&v, "Open the response"));
    assert!(!said(&v, "Open the response (inferred)"));
    let generation = v.model.generation();
    let _ = v.apply(M::Committed {
        generation,
        id: 1,
        result: Ok(Some(super::model::CommitLine {
            id: "0123456789abcdef".into(),
            subject: "add acme".into(),
            of_file: true,
        })),
    });
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click(crate::testing::ph(crate::icons::ui::Ui::Copy).as_str())
        .unwrap();
    let got: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(got.iter().any(|m| m.contains("CopyCommit")), "{got:?}");
}

#[test]
fn a_failed_traffic_count_is_said_in_place_of_the_event_count() {
    let (mut v, _rt, _dir) = pressed_read();
    let generation = v.model.generation();
    let _ = v.apply(M::Trafficked {
        generation,
        result: Err("the archive is busy".into()),
    });
    assert!(said(&v, "the archive is busy"));
}

#[test]
fn scrolling_away_from_the_newest_stops_following_and_the_toggle_resumes_it() {
    let (mut v, _rt, _dir) = pressed_read();
    let port = |offset| crate::widgets::virtual_list::Port {
        offset,
        height: 100.0,
        width: 400.0,
        content: 2000.0,
    };
    let _ = v.update(Msg::Scrolled(port(1800.0)));
    let _ = v.update(Msg::Scrolled(port(900.0)));
    let _ = v.update(Msg::Scrolled(port(1200.0)));
    assert!(!v.model.following(), "scrolled away from the newest");
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click(crate::testing::ph(crate::icons::ui::Ui::ArrowLineUp).as_str())
        .unwrap();
    let got: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(got.iter().any(|m| m.contains("Follow")), "{got:?}");
}

#[test]
fn the_rule_card_counts_then_says_what_the_save_did() {
    let (mut v, _rt, _dir) = pressed_read();
    let _ = v.apply(M::Pick(super::model::Pane::Sent, 2));
    let ticket_of = |fx: Vec<Effect>| match fx.as_slice() {
        [Effect::Preview { ticket, .. }] => *ticket,
        other => panic!("{other:?}"),
    };
    let ticket = ticket_of(v.model.update(M::MakeRule));
    assert!(said(&v, "Counting what it finds here…"));
    let _ = v.apply(M::RuleSaved {
        id: 1,
        ticket,
        result: Ok("Saved for this session".into()),
    });
    assert!(said(&v, "Saved for this session"));
    let fx = v
        .model
        .update(M::RuleMatching(super::model::Matching::Literal));
    assert!(
        fx.is_empty(),
        "a literal for every session is refused: {fx:?}"
    );
    assert!(said(
        &v,
        "a literal is a secret: keep it for the session, or name its vault entry",
    ));
    let _ = v.apply(M::RuleSaved {
        id: 1,
        ticket: ticket + 1,
        result: Err("the rules list is full".into()),
    });
    assert!(said(&v, "the rules list is full"));
}

#[test]
fn a_traffic_count_replaces_the_event_count_and_a_repository_commit_is_copyable() {
    let (mut v, _rt, _dir) = pressed_read();
    let generation = v.model.generation();
    let _ = v.apply(M::Trafficked {
        generation,
        result: Ok(mono_agents::audit::Traffic {
            requests: 2,
            bytes_out: 2048,
            bytes_in: 300,
            hits: 1,
            denials: 0,
        }),
    });
    assert!(said(
        &v,
        "2 requests · 2 KB out · 300 B in · 1 hits · 0 refused"
    ));
    let _ = v.apply(M::Committed {
        generation,
        id: 1,
        result: Ok(Some(super::model::CommitLine {
            id: "fedcba9876543210".into(),
            subject: "add acme".into(),
            of_file: false,
        })),
    });
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click(crate::testing::ph(crate::icons::ui::Ui::Copy).as_str())
        .unwrap();
    let got: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(got.iter().any(|m| m.contains("CopyCommit")), "{got:?}");
}

fn rules_job(fx: &[model::Effect]) -> u64 {
    match fx {
        [
            model::Effect::Rules(
                super::rules::Effect::Load { job, .. } | super::rules::Effect::Write { job, .. },
            ),
        ] => *job,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_rules_page_words_every_state_it_can_be_in() {
    use super::rules::{Matcher, Msg as R, Tested};
    use mono_core::domain::RepoId;
    use mono_core::redact::{Match, Rule, builtin_rules};
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("settings.db");
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        Some(db),
        LocalZone::utc(),
    );
    open(&mut v);
    let _ = v.apply(M::Section(super::shape::Section::Rules));
    let shows = |v: &AuditView, text: &str| {
        let mut ui = simulator(v.view(Look::DEFAULT));
        assert!(ui.find(text).is_ok(), "{text}");
    };
    let fx = v.model.update(M::Rules(R::Scope(None)));
    shows(&v, "Reading the rules…");
    let job = rules_job(&fx);
    v.model.update(M::Rules(R::Loaded {
        job,
        result: Err("settings are unreadable".into()),
    }));
    shows(&v, "settings are unreadable");
    let id = RepoId::new();
    for (own, said) in [
        (
            false,
            "The global list; a rule added here is this project's own",
        ),
        (
            true,
            "This project's rules first, then the global list; only its own change here",
        ),
    ] {
        let fx = v.model.update(M::Rules(R::Scope(Some(id))));
        let job = rules_job(&fx);
        v.model.update(M::Rules(R::Loaded {
            job,
            result: Ok(rules::Listed::clean(builtin_rules(), own)),
        }));
        shows(&v, said);
    }
    let fx = v.model.update(M::Rules(R::Scope(None)));
    let job = rules_job(&fx);
    let mut list = vec![Rule::new("acme-mine", Match::Pattern("acme-[0-9]+".into()))];
    list.extend(builtin_rules());
    v.model.update(M::Rules(R::Loaded {
        job,
        result: Ok(rules::Listed::clean(list, false)),
    }));
    shows(&v, "acme-mine");
    shows(&v, "pk-block");
    assert!(
        simulator(v.view(Look::DEFAULT))
            .snapshot(&Look::DEFAULT.iced_theme())
            .is_ok()
    );
    v.model.update(M::Rules(R::Matcher(Matcher::Secret)));
    shows(&v, "e.g. ACME_DB_PASSWORD");
    v.model.update(M::Rules(R::Save));
    shows(&v, "name the rule");
    v.model.update(M::Rules(R::Id("acme-db".into())));
    v.model.update(M::Rules(R::Save));
    shows(&v, "name a vault entry");
    v.model
        .update(M::Rules(R::Value("ACME_DB_PASSWORD".into())));
    let fx = v.model.update(M::Rules(R::Save));
    let job = rules_job(&fx);
    v.model.update(M::Rules(R::Written {
        job,
        result: Ok(rules::Listed::clean(builtin_rules(), false)),
    }));
    shows(&v, "Saved");
    v.model.update(M::Rules(R::Remask));
    shows(&v, "Re-masking…");
    v.model
        .update(M::Rules(R::Remasked(Ok("Masked 3 records".into()))));
    shows(&v, "Masked 3 records");
    v.model.update(M::Rules(R::Remask));
    v.model
        .update(M::Rules(R::Remasked(Err("archive is locked".into()))));
    shows(&v, "archive is locked");
    let ticket = |fx: Vec<model::Effect>| match fx.as_slice() {
        [model::Effect::Rules(super::rules::Effect::Test { ticket, .. })] => *ticket,
        other => panic!("{other:?}"),
    };
    let t = ticket(v.model.update(M::Rules(R::Test("x".into()))));
    v.model.update(M::Rules(R::Tested {
        ticket: t,
        result: Ok(Tested {
            text: "x".into(),
            hits: Vec::new(),
            denied: Some("deny-acme".into()),
        }),
    }));
    shows(&v, "Refused by rule deny-acme");
    shows(&v, super::rules::NO_HIT);
    let t = ticket(v.model.update(M::Rules(R::Test("y".into()))));
    v.model.update(M::Rules(R::Tested {
        ticket: t,
        result: Err("the test failed".into()),
    }));
    shows(&v, "the test failed");
}

#[test]
fn a_press_on_a_rules_switch_asks_to_toggle_that_rule() {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("settings.db");
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        Some(db),
        LocalZone::utc(),
    );
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Rules));
    settle(&mut v, t);
    let probe = |left: f32| -> String {
        let mut ui = simulator(v.view(Look::DEFAULT));
        let at = ui.find("pk-block").unwrap().bounds();
        ui.point_at(iced::Point::new(at.x - left, at.center_y()));
        ui.simulate(iced_test::simulator::click());
        format!("{:?}", ui.into_messages().collect::<Vec<_>>())
    };
    let hit = (1..40_u8)
        .map(|n| probe(f32::from(n) * 2.0))
        .find(|said| said.contains("Toggle("));
    assert!(hit.is_some(), "a press left of the id toggles the rule");
}

#[test]
fn a_secret_rule_is_drawn_above_an_allow_placed_first_and_says_so() {
    use mono_core::redact::{Action, Match, Rule};
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("settings.db");
    let rules::Listed { rules: base, .. } = jobs::load_rules(Some(&db), None).unwrap();
    let mut allow = Rule::new("allow-1", Match::Pattern("[A-Za-z0-9]{17}".into()));
    allow.action = Action::Allow;
    let mut list = vec![allow];
    list.extend(base.iter().cloned());
    list.push(Rule::new("db-mask", Match::Secret("db".into())));
    jobs::save_rules(Some(&db), None, &base, &list).unwrap();
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        Some(db),
        LocalZone::utc(),
    );
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Rules));
    settle(&mut v, t);
    let mut ui = simulator(v.rules_view(Look::DEFAULT, 900.0));
    let mut y = |t: &str| ui.find(t).unwrap_or_else(|_| panic!("{t}")).bounds().y;
    let caption = format!(
        "{} \u{2022} vault entry db \u{2022} yours",
        super::rules_view::PINNED
    );
    let (secret, first, said) = (y("db-mask"), y("allow-1"), y(caption.as_str()));
    assert!(secret < first, "pinned on top: {secret} {first}");
    assert!(
        said > secret && said < first,
        "the caption is the pinned row's"
    );
}

#[test]
fn the_rules_page_marks_a_refused_stored_rule_and_removing_it_saves() {
    use super::rules::Msg as R;
    use mono_core::redact::{Action, Match, Rule, builtin_rules};
    use mono_core::settings::{Scope, SessionAudit, Settings};
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let db = dir.path().join("settings.db");
    let mut bad = Rule::new("db-allow", Match::Secret("ACME_DB".into()));
    bad.action = Action::Allow;
    let mut stored = builtin_rules();
    stored.insert(0, bad);
    let text = serde_json::to_string(&serde_json::to_string(&stored).unwrap()).unwrap();
    let store = mono_core::store::Store::open(&db).unwrap();
    mono_core::settings::Setting::AuditRules
        .plant(store.conn(), &text)
        .unwrap();
    drop(store);
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::default(),
        Some(db.clone()),
        LocalZone::utc(),
    );
    open(&mut v);
    let (t, _) = v.apply(M::Section(super::shape::Section::Rules));
    settle(&mut v, t);
    let banner = format!("{}: db-allow", super::rules::FAULTY);
    {
        let mut ui = simulator(v.rules_view(Look::DEFAULT, 900.0));
        assert!(ui.find(banner.as_str()).is_ok(), "the banner names it");
        assert!(ui.find(super::rules_view::REFUSED).is_ok(), "the row's tag");
        assert!(ui.find("db-allow").is_ok(), "the rule is listed");
    }
    let (t, _) = v.apply(M::Rules(R::Remove(0)));
    settle(&mut v, t);
    assert!(v.model.rules().faults().is_empty());
    let mut ui = simulator(v.rules_view(Look::DEFAULT, 900.0));
    assert!(ui.find(banner.as_str()).is_err(), "the banner is gone");
    assert!(ui.find("db-allow").is_err(), "the rule is gone");
    let settings = Settings::open_at(&db).unwrap();
    assert!(SessionAudit::load(&settings, &Scope::Global).is_ok());
}

fn store_rules_row(db: &std::path::Path, list: &[mono_core::redact::Rule]) {
    let text = serde_json::to_string(&serde_json::to_string(list).unwrap()).unwrap();
    let store = mono_core::store::Store::open(db).unwrap();
    mono_core::settings::Setting::AuditRules
        .plant(store.conn(), &text)
        .unwrap();
}

#[test]
fn two_refused_rules_go_one_write_at_a_time_in_one_part_or_two() {
    use mono_core::redact::{Action, Match, Rule, builtin_rules};
    use mono_core::settings::{Scope, SessionAudit, Settings};
    let allow = |id: &str| {
        let mut r = Rule::new(id, Match::Secret(id.to_uppercase()));
        r.action = Action::Allow;
        r
    };
    let refused = |db: &std::path::Path| {
        let s = Settings::open_at(db).unwrap();
        SessionAudit::load(&s, &Scope::Global).is_err()
    };
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("settings.db");
    let mut two = builtin_rules();
    two.insert(0, allow("db-a"));
    two.insert(1, allow("db-b"));
    store_rules_row(&db, &two);
    let read = jobs::load_rules(Some(&db), None).unwrap();
    assert_eq!(read.faults.len(), 2);
    let one = jobs::save_rules(Some(&db), None, &read.rules, &two[1..]).unwrap();
    assert_eq!(one.faults.len(), 1, "one mark left");
    assert!(refused(&db), "sessions wait for the last one");
    let none = jobs::save_rules(Some(&db), None, &one.rules, &two[2..]).unwrap();
    assert!(none.faults.is_empty());
    assert!(!refused(&db), "sessions start again");
    let acme = repo_at(&db, "acme");
    let mut theirs = allow("acme-db");
    mono_core::settings::pin_to_project(&mut theirs, acme);
    let mut split = vec![theirs];
    split.push(allow("db-a"));
    split.extend(builtin_rules());
    store_rules_row(&db, &split);
    let seen = jobs::load_rules(Some(&db), Some(acme)).unwrap();
    let ids: Vec<&str> = seen.faults.iter().map(|m| m.error.id.as_str()).collect();
    assert_eq!(ids, ["acme-db", "db-a"]);
    let mine = jobs::save_rules(Some(&db), Some(acme), &seen.rules, &seen.rules[1..]).unwrap();
    assert!(!mine.own, "the project's own rule went");
    assert!(refused(&db));
    let global = jobs::load_rules(Some(&db), None).unwrap();
    let left = global.rules.iter().position(|r| r.id == "db-a").unwrap();
    let mut fixed = global.rules.clone();
    fixed[left].action = Action::Mask;
    let done = jobs::save_rules(Some(&db), None, &global.rules, &fixed).unwrap();
    assert!(done.faults.is_empty(), "fixed in place");
    assert!(!refused(&db));
}
