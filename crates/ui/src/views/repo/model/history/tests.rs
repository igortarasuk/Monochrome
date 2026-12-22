use std::sync::Arc;

use mono_git::ops::OpRequest;
use mono_git::state::{HeadState, Op};

use super::super::fixtures::{at, detail, detail_as, loaded, log_doc, long_log, opened};
use super::super::{Effect, Msg, PopMsg};
use super::*;
use crate::views::repo::model::Pick;
use crate::views::repo::model::explorer_menu::{Kind, Open, Target};

fn hm(m: &mut RepoModel, msg: HistoryMsg) -> Vec<Effect> {
    m.update(Msg::History(msg))
}

fn request(fx: &[Effect]) -> Option<&OpRequest> {
    fx.iter().find_map(|e| match e {
        Effect::PanelOp(_, _, r) | Effect::Op(_, _, r) => Some(r),
        _ => None,
    })
}

fn id(row: usize) -> String {
    log_doc().commits[row].id.clone()
}

fn detached() -> RepoModel {
    let mut m = RepoModel::default();
    let mut s = (*at(1)).clone();
    s.head = HeadState::Detached { commit: id(0) };
    m.update(Msg::Opened {
        snapshot: Arc::new(s),
        policy: None,
        watch_error: None,
    });
    m.update(Msg::Log(1, Ok(log_doc())));
    m
}

#[test]
fn a_scope_chip_reads_the_log_again_over_its_scope() {
    use mono_git::read::RefScope;
    let mut m = detached();
    assert_eq!(
        m.history.scope(),
        RefScope::Head,
        "the current branch first"
    );
    let fx = hm(&mut m, HistoryMsg::Scope(RefScope::All));
    assert!(
        matches!(fx[..], [Effect::LoadLog(1, RefScope::All)]),
        "{fx:?}"
    );
    assert_eq!(m.history.scope, RefScope::All);
    assert!(
        hm(&mut m, HistoryMsg::Scope(RefScope::All)).is_empty(),
        "already on"
    );
    let before = m.log.get().cloned().unwrap();
    assert!(m.update(Msg::Log(1, Ok(log_doc()))).is_empty());
    assert!(Arc::ptr_eq(&before, m.log.get().unwrap()), "stale scope");
    let mut all = (*log_doc()).clone();
    all.scope = RefScope::All;
    let all = Arc::new(all);
    m.update(Msg::Log(1, Ok(all.clone())));
    assert!(Arc::ptr_eq(&all, m.log.get().unwrap()));
    let fx = m.update(Msg::Changed(at(2)));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::LoadLog(2, RefScope::All))),
        "{fx:?}"
    );
    let fx = hm(&mut m, HistoryMsg::Scope(RefScope::Standard));
    assert!(matches!(fx[..], [Effect::LoadLog(2, RefScope::Standard)]));
}

#[test]
fn a_new_snapshot_reads_the_current_branch_again() {
    use mono_git::read::RefScope;
    let mut m = detached();
    let fx = m.update(Msg::Changed(at(2)));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::LoadLog(2, RefScope::Head))),
        "a branch switch is a new snapshot: {fx:?}"
    );
}

#[test]
fn a_scope_chip_before_a_snapshot_only_sets_the_scope() {
    let mut m = RepoModel::default();
    let all = mono_git::read::RefScope::All;
    assert!(hm(&mut m, HistoryMsg::Scope(all)).is_empty());
    assert_eq!(m.history.scope, all);
}

