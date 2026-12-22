use std::path::PathBuf;
use std::time::Duration;

use iced::{Rectangle, Size};

use crate::widgets::virtual_list::Port;
use iced_test::selector::{Candidate, Target};
use mono_core::domain::CommentPart;
use mono_core::events::Bus;
use mono_git::state::{HeadState, Snapshot};

use super::*;
use crate::pool::Pool;
use crate::testing::{ph, settings, simulator};
use crate::views::repo::diff::{self as d, DiffKey, HunkOp};
use crate::views::repo::model::fixtures::{WORKTREE, loaded, snap};
use crate::views::repo::model::{RepoModel, Tab};

const TIP: &str = "26069c9b7d2bff600cc33810c9129bcb97f37acc";

fn sized(ui: f32) -> Look {
    Look {
        ui,
        mono: ui + 1.0,
        ..Look::DEFAULT
    }
}

const MAIN_MIN: f32 = 720.0 - crate::layout::RAIL_MIN - crate::layout::WORKSPACE_MIN;

fn clean(head: HeadState, g: u64) -> Snapshot {
    let mut s = snap();
    s.generation = g;
    s.head = head;
    s.staged.clear();
    s.unstaged.clear();
    s.conflicted.clear();
    s
}

fn on(name: &str) -> HeadState {
    HeadState::OnBranch { name: name.into() }
}

fn commit(subject: &str, applied: bool) -> RangeRow {
    RangeRow {
        id: TIP.into(),
        merge: false,
        author: "Ada Lovelace".into(),
        age: "2 h ago".into(),
        subject: subject.into(),
        applied,
        empty: false,
    }
}

fn reviewing(commits: Vec<RangeRow>, uncommitted: usize) -> (RepoModel, SessionId) {
    let mut m = loaded();
    m.update(model::Msg::Changed(Arc::new(clean(on("feat/x"), 2))));
    let id = SessionId::new();
    let path = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    m.update(model::Msg::Review(ReviewMsg::Open {
        session: id,
        path,
        file: None,
    }));
    m.update(model::Msg::Review(ReviewMsg::Watched {
        session: id,
        out: Ok(Arc::new(clean(on("task"), 5))),
    }));
    let files = mono_git::parse::diff::parse_diff(WORKTREE).unwrap();
    let files: Vec<_> = files.into_iter().map(|f| (f, HunkOp::Stage)).collect();
    let n = files.len();
    let doc = ReviewDoc {
        main_gen: 2,
        wt_gen: 5,
        wt_head: TIP.into(),
        ancestor: true,
        commits,
        uncommitted,
        diff: Arc::new(d::build_review(DiffKey::Session(id), files, d::LONG_LINE)),
        parts: vec![CommentPart::Unstaged; n],
        line_rows: Arc::default(),
        comments: Vec::new(),
        draft: None,
    };
    m.update(model::Msg::Review(ReviewMsg::Loaded {
        session: id,
        written: 0,
        pair: (2, 5),
        out: Ok(Arc::new(doc)),
    }));
    assert!(m.review_live(id).is_some());
    (m, id)
}

fn view_with(model: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = model;
    (v, rt)
}

fn texts(el: Element<'_, Msg>, size: Size) -> Vec<(String, Rectangle)> {
    let mut ui = iced_test::Simulator::with_size(settings(), size, el);
    let mut seen = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content,
            visible_bounds: Some(shown),
            ..
        } = c
            && !content.trim().is_empty()
        {
            seen.push((content.to_owned(), shown));
        }
        None::<Target>
    });
    seen
}

