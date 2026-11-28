use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mono_core::domain::{RepoId, SessionId};
use mono_core::store::sessions::{Excerpt, Found, SessionHit};

use super::model::{
    Act, CAP, CAPPED, Effect, FileHit, FilesOut, Kind, Known, Mode, Msg as M, Nav, RankJob,
    RankList, Row, SearchModel,
};
use super::*;
use crate::theme::Look;

fn known(name: &str, group: Option<&str>, generation: u64) -> Known {
    Known {
        id: RepoId::new(),
        name: name.into(),
        group: group.map(Into::into),
        root: PathBuf::from(format!("/nonexistent/{name}")),
        generation,
    }
}

fn two() -> Vec<Known> {
    vec![known("acme", Some("Work"), 3), known("ledger", None, 0)]
}

fn paths(list: &[&str]) -> Arc<Vec<PathBuf>> {
    Arc::new(list.iter().map(PathBuf::from).collect())
}

fn session(title: &str, repo: Option<&Known>) -> SessionHit {
    SessionHit {
        id: SessionId::new(),
        title: title.into(),
        repo: repo.map(|k| k.id),
        repo_name: repo.map(|k| k.name.clone()),
        harness: "harness-a".into(),
        started_at: 0,
        excerpt: Some(Excerpt {
            text: "we ran the deploy twice".into(),
            start: 11,
            len: 6,
        }),
    }
}

fn hit(k: &Known, path: &str) -> FileHit {
    FileHit {
        repo: k.id,
        project: k.name.clone(),
        path: path.into(),
        matched: vec![0],
        generation: k.generation,
    }
}

fn up(m: &mut SearchModel, msg: M, known: &[Known]) -> Vec<Effect> {
    let mut fx = m.update(msg, known);
    if let Some(ix) = fx.iter().position(|e| matches!(e, Effect::Settle(_))) {
        let Effect::Settle(t) = fx.remove(ix) else {
            unreachable!()
        };
        fx.extend(m.update(M::Settled(t), known));
    }
    fx
}

fn kinds(fx: &[Effect]) -> Vec<&'static str> {
    fx.iter()
        .map(|e| match e {
            Effect::List { .. } => "list",
            Effect::Rank(_) => "rank",
            Effect::Sessions { .. } => "sessions",
            Effect::Focus => "focus",
            Effect::Settle(_) => "settle",
            Effect::Reveal(..) => "reveal",
            Effect::Act(_) => "act",
        })
        .collect()
}

fn listed(m: &mut SearchModel, k: &Known, files: &[&str], known: &[Known]) -> Vec<Effect> {
    up(
        m,
        M::Listed {
            repo: k.id,
            generation: k.generation,
            result: Ok(paths(files)),
        },
        known,
    )
}

fn rank_of(fx: &[Effect]) -> &RankJob {
    fx.iter()
        .find_map(|e| match e {
            Effect::Rank(j) => Some(&**j),
            _ => None,
        })
        .expect("a ranking job")
}

fn sessions_seq(fx: &[Effect]) -> u64 {
    fx.iter()
        .find_map(|e| match e {
            Effect::Sessions { seq, .. } => Some(*seq),
            _ => None,
        })
        .expect("a sessions job")
}

fn answered(ks: &[Known], files: Vec<FileHit>, found: Vec<SessionHit>) -> SearchModel {
    let mut m = SearchModel::default();
    let mut fx = up(&mut m, M::Query("a".into()), ks);
    for k in ks {
        fx = listed(&mut m, k, &["a.rs"], ks);
    }
    let job = rank_of(&fx).seq;
    let used = ks.iter().map(|k| (k.id, k.generation)).collect();
    up(
        &mut m,
        M::Files {
            seq: job,
            out: Box::new(FilesOut {
                hits: files,
                capped: false,
                used,
            }),
        },
        ks,
    );
    let seq = m.sessions_seq();
    up(
        &mut m,
        M::Sessions {
            seq,
            result: Ok(Found {
                hits: found,
                capped: false,
                ..Found::default()
            }),
        },
        ks,
    );
    m
}

#[test]
fn the_modes_are_all_sessions_files_projects_in_that_order() {
    let titles: Vec<&str> = Mode::ALL.iter().map(|m| m.title()).collect();
    assert_eq!(titles, ["All", "Sessions", "Files", "Projects"]);
    assert_eq!(Mode::default(), Mode::All);
    assert_eq!(Kind::Project.title(), "Projects");
    assert_eq!(Kind::File.title(), "Files");
    assert_eq!(Kind::Session.title(), "Sessions");
}

#[test]
fn an_empty_query_searches_nothing_and_shows_no_rows() {
    let mut m = SearchModel::default();
    let ks = two();
    assert!(up(&mut m, M::Query("  ".into()), &ks).is_empty());
    assert!(m.rows().is_empty());
    assert!(!m.has_query() && !m.pending());
    assert!(up(&mut m, M::Clear, &ks).is_empty());
}

