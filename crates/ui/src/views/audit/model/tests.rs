use mono_agents::audit::{Detail, Hit, Kind};
use time::macros::datetime;

use super::*;
use crate::theme;

pub(crate) fn hit(id: i64, subject: &str) -> Hit {
    Hit {
        id,
        at: "2026-10-20T06:07:08.000Z".into(),
        session: "0192f0a0-0000-7000-8000-000000000000".into(),
        repo: None,
        kind: "command".into(),
        actor: "agent".into(),
        subject: subject.into(),
        cwd: None,
        outcome: "allowed".into(),
        policy_rule: None,
        parent: None,
        source: "shim".into(),
        excerpt: None,
        truncated: false,
        tool_use_id: None,
        tool: None,
        wire_bytes: None,
        hits: None,
    }
}

fn opened(ids: &[i64]) -> AuditModel {
    let mut m = AuditModel::default();
    let fx = m.update(Msg::Opened);
    assert!(
        matches!(
            &fx[..],
            [Effect::Upstream, Effect::Query { generation: 1, .. }]
        ),
        "{fx:?}"
    );
    let hits = ids
        .iter()
        .rev()
        .map(|&i| hit(i, &format!("e{i}")))
        .collect();
    m.update(Msg::Read {
        generation: 1,
        result: Ok(hits),
    });
    m
}

fn ids(m: &AuditModel) -> Vec<i64> {
    m.rows().iter().map(|h| h.id).collect()
}

#[test]
fn the_filters_name_every_chosen_value_and_nothing_else() {
    let now = datetime!(2026-10-20 10:30 UTC);
    let kyiv = LocalZone::fixed(time::UtcOffset::from_hms(3, 0, 0).unwrap());
    assert_eq!(
        Query::default().filters(now, &kyiv),
        Filters {
            limit: Some(READ),
            kinds: Section::Command
                .every()
                .into_iter()
                .map(|k| k.as_str().to_owned())
                .collect(),
            ..Filters::default()
        }
    );
    let repo = RepoId::new();
    let q = Query {
        text: "ssh".into(),
        session: "  s-1 ".into(),
        repo: Some(repo),
        kind: Some(Kind::Command),
        actor: Actor::Engineer,
        outcome: Outcome::Exit,
        since: Since::Today,
        has_hits: true,
        path: None,
        section: Section::Gateway,
    };
    let f = q.filters(now, &kyiv);
    assert!(f.kinds.is_empty() && f.has_hits, "one kind asked");
    assert_eq!(f.session.as_deref(), Some("s-1"));
    assert_eq!(f.repo, Some(repo.0.to_string()));
    assert_eq!(f.kind.as_deref(), Some("command"));
    assert_eq!(
        (f.actor.as_deref(), f.outcome.as_deref()),
        (Some("engineer"), Some("exit"))
    );
    assert_eq!(
        f.since.as_deref(),
        Some("2026-10-20T00:00:00+03:00"),
        "local midnight"
    );
    assert_eq!(
        Since::Week.bound(now, &LocalZone::utc()).as_deref(),
        Some("2026-10-13T10:30:00Z")
    );
    assert_eq!(Since::All.bound(now, &kyiv), None);
    let words: Vec<&str> = Outcome::ALL.iter().map(|o| o.label()).collect();
    assert_eq!(words, ["Any", "Allowed", "Denied", "Exited", "Error"]);
    let who: Vec<&str> = Actor::ALL.iter().map(|a| a.label()).collect();
    assert_eq!(who, ["Anyone", "Agent", "Engineer"]);
    let when: Vec<&str> = Since::ALL.iter().map(|s| s.label()).collect();
    assert_eq!(when, ["Today", "7 days", "All"]);
}

#[test]
fn the_stream_is_drawn_newest_first_with_the_newest_kept_in_view() {
    let mut m = AuditModel::default();
    m.update(Msg::Opened);
    let fx = m.update(Msg::Read {
        generation: 1,
        result: Ok(vec![hit(3, "c"), hit(2, "b"), hit(1, "a")]),
    });
    assert_eq!(ids(&m), [3, 2, 1], "newest at the top");
    assert_eq!(fx, [Effect::End]);
    assert!(m.following() && !m.reading());
}