#[test]
fn the_filter_matches_subject_author_and_id_with_the_case_toggle() {
    let doc = log_doc();
    let all: Vec<usize> = (0..doc.commits.len()).collect();
    assert_eq!(filter(&doc, "  ", false), all, "a blank query keeps all");
    assert_eq!(filter(&doc, "ahead of", false), [0]);
    assert_eq!(filter(&doc, "AHEAD OF", false), [0], "case-blind");
    assert!(
        filter(&doc, "AHEAD OF", true).is_empty(),
        "Aa respects case"
    );
    assert_eq!(filter(&doc, "acme dev", false), all, "the author");
    assert!(filter(&doc, "acme dev", true).is_empty());
    assert_eq!(filter(&doc, &id(3)[..10], false), [3], "an id prefix");
    let tens = filter(&doc, "work 1", false);
    assert!(tens.contains(&4) && tens.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn steps_wrap_both_ways_and_nothing_steps_in_nothing() {
    assert_eq!(step(None, 3, false), Some(0));
    assert_eq!(step(None, 3, true), Some(2));
    assert_eq!(step(Some(2), 3, false), Some(0));
    assert_eq!(step(Some(0), 3, true), Some(2));
    assert_eq!(step(Some(1), 3, false), Some(2));
    assert_eq!(step(None, 0, false), None);
}

#[test]
fn a_query_filters_the_table_and_enter_steps_through_its_matches() {
    let mut m = loaded();
    assert!(m.history_rows().is_none(), "no query: every row");
    assert!(m.history_count().is_none());
    assert!(hm(&mut m, HistoryMsg::Query("main work".into())).is_empty());
    let rows = m.history_rows().unwrap().to_vec();
    assert_eq!(rows.len(), 10);
    assert_eq!(m.history_count(), Some((0, 10)));
    let fx = hm(&mut m, HistoryMsg::Step { back: false });
    assert!(fx.iter().any(|e| matches!(e, Effect::RevealHistory(0, 10))));
    assert!(fx.iter().any(|e| matches!(e, Effect::LoadDetail(_))));
    assert_eq!(m.history.selected.as_deref(), Some(id(rows[0]).as_str()));
    hm(&mut m, HistoryMsg::Step { back: true });
    assert_eq!(m.history_count(), Some((10, 10)), "back wraps to the last");
    hm(&mut m, HistoryMsg::Case);
    assert!(m.history.case);
    assert_eq!(m.history_count(), Some((0, 10)), "a new filter starts over");
    hm(&mut m, HistoryMsg::Query("MAIN WORK".into()));
    assert_eq!(m.history_rows(), Some(&[][..]));
    assert!(hm(&mut m, HistoryMsg::Step { back: false }).is_empty());
    hm(&mut m, HistoryMsg::Query(String::new()));
    assert!(m.history_rows().is_none());
    assert!(hm(&mut m, HistoryMsg::Step { back: false }).is_empty());
}

#[test]
fn a_new_log_filters_again_and_a_long_one_goes_to_the_pool() {
    let mut m = loaded();
    hm(&mut m, HistoryMsg::Query("main work 1".into()));
    let before = m.history_rows().unwrap().to_vec();
    m.update(Msg::Changed(at(2)));
    let mut longer = (*log_doc()).clone();
    let extra = longer.commits[0].clone();
    longer.commits.insert(0, extra);
    longer.dates.insert(0, String::new());
    m.update(Msg::Log(2, Ok(Arc::new(longer))));
    let after = m.history_rows().unwrap().to_vec();
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0], before[0] + 1, "indices of the new log");
    let mut big = (*log_doc()).clone();
    while big.commits.len() <= UI_FILTER_MAX {
        big.commits.extend_from_slice(&log_doc().commits);
    }
    m.update(Msg::Changed(at(3)));
    let fx = m.update(Msg::Log(3, Ok(Arc::new(big))));
    let job = fx
        .iter()
        .find_map(|e| match e {
            Effect::FilterLog(j) => Some(j.clone()),
            _ => None,
        })
        .expect("a pool filter");
    assert_eq!((job.generation, job.query.as_str()), (3, "main work 1"));
    let rows = Arc::new(filter(&job.log, &job.query, job.case));
    let stale = HistoryMsg::Filtered {
        seq: job.seq - 1,
        generation: 3,
        rows: rows.clone(),
    };
    assert_eq!(
        m.history_rows(),
        Some(&[][..]),
        "rows of log 2 are not drawn"
    );
    assert!(m.history_filtering());
    hm(&mut m, stale);
    assert!(m.history_filtering(), "older job dropped");
    let fresh = HistoryMsg::Filtered {
        seq: job.seq,
        generation: 3,
        rows: rows.clone(),
    };
    hm(&mut m, fresh);
    assert_eq!(m.history_rows().unwrap(), rows.as_slice());
    assert!(!m.history_filtering());
}