#[test]
fn typing_filters_projects_at_once_and_starts_the_file_and_session_jobs() {
    let mut m = SearchModel::default();
    let ks = two();
    let fx = up(&mut m, M::Query("led".into()), &ks);
    assert_eq!(kinds(&fx), ["list", "list", "sessions"]);
    assert_eq!(sessions_seq(&fx), m.sessions_seq());
    assert_eq!(m.rows(), [Row::Heading(Kind::Project, 1), Row::Project(0)]);
    assert_eq!(m.project(0).unwrap().name, "ledger");
    assert!(m.pending(), "the files and sessions are awaited");
    assert_eq!(m.epoch(), 1);
}

#[test]
fn a_group_name_finds_its_projects_too() {
    let mut m = SearchModel::default();
    up(&mut m, M::Query("work".into()), &two());
    assert_eq!(m.project(0).unwrap().name, "acme");
}

#[test]
fn a_list_is_read_once_per_generation_and_ranked_when_it_arrives() {
    let mut m = SearchModel::default();
    let ks = two();
    up(&mut m, M::Query("a".into()), &ks);
    let fx = up(&mut m, M::Query("ab".into()), &ks);
    assert_eq!(kinds(&fx), ["sessions"], "the reads are in flight");
    let fx = listed(&mut m, &ks[0], &["a.rs", "b.rs"], &ks);
    let job = rank_of(&fx);
    assert_eq!(job.lists.len(), 1);
    assert_eq!((job.lists[0].generation, job.query.as_str()), (3, "ab"));
    let fx = listed(&mut m, &ks[1], &["c.rs"], &ks);
    assert_eq!(rank_of(&fx).lists.len(), 2);
    let again = up(&mut m, M::Query("abc".into()), &ks);
    assert_eq!(
        kinds(&again),
        ["rank", "sessions"],
        "fresh lists are not read again"
    );
}

#[test]
fn a_new_generation_reads_the_list_again_and_zero_is_dropped_on_open() {
    let mut m = SearchModel::default();
    let mut ks = two();
    up(&mut m, M::Query("a".into()), &ks);
    listed(&mut m, &ks.clone()[0], &["a.rs"], &ks);
    listed(&mut m, &ks.clone()[1], &["b.rs"], &ks);
    ks[0].generation = 4;
    let fx = up(&mut m, M::Changed, &ks);
    assert_eq!(kinds(&fx), ["list", "rank"]);
    assert_eq!(rank_of(&fx).lists.len(), 1, "only the ledger list is fresh");
    ks[0].generation = 4;
    let fx = up(&mut m, M::Opened, &ks);
    assert_eq!(kinds(&fx)[0], "focus");
    assert!(
        kinds(&fx).contains(&"list"),
        "the unopened list is read again"
    );
}

#[test]
fn files_from_every_project_are_grouped_with_projects_and_sessions() {
    let ks = two();
    let m = answered(
        &ks,
        vec![hit(&ks[0], "src/a.rs"), hit(&ks[1], "b.rs")],
        vec![session("Fix the login", Some(&ks[0]))],
    );
    assert_eq!(
        m.rows(),
        [
            Row::Heading(Kind::Project, 1),
            Row::Project(0),
            Row::Heading(Kind::File, 2),
            Row::File(0),
            Row::File(1),
            Row::Heading(Kind::Session, 1),
            Row::Session(0),
        ]
    );
    assert_eq!(m.selected(), 1, "the first result is selected");
    assert!(!m.pending());
}

#[test]
fn a_kind_cut_at_the_cap_adds_one_line_at_the_end() {
    let many: Vec<Known> = (0..=CAP)
        .map(|i| known(&format!("p{i}"), None, 0))
        .collect();
    let mut m = SearchModel::default();
    up(&mut m, M::Mode(Mode::Projects), &many);
    up(&mut m, M::Query("p".into()), &many);
    let rows = m.rows();
    assert_eq!(rows[0], Row::Heading(Kind::Project, CAP));
    assert_eq!(rows.len(), CAP + 2);
    assert_eq!(rows.last(), Some(&Row::Capped));
    assert!(CAPPED.starts_with("Results limited"));
    let ks = two();
    let mut m = SearchModel::default();
    let fx = up(&mut m, M::Query("a".into()), &ks);
    listed(&mut m, &ks[0], &["a.rs"], &ks);
    let seq = rank_of(&listed(&mut m, &ks[1], &["b.rs"], &ks)).seq;
    up(
        &mut m,
        M::Files {
            seq,
            out: Box::new(FilesOut {
                hits: vec![hit(&ks[0], "a.rs")],
                capped: true,
                used: vec![(ks[0].id, 3), (ks[1].id, 0)],
            }),
        },
        &ks,
    );
    assert_eq!(m.rows().last(), Some(&Row::Capped), "{fx:?}");
}

