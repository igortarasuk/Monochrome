use super::super::fixtures::{CACHED, GAPS, at, doc, kinds, loaded, staged_key, unstaged_key};
use super::super::{Msg, RepoAction, Tab};
use super::*;

fn gaps() -> RepoModel {
    let mut m = loaded();
    m.update(Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), GAPS, HunkOp::Stage)),
    ));
    m
}

fn diff(m: &mut RepoModel, msg: DiffMsg) -> Vec<Effect> {
    m.update(Msg::DiffView(msg))
}

fn act(m: &mut RepoModel, action: RepoAction, top: usize) -> Vec<Effect> {
    m.update(Msg::Action { action, top })
}

#[test]
fn each_tab_keeps_its_layout_and_new_tabs_take_the_setting() {
    let mut m = loaded();
    assert_eq!(m.diff_state.mode(), Mode::Mirror);
    diff(&mut m, DiffMsg::Default(DiffLayout::Stacked));
    assert_eq!(
        m.diff_state.mode(),
        Mode::Stacked,
        "the setting names the default"
    );
    let fx = diff(
        &mut m,
        DiffMsg::Layout {
            mode: Mode::Mirror,
            top: 0,
        },
    );
    assert_eq!(kinds(&fx), ["scroll"]);
    assert_eq!(m.diff_state.mode(), Mode::Mirror);
    assert!(
        diff(
            &mut m,
            DiffMsg::Layout {
                mode: Mode::Mirror,
                top: 0
            }
        )
        .is_empty(),
        "already"
    );
    m.update(Msg::Select(staged_key()));
    assert_eq!(m.diff_state.mode(), Mode::Stacked);
    m.update(Msg::Select(unstaged_key()));
    assert_eq!(m.diff_state.mode(), Mode::Mirror);
    m.update(Msg::CloseTab(Tab::Diff(unstaged_key())));
    m.update(Msg::Select(unstaged_key()));
    assert_eq!(m.diff_state.mode(), Mode::Stacked);
    let mut empty = RepoModel::default();
    assert!(empty.set_layout(Mode::Stacked, 0).is_empty());
}

#[test]
fn a_layout_switch_keeps_the_card_in_view() {
    let mut m = loaded();
    m.update(Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), CACHED, HunkOp::Stage)),
    ));
    let d = m.diff_state.diff.get().unwrap().clone();
    let main = d.files.iter().position(|f| f.path() == "main.rs").unwrap();
    let top = d.header_row(Mode::Mirror, main).unwrap() + 1;
    let fx = m.set_layout(Mode::Stacked, top);
    let want = d.header_row(Mode::Stacked, main).unwrap();
    assert!(
        matches!(fx.as_slice(), [Effect::ScrollDiff(r, n)] if *r == want && *n == d.len(Mode::Stacked))
    );
}

#[test]
fn cards_fold_one_by_one_or_all_at_once() {
    let mut m = loaded();
    m.update(Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), CACHED, HunkOp::Stage)),
    ));
    let d = m.diff_state.diff.get().unwrap().clone();
    let n = d.len(Mode::Mirror);
    assert_eq!(m.diff_rows(), n);
    diff(&mut m, DiffMsg::FoldFile(3));
    assert_eq!(m.diff_state.folded(), &BTreeSet::from([3]));
    assert!(m.diff_rows() < n);
    diff(&mut m, DiffMsg::FoldFile(3));
    assert!(m.diff_state.folded().is_empty() && m.diff_rows() == n);
    diff(&mut m, DiffMsg::FoldFile(99));
    assert!(m.diff_state.folded().is_empty(), "no such card");
    assert_eq!(kinds(&diff(&mut m, DiffMsg::FoldAll)), ["scroll"]);
    assert_eq!(m.diff_rows(), d.files.len());
    diff(&mut m, DiffMsg::FoldAll);
    assert_eq!(m.diff_rows(), n);
    diff(&mut m, DiffMsg::FoldFile(0));
    let next = d.header_row(Mode::Mirror, 1).unwrap();
    assert_eq!(m.doc_row(1), next);
    assert_eq!(
        m.target(1).map(|(p, _)| p),
        Some(d.files[1].path().to_owned())
    );
    let mut empty = RepoModel::default();
    assert!(diff(&mut empty, DiffMsg::FoldFile(0)).is_empty());
    assert!(diff(&mut empty, DiffMsg::FoldAll).is_empty());
    assert_eq!(empty.diff_rows(), 0);
}