#[test]
fn a_filter_change_starts_a_generation_and_drops_older_answers() {
    let mut m = opened(&[1, 2]);
    let fx = m.update(Msg::Kind(Some(Kind::FileWrite)));
    assert!(
        matches!(&fx[..], [Effect::Query { generation: 2, query }] if query.kind == Some(Kind::FileWrite))
    );
    assert!(
        m.rows().is_empty() && m.reading(),
        "the old rows are not drawn"
    );
    assert!(m.update(Msg::Kind(Some(Kind::FileWrite))).is_empty());
    assert!(
        m.update(Msg::Read {
            generation: 1,
            result: Ok(vec![hit(9, "late")]),
        })
        .is_empty()
    );
    assert!(m.rows().is_empty(), "an older answer is dropped");
    m.update(Msg::Read {
        generation: 2,
        result: Ok(vec![hit(5, "w")]),
    });
    assert_eq!(ids(&m), [5]);
    for msg in [
        Msg::Repo(Some(RepoId::new())),
        Msg::Actor(Actor::Agent),
        Msg::Outcome(Outcome::Denied),
        Msg::Since(Since::Week),
    ] {
        let before = m.generation();
        let fx = m.update(msg);
        assert_eq!(m.generation(), before + 1);
        assert!(matches!(&fx[..], [Effect::Query { .. }]));
    }
}

#[test]
fn typing_waits_for_the_pause_and_only_the_last_ticket_reads() {
    let mut m = opened(&[1]);
    let first = m.update(Msg::Text("ss".into()));
    let second = m.update(Msg::Text("ssh".into()));
    assert_eq!(
        (first, second),
        (vec![Effect::Settle(2)], vec![Effect::Settle(3)])
    );
    assert!(
        m.update(Msg::Settled(2)).is_empty(),
        "an older pause reads nothing"
    );
    let fx = m.update(Msg::Settled(3));
    assert!(matches!(&fx[..], [Effect::Query { generation: 3, query }] if query.text == "ssh"));
    let fx = m.update(Msg::Session("s-1".into()));
    assert_eq!(fx, [Effect::Settle(4)]);
    assert_eq!(m.query().session, "s-1");
}

#[test]
fn a_new_event_reads_what_arrived_and_appends_it_while_following() {
    let mut m = opened(&[1, 2]);
    let fx = m.update(Msg::Arrived);
    assert!(
        matches!(
            &fx[..],
            [Effect::Live {
                generation: 1,
                after: 2,
                ..
            }]
        ),
        "{fx:?}"
    );
    assert!(m.update(Msg::Arrived).is_empty());
    let fx = m.update(Msg::Lived {
        generation: 1,
        result: Ok(vec![hit(4, "d"), hit(3, "c"), hit(2, "dup")]),
    });
    assert_eq!(ids(&m), [4, 3, 2, 1], "only newer rows, newest first");
    assert!(
        matches!(&fx[..], [Effect::End, Effect::Live { after: 4, .. }]),
        "{fx:?}"
    );
    let fx = m.update(Msg::Lived {
        generation: 1,
        result: Ok(Vec::new()),
    });
    assert!(fx.is_empty(), "nothing new, nothing to reveal");
}

#[test]
fn a_live_answer_of_an_old_generation_is_dropped() {
    let mut m = opened(&[1]);
    m.update(Msg::Arrived);
    m.update(Msg::Outcome(Outcome::Denied));
    let fx = m.update(Msg::Lived {
        generation: 1,
        result: Ok(vec![hit(7, "x")]),
    });
    assert!(fx.is_empty() && m.rows().is_empty());
    assert!(m.update(Msg::Arrived).is_empty());
    let fx = m.update(Msg::Read {
        generation: 2,
        result: Ok(vec![hit(8, "y")]),
    });
    assert!(
        matches!(
            &fx[..],
            [
                Effect::Live {
                    generation: 2,
                    after: 8,
                    ..
                },
                Effect::End
            ]
        ),
        "{fx:?}"
    );
}

#[test]
fn a_scroll_down_stops_following_and_the_toggle_resumes_it() {
    let mut m = opened(&[1, 2, 3]);
    let at = |offset, max| Msg::Scrolled { offset, max };
    m.update(at(0.0, 400.0));
    assert!(m.following(), "the newest row is where it rests");
    m.update(at(0.4, 400.0));
    assert!(m.following(), "a jitter of less than a pixel keeps it");
    m.update(at(120.0, 400.0));
    assert!(!m.following(), "a scroll into the older rows stops it");
    let fx = m.update(Msg::Lived {
        generation: 1,
        result: Ok(vec![hit(4, "d")]),
    });
    assert!(fx.is_empty(), "no jump to the end while stopped");
    assert_eq!(m.update(Msg::Follow), [Effect::End]);
    assert!(m.following());
    assert!(m.update(Msg::Follow).is_empty());
    assert!(!m.following());
}

#[test]
fn a_closed_page_ignores_the_bus_and_reads_again_when_shown() {
    let mut m = opened(&[1]);
    m.update(Msg::Closed);
    assert!(m.update(Msg::Arrived).is_empty());
    let fx = m.update(Msg::Opened);
    assert!(matches!(&fx[..], [Effect::Query { generation: 2, .. }]));
    m.update(Msg::Read {
        generation: 2,
        result: Ok(vec![hit(1, "a")]),
    });
    assert!(
        m.update(Msg::Opened).is_empty(),
        "shown again while open: kept"
    );
}