#[test]
fn an_answer_of_an_older_sequence_is_dropped() {
    let ks = two();
    let mut m = SearchModel::default();
    up(&mut m, M::Query("a".into()), &ks);
    let old = rank_of(&listed(&mut m, &ks[0], &["a.rs"], &ks)).seq;
    let fx = listed(&mut m, &ks[1], &["b.rs"], &ks);
    let new = rank_of(&fx).seq;
    assert!(new > old);
    let files = |seq, path: &str| M::Files {
        seq,
        out: Box::new(FilesOut {
            hits: vec![hit(&ks[0], path)],
            capped: false,
            used: vec![(ks[0].id, 3), (ks[1].id, 0)],
        }),
    };
    up(&mut m, files(old, "old.rs"), &ks);
    assert!(m.file(0).is_none(), "the old ranking is not shown");
    up(&mut m, files(new, "new.rs"), &ks);
    assert_eq!(m.file(0).unwrap().path, "new.rs");
    let stale = m.sessions_seq() - 1;
    up(
        &mut m,
        M::Sessions {
            seq: stale,
            result: Ok(Found {
                hits: vec![session("old", None)],
                capped: false,
                ..Found::default()
            }),
        },
        &ks,
    );
    assert!(m.session(0).is_none());
}

#[test]
fn a_ranking_of_an_older_generation_is_dropped_and_asked_again() {
    let mut ks = two();
    let mut m = SearchModel::default();
    up(&mut m, M::Query("a".into()), &ks);
    listed(&mut m, &ks[0].clone(), &["a.rs"], &ks);
    let seq = rank_of(&listed(&mut m, &ks[1].clone(), &["b.rs"], &ks)).seq;
    ks[0].generation = 4;
    let out = FilesOut {
        hits: vec![hit(&ks[0], "ghost.rs")],
        capped: false,
        used: vec![(ks[0].id, 3), (ks[1].id, 0)],
    };
    let fx = up(
        &mut m,
        M::Files {
            seq,
            out: Box::new(out),
        },
        &ks,
    );
    assert!(m.file(0).is_none(), "a ghost path is never shown");
    assert_eq!(
        kinds(&fx),
        ["list", "rank"],
        "a newer request can still win"
    );
}

#[test]
fn switching_the_mode_keeps_only_its_kind_and_cancels_the_rest() {
    let ks = two();
    let mut m = answered(
        &ks,
        vec![hit(&ks[0], "a.rs")],
        vec![session("Fix the login", Some(&ks[0]))],
    );
    let fx = up(&mut m, M::Mode(Mode::Files), &ks);
    assert_eq!(kinds(&fx)[0], "focus");
    assert!(m.project(0).is_none() && m.session(0).is_none());
    assert_eq!(m.mode(), Mode::Files);
    assert!(!kinds(&fx).contains(&"sessions"));
    let fx = up(&mut m, M::Mode(Mode::Sessions), &ks);
    assert!(kinds(&fx).contains(&"sessions"));
    assert!(m.file(0).is_none());
    assert_eq!(kinds(&up(&mut m, M::Mode(Mode::Sessions), &ks)), ["focus"]);
}

#[test]
fn a_press_on_each_kind_names_its_act() {
    let ks = two();
    let mut m = answered(
        &ks,
        vec![hit(&ks[0], "src/a.rs")],
        vec![session("Fix the login", Some(&ks[0]))],
    );
    let act = |m: &mut SearchModel, ix| match up(m, M::Press(ix), &ks).as_slice() {
        [Effect::Act(a)] => Some(a.clone()),
        _ => None,
    };
    assert_eq!(act(&mut m, 1), Some(Act::Project(m.project(0).unwrap().id)));
    assert_eq!(
        act(&mut m, 3),
        Some(Act::File {
            repo: ks[0].id,
            path: "src/a.rs".into()
        })
    );
    let sid = m.session(0).unwrap().id;
    assert_eq!(
        act(&mut m, 5),
        Some(Act::Session {
            repo: ks[0].id,
            id: sid
        })
    );
    assert_eq!(m.selected(), 5);
    assert_eq!(act(&mut m, 0), None, "a heading is not a result");
    assert_eq!(act(&mut m, 99), None);
}

#[test]
fn a_press_on_a_stale_file_is_refused_and_the_search_runs_again() {
    let mut ks = two();
    let mut m = answered(&ks, vec![hit(&ks[0], "src/a.rs")], vec![]);
    ks[0].generation = 4;
    let ix = m
        .rows()
        .iter()
        .position(|r| matches!(r, Row::File(_)))
        .unwrap();
    let fx = up(&mut m, M::Press(ix), &ks);
    assert!(!kinds(&fx).contains(&"act"), "no file is opened");
    assert!(kinds(&fx).contains(&"list"), "the list is read again");
    assert!(m.notice().unwrap().contains("changed underneath"));
}

#[test]
fn a_session_without_a_project_and_a_vanished_project_are_refused_in_words() {
    let ks = two();
    let mut m = answered(&ks, vec![], vec![session("Loose", None)]);
    let ix = m
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Session(_)))
        .unwrap();
    assert!(up(&mut m, M::Press(ix), &ks).is_empty());
    assert!(m.notice().unwrap().contains("no project"));
    let mut m = answered(&ks, vec![], vec![]);
    let ix = m
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Project(_)))
        .unwrap();
    assert!(up(&mut m, M::Press(ix), &[]).is_empty());
    assert!(m.notice().unwrap().contains("gone"));
}