#[test]
fn alt_enter_opens_the_file_of_the_selected_row() {
    let mut m = gaps();
    assert!(m.available(RepoAction::OpenDiffFile, 0));
    let fx = act(&mut m, RepoAction::OpenDiffFile, 0);
    assert!(kinds(&fx).contains(&"load-doc"), "{:?}", kinds(&fx));
    assert_eq!(m.tabs.active(), Some(&Tab::File("notes.txt".into())));
    let mut m = gaps();
    let d = m.diff_state.diff.get().unwrap().clone();
    let row = (0..d.len(Mode::Mirror))
        .find(|r| d.hunk_starts(Mode::Mirror, *r) == Some((0, 1)))
        .unwrap();
    assert_eq!(m.selected_file(row), Some(0));
    assert_eq!(d.line_at(Mode::Mirror, m.doc_row(row)), 22);
    assert!(!m.open_card(0, row).is_empty());
}

#[test]
fn open_file_refuses_a_commit_a_deleted_file_and_a_stale_diff() {
    let mut m = loaded();
    let key = DiffKey::Commit("ab".repeat(20));
    m.diff_state.selection = Some(key.clone());
    m.update(Msg::Diff(
        1,
        key.clone(),
        Ok(doc(key, CACHED, HunkOp::None)),
    ));
    assert_eq!(
        m.diff_state.open_file_refusal(0),
        Some("a commit's file has no read-only tab yet")
    );
    assert!(!m.available(RepoAction::OpenDiffFile, 0));
    let mut m = loaded();
    m.update(Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), CACHED, HunkOp::Stage)),
    ));
    let d = m.diff_state.diff.get().unwrap().clone();
    let gone = d.files.iter().position(|f| f.path() == "gone.txt").unwrap();
    assert_eq!(
        m.diff_state.open_file_refusal(gone),
        Some("the file was deleted")
    );
    assert_eq!(m.diff_state.open_file_refusal(99), Some("no such file"));
    assert!(m.open_card(gone, 0).is_empty());
    m.update(Msg::Changed(at(2)));
    let fx = diff(
        &mut m,
        DiffMsg::OpenFile {
            generation: 1,
            file: 0,
        },
    );
    assert!(fx.is_empty());
    assert!(m.open_card(0, 0).is_empty(), "the diff is not live");
}

#[test]
fn an_edge_reads_only_for_the_live_diff_one_at_a_time() {
    let mut m = gaps();
    let press = |generation| DiffMsg::Expand {
        generation,
        revision: 0,
        file: 0,
        hunk: 1,
        side: Side::Top,
    };
    assert!(diff(&mut m, press(0)).is_empty(), "drawn from another diff");
    let bad = DiffMsg::Expand {
        generation: 1,
        revision: 0,
        file: 0,
        hunk: 9,
        side: Side::Top,
    };
    assert!(diff(&mut m, bad).is_empty(), "no such hunk");
    let fx = diff(&mut m, press(1));
    let [
        Effect::Expand {
            doc: base, hunk: 1, ..
        },
    ] = fx.as_slice()
    else {
        panic!("{:?}", kinds(&fx));
    };
    let base = base.clone();
    assert!(diff(&mut m, press(1)).is_empty(), "one read at a time");
    let grown = Arc::new(
        base.expanded(
            0,
            1,
            Side::Top,
            &crate::views::repo::diff::Text::of(GAPS_NEW),
        )
        .unwrap(),
    );
    let fx = diff(
        &mut m,
        DiffMsg::Expanded {
            base: base.clone(),
            out: Ok(grown.clone()),
        },
    );
    assert!(fx.is_empty());
    assert!(Arc::ptr_eq(m.diff_state.diff.get().unwrap(), &grown));
    assert_eq!(m.diff_state.diff.generation(), 1);
    let fx = diff(
        &mut m,
        DiffMsg::Expanded {
            base: base.clone(),
            out: Ok(base),
        },
    );
    assert!(fx.is_empty() && Arc::ptr_eq(m.diff_state.diff.get().unwrap(), &grown));
    let latest = m.diff_state.diff.get().unwrap().clone();
    let fx = diff(
        &mut m,
        DiffMsg::Expanded {
            base: latest,
            out: Err(ErrorCard::plain("x", "y")),
        },
    );
    assert!(fx.is_empty() && m.errors.len() == 1);
    m.update(Msg::Changed(at(2)));
    assert!(diff(&mut m, press(1)).is_empty(), "not live");
}

const GAPS_NEW: &[u8] = include_bytes!("../../../../../../../tests/fixtures/git/diff/gaps-new.txt");