#[test]
fn why_lists_one_path_newest_first_across_sessions() {
    let mut m = opened(&[1]);
    m.update(Msg::Text("old".into()));
    let fx = m.update(Msg::Why("/w/acme/src/a.rs".into()));
    let Some(Effect::Query { query, .. }) = fx.first() else {
        panic!("{fx:?}");
    };
    assert_eq!(query.path.as_deref(), Some("/w/acme/src/a.rs"));
    assert!(query.text.is_empty() && query.session.is_empty());
    assert!(m.following(), "every list follows the newest row");
    m.update(Msg::Read {
        generation: m.generation(),
        result: Ok(vec![hit(3, "c"), hit(2, "b")]),
    });
    assert_eq!(ids(&m), [3, 2], "newest first");
    m.update(Msg::Arrived);
    m.update(Msg::Lived {
        generation: m.generation(),
        result: Ok(vec![hit(5, "e"), hit(4, "d")]),
    });
    assert_eq!(ids(&m), [5, 4, 3, 2], "a new one goes on top");
    let fx = m.update(Msg::ClearPath);
    assert!(matches!(&fx[..], [Effect::Query { query, .. }] if query.path.is_none()));
    assert!(m.following());
}

#[test]
fn a_press_reads_the_detail_and_the_commit_of_a_known_project() {
    let repo = RepoId::new();
    let mut m = AuditModel::default();
    m.set_projects(vec![Project {
        id: repo,
        name: "acme".into(),
        root: "/w/acme".into(),
    }]);
    m.update(Msg::Opened);
    let mut known = hit(2, "b");
    known.repo = Some(repo.0.to_string());
    m.update(Msg::Read {
        generation: 1,
        result: Ok(vec![known.clone(), hit(1, "a")]),
    });
    assert_eq!(m.project_name(known.repo.as_deref()), Some("acme"));
    let fx = m.update(Msg::Press(2));
    assert_eq!(
        fx,
        [
            Effect::Detail {
                generation: 1,
                id: 2
            },
            Effect::Facts {
                generation: 1,
                id: 2
            },
            Effect::Commit {
                generation: 1,
                id: 2,
                root: "/w/acme".into(),
                path: None,
                at: known.at,
            }
        ]
    );
    let fx = m.update(Msg::Press(1));
    assert_eq!(
        fx,
        [
            Effect::Detail {
                generation: 1,
                id: 1
            },
            Effect::Facts {
                generation: 1,
                id: 1
            }
        ]
    );
    assert_eq!(
        m.selected().unwrap().commit,
        Some(Ok(None)),
        "no project, no log"
    );
    assert!(m.update(Msg::Press(9)).is_empty());
    let mut write = hit(3, "/w/acme/src/a.rs");
    write.kind = "file_write".into();
    write.repo = Some(repo.0.to_string());
    m.update(Msg::Arrived);
    m.update(Msg::Lived {
        generation: 1,
        result: Ok(vec![write]),
    });
    let fx = m.update(Msg::Press(3));
    assert!(
        matches!(&fx[..], [_, _, Effect::Commit { path: Some(p), .. }] if p == "/w/acme/src/a.rs"),
        "{fx:?}"
    );
}

#[test]
fn a_detail_is_kept_only_for_its_event_and_generation() {
    let mut m = opened(&[1, 2]);
    m.update(Msg::Press(1));
    let detail = |id, payload: &str| Detail {
        hit: hit(id, "x"),
        payload: Some(payload.into()),
        cut: false,
        unreadable: false,
    };
    m.update(Msg::Detailed {
        generation: 1,
        id: 2,
        result: Ok(Some(Box::new(detail(2, "other")))),
    });
    assert_eq!(m.selected().unwrap().detail, None, "another event's detail");
    m.update(Msg::Detailed {
        generation: 1,
        id: 1,
        result: Ok(Some(Box::new(detail(1, "line one")))),
    });
    assert!(matches!(&m.selected().unwrap().detail, Some(Ok(d)) if d.hit.id == 1));
    m.update(Msg::Facted {
        generation: 1,
        id: 2,
        result: Ok(Box::default()),
    });
    assert_eq!(m.selected().unwrap().facts, None, "another event's facts");
    m.update(Msg::Committed {
        generation: 1,
        id: 1,
        result: Ok(Some(CommitLine {
            id: "abc123".into(),
            subject: "Fix".into(),
            of_file: false,
        })),
    });
    assert_eq!(
        m.update(Msg::CopyCommit),
        [Effect::Act(Act::Copy("abc123".into()))]
    );
    m.update(Msg::Since(Since::Today));
    assert!(m.selected().is_none());
    m.update(Msg::Detailed {
        generation: 1,
        id: 1,
        result: Ok(None),
    });
    assert!(m.selected().is_none());
    assert!(m.update(Msg::CopyCommit).is_empty());
}