#[test]
fn the_arrows_skip_headings_and_enter_presses_the_selected_row() {
    let ks = two();
    let mut m = answered(
        &ks,
        vec![hit(&ks[0], "src/a.rs")],
        vec![session("Fix the login", Some(&ks[0]))],
    );
    assert_eq!(m.selected(), 1);
    let fx = up(&mut m, M::Key(Nav::Down), &ks);
    assert!(matches!(fx[..], [Effect::Reveal(3)]));
    assert_eq!(m.selected(), 3, "the Files heading is skipped");
    up(&mut m, M::Key(Nav::Down), &ks);
    assert_eq!(m.selected(), 5);
    assert!(
        up(&mut m, M::Key(Nav::Down), &ks).is_empty(),
        "the last row"
    );
    up(&mut m, M::Key(Nav::Up), &ks);
    assert_eq!(m.selected(), 3);
    let fx = up(&mut m, M::Key(Nav::Enter), &ks);
    assert!(matches!(&fx[..], [Effect::Act(Act::File { .. })]));
    up(&mut m, M::Key(Nav::Up), &ks);
    up(&mut m, M::Key(Nav::Up), &ks);
    assert!(up(&mut m, M::Key(Nav::Up), &ks).is_empty(), "the first row");
}

#[test]
fn clear_empties_the_query_and_the_rows() {
    let ks = two();
    let mut m = answered(&ks, vec![hit(&ks[0], "a.rs")], vec![]);
    assert!(up(&mut m, M::Clear, &ks).is_empty());
    assert_eq!(m.query(), "");
    assert!(m.rows().is_empty());
}

#[test]
fn a_failed_list_or_read_and_a_lost_job_say_so_and_stop_waiting() {
    let ks = two();
    let mut m = SearchModel::default();
    up(&mut m, M::Query("a".into()), &ks);
    up(
        &mut m,
        M::Listed {
            repo: ks[0].id,
            generation: 3,
            result: Err("git is missing".into()),
        },
        &ks,
    );
    assert_eq!(m.notice(), Some("acme: git is missing"));
    let seq = m.sessions_seq();
    up(
        &mut m,
        M::Sessions {
            seq,
            result: Err("the store is not available".into()),
        },
        &ks,
    );
    assert!(m.notice().unwrap().starts_with("sessions:"));
    up(&mut m, M::Died(Kind::File), &ks);
    assert!(m.notice().unwrap().contains("files search died"));
    up(&mut m, M::Died(Kind::Session), &ks);
    assert!(!m.pending(), "nothing is waited for after both died");
}

#[test]
fn no_projects_means_no_files_and_nothing_to_wait_for() {
    let mut m = SearchModel::default();
    let fx = up(&mut m, M::Query("a".into()), &[]);
    assert_eq!(kinds(&fx), ["sessions"]);
    assert!(m.rows().is_empty());
}