#[test]
fn find_searches_steps_through_rows_and_closes() {
    let mut m = gaps();
    assert_eq!(
        kinds(&diff(&mut m, DiffMsg::Find(FindAct::Open))),
        ["focus"]
    );
    assert!(
        diff(
            &mut m,
            DiffMsg::Find(FindAct::Step {
                back: false,
                top: 0
            })
        )
        .is_empty(),
        "no hits yet"
    );
    let fx = diff(&mut m, DiffMsg::Find(FindAct::Query("changed".into())));
    let [Effect::DiffFind { doc: d, query, seq }] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    assert_eq!(query, "changed");
    let hits = Arc::new(crate::views::repo::diff::search(d, query, *seq));
    let old = Arc::new(crate::views::repo::diff::search(d, "x", seq - 1));
    diff(&mut m, DiffMsg::Found(old));
    assert!(m.diff_state.diff_tabs.find.hits.is_none());
    diff(&mut m, DiffMsg::Found(hits.clone()));
    let rows = hits.rows[Mode::Mirror.ix()].clone();
    assert_eq!(rows.len(), 2);
    let fx = diff(
        &mut m,
        DiffMsg::Find(FindAct::Step {
            back: false,
            top: 0,
        }),
    );
    assert!(matches!(fx.as_slice(), [Effect::ScrollDiff(r, _)] if *r == rows[0]));
    let fx = diff(
        &mut m,
        DiffMsg::Find(FindAct::Step {
            back: false,
            top: 0,
        }),
    );
    assert!(matches!(fx.as_slice(), [Effect::ScrollDiff(r, _)] if *r == rows[1]));
    let fx = diff(
        &mut m,
        DiffMsg::Find(FindAct::Step {
            back: false,
            top: 0,
        }),
    );
    assert!(
        matches!(fx.as_slice(), [Effect::ScrollDiff(r, _)] if *r == rows[0]),
        "wraps"
    );
    let fx = diff(&mut m, DiffMsg::Find(FindAct::Step { back: true, top: 0 }));
    assert!(
        matches!(fx.as_slice(), [Effect::ScrollDiff(r, _)] if *r == rows[1]),
        "back wraps"
    );
    m.diff_state.diff_tabs.find.at = None;
    let fx = diff(
        &mut m,
        DiffMsg::Find(FindAct::Step {
            back: true,
            top: rows[1],
        }),
    );
    assert!(matches!(fx.as_slice(), [Effect::ScrollDiff(r, _)] if *r == rows[0]));
    diff(&mut m, DiffMsg::FoldAll);
    m.diff_state.diff_tabs.find.at = None;
    diff(
        &mut m,
        DiffMsg::Find(FindAct::Step {
            back: false,
            top: 0,
        }),
    );
    assert!(m.diff_state.folded().is_empty());
    m.update(Msg::Changed(at(2)));
    let fx = m.update(Msg::Diff(
        2,
        unstaged_key(),
        Ok(doc(unstaged_key(), GAPS, HunkOp::Stage)),
    ));
    assert_eq!(kinds(&fx), ["diff-find"]);
    assert!(m.diff_state.diff_tabs.find.hits.is_none());
    assert!(diff(&mut m, DiffMsg::Find(FindAct::Query(String::new()))).is_empty());
    m.update(Msg::Escape);
    assert!(!m.diff_state.diff_tabs.find.open);
}

#[test]
fn the_commit_id_is_copied() {
    let mut m = gaps();
    assert!(
        diff(&mut m, DiffMsg::CopyId).is_empty(),
        "a change has no id"
    );
    let key = DiffKey::Commit("ab".repeat(20));
    m.diff_state.selection = Some(key.clone());
    let card = crate::views::repo::diff::CommitCard {
        id: "ab".repeat(20),
        ..Default::default()
    };
    let files = mono_git::parse::diff::parse_diff(GAPS).unwrap();
    let cap = crate::views::repo::diff::LONG_LINE;
    let d = crate::views::repo::diff::build(key.clone(), Some(card), files, HunkOp::None, cap);
    m.update(Msg::Diff(1, key, Ok(Arc::new(d))));
    let fx = diff(&mut m, DiffMsg::CopyId);
    assert!(matches!(fx.as_slice(), [Effect::CopyText(t)] if *t == "ab".repeat(20)));
}

#[test]
fn the_current_hunk_follows_the_row_after_a_merge_renumbers_hunks() {
    let mut m = gaps();
    let d = m.diff_state.diff.get().unwrap().clone();
    let second = (0..d.len(Mode::Mirror))
        .find(|r| d.hunk_starts(Mode::Mirror, *r) == Some((0, 1)))
        .unwrap();
    let text = crate::views::repo::diff::Text::of(GAPS_NEW);
    let grown = d.expanded(0, 0, Side::Bottom, &text).unwrap();
    let grown = Arc::new(grown.expanded(0, 1, Side::Top, &text).unwrap());
    assert_eq!(grown.files[0].hunks.len(), 1, "the excerpts merged");
    let fx = diff(
        &mut m,
        DiffMsg::Expand {
            generation: 1,
            revision: 0,
            file: 0,
            hunk: 1,
            side: Side::Top,
        },
    );
    assert_eq!(kinds(&fx), ["expand"]);
    diff(
        &mut m,
        DiffMsg::Expanded {
            base: d,
            out: Ok(grown),
        },
    );
    for top in [0, second] {
        let (f, h) = m.current_hunk(top).unwrap();
        assert!(
            h < m.diff_state.diff.get().unwrap().files[f].hunks.len(),
            "hunk {h} is gone"
        );
    }
}