#[test]
fn a_gone_or_failed_detail_says_so() {
    let mut m = opened(&[1]);
    m.update(Msg::Press(1));
    m.update(Msg::Detailed {
        generation: 1,
        id: 1,
        result: Ok(None),
    });
    assert_eq!(
        m.selected().unwrap().detail,
        Some(Err("the event is gone".into()))
    );
    m.update(Msg::CloseDetail);
    assert!(m.selected().is_none());
}

#[test]
fn the_session_link_needs_a_known_project_and_a_session_id() {
    let repo = RepoId::new();
    let mut m = AuditModel::default();
    m.set_projects(vec![Project {
        id: repo,
        name: "acme".into(),
        root: "/w/acme".into(),
    }]);
    m.update(Msg::Opened);
    let mut h = hit(1, "a");
    h.repo = Some(repo.0.to_string());
    let mut engineer = hit(2, "b");
    engineer.session = "engineer".into();
    engineer.repo = h.repo.clone();
    m.update(Msg::Read {
        generation: 1,
        result: Ok(vec![engineer.clone(), h.clone()]),
    });
    m.update(Msg::Press(1));
    m.update(Msg::Detailed {
        generation: 1,
        id: 1,
        result: Ok(Some(Box::new(Detail {
            hit: h.clone(),
            payload: None,
            cut: false,
            unreadable: false,
        }))),
    });
    assert!(m.session_linked());
    let id = SessionId::parse(&h.session).unwrap();
    assert_eq!(
        m.update(Msg::OpenSession),
        [Effect::Act(Act::Session { repo, id })]
    );
    m.update(Msg::Press(2));
    m.update(Msg::Detailed {
        generation: 1,
        id: 2,
        result: Ok(Some(Box::new(Detail {
            hit: engineer,
            payload: None,
            cut: false,
            unreadable: false,
        }))),
    });
    assert!(!m.session_linked());
    assert!(m.update(Msg::OpenSession).is_empty());
}

#[test]
fn a_failed_read_is_said_and_clears_the_rows() {
    let mut m = AuditModel::default();
    m.update(Msg::Opened);
    m.update(Msg::Read {
        generation: 1,
        result: Err("the audit archive is not open".into()),
    });
    assert_eq!(m.error(), Some("the audit archive is not open"));
    assert!(m.rows().is_empty() && !m.reading());
    m.update(Msg::Arrived);
    m.update(Msg::Lived {
        generation: 1,
        result: Err("locked".into()),
    });
    assert_eq!(m.error(), Some("locked"));
}

#[test]
fn the_stream_keeps_its_newest_rows_only() {
    let all: Vec<i64> = (1..=i64::try_from(KEPT).unwrap()).collect();
    let mut m = opened(&all);
    m.update(Msg::Arrived);
    m.update(Msg::Lived {
        generation: 1,
        result: Ok(vec![hit(i64::try_from(KEPT).unwrap() + 1, "new")]),
    });
    assert_eq!(m.rows().len(), KEPT);
    let newest = i64::try_from(KEPT).unwrap() + 1;
    assert_eq!(m.rows()[0].id, newest, "the newest at the top");
    assert_eq!(m.rows()[KEPT - 1].id, 2, "the oldest one dropped");
}

#[test]
fn lines_times_tones_and_the_meta_parts() {
    assert_eq!(line_ranges("a\nbc\n"), [(0, 1), (2, 4)]);
    assert_eq!(line_ranges("x"), [(0, 1)]);
    assert_eq!(line_ranges(""), [(0, 0)]);
    let long = format!("{}é{}", "a".repeat(LINE_MAX - 1), "b".repeat(5));
    let parts = line_ranges(&long);
    assert_eq!(
        parts,
        [(0, LINE_MAX - 1), (LINE_MAX - 1, long.len())],
        "cut before é"
    );
    let kyiv = LocalZone::fixed(time::UtcOffset::from_hms(3, 0, 0).unwrap());
    assert_eq!(when("2026-10-20T22:07:08.500Z", &kyiv), "10-21 01:07:08");
    assert_eq!(when("not a time", &kyiv), "not a time");
    assert_eq!(outcome_tone(Look::DEFAULT, "denied"), theme::REMOVED);
    assert_eq!(outcome_tone(Look::DEFAULT, "error"), theme::REMOVED);
    assert_eq!(outcome_tone(Look::DEFAULT, "exit:2"), theme::MODIFIED);
    assert_eq!(outcome_tone(Look::DEFAULT, "exit:0"), theme::TEXT_MUTED);
    assert_eq!(outcome_tone(Look::DEFAULT, "allowed"), theme::TEXT_MUTED);
    let h = hit(1, "ls");
    assert_eq!(
        meta_parts(&h, Some("acme"), &LocalZone::utc()),
        ["command", "agent", "acme", "0192f0a0", "10-20 06:07:08"]
    );
    let mut bare = hit(2, "x");
    bare.repo = Some("r-1".into());
    assert_eq!(meta_parts(&bare, None, &LocalZone::utc())[2], "r-1");
}