#[test]
fn the_ranking_orders_files_across_projects_and_marks_the_matches() {
    let a = known("acme", None, 1);
    let b = known("ledger", None, 2);
    let job = RankJob {
        seq: 1,
        query: "lib".into(),
        lists: vec![
            RankList {
                repo: a.id,
                project: a.name.clone(),
                generation: 1,
                files: paths(&["src/lib.rs", "README.md", "src/library/mod.rs"]),
            },
            RankList {
                repo: b.id,
                project: b.name.clone(),
                generation: 2,
                files: paths(&["lib.rs", "notes.txt"]),
            },
        ],
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let out = jobs::rank(&job);
    let found: Vec<(&str, &str)> = out
        .hits
        .iter()
        .map(|h| (h.project.as_str(), h.path.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("ledger", "lib.rs"),
            ("acme", "src/lib.rs"),
            ("acme", "src/library/mod.rs")
        ]
    );
    assert_eq!(out.hits[0].matched, [0, 1, 2]);
    assert_eq!(out.hits[0].generation, 2);
    assert!(!out.capped);
    assert_eq!(out.used, [(a.id, 1), (b.id, 2)]);
    job.cancel.store(true, Ordering::Relaxed);
    assert!(jobs::rank(&job).hits.is_empty(), "a cancelled job stops");
}

#[test]
fn the_ranking_keeps_the_first_cap_files_and_says_it_cut() {
    let a = known("acme", None, 1);
    let files: Vec<PathBuf> = (0..CAP + 50)
        .map(|i| PathBuf::from(format!("f{i}.rs")))
        .collect();
    let job = RankJob {
        seq: 1,
        query: "f".into(),
        lists: vec![RankList {
            repo: a.id,
            project: "acme".into(),
            generation: 1,
            files: Arc::new(files),
        }],
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let out = jobs::rank(&job);
    assert_eq!(out.hits.len(), CAP);
    assert!(out.capped);
}

#[test]
fn the_sessions_job_reads_the_store_and_needs_one() {
    use mono_core::domain::Session;
    use mono_core::store::{Store, sessions};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    std::fs::create_dir(dir.path().join("sessions")).unwrap();
    let transcript = dir.path().join("sessions").join("fix-login.jsonl");
    let mut file = std::fs::File::create(&transcript).unwrap();
    std::io::Write::write_all(&mut file, b"first\nwe ran the DEPLOY twice\n").unwrap();
    {
        let store = Store::open(&db).unwrap();
        let s = Session {
            id: SessionId::new(),
            workstream: None,
            harness: "harness-a".into(),
            model: "model-a".into(),
            started_at: time::macros::datetime!(2026-01-02 03:04:05 UTC),
            ended_at: None,
            transcript_path: transcript,
        };
        sessions::insert(store.conn(), &s).unwrap();
    }
    let no = AtomicBool::new(false);
    let found = jobs::sessions(Some(&db), "deploy", &no, None).unwrap();
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.hits[0].title, "fix-login");
    let e = found.hits[0].excerpt.as_ref().unwrap();
    assert_eq!(e.text, "we ran the DEPLOY twice");
    assert!(jobs::sessions(None, "deploy", &no, None).is_err());
    let outside = dir.path().join("elsewhere.jsonl");
    let mut file = std::fs::File::create(&outside).unwrap();
    std::io::Write::write_all(&mut file, b"the deploy again\n").unwrap();
    {
        let store = Store::open(&db).unwrap();
        store
            .conn()
            .execute(
                "UPDATE session SET transcript_path = ?1",
                [outside.to_str().unwrap()],
            )
            .unwrap();
    }
    let found = jobs::sessions(Some(&db), "deploy", &no, None).unwrap();
    assert!(found.hits.is_empty(), "outside the sessions directory");
    assert_eq!(found.skipped, 1);
}

#[test]
fn listing_a_missing_work_tree_is_an_error_not_a_panic() {
    let root = PathBuf::from("/nonexistent/no-such-work-tree");
    assert!(jobs::list(None, &crate::testing::git_search(), &root).is_err());
}

fn view() -> (SearchView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (SearchView::new(Pool::new(rt.handle().clone()), None), rt)
}

fn msgs(v: &SearchView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    act(&mut ui);
    ui.into_messages().collect()
}

#[test]
fn the_empty_state_names_the_page_and_each_mode_with_its_key() {
    let (v, _rt) = view();
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for t in [
        "Search projects, files and sessions",
        crate::keymap::keys("Alt+1").as_str(),
        crate::keymap::keys("Alt+2").as_str(),
        crate::keymap::keys("Alt+3").as_str(),
        crate::keymap::keys("Alt+4").as_str(),
    ] {
        assert!(ui.find(t).is_ok(), "{t}");
    }
    assert!(
        ui.find(crate::keymap::keys("Ctrl+Shift+F searches text inside one project").as_str())
            .is_ok()
    );
}

#[test]
fn a_mode_chip_press_picks_that_mode() {
    let (v, _rt) = view();
    let got = msgs(&v, |ui| ui.click("Files").map(|_| ()).unwrap());
    assert!(
        matches!(got.as_slice(), [Msg::Model(M::Mode(Mode::Files))]),
        "{got:?}"
    );
}

#[test]
fn typing_in_the_box_sends_the_query() {
    let (v, _rt) = view();
    let got = msgs(&v, |ui| {
        ui.click("Search projects, files and sessions").unwrap();
        ui.typewrite("led");
    });
    assert!(
        got.iter()
            .any(|m| matches!(m, Msg::Model(M::Query(q)) if q.starts_with('l'))),
        "{got:?}"
    );
}

fn answered_view(mode: Mode) -> (SearchView, Vec<Known>, tokio::runtime::Runtime) {
    let (mut v, rt) = view();
    let ks = vec![known("ledger", Some("Work"), 2)];
    let _ = v.apply(M::Mode(mode), &ks);
    let _ = v.apply(M::Query("l".into()), &ks);
    let _ = v.apply(
        M::Listed {
            repo: ks[0].id,
            generation: 2,
            result: Ok(paths(&["src/lib.rs"])),
        },
        &ks,
    );
    let seq = v.model.sessions_seq();
    let _ = v.apply(
        M::Files {
            seq: v.model.files_seq(),
            out: Box::new(FilesOut {
                hits: vec![hit(&ks[0], "src/lib.rs")],
                capped: false,
                used: vec![(ks[0].id, 2)],
            }),
        },
        &ks,
    );
    let _ = v.apply(
        M::Sessions {
            seq,
            result: Ok(Found {
                hits: vec![session("Fix the login", Some(&ks[0]))],
                capped: false,
                ..Found::default()
            }),
        },
        &ks,
    );
    (v, ks, rt)
}

#[test]
fn a_project_row_and_its_press() {
    let (mut v, ks, _rt) = answered_view(Mode::Projects);
    let got = msgs(&v, |ui| {
        assert!(ui.find("Projects · 1").is_ok());
        assert!(ui.find("Work").is_ok(), "the group is shown");
        ui.click("ledger").map(|_| ()).unwrap();
    });
    let [Msg::Model(M::Press(ix))] = got.as_slice() else {
        panic!("{got:?}");
    };
    let (_, acts) = v.apply(M::Press(*ix), &ks);
    assert_eq!(acts, [Act::Project(ks[0].id)]);
}

#[test]
fn a_file_row_shows_its_project_and_a_press_opens_it() {
    let (mut v, ks, _rt) = answered_view(Mode::Files);
    let got = msgs(&v, |ui| {
        assert!(ui.find("Files · 1").is_ok());
        ui.click("ledger").map(|_| ()).unwrap();
    });
    let [Msg::Model(M::Press(ix))] = got.as_slice() else {
        panic!("{got:?}");
    };
    let (_, acts) = v.apply(M::Press(*ix), &ks);
    assert_eq!(
        acts,
        [Act::File {
            repo: ks[0].id,
            path: "src/lib.rs".into()
        }]
    );
}

#[test]
fn a_session_row_shows_title_and_project_and_a_press_opens_it() {
    let (mut v, ks, _rt) = answered_view(Mode::Sessions);
    let got = msgs(&v, |ui| {
        assert!(ui.find("Sessions · 1").is_ok());
        assert!(ui.find("ledger").is_ok(), "the project column");
        ui.click("Fix the login").map(|_| ()).unwrap();
    });
    let [Msg::Model(M::Press(ix))] = got.as_slice() else {
        panic!("{got:?}");
    };
    let (_, acts) = v.apply(M::Press(*ix), &ks);
    assert!(matches!(acts.as_slice(), [Act::Session { .. }]));
}

#[test]
fn all_groups_its_kinds_in_one_list() {
    let (v, _ks, _rt) = answered_view(Mode::All);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for t in ["Projects · 1", "Files · 1", "Sessions · 1"] {
        assert!(ui.find(t).is_ok(), "{t}");
    }
}

#[test]
fn no_matches_and_searching_stand_in_for_the_list() {
    let (mut v, _rt) = view();
    let _ = v.apply(M::Query("zzz".into()), &[]);
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Searching…").is_ok(), "the sessions are awaited");
    }
    let seq = v.model.sessions_seq();
    let _ = v.apply(
        M::Sessions {
            seq,
            result: Ok(Found::default()),
        },
        &[],
    );
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("No matches").is_ok());
}