#[test]
fn a_press_drawn_before_an_excerpt_grew_is_ignored() {
    let mut m = gaps();
    let base = m.diff_state.diff.get().unwrap().clone();
    let text = crate::views::repo::diff::Text::of(GAPS_NEW);
    let grown = Arc::new(base.expanded(0, 0, Side::Top, &text).unwrap());
    assert_eq!((base.revision, grown.revision), (0, 1));
    let press = |revision| DiffMsg::Expand {
        generation: 1,
        revision,
        file: 0,
        hunk: 0,
        side: Side::Bottom,
    };
    assert_eq!(kinds(&diff(&mut m, press(0))), ["expand"]);
    diff(
        &mut m,
        DiffMsg::Expanded {
            base,
            out: Ok(grown),
        },
    );
    assert!(m.update(Msg::Hunk(0, 0, 1)).is_empty(), "stale hunk press");
    assert_eq!(kinds(&m.update(Msg::Hunk(1, 0, 1))), ["hunk"]);
    assert!(diff(&mut m, press(0)).is_empty(), "stale edge press");
    assert_eq!(kinds(&diff(&mut m, press(1))), ["expand"]);
}

#[test]
fn a_search_of_the_last_tab_is_dropped_after_a_switch() {
    let mut m = gaps();
    diff(&mut m, DiffMsg::Find(FindAct::Open));
    let fx = diff(&mut m, DiffMsg::Find(FindAct::Query("line".into())));
    let [Effect::DiffFind { doc: d, seq, .. }] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    let late = Arc::new(crate::views::repo::diff::search(d, "line", *seq));
    m.update(Msg::Select(staged_key()));
    diff(&mut m, DiffMsg::Found(late));
    assert!(
        m.diff_state.diff_tabs.find.hits.is_none(),
        "it answered for the old document"
    );
}

#[test]
fn a_card_far_from_the_top_row_opens_at_its_first_hunk() {
    let mut m = loaded();
    m.update(Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), CACHED, HunkOp::Stage)),
    ));
    let d = m.diff_state.diff.get().unwrap().clone();
    let other = d
        .files
        .iter()
        .position(|f| f.path() != "gone.txt" && !f.hunks.is_empty())
        .unwrap();
    let top = d.header_row(Mode::Mirror, other).unwrap();
    let far = (0..d.files.len())
        .find(|f| *f != other && !d.files[*f].hunks.is_empty() && d.files[*f].path() != "gone.txt")
        .unwrap();
    let fx = m.open_card(far, top);
    assert!(!fx.is_empty(), "{:?}", m.notice());
    let want = d.files[far].path();
    assert_eq!(m.tabs.active(), Some(&Tab::File(want.into())));
}

#[test]
fn the_step_buttons_put_the_next_or_previous_card_on_top() {
    let mut m = loaded();
    m.update(Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), CACHED, HunkOp::Stage)),
    ));
    let d = m.diff_state.diff.get().unwrap().clone();
    let mode = m.diff_state.mode();
    let n = d.len(mode);
    let second = d.header_row(mode, 1).unwrap();
    let fx = diff(&mut m, DiffMsg::StepFile { top: 0, down: true });
    assert!(
        matches!(fx.as_slice(), [Effect::ScrollDiff(r, c)] if *r == second && *c == n),
        "{fx:?}"
    );
    let fx = diff(
        &mut m,
        DiffMsg::StepFile {
            top: second,
            down: false,
        },
    );
    assert!(
        matches!(fx.as_slice(), [Effect::ScrollDiff(0, _)]),
        "{fx:?}"
    );
    let last = d.files.len() - 1;
    let end = d.header_row(mode, last).unwrap();
    let fx = diff(
        &mut m,
        DiffMsg::StepFile {
            top: end,
            down: true,
        },
    );
    assert!(
        matches!(fx.as_slice(), [Effect::ScrollDiff(r, _)] if *r == end),
        "the last stays"
    );
    let mut empty = RepoModel::default();
    assert!(diff(&mut empty, DiffMsg::StepFile { top: 0, down: true }).is_empty());
}