#[test]
fn scene_the_toolbar_fits_the_narrowest_main_pane_with_sync_rightmost() {
    let rows = vec![
        commit("Shout the second line", true),
        commit("Add a file", false),
    ];
    let (mut v, _rt) = view_with(reviewing(rows, 2).0);
    let Some(DiffKey::Session(id)) = v.model.diff_state.selection else {
        unreachable!("the review is shown")
    };
    for ui in [13.0, 16.0] {
        let l = sized(ui);
        v.follow(l);
        v.lists.diff.scrolled(Port {
            offset: 0.0,
            height: 400.0,
            width: MAIN_MIN,
            content: 0.0,
        });
        let size = Size::new(MAIN_MIN, 600.0);
        let seen = texts(v.review_pane(l, id), size);
        let at = |t: &str| {
            seen.iter()
                .find(|(s, _)| s == t)
                .map_or_else(|| panic!("{ui}: {t} not drawn in {seen:?}"), |(_, r)| *r)
        };
        let sync = at(SYNC);
        let find = at(&ph(Ui::MagnifyingGlass));
        let fold = at(&ph(Ui::CaretUpDown));
        assert!(sync.x + sync.width <= MAIN_MIN, "{ui}: inside {sync:?}");
        for (t, r) in &seen {
            if r.y < sync.y + sync.height && r.y + r.height > sync.y {
                assert!(r.x <= sync.x || t == SYNC, "{ui}: {t} right of Sync");
            }
        }
        assert!(find.x + find.width <= sync.x, "{ui}: find then Sync");
        assert!(fold.x < find.x, "{ui}: the layout tools at the left");
        assert!(
            (sync.center_y() - find.center_y()).abs() < 2.0,
            "{ui}: one row"
        );
        let note = at("2 uncommitted files stay in the worktree");
        assert!(
            note.y >= sync.y + sync.height,
            "{ui}: the note under the bar"
        );
        let subject = at("Shout the second line");
        assert!(subject.y > note.y, "{ui}: the commits under the notes");
        assert!(
            seen.iter().any(|(t, _)| t == APPLIED),
            "{ui}: the applied tag"
        );
        for (t, r) in &seen {
            assert!(
                r.x >= 0.0 && r.x + r.width <= MAIN_MIN + 0.5,
                "{ui}: {t} {r:?}"
            );
        }
    }
}

#[test]
fn sync_sends_the_pair_it_was_drawn_at_and_a_refused_one_still_presses() {
    let (v, _rt) = view_with(reviewing(vec![commit("work", false)], 0).0);
    let Some(DiffKey::Session(id)) = v.model.diff_state.selection else {
        unreachable!("the review is shown")
    };
    let press = |v: &RepoView| -> Vec<Msg> {
        let mut sim = simulator(v.review_pane(Look::DEFAULT, id));
        sim.click(SYNC).unwrap();
        sim.into_messages().collect()
    };
    let sent = press(&v);
    assert!(
        matches!(
            &sent[..],
            [Msg::Model(model::Msg::Review(ReviewMsg::Sync {
                pair: (2, 5),
                ..
            }))]
        ),
        "{sent:?}"
    );
    let (v, _rt) = view_with(reviewing(vec![commit("work", true)], 0).0);
    let Some(DiffKey::Session(id2)) = v.model.diff_state.selection else {
        unreachable!("the review is shown")
    };
    let mut sim = simulator(v.review_pane(Look::DEFAULT, id2));
    sim.click(SYNC).unwrap();
    assert_eq!(sim.into_messages().count(), 1, "faint, still pressable");
}

#[test]
fn a_commit_row_cuts_its_meta_from_the_end_and_keeps_the_id() {
    let l = Look::DEFAULT;
    let c = commit("A subject long enough to be cut somewhere", false);
    let wide = texts(commit_row(l, &c, 600.0), Size::new(600.0, 60.0));
    let has = |seen: &[(String, Rectangle)], t: &str| seen.iter().any(|(s, _)| s == t);
    assert!(has(&wide, "26069c9 • Ada Lovelace • 2 h ago"), "{wide:?}");
    let short = ui_width("26069c9 • Ada Lovelace", l.meta());
    let w = short + l.icon() + 2.0 * GAP + 24.0;
    let narrow = texts(commit_row(l, &c, w), Size::new(w, 60.0));
    assert!(
        has(&narrow, "26069c9 • Ada Lovelace"),
        "age first: {narrow:?}"
    );
    let tight = texts(commit_row(l, &c, 120.0), Size::new(120.0, 60.0));
    assert!(
        tight.iter().any(|(s, _)| s.starts_with("26069c9")),
        "the id stays: {tight:?}"
    );
    let applied = commit("x", true);
    let seen = texts(commit_row(l, &applied, 400.0), Size::new(400.0, 60.0));
    assert!(has(&seen, APPLIED));
    let mut empty = commit("checkpoint", false);
    empty.empty = true;
    let seen = texts(commit_row(l, &empty, 400.0), Size::new(400.0, 60.0));
    assert!(has(&seen, EMPTY) && !has(&seen, APPLIED), "{seen:?}");
}