#[test]
fn the_cap_line_and_a_notice_are_drawn() {
    let many: Vec<Known> = (0..=CAP)
        .map(|i| known(&format!("p{i}"), None, 0))
        .collect();
    let (mut v, _rt) = view();
    let _ = v.apply(M::Mode(Mode::Projects), &many);
    let _ = v.apply(M::Query("p".into()), &many);
    let _ = v.apply(M::Press(0), &many);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Projects · 200").is_ok());
    let (mut v, _rt) = view();
    let _ = v.apply(M::Query("a".into()), &[]);
    let _ = v.apply(M::Died(Kind::Session), &[]);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("the sessions search died").is_ok());
}

#[test]
fn a_cut_kind_draws_the_limit_line_under_the_list() {
    let (mut v, _rt) = view();
    let ks = vec![known("ledger", None, 0)];
    let _ = v.apply(M::Mode(Mode::Files), &ks);
    let _ = v.apply(M::Query("l".into()), &ks);
    let _ = v.apply(
        M::Listed {
            repo: ks[0].id,
            generation: 0,
            result: Ok(paths(&["lib.rs"])),
        },
        &ks,
    );
    let out = FilesOut {
        hits: vec![hit(&ks[0], "lib.rs")],
        capped: true,
        used: vec![(ks[0].id, 0)],
    };
    let seq = v.model.files_seq();
    let _ = v.apply(
        M::Files {
            seq,
            out: Box::new(out),
        },
        &ks,
    );
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(CAPPED).is_ok());
}

#[test]
fn scrolling_and_effects_become_tasks_and_acts_are_handed_up() {
    let (mut v, _rt) = view();
    let ks = two();
    let (_task, acts) = v.update(Msg::Model(M::Query("a".into())), &ks);
    assert!(acts.is_empty());
    let (_task, acts) = v.update(Msg::Model(M::Opened), &ks);
    assert!(acts.is_empty());
    v.follow(Look::DEFAULT);
    let from: Msg = M::Clear.into();
    assert!(matches!(from, Msg::Model(M::Clear)));
}

#[test]
fn typing_starts_no_job_until_the_pause_ends_and_only_the_last_key_counts() {
    let ks = two();
    let mut m = SearchModel::default();
    let first = m.update(M::Query("a".into()), &ks);
    let Some(Effect::Settle(t1)) = first.first() else {
        panic!("{first:?}");
    };
    assert_eq!(first.len(), 1, "projects are filtered, no job started");
    assert_eq!(m.rows().len(), 2, "the projects show at once");
    assert!(m.pending(), "the page says it is searching");
    let second = m.update(M::Query("ab".into()), &ks);
    let Some(Effect::Settle(t2)) = second.first() else {
        panic!("{second:?}");
    };
    assert_ne!(t1, t2);
    assert!(m.update(M::Settled(*t1), &ks).is_empty(), "an old pause");
    let fx = m.update(M::Settled(*t2), &ks);
    assert_eq!(kinds(&fx), ["list", "list", "sessions"]);
    assert_eq!(m.ticket(), *t2);
}

#[test]
fn an_empty_query_or_a_mode_with_nothing_to_wait_for_sets_no_pause() {
    let ks = two();
    let mut m = SearchModel::default();
    assert!(m.update(M::Query(String::new()), &ks).is_empty());
    m.update(M::Mode(Mode::Projects), &ks);
    assert!(m.update(M::Query("a".into()), &ks).is_empty());
}