fn facts_with(sent: &str) -> Facts {
    Facts {
        section: Section::Gateway,
        sent: Block::plain(sent, &[]),
        why: Some(WhyLink {
            response: 40,
            inferred: true,
        }),
        ..Facts::default()
    }
    .shaped()
}

fn selected(m: &mut AuditModel, id: i64, h: Hit, facts: Facts) {
    m.update(Msg::Press(id));
    let g = m.generation();
    m.update(Msg::Detailed {
        generation: g,
        id,
        result: Ok(Some(Box::new(Detail {
            hit: h,
            payload: None,
            cut: false,
            unreadable: false,
        }))),
    });
    m.update(Msg::Facted {
        generation: g,
        id,
        result: Ok(Box::new(facts)),
    });
}

#[test]
fn a_nav_row_lists_its_kinds_and_rules_read_their_list_instead() {
    let mut m = opened(&[1]);
    let fx = m.update(Msg::Section(Section::Gateway));
    let [Effect::Query { query, .. }] = fx.as_slice() else {
        panic!("{fx:?}")
    };
    let f = query.filters(datetime!(2026-10-20 10:30 UTC), &LocalZone::utc());
    assert_eq!(f.kinds, ["request", "response"]);
    assert!(m.update(Msg::Section(Section::Gateway)).is_empty());
    let fx = m.update(Msg::Session("s-1".into()));
    let ticket = m.generation();
    assert_eq!(fx, [Effect::Settle(ticket)]);
    let fx = m.update(Msg::Settled(ticket));
    assert!(
        matches!(&fx[..], [Effect::Query { .. }, Effect::Traffic { session, .. }] if session == "s-1"),
        "{fx:?}"
    );
    let t = Traffic {
        requests: 2,
        bytes_out: 2048,
        bytes_in: 300,
        hits: 1,
        denials: 0,
    };
    m.update(Msg::Trafficked {
        generation: ticket,
        result: Ok(t),
    });
    assert_eq!(m.traffic(), Some(&Ok(t)));
    assert_eq!(
        traffic_line(&t),
        "2 requests · 2 KB out · 300 B in · 1 hits · 0 refused"
    );
    m.update(Msg::HasHits);
    assert!(
        m.query().has_hits && m.traffic().is_none(),
        "a new generation"
    );
    let fx = m.update(Msg::Section(Section::Rules));
    assert!(
        matches!(&fx[..], [Effect::Rules(rules::Effect::Load { .. })]),
        "{fx:?}"
    );
    assert!(
        m.update(Msg::Arrived).is_empty(),
        "the rules page reads no rows"
    );
    m.update(Msg::Upstream(Some("api.example.com".into())));
    assert_eq!(m.domain(), Some("api.example.com"));
}

#[test]
fn a_picked_line_makes_a_rule_previewed_and_saved_for_the_project() {
    let repo = RepoId::new();
    let mut m = AuditModel::default();
    m.set_projects(vec![Project {
        id: repo,
        name: "acme".into(),
        root: "/w/acme".into(),
    }]);
    m.update(Msg::Opened);
    let mut h = hit(1, "POST /v1/messages");
    h.repo = Some(repo.0.to_string());
    m.update(Msg::Read {
        generation: 1,
        result: Ok(vec![h.clone()]),
    });
    selected(&mut m, 1, h, facts_with("head\nkey=ab12cd34"));
    assert!(m.update(Msg::Pick(Pane::Sent, 1)).is_empty());
    assert_eq!(
        m.selected().unwrap().picked_text().as_deref(),
        Some("key=ab12cd34")
    );
    let fx = m.update(Msg::MakeRule);
    let [
        Effect::Preview {
            ticket,
            rule,
            texts,
            ..
        },
    ] = fx.as_slice()
    else {
        panic!("{fx:?}")
    };
    assert_eq!(rule.matcher, Match::Pattern("key=[A-Za-z0-9]{8}".into()));
    assert_eq!(texts.len(), 1);
    let draft = m.selected().unwrap().draft.clone().unwrap();
    assert_eq!(
        (draft.scope, draft.action),
        (RuleScope::Project, Action::Mask)
    );
    m.update(Msg::Previewed {
        id: 1,
        ticket: *ticket,
        result: Ok(1),
    });
    assert_eq!(
        m.selected().unwrap().draft.as_ref().unwrap().preview,
        Some(Ok(1))
    );
    assert_eq!(m.target(), Ok(Target::Repo(repo)));
    let fx = m.update(Msg::SaveRule);
    let [Effect::SaveRule { target, ticket, .. }] = fx.as_slice() else {
        panic!("{fx:?}")
    };
    assert_eq!(target, &Target::Repo(repo));
    assert!(m.update(Msg::SaveRule).is_empty(), "one save at a time");
    m.update(Msg::RuleSaved {
        id: 1,
        ticket: *ticket,
        result: Ok("saved".into()),
    });
    let d = m.selected().unwrap().draft.clone().unwrap();
    assert_eq!((d.saving, d.saved), (false, Some(Ok("saved".into()))));
    m.update(Msg::CloseRule);
    assert!(m.selected().unwrap().draft.is_none());
}