#[test]
fn the_notes_say_what_runs_where_it_stopped_why_and_what_stays() {
    let (m, id) = reviewing(vec![commit("work", false)], 1);
    let r = m.review(id).unwrap().clone();
    let doc = r.doc.clone().unwrap();
    let words = |r: &Review| -> Vec<String> {
        notes(Look::DEFAULT, r, &doc)
            .into_iter()
            .map(|n| n.0)
            .collect()
    };
    assert_eq!(words(&r), ["1 uncommitted file stays in the worktree"]);
    let mut busy = r;
    busy.syncing = true;
    busy.stopped = Some(model::Stop {
        at: TIP.into(),
        why: Some("in the way of the pick: b.txt".into()),
        after: 3,
    });
    busy.notice = Some(((2, 5), "nothing to sync".into()));
    assert_eq!(
        words(&busy),
        [
            "syncing…",
            "Sync stopped on 26069c9: resolve in Changes",
            "in the way of the pick: b.txt",
            "nothing to sync",
            "1 uncommitted file stays in the worktree",
        ]
    );
    assert_eq!(left_behind(0), None);
    assert_eq!(
        left_behind(4).as_deref(),
        Some("4 uncommitted files stay in the worktree")
    );
    let tones: Vec<u32> = notes(Look::DEFAULT, &busy, &doc)
        .into_iter()
        .map(|n| n.1)
        .collect();
    assert_eq!(tones[1], theme::MODIFIED);
    assert_eq!((tones[2], tones[3]), (theme::ERROR, theme::ERROR));
}

#[test]
fn the_commit_rows_take_their_height_up_to_half_the_room() {
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(near(commits_height(0, 44.0, 400.0), 0.0));
    assert!(near(commits_height(2, 44.0, 400.0), 88.0));
    assert!(
        near(commits_height(40, 44.0, 400.0), 176.0),
        "four whole rows"
    );
    assert!(
        near(commits_height(40, 44.0, 50.0), 44.0),
        "one row at least"
    );
    let tips = [
        (
            SyncPlan::FastForward { to: TIP.into() },
            "Sync: fast-forward the checkout",
        ),
        (
            SyncPlan::Pick {
                oids: vec![TIP.into()],
                empty: vec![],
            },
            "Sync: pick 1 commit",
        ),
        (
            SyncPlan::Pick {
                oids: vec![TIP.into(), TIP.into()],
                empty: vec![],
            },
            "Sync: pick 2 commits",
        ),
    ];
    for (p, t) in tips {
        assert_eq!(plan_tip(&p), t);
    }
}

#[test]
fn a_review_says_what_it_waits_for_or_why_it_failed() {
    let mut m = loaded();
    let id = SessionId::new();
    let path = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    m.update(model::Msg::Review(ReviewMsg::Open {
        session: id,
        path,
        file: None,
    }));
    let (mut v, _rt) = view_with(m);
    let size = Size::new(600.0, 200.0);
    let has = |seen: &[(String, Rectangle)], t: &str| seen.iter().any(|(s, _)| s == t);
    let seen = texts(v.review_pane(Look::DEFAULT, id), size);
    assert!(has(&seen, "opening the session's worktree…"), "{seen:?}");
    let e = model::ErrorCard::plain("Cannot open the session's worktree", "gone");
    let _ = v.apply(model::Msg::Review(ReviewMsg::Watched {
        session: id,
        out: Err(e),
    }));
    let seen = texts(v.review_pane(Look::DEFAULT, id), size);
    assert!(has(&seen, "Cannot open the session's worktree"), "{seen:?}");
    let seen = texts(v.review_pane(Look::DEFAULT, SessionId::new()), size);
    assert!(has(&seen, "the review is closed"), "{seen:?}");
}