#[test]
fn a_failed_or_lost_job_clears_that_kinds_old_hits() {
    let ks = two();
    let mut m = answered(
        &ks,
        vec![hit(&ks[0], "a.rs")],
        vec![session("Fix the login", Some(&ks[0]))],
    );
    let seq = m.sessions_seq();
    m.update(
        M::Sessions {
            seq,
            result: Err("the store is not available".into()),
        },
        &ks,
    );
    assert!(m.session(0).is_none(), "the old sessions are gone");
    assert!(
        !m.rows()
            .iter()
            .any(|r| matches!(r, Row::Session(_) | Row::Heading(Kind::Session, _)))
    );
    assert!(m.file(0).is_some(), "the files stay");
    m.update(M::Died(Kind::File), &ks);
    assert!(m.file(0).is_none());
    assert_eq!(m.rows().len(), 2, "only the project and its heading");
}

#[test]
fn a_cut_mark_goes_with_the_hits_of_a_failed_kind() {
    let ks = two();
    let mut m = SearchModel::default();
    up(&mut m, M::Query("a".into()), &ks);
    let seq = m.sessions_seq();
    m.update(
        M::Sessions {
            seq,
            result: Ok(Found {
                hits: vec![session("x", None)],
                capped: true,
                ..Found::default()
            }),
        },
        &ks,
    );
    assert_eq!(m.rows().last(), Some(&Row::Capped));
    m.update(M::Died(Kind::Session), &ks);
    assert!(!m.rows().contains(&Row::Capped));
}

#[test]
fn the_transcript_counts_make_one_line() {
    let ks = two();
    let mut m = SearchModel::default();
    up(&mut m, M::Query("a".into()), &ks);
    assert_eq!(m.transcripts_note(), None);
    let seq = m.sessions_seq();
    let found = |truncated, skipped| M::Sessions {
        seq,
        result: Ok(Found {
            truncated,
            skipped,
            ..Found::default()
        }),
    };
    m.update(found(2, 1), &ks);
    assert_eq!(
        m.transcripts_note().as_deref(),
        Some("2 transcripts truncated, 1 unreadable")
    );
    m.update(found(1, 0), &ks);
    assert_eq!(
        m.transcripts_note().as_deref(),
        Some("1 transcript truncated")
    );
    m.update(found(0, 3), &ks);
    assert_eq!(m.transcripts_note().as_deref(), Some("3 unreadable"));
}

#[test]
fn the_line_of_counts_is_drawn_and_goes_with_a_new_query() {
    let (mut v, _rt) = view();
    let ks = two();
    let _ = v.apply(M::Query("a".into()), &ks);
    let seq = v.model.sessions_seq();
    let result = Ok(Found {
        truncated: 2,
        skipped: 1,
        ..Found::default()
    });
    let _ = v.apply(M::Sessions { seq, result }, &ks);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("2 transcripts truncated, 1 unreadable").is_ok());
}

#[test]
fn lists_of_projects_that_are_gone_are_dropped() {
    let mut ks = two();
    let mut m = SearchModel::default();
    up(&mut m, M::Query("a".into()), &ks);
    listed(&mut m, &ks[0].clone(), &["a.rs"], &ks);
    listed(&mut m, &ks[1].clone(), &["b.rs"], &ks);
    assert_eq!(m.cached(), 2);
    ks.pop();
    m.update(M::Changed, &ks);
    assert_eq!(m.cached(), 1, "the removed project's list is released");
}

#[test]
fn a_long_group_name_is_cut_in_its_column() {
    let (mut v, _rt) = view();
    let long = "a-group-name-that-is-far-too-long-for-its-column-in-any-row";
    let ks = vec![known("ledger", Some(long), 0)];
    let _ = v.apply(M::Mode(Mode::Projects), &ks);
    let _ = v.apply(M::Query("ledger".into()), &ks);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(long).is_err(), "never drawn whole");
}

#[test]
fn a_newer_list_of_a_known_project_replaces_the_old_and_an_older_one_does_not() {
    let mut m = SearchModel::default();
    let ks = two();
    up(&mut m, M::Query("a".into()), &ks);
    listed(&mut m, &ks[0], &["a.rs"], &ks);
    let fx = up(
        &mut m,
        M::Listed {
            repo: ks[0].id,
            generation: 2,
            result: Ok(paths(&["old.rs"])),
        },
        &ks,
    );
    drop(fx);
    let fx = up(&mut m, M::Query("ab".into()), &ks);
    let job = rank_of(&fx);
    assert_eq!(job.lists[0].files.as_slice(), [PathBuf::from("a.rs")]);
}

#[test]
fn a_failed_list_names_its_project_and_a_lost_job_has_its_words() {
    let mut m = SearchModel::default();
    let ks = two();
    up(&mut m, M::Query("a".into()), &ks);
    up(
        &mut m,
        M::Listed {
            repo: ks[0].id,
            generation: 3,
            result: Err("no such tree".into()),
        },
        &ks,
    );
    assert_eq!(m.notice(), Some("acme: no such tree"));
    assert_eq!(died::<u8>(), Err("the job died".to_owned()));
}