#[test]
fn a_literal_is_kept_only_for_the_session_and_a_bad_pattern_is_said() {
    let mut m = opened(&[1]);
    selected(&mut m, 1, hit(1, "x"), facts_with("token hunter2"));
    m.update(Msg::Pick(Pane::Sent, 0));
    m.update(Msg::MakeRule);
    assert_eq!(
        m.selected().unwrap().draft.as_ref().unwrap().scope,
        RuleScope::All,
        "no project: all"
    );
    assert!(m.update(Msg::RuleMatching(Matching::Literal)).is_empty());
    let said = |m: &AuditModel| m.selected().unwrap().draft.clone().unwrap().preview;
    assert!(matches!(said(&m), Some(Err(e)) if e.contains("session")));
    let fx = m.update(Msg::RuleScope(RuleScope::Session));
    assert!(
        matches!(&fx[..], [Effect::Preview { rule, .. }] if rule.matcher == Match::Literal("token hunter2".into()))
    );
    assert_eq!(m.target(), Ok(Target::Session(hit(1, "x").session)));
    m.update(Msg::RuleMatching(Matching::Pattern));
    let fx = m.update(Msg::RulePattern("(".into()));
    assert!(
        matches!(&fx[..], [Effect::Preview { .. }]),
        "the model compiles nothing: the pool checks the pattern"
    );
    m.update(Msg::RuleScope(RuleScope::Project));
    assert_eq!(m.target(), Err("this event has no known project".into()));
    m.update(Msg::RulePattern("hunter[0-9]".into()));
    assert!(m.update(Msg::SaveRule).is_empty());
    let saved = m.selected().unwrap().draft.clone().unwrap().saved;
    assert_eq!(saved, Some(Err("this event has no known project".into())));
    m.update(Msg::RuleMatching(Matching::Secret));
    assert!(matches!(said(&m), Some(Err(e)) if e.contains("vault")));
    let fx = m.update(Msg::RuleSecret("deploy-key".into()));
    assert!(matches!(&fx[..], [Effect::Preview { .. }]));
    m.update(Msg::RuleAction(Action::Allow));
    assert!(matches!(said(&m), Some(Err(e)) if e.contains("never allowed")));
    m.update(Msg::RuleAction(Action::Mask));
    let fx = m.update(Msg::Pick(Pane::Sent, 0));
    assert!(
        matches!(&fx[..], [Effect::Preview { .. }]),
        "a new pick re-drafts"
    );
    m.update(Msg::RuleText("hunter2".into()));
    let d = m.selected().unwrap().draft.clone().unwrap();
    assert_eq!(
        (d.text.as_str(), d.pattern.as_str()),
        ("hunter2", "[A-Za-z0-9]{7}")
    );
    m.update(Msg::RuleAction(Action::Deny));
    m.update(Msg::Previewed {
        id: 1,
        ticket: 1,
        result: Ok(9),
    });
    assert_ne!(said(&m), Some(Ok(9)), "an old preview is dropped");
}

#[test]
fn why_opens_the_response_on_the_gateway_list() {
    let mut m = opened(&[1]);
    selected(&mut m, 1, hit(1, "[\"ls\"]"), facts_with("ls"));
    let fx = m.update(Msg::OpenWhy);
    assert_eq!(m.query().section, Section::Gateway);
    let g = m.generation();
    assert!(
        matches!(&fx[..], [Effect::Query { .. }, Effect::Detail { id: 40, generation }, Effect::Facts { id: 40, .. }] if *generation == g),
        "{fx:?}"
    );
    assert_eq!(m.selected().unwrap().id, 40);
    assert!(m.update(Msg::OpenWhy).is_empty(), "no facts yet");
}