#[test]
fn a_watched_worktree_feeds_its_review_and_closing_drops_it() {
    let dir = crate::testing::temp_repo();
    let home = dir.path().join("home");
    let git = crate::testing::isolated_git(&home);
    let root = dir.path().join("repo");
    let wt = root.join(".monochrome-worktrees/0a0b0c0d");
    let at = wt.to_str().unwrap().to_owned();
    git.raw(
        &root,
        &["worktree", "add", "-q", "-b", "task", &at],
        Duration::from_secs(30),
    )
    .unwrap();
    let s = jobs::start(&root, Bus::new(), None, None, git.clone(), None)
        .unwrap()
        .0;
    let (mut v, rt) = view_with(loaded());
    v.session = Some(s.clone());
    let id = SessionId::new();
    let _ = v.apply(model::Msg::Review(ReviewMsg::Open {
        session: id,
        path: wt.clone(),
        file: None,
    }));
    let w = Arc::new(jobs::watch(&s, &wt).unwrap());
    let _ = v.watched(id, Ok(w.clone()));
    let first = v.model.review(id).unwrap().wt_latest();
    assert!(first > 0, "the first snapshot is the review's");
    let g = w.handle.refresh(&git).unwrap().unwrap();
    let event = Event::RepoChanged {
        repo: w.handle.id(),
        generation: g,
    };
    assert!(v.review_bus(&event).is_some(), "the worktree's event");
    assert_eq!(v.model.review(id).unwrap().wt_latest(), g);
    let other = Event::RepoChanged {
        repo: s.handle.id(),
        generation: 99,
    };
    assert!(v.review_bus(&other).is_none(), "the main checkout's is not");
    w.handle.refresh(&git).unwrap();
    let _ = v.on_lag();
    assert!(
        v.model.review(id).unwrap().wt_latest() > g,
        "a lag pulls it"
    );
    let _ = v.apply(model::Msg::CloseTab(Tab::Diff(DiffKey::Session(id))));
    assert!(v.session_state.watched.is_empty() && v.model.review(id).is_none());
    let late = Arc::new(jobs::watch(&s, &wt).unwrap());
    let dropped = v.watched(id, Ok(late));
    let _ = crate::testing::drain(dropped);
    assert!(v.session_state.watched.is_empty());
    drop(rt);
}

#[test]
fn the_session_headers_review_opens_the_tab_of_its_worktree() {
    let (mut v, _rt) = view_with(loaded());
    let header = crate::views::session::model::Header::default();
    let tab = v.session_page.seat_agent(header, None, Vec::new());
    let _ = v.update(Msg::Session(crate::views::session::Msg::Review(tab)));
    assert!(v.model.reviews.is_empty(), "no worktree, no review");
    let id = SessionId::new();
    let path = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    let own = crate::views::session::agent::OwnWorktree {
        repo: mono_core::domain::RepoId::new(),
        session: id,
        path: path.clone(),
        project: "/srv/acme/widget".into(),
        default_branch: "main".into(),
        branch: None,
    };
    v.session_page.model.set_worktree(tab, own);
    let _ = v.update(Msg::Session(crate::views::session::Msg::Review(tab)));
    assert_eq!(v.model.review(id).map(|r| r.path.clone()), Some(path));
    assert!(v.model.tabs.shows(&Tab::Diff(DiffKey::Session(id))));
    assert_eq!(v.model.diff_state.selection, Some(DiffKey::Session(id)));
}

#[test]
fn a_removed_worktree_closes_its_review_and_a_kept_one_does_not() {
    use crate::views::session::Msg as S;
    use mono_agents::session_checkout::{Kept, Retired};
    let (m, id) = reviewing(vec![commit("work", false)], 0);
    let (mut v, _rt) = view_with(m);
    let _ = v.update(Msg::Session(S::Retired(
        id,
        Ok(Retired::Kept(Kept::Dirty(1))),
    )));
    assert!(v.model.review(id).is_some(), "the worktree is still there");
    let _ = v.update(Msg::Session(S::Retired(
        SessionId::new(),
        Ok(Retired::Removed),
    )));
    assert!(v.model.review(id).is_some(), "another session's");
    let _ = v.update(Msg::Session(S::Retired(id, Ok(Retired::Removed))));
    assert!(v.model.review(id).is_none());
    assert!(!v.model.tabs.shows(&Tab::Diff(DiffKey::Session(id))));
}

#[test]
fn a_wheel_over_the_commit_rows_scrolls_their_list() {
    let commits = (0..30)
        .map(|i| commit(&format!("work {i}"), false))
        .collect();
    let (m, id) = reviewing(commits, 0);
    let (v, _rt) = view_with(m);
    let size = Size::new(600.0, 700.0);
    let at = iced::Point::new(300.0, 60.0);
    let got = crate::testing::scroll(v.review_pane(Look::DEFAULT, id), size, at);
    let hit = got
        .iter()
        .any(|m| matches!(m, Msg::Scrolled(List::Review, _)));
    assert!(hit, "{}", got.len());
}