#[test]
fn a_selection_reads_its_detail_once_and_the_cache_keeps_two_hundred() {
    let mut m = loaded();
    let fx = hm(&mut m, HistoryMsg::Select(id(1)));
    assert!(matches!(fx.as_slice(), [Effect::LoadDetail(x)] if *x == id(1)));
    assert!(
        hm(&mut m, HistoryMsg::Select(id(1))).is_empty(),
        "in flight"
    );
    hm(&mut m, HistoryMsg::Detail(id(1), Ok(detail_as(&id(1)))));
    assert!(m.history.detail(&id(1)).is_some());
    hm(&mut m, HistoryMsg::Select(id(2)));
    assert!(hm(&mut m, HistoryMsg::Select(id(1))).is_empty(), "cached");
    let card = ErrorCard::plain("Cannot read the commit", "gone");
    hm(&mut m, HistoryMsg::Detail(id(2), Err(card.clone())));
    assert_eq!(m.history.failure(&id(2)), Some(&card));
    assert!(m.history.failure(&id(1)).is_none());
    let fx = hm(&mut m, HistoryMsg::Select(id(2)));
    assert!(
        matches!(fx.as_slice(), [Effect::LoadDetail(_)]),
        "a failure is read again"
    );
    hm(&mut m, HistoryMsg::Detail(id(2), Ok(detail_as(&id(2)))));
    assert!(m.history.failure(&id(2)).is_none(), "a good read clears it");
    for n in 0..MAX_DETAILS + 5 {
        let k = format!("{n:040x}");
        hm(&mut m, HistoryMsg::Detail(k.clone(), Ok(detail_as(&k))));
    }
    assert_eq!(m.history.cached(), MAX_DETAILS);
    assert!(m.history.detail(&id(1)).is_none(), "the oldest went");
    assert!(
        m.history
            .detail(&format!("{:040x}", MAX_DETAILS + 4))
            .is_some()
    );
}

#[test]
fn arrows_move_the_selection_enter_opens_and_copy_copies() {
    let mut m = loaded();
    let fx = hm(&mut m, HistoryMsg::Key(HistoryKey::Down));
    assert!(fx.iter().any(|e| matches!(e, Effect::RevealHistory(0, 50))));
    hm(&mut m, HistoryMsg::Key(HistoryKey::Down));
    assert_eq!(m.history.selected.as_deref(), Some(id(1).as_str()));
    hm(&mut m, HistoryMsg::Key(HistoryKey::Up));
    hm(&mut m, HistoryMsg::Key(HistoryKey::Up));
    assert_eq!(
        m.history.selected.as_deref(),
        Some(id(0).as_str()),
        "stops at the top"
    );
    let fx = hm(&mut m, HistoryMsg::Key(HistoryKey::Copy));
    assert!(matches!(fx.as_slice(), [Effect::CopyText(t)] if *t == id(0)));
    hm(&mut m, HistoryMsg::Key(HistoryKey::Enter));
    let key = DiffKey::Commit(id(0));
    assert_eq!(m.tabs.active(), Some(&Tab::Diff(key.clone())));
    assert_eq!(m.diff_state.selection, Some(key));
    m.history.selected = None;
    assert!(hm(&mut m, HistoryMsg::Key(HistoryKey::Enter)).is_empty());
    assert!(hm(&mut m, HistoryMsg::Key(HistoryKey::Copy)).is_empty());
}