#[test]
fn fold_and_expand_act_only_on_the_event_they_were_drawn_for() {
    let mut m = AuditModel::default();
    m.update(Msg::Opened);
    let h = hit(1, "POST /v1/messages");
    m.update(Msg::Read {
        generation: 1,
        result: Ok(vec![h.clone()]),
    });
    let body = r#"{"a":{"b":"x\ny"},"c":1}"#;
    let facts = Facts {
        section: Section::Gateway,
        sent: Block::json(body, &[]),
        ..Facts::default()
    }
    .shaped();
    selected(&mut m, 1, h, facts);
    let s = m.selected().unwrap();
    let rows = &s.facts().unwrap().doc(Pane::Sent).rows;
    assert_eq!(rows[0].text, "a: {1 key}");
    assert_eq!(
        s.facts().unwrap().text_of(Pane::Sent, 0),
        None,
        "an object picks nothing"
    );
    assert_eq!(
        s.facts().unwrap().text_of(Pane::Sent, 2).as_deref(),
        Some("y")
    );
    m.update(Msg::Fold {
        id: 9,
        pane: Pane::Sent,
        row: 0,
    });
    m.update(Msg::Expand {
        id: 9,
        pane: Pane::Sent,
    });
    let s = m.selected().unwrap();
    assert!(s.folded[Pane::Sent.ix()].is_empty() && s.folds == 0 && s.full.is_none());
    m.update(Msg::Fold {
        id: 1,
        pane: Pane::Sent,
        row: 0,
    });
    m.update(Msg::Expand {
        id: 1,
        pane: Pane::Changed,
    });
    let s = m.selected().unwrap();
    assert!(s.folded[Pane::Sent.ix()].contains(&0));
    assert_eq!((s.folds, s.full), (1, Some(Pane::Changed)));
    m.update(Msg::Escape);
    assert_eq!(
        m.selected().unwrap().full,
        None,
        "Esc closes the full block"
    );
    m.update(Msg::Expand {
        id: 1,
        pane: Pane::Log,
    });
    m.update(Msg::Shrink);
    assert_eq!(m.selected().unwrap().full, None);
    m.update(Msg::Fold {
        id: 1,
        pane: Pane::Sent,
        row: 0,
    });
    let s = m.selected().unwrap();
    assert!(
        s.folded[Pane::Sent.ix()].is_empty(),
        "a second press opens it"
    );
    assert_eq!(s.folds, 2);
    assert_eq!(Pane::ALL.map(Pane::ix), [0, 1, 2, 3, 4]);
}

#[test]
fn the_agent_actor_and_every_outcome_word_reach_the_archive_filters() {
    let now = datetime!(2026-10-20 10:30 UTC);
    let asked = |actor, outcome| {
        let q = Query {
            actor,
            outcome,
            ..Query::default()
        };
        let f = q.filters(now, &LocalZone::utc());
        (f.actor, f.outcome)
    };
    assert_eq!(
        asked(Actor::Agent, Outcome::Allowed),
        (Some("agent".into()), Some("allowed".into()))
    );
    assert_eq!(
        asked(Actor::Any, Outcome::Denied),
        (None, Some("denied".into()))
    );
    assert_eq!(
        asked(Actor::Any, Outcome::Error),
        (None, Some("error".into()))
    );
}

#[test]
fn a_rule_is_made_from_a_hit_excerpt_but_never_from_a_gap_row() {
    let hit = RuleHit {
        rule: "assign".into(),
        action: "mask".into(),
        start: 0,
        len: 4,
        class: 4,
        part: "text".into(),
        tool_use_id: None,
        excerpt: "key=****".into(),
    };
    let facts = Facts {
        section: Section::Command,
        changed: vec![Change::Gap],
        log: vec![hit],
        ..Facts::default()
    }
    .shaped();
    assert_eq!(
        facts.text_of(Pane::Log, 0).as_deref(),
        Some("key=****"),
        "the log line is its excerpt"
    );
    assert_eq!(facts.text_of(Pane::Log, 3), None);
    assert_eq!(facts.text_of(Pane::Changed, 0), None, "a gap is no text");
}

#[test]
fn showing_the_page_on_the_rules_section_reads_the_rules_list() {
    let mut m = AuditModel::default();
    let first = m.update(Msg::Section(Section::Rules));
    assert!(
        matches!(&first[..], [Effect::Rules(rules::Effect::Load { .. })]),
        "{first:?}"
    );
    let fx = m.update(Msg::Opened);
    assert!(
        matches!(
            &fx[..],
            [Effect::Upstream, Effect::Rules(rules::Effect::Load { .. })]
        ),
        "{fx:?}"
    );
}

#[test]
fn rule_and_session_messages_do_nothing_without_a_selected_event() {
    let mut m = opened(&[1]);
    for msg in [
        Msg::Pick(Pane::Sent, 0),
        Msg::MakeRule,
        Msg::RuleText("x".into()),
        Msg::SaveRule,
        Msg::OpenSession,
    ] {
        let name = format!("{msg:?}");
        assert!(m.update(msg).is_empty(), "{name} acted on nothing");
    }
    assert_eq!(m.target(), Err("nothing is selected".into()));
}