type Live = (
    RepoView,
    Option<tokio::runtime::Runtime>,
    PathBuf,
    SessionId,
    tempfile::TempDir,
);

fn live_view(lost: bool) -> Live {
    let dir = crate::testing::temp_repo();
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let root = dir.path().join("repo");
    let wt = root.join(".monochrome-worktrees/0a0b0c0d");
    let at = wt.to_str().unwrap().to_owned();
    let argv = ["worktree", "add", "-q", "-b", "task", &at];
    git.raw(&root, &argv, Duration::from_secs(30)).unwrap();
    let s = jobs::start(&root, Bus::new(), None, None, git, None)
        .unwrap()
        .0;
    let (mut v, rt) = view_with(loaded());
    v.session = Some(s);
    let id = SessionId::new();
    let _ = v.apply(model::Msg::Review(ReviewMsg::Open {
        session: id,
        path: wt.clone(),
        file: None,
    }));
    if lost {
        drop(rt);
        return (v, None, wt, id, dir);
    }
    (v, Some(rt), wt, id, dir)
}

fn said(task: Task<Msg>) -> String {
    format!("{:?}", crate::testing::drain(task))
}

#[test]
fn every_review_effect_runs_in_the_pool_and_a_lost_job_says_it_died() {
    let (mut v, rt, wt, id, _dir) = live_view(true);
    assert!(rt.is_none());
    let s = v.session.clone().unwrap();
    let main = s.handle.latest();
    let w = Arc::new(jobs::watch(&s, &wt).unwrap());
    v.session_state.watched.insert(id, w.clone());
    let wtsnap = w.handle.latest();
    let fx = [
        ReviewFx::Watch {
            session: id,
            path: wt.clone(),
        },
        ReviewFx::Load {
            session: id,
            path: wt,
            main: main.clone(),
            worktree: wtsnap.clone(),
            draft: None,
            written: 0,
        },
        ReviewFx::Hunk {
            session: id,
            worktree: wtsnap,
            policy: s.policy.clone(),
            doc: Arc::new(d::build_review(
                DiffKey::Session(id),
                Vec::new(),
                d::LONG_LINE,
            )),
            file: 0,
            hunk: 0,
        },
        ReviewFx::Sync {
            session: id,
            main,
            policy: s.policy.clone(),
            plan: SyncPlan::FastForward { to: TIP.into() },
            tip: TIP.into(),
        },
    ];
    for e in fx {
        let seen = said(v.review_effect(e));
        assert!(seen.contains("runtime stopped"), "{seen}");
    }
}

#[test]
fn review_effects_with_a_live_pool_do_their_work_and_old_handles_drop() {
    let (mut v, rt, wt, id, _dir) = live_view(false);
    let _rt = rt;
    let s = v.session.clone().unwrap();
    let main = s.handle.latest();
    let w = Arc::new(jobs::watch(&s, &wt).unwrap());
    let wtsnap = w.handle.latest();
    let doc = Arc::new(d::build_review(
        DiffKey::Session(id),
        Vec::new(),
        d::LONG_LINE,
    ));
    let hunk = |session| ReviewFx::Hunk {
        session,
        worktree: wtsnap.clone(),
        policy: s.policy.clone(),
        doc: doc.clone(),
        file: 0,
        hunk: 0,
    };
    assert!(
        said(v.review_effect(hunk(id))).len() < 3,
        "nothing watched yet"
    );
    let first = v.watched(id, Ok(w));
    let _ = crate::testing::drain(first);
    let second = Arc::new(jobs::watch(&s, &wt).unwrap());
    let replaced = v.watched(id, Ok(second));
    let _ = crate::testing::drain(replaced);
    assert!(said(v.review_effect(hunk(id))).contains("HunkDone"));
    let sync = ReviewFx::Sync {
        session: id,
        main,
        policy: s.policy.clone(),
        plan: SyncPlan::FastForward { to: TIP.into() },
        tip: TIP.into(),
    };
    assert!(said(v.review_effect(sync)).contains("Synced"));
    let refused = ReviewFx::Refused {
        session: id,
        argv: vec!["cherry-pick".into()],
        why: "HEAD moved".into(),
    };
    assert!(
        said(v.review_effect(refused)).len() < 3,
        "audited, no message"
    );
}