#[test]
fn opening_needs_the_latest_log_and_a_file_opens_scoped() {
    let mut m = loaded();
    let stale = HistoryMsg::OpenDiff {
        generation: 0,
        id: id(2),
    };
    assert!(hm(&mut m, stale).is_empty());
    assert_eq!(m.notice(), Some(STALE));
    let unknown = HistoryMsg::OpenDiff {
        generation: 1,
        id: "f".repeat(40),
    };
    assert!(hm(&mut m, unknown).is_empty());
    let fx = hm(
        &mut m,
        HistoryMsg::OpenFile {
            generation: 1,
            id: id(2),
            path: "docs/guide.md".into(),
        },
    );
    let key = DiffKey::CommitFile {
        id: id(2),
        path: "docs/guide.md".into(),
    };
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::LoadDiff(1, k) if *k == key))
    );
    assert_eq!(m.tabs.active(), Some(&Tab::Diff(key)));
    m.update(Msg::Changed(at(2)));
    let open = HistoryMsg::OpenDiff {
        generation: 2,
        id: id(2),
    };
    assert!(hm(&mut m, open).is_empty());
}

#[test]
fn the_menu_table_follows_the_state_machine() {
    let titles = |items: &[Item<HistoryAct, ()>]| -> Vec<(String, bool, Option<String>)> {
        items
            .iter()
            .filter_map(|i| match i {
                Item::Act {
                    label,
                    enabled,
                    hint,
                    ..
                } => Some((label.clone(), *enabled, hint.clone())),
                _ => None,
            })
            .collect()
    };
    let on = HeadState::OnBranch {
        name: "main".into(),
    };
    let branch = [Op::CreateBranchForTask, Op::SwitchBranch, Op::Fetch];
    let got = titles(&menu_items(&on, &branch, (false, false)));
    let off = |why: &str| Some(why.to_owned());
    assert_eq!(
        got,
        [
            ("Checkout".into(), false, off("only from a detached HEAD")),
            ("Create branch here…".into(), true, None),
            ("Cherry-pick".into(), false, off(NOT_YET)),
            ("Revert".into(), false, off(NOT_YET)),
            ("Copy id".into(), true, None),
            ("Copy subject".into(), true, None),
        ]
    );
    let detached = HeadState::Detached { commit: id(0) };
    let ops = [Op::Checkout, Op::CreateBranchForTask];
    let got = titles(&menu_items(&detached, &ops, (false, false)));
    assert!(got[0].1 && got[1].1);
    let got = titles(&menu_items(&detached, &ops, (true, false)));
    assert_eq!(got[0].2.as_deref(), Some(BUSY), "an op is running");
    let merging = HeadState::Merging {
        into: "main".into(),
    };
    let got = titles(&menu_items(&merging, &[Op::Fetch], (false, false)));
    assert!(!got[1].1 && got[1].2.as_deref().unwrap().starts_with("not while"));
}

#[test]
fn checkout_from_the_menu_runs_on_a_detached_head_and_refuses_otherwise() {
    let mut m = detached();
    let open = HistoryMsg::Menu {
        generation: 1,
        id: id(3),
        at: (10.0, 20.0),
    };
    m.explorer.menu = Some(Open {
        target: Target {
            path: String::new(),
            kind: Kind::Root,
            ignored: false,
        },
        at: (0.0, 0.0),
    });
    assert!(hm(&mut m, open).is_empty());
    assert!(m.explorer.menu.is_none(), "one menu at a time");
    assert!(m.takes_keys(), "the menu has the keyboard");
    let fx = hm(&mut m, HistoryMsg::Pick(HistoryAct::Checkout));
    let want = OpRequest::Checkout { target: id(3) };
    assert_eq!(request(&fx), Some(&want));
    assert!(m.history.menu.is_none());
    let mut m = loaded();
    hm(
        &mut m,
        HistoryMsg::Menu {
            generation: 1,
            id: id(3),
            at: (0.0, 0.0),
        },
    );
    assert!(request(&hm(&mut m, HistoryMsg::Pick(HistoryAct::Checkout))).is_none());
    assert_eq!(m.notice(), Some("Checkout: only from a detached HEAD"));
}