#[test]
fn a_rule_cannot_be_drafted_saved_or_aimed_while_the_event_is_still_being_read() {
    let mut m = opened(&[1]);
    m.update(Msg::Press(1));
    assert!(
        m.update(Msg::RuleText("x".into())).is_empty(),
        "no draft yet"
    );
    assert!(m.update(Msg::SaveRule).is_empty(), "no draft to save");
    assert_eq!(m.target(), Err("no rule is drafted".into()));
    assert!(m.update(Msg::OpenSession).is_empty(), "no detail yet");
    m.update(Msg::MakeRule);
    assert_eq!(
        m.target(),
        Err("the event is still being read".into()),
        "a draft without its event has no target"
    );
}

#[test]
fn a_response_and_its_redactions_fold_into_the_request_row() {
    let of = |id: i64, kind: &str, parent: Option<i64>, outcome: &str, bytes: Option<u64>| Hit {
        kind: kind.into(),
        parent,
        outcome: outcome.into(),
        wire_bytes: bytes,
        ..hit(id, "POST /v1/messages")
    };
    let rows = vec![
        of(5, "response", Some(1), "status:200", Some(48 * 1024)),
        of(4, "redaction", Some(1), "masked", None),
        of(3, "redaction", Some(1), "masked", None),
        of(2, "response", Some(9), "status:500", None),
        of(1, "request", None, "allowed", Some(2048)),
    ];
    let (shown, folds) = fold(&rows);
    let ids: Vec<i64> = shown.iter().map(|h| h.id).collect();
    assert_eq!(ids, [2, 1], "an orphan response stays; the pair is one row");
    let f = &folds[&1];
    assert_eq!(f.status.as_deref(), Some("200"));
    assert_eq!(f.back, Some(48 * 1024));
    assert_eq!(f.masks, 2);
    let line = super::super::shape::summary_folded(&shown[1], Some(f));
    assert_eq!(line, "/v1/messages · 2 KB · 200 ← 48 KB · 2 masked");
}

#[test]
fn a_session_pick_names_title_project_time_and_short_id() {
    let named = mono_core::store::sessions::Named {
        id: mono_core::domain::SessionId::new(),
        title: Some(" Describe the dev project ".into()),
        repo: Some("acme".into()),
        profile_dir: Some("/dev/work".into()),
    };
    let p = SessionPick::new("0192f0a0-0000-7000", Some(&named), Some("14:57"));
    assert_eq!(
        p.label,
        "Describe the dev project · acme · 14:57 · 0192f0a0"
    );
    assert_eq!(p.profile.as_deref(), Some("/dev/work"));
    assert_eq!(SessionPick::new("abcdef0123", None, None).label, "abcdef01");
}

#[test]
fn rows_and_picks_of_another_profile_s_sessions_are_hidden() {
    let mut m = opened(&[]);
    let at = |id: i64, session: &str| Hit {
        session: session.into(),
        ..hit(id, "e")
    };
    m.update(Msg::Read {
        generation: 1,
        result: Ok(vec![at(3, "work"), at(2, "home"), at(1, "unknown")]),
    });
    let pick = |id: &str, profile: Option<&str>| SessionPick {
        id: id.into(),
        label: id.into(),
        profile: profile.map(str::to_owned),
    };
    m.update(Msg::Picks(Ok(vec![
        pick("work", Some("/dev/work")),
        pick("home", Some("/dev/home")),
    ])));
    assert_eq!(ids(&m), [3, 2, 1], "no window profile: everything");
    m.set_who(Some("/dev/work".into()));
    assert_eq!(ids(&m), [3, 1]);
    let picks: Vec<&str> = m.picks().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(picks, ["work"]);
}

#[test]
fn audit_times_and_bounds_carry_the_offset_of_their_own_instant() {
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    assert_eq!(
        when("2026-07-15T12:00:00Z", &kyiv),
        "07-15 15:00:00",
        "summer event"
    );
    assert_eq!(
        when("2026-01-15T12:00:00Z", &kyiv),
        "01-15 14:00:00",
        "winter event"
    );
    let today = |now| Since::Today.bound(now, &kyiv);
    assert_eq!(
        today(datetime!(2026-01-15 21:59 UTC)).as_deref(),
        Some("2026-01-15T00:00:00+02:00")
    );
    assert_eq!(
        today(datetime!(2026-01-15 22:01 UTC)).as_deref(),
        Some("2026-01-16T00:00:00+02:00")
    );
    assert_eq!(
        today(datetime!(2026-07-15 20:59 UTC)).as_deref(),
        Some("2026-07-15T00:00:00+03:00")
    );
    assert_eq!(
        today(datetime!(2026-07-15 21:01 UTC)).as_deref(),
        Some("2026-07-16T00:00:00+03:00")
    );
    let week = Since::Week.bound(datetime!(2026-03-30 10:00 UTC), &kyiv);
    assert_eq!(
        week.as_deref(),
        Some("2026-03-23T12:00:00+02:00"),
        "seven days back is the same instant, shown in winter time"
    );
}