#[test]
fn the_pool_runs_the_list_rank_and_sessions_effects_to_their_messages() {
    use crate::testing::drain;
    let (mut v, _rt) = view();
    let ks = two();
    let listed = drain(v.effect(Effect::List {
        repo: ks[0].id,
        generation: 3,
        root: ks[0].root.clone(),
    }));
    assert!(matches!(
        listed.as_slice(),
        [Msg::Model(M::Listed { result: Err(_), .. })]
    ));
    let job = RankJob {
        seq: 1,
        query: "a".into(),
        lists: vec![RankList {
            repo: ks[0].id,
            project: "acme".into(),
            generation: 3,
            files: paths(&["a.rs"]),
        }],
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let ranked = drain(v.effect(Effect::Rank(Box::new(job))));
    assert!(matches!(
        ranked.as_slice(),
        [Msg::Model(M::Files { seq: 1, .. })]
    ));
    let sessions = drain(v.effect(Effect::Sessions {
        seq: 2,
        query: "a".into(),
        cancel: Arc::new(AtomicBool::new(false)),
    }));
    assert!(matches!(
        sessions.as_slice(),
        [Msg::Model(M::Sessions {
            seq: 2,
            result: Err(_)
        })]
    ));
}

#[test]
fn a_session_without_an_excerpt_is_a_row_with_no_text() {
    let (mut v, ks, _rt) = answered_view(Mode::Sessions);
    let mut bare = session("Fix the login", Some(&ks[0]));
    bare.excerpt = None;
    let seq = v.model.sessions_seq();
    let _ = v.apply(
        M::Sessions {
            seq,
            result: Ok(Found {
                hits: vec![bare],
                capped: false,
                ..Found::default()
            }),
        },
        &ks,
    );
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Fix the login").is_ok());
}

#[test]
fn the_pause_after_typing_ends_with_its_ticket() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut v = SearchView::new(Pool::new(rt.handle().clone()), None);
    let _guard = rt.enter();
    let seen = crate::testing::drain(v.effect(Effect::Settle(7)));
    assert!(
        matches!(seen.as_slice(), [Msg::Model(M::Settled(7))]),
        "{seen:?}"
    );
}

#[test]
fn a_store_that_lost_its_sessions_table_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    {
        let store = mono_core::store::Store::open(&db).unwrap();
        store
            .conn()
            .execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE session;")
            .unwrap();
    }
    let no = AtomicBool::new(false);
    assert!(jobs::sessions(Some(&db), "x", &no, None).is_err());
}

#[test]
fn the_sessions_job_refuses_a_store_it_cannot_open_and_a_root_without_a_parent() {
    let dir = tempfile::tempdir().unwrap();
    let no = AtomicBool::new(false);
    let blocked = dir.path().join("file");
    crate::testing::put(&blocked, "x");
    let err = jobs::sessions(Some(&blocked.join("m.db")), "x", &no, None).unwrap_err();
    assert!(err.contains("create"), "{err}");
    assert_eq!(
        jobs::transcripts_root(std::path::Path::new("/")),
        PathBuf::from("/sessions")
    );
}

#[test]
fn every_mode_of_the_answered_page_is_drawn() {
    let theme = Look::DEFAULT.iced_theme();
    for mode in Mode::ALL {
        let (v, _ks, _rt) = answered_view(mode);
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.snapshot(&theme).is_ok(), "{mode:?}");
    }
}

#[test]
fn each_row_takes_the_height_of_its_kit_row() {
    for l in [
        Look::DEFAULT,
        Look {
            ui: 16.0,
            ..Look::DEFAULT
        },
    ] {
        let rows = [
            Row::Heading(Kind::Project, 1),
            Row::Project(0),
            Row::File(0),
            Row::Session(0),
            Row::Capped,
        ];
        let label = l.row_h() + crate::kit::section::TOP;
        assert_eq!(
            view::heights(l, &rows),
            [label, l.row_h(), l.row2(), l.row2(), l.row_h()]
        );
    }
}

#[test]
fn a_reveal_scrolls_by_the_rows_own_heights() {
    let (mut v, _ks, _rt) = answered_view(Mode::All);
    v.follow(Look::DEFAULT);
    v.list.scrolled(crate::widgets::virtual_list::Port {
        offset: 0.0,
        height: 100.0,
        width: 400.0,
        content: 0.0,
    });
    let heights = view::heights(Look::DEFAULT, v.model.rows());
    let last = heights.len() - 1;
    let _ = v.effect(Effect::Reveal(last));
    let total: f32 = heights.iter().sum();
    assert!(
        (v.list.offset() - (total - 100.0)).abs() < 0.5,
        "{heights:?}"
    );
    let _ = v.effect(Effect::Reveal(0));
    assert!(v.list.offset().abs() < 0.5, "back to the top");
}

#[test]
fn a_narrow_empty_page_wraps_its_sentences_inside_the_page() {
    let (v, _rt) = view();
    let width = 180.0;
    let size = iced::Size::new(width, 600.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    for t in [
        "Search projects, files and sessions",
        crate::keymap::keys("Ctrl+Shift+F searches text inside one project").as_str(),
    ] {
        let b = ui.find(t).unwrap().bounds();
        assert!(b.x >= 0.0 && b.x + b.width <= width + 0.5, "{t}: {b:?}");
        assert!(b.height > Look::DEFAULT.ui * 2.0, "{t} wraps: {b:?}");
    }
}