#[test]
fn the_menu_copies_refuses_stale_rows_and_closes_on_a_newer_snapshot() {
    let mut m = loaded();
    let open = |m: &mut RepoModel, generation| {
        hm(
            m,
            HistoryMsg::Menu {
                generation,
                id: id(1),
                at: (0.0, 0.0),
            },
        )
    };
    open(&mut m, 0);
    assert!(m.history.menu.is_none(), "a stale row opens nothing");
    open(&mut m, 1);
    let fx = hm(&mut m, HistoryMsg::Pick(HistoryAct::CopySubject));
    assert!(matches!(fx.as_slice(), [Effect::CopyText(t)] if t == "main tip"));
    open(&mut m, 1);
    assert!(m.update(Msg::MenuKey(Key::Down)).is_empty());
    assert!(m.update(Msg::MenuKey(Key::Down)).is_empty());
    let fx = m.update(Msg::MenuKey(Key::Enter));
    assert!(
        matches!(fx.as_slice(), [Effect::CopyText(t)] if *t == id(1)),
        "{fx:?}"
    );
    open(&mut m, 1);
    m.update(Msg::Escape);
    assert!(m.history.menu.is_none());
    open(&mut m, 1);
    m.update(Msg::MenuKey(Key::Esc));
    assert!(m.history.menu.is_none());
    open(&mut m, 1);
    hm(&mut m, HistoryMsg::Pick(HistoryAct::Revert));
    assert_eq!(m.notice(), Some(NOT_YET));
    open(&mut m, 1);
    m.update(Msg::Changed(at(2)));
    assert!(m.history.menu.is_none(), "the menu went with its snapshot");
}

#[test]
fn create_branch_here_opens_the_popover_and_the_branch_starts_at_the_commit() {
    let mut m = loaded();
    hm(
        &mut m,
        HistoryMsg::Menu {
            generation: 1,
            id: id(4),
            at: (0.0, 0.0),
        },
    );
    let fx = hm(&mut m, HistoryMsg::Pick(HistoryAct::CreateBranch));
    assert!(fx.iter().any(|e| matches!(e, Effect::LoadStashes(1))));
    assert_eq!(
        m.branch_state.popover().unwrap().from.as_deref(),
        Some(id(4).as_str())
    );
    let pick = PopMsg::Pick {
        generation: 1,
        pick: Pick::CreateOrphan("fresh".into()),
        at: None,
    };
    let fx = m.update(Msg::Pop(pick));
    let want = OpRequest::CreateBranchForTask {
        name: "fresh".into(),
        from: Some(id(4)),
    };
    assert_eq!(request(&fx), Some(&want));
}

#[test]
fn opening_with_head_selects_it_and_fold_and_close_change_the_pane() {
    let (mut m, _) = opened();
    let fx = hm(&mut m, HistoryMsg::Open { head: true });
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::RevealHistory(..))),
        "no log yet"
    );
    assert_eq!(m.tabs.active(), Some(&Tab::History));
    assert!(m.tabs.history_shown());
    m.update(Msg::Log(1, Ok(log_doc())));
    hm(&mut m, HistoryMsg::Query("main tip".into()));
    let fx = hm(&mut m, HistoryMsg::Open { head: true });
    assert!(fx.iter().any(|e| matches!(e, Effect::RevealHistory(0, 50))));
    assert!(m.history.query.is_empty(), "the query is cleared");
    assert_eq!(m.history.selected.as_deref(), Some(id(0).as_str()));
    hm(&mut m, HistoryMsg::Fold);
    assert!(m.history.folded);
    hm(&mut m, HistoryMsg::Fold);
    hm(&mut m, HistoryMsg::Close);
    assert!(m.history.selected.is_none() && !m.history.folded);
    let fx = hm(&mut m, HistoryMsg::Copy("abc".into()));
    assert!(matches!(fx.as_slice(), [Effect::CopyText(t)] if t == "abc"));
}

#[test]
fn the_detail_document_has_totals_a_tree_and_knows_a_list() {
    let d = detail();
    assert_eq!((d.added, d.removed), (4, 2));
    assert_eq!(d.date, "16 Oct 2026 12:30");
    assert!(d.listy);
    let names: Vec<(String, usize)> = d
        .rows
        .iter()
        .map(|r| match r {
            DetailRow::Dir { name, depth } => (format!("{name}/"), *depth),
            DetailRow::File { name, depth, .. } => (name.clone(), *depth),
        })
        .collect();
    let want = [
        ("docs/", 0),
        ("guide.md", 1),
        ("src/", 0),
        ("main.rs", 1),
        ("notes.txt", 0),
    ];
    let want: Vec<(String, usize)> = want.iter().map(|(n, d)| ((*n).to_owned(), *d)).collect();
    assert_eq!(names, want);
    assert_eq!(marker_of(d.detail.files[0].kind), "R");
    assert_eq!(marker_of(FileStatus::Added), "A");
    assert_eq!(marker_of(FileStatus::Copied { similarity: None }), "C");
    let lines = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert!(listy(&lines(&["1. first", "2) second"])));
    assert!(listy(&lines(&["  * star"])));
    assert!(!listy(&lines(&["Plain prose.", "2026 was a year."])));
}

#[test]
fn rows_of_an_older_log_are_never_drawn_against_a_shorter_new_one() {
    let mut m = loaded();
    m.update(Msg::Changed(at(2)));
    let fx = m.update(Msg::Log(2, Ok(long_log(202))));
    assert!(fx.is_empty());
    let fx = hm(&mut m, HistoryMsg::Query("main work 1".into()));
    let Some(Effect::FilterLog(job)) = fx.first() else {
        panic!("{fx:?}")
    };
    let rows = Arc::new(filter(&job.log, &job.query, job.case));
    let last = *rows.last().unwrap();
    let done = HistoryMsg::Filtered {
        seq: job.seq,
        generation: 2,
        rows,
    };
    hm(&mut m, done);
    m.history.selected = Some(id(4));
    m.update(Msg::Changed(at(3)));
    let shorter = long_log(101);
    assert!(
        shorter.commits.len() <= last,
        "an old index is past its end"
    );
    m.update(Msg::Log(3, Ok(shorter)));
    assert_eq!(m.history_rows(), Some(&[][..]), "filtering: nothing drawn");
    assert!(m.history_filtering());
    hm(&mut m, HistoryMsg::Key(HistoryKey::Down));
    hm(&mut m, HistoryMsg::Step { back: false });
}

#[test]
fn a_fetched_only_commit_offers_no_revert_and_a_local_one_does() {
    let mut m = loaded();
    let mut doc = (*log_doc()).clone();
    let marked = std::iter::once(id(1)).collect();
    doc.mark(Some("refs/remotes/origin/main"), &marked);
    m.update(Msg::Log(1, Ok(Arc::new(doc))));
    let labels = |m: &mut RepoModel, row: usize| {
        let menu = HistoryMsg::Menu {
            generation: 1,
            id: id(row),
            at: (0.0, 0.0),
        };
        hm(m, menu);
        let items = m.history_menu_items();
        items
            .iter()
            .filter_map(|i| match i {
                Item::Act { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect::<Vec<String>>()
    };
    let fetched = labels(&mut m, 1);
    assert!(fetched.contains(&"Cherry-pick".to_owned()), "{fetched:?}");
    assert!(!fetched.contains(&"Revert".to_owned()), "{fetched:?}");
    let local = labels(&mut m, 2);
    assert!(local.contains(&"Revert".to_owned()), "{local:?}");
}
