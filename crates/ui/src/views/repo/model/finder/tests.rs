use super::super::fixtures::{at, kinds, opened};
use super::super::{Msg, Tab};
use super::*;
use crate::widgets::menu::Key;

fn paths(names: &[&str]) -> Arc<Vec<PathBuf>> {
    Arc::new(names.iter().map(PathBuf::from).collect())
}

fn finder(m: &mut RepoModel, msg: FinderMsg) -> Vec<Effect> {
    m.update(Msg::Finder(msg))
}

fn rank_job(fx: &[Effect]) -> RankJob {
    fx.iter()
        .find_map(|e| match e {
            Effect::Rank(j) => Some((**j).clone()),
            _ => None,
        })
        .expect("a rank job")
}

fn ranked(names: &[&str]) -> RepoModel {
    let (mut m, _) = opened();
    finder(&mut m, FinderMsg::Open);
    let fx = m.update(Msg::Search(super::super::SearchMsg::Listed(
        1,
        Ok(paths(names)),
    )));
    answer(&mut m, &rank_job(&fx));
    m
}

fn answer(m: &mut RepoModel, job: &RankJob) {
    let order = rank(&job.query, &job.files, &job.recent);
    finder(
        m,
        FinderMsg::Ranked {
            seq: job.seq,
            generation: job.generation,
            files: job.files.clone(),
            order: Arc::new(order),
        },
    );
}

fn query(m: &mut RepoModel, text: &str) {
    let fx = finder(m, FinderMsg::Query(text.into()));
    answer(m, &rank_job(&fx));
}

fn rows_of(m: &RepoModel) -> Vec<String> {
    let f = m.finding.finder().unwrap();
    (0..f.rows())
        .map(|i| f.path(i).unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn an_empty_query_lists_the_recent_files_first_newest_first() {
    let files: Vec<PathBuf> = ["a.rs", "b.rs", "c.rs", "d.rs"].map(PathBuf::from).into();
    assert_eq!(rank("", &files, &[]), [0, 1, 2, 3], "no recents: as listed");
    let recent = ["c.rs".to_owned(), "gone.rs".to_owned(), "a.rs".to_owned()];
    assert_eq!(rank("", &files, &recent), [2, 0, 1, 3]);
    assert_eq!(rank("  ", &files, &recent), [2, 0, 1, 3], "blank is empty");
}

#[test]
fn a_query_ranks_by_the_engines_fuzzy_match_and_drops_misses() {
    let files: Vec<PathBuf> = ["src/main.rs", "docs/readme.md", "src/model.rs"]
        .map(PathBuf::from)
        .into();
    let order = rank("model", &files, &[]);
    assert_eq!(order, [2]);
    let order = rank("rs", &files, &[]);
    assert!(order.contains(&0) && order.contains(&2) && !order.contains(&1));
}

#[test]
fn matched_characters_come_from_the_file_name_first() {
    assert_eq!(match_positions("mod", "src/model.rs"), [4, 5, 6]);
    assert_eq!(
        match_positions("MOD", "src/model.rs"),
        [4, 5, 6],
        "case folds"
    );
    assert_eq!(
        match_positions("m o", "src/model.rs"),
        [4, 5],
        "blanks ignored"
    );
}

#[test]
fn matched_characters_fall_back_to_the_latest_match_over_the_path() {
    assert_eq!(match_positions("smr", "src/model.rs"), [0, 4, 10]);
    assert!(match_positions("zzz", "src/model.rs").is_empty());
    assert!(match_positions("", "src/model.rs").is_empty());
}

#[test]
fn opening_the_finder_focuses_the_box_and_reads_the_list() {
    let (mut m, _) = opened();
    let fx = finder(&mut m, FinderMsg::Open);
    assert_eq!(kinds(&fx), ["focus", "list-files"]);
    assert!(matches!(fx[0], Effect::Focus(Focus::Finder)));
    assert!(m.finding.finder().is_some() && m.takes_keys());
    assert_eq!(m.finding.finder().unwrap().rows(), 0, "nothing ranked yet");
}

#[test]
fn the_list_arrives_and_is_ranked_in_the_pool() {
    let m = ranked(&["a.rs", "b.rs"]);
    assert_eq!(rows_of(&m), ["a.rs", "b.rs"]);
    let mut m = ranked(&["a.rs"]);
    finder(&mut m, FinderMsg::Close);
    let fx = finder(&mut m, FinderMsg::Open);
    assert_eq!(kinds(&fx), ["focus", "rank"]);
}

#[test]
fn typing_ranks_again_and_selects_the_first_row() {
    let mut m = ranked(&["src/a.rs", "src/b.rs", "docs/b.md"]);
    m.finder_key(Key::Down);
    assert_eq!(m.finding.finder().unwrap().selected, 1);
    query(&mut m, "b");
    assert_eq!(m.finding.finder().unwrap().selected, 0);
    assert_eq!(rows_of(&m).len(), 2);
    assert_eq!(m.finding.finder().unwrap().query, "b");
}

#[test]
fn an_old_ranking_is_dropped() {
    let mut m = ranked(&["a.rs", "b.rs"]);
    let first = rank_job(&finder(&mut m, FinderMsg::Query("a".into())));
    let second = rank_job(&finder(&mut m, FinderMsg::Query("b".into())));
    answer(&mut m, &first);
    assert_eq!(
        rows_of(&m),
        ["a.rs", "b.rs"],
        "the stale answer changes nothing"
    );
    answer(&mut m, &second);
    assert_eq!(rows_of(&m), ["b.rs"]);
}

#[test]
fn the_arrows_move_the_selection_within_the_list_and_scroll_to_it() {
    let mut m = ranked(&["a", "b", "c"]);
    assert!(matches!(
        m.finder_key(Key::Up)[..],
        [Effect::RevealFinder(0, 3)]
    ));
    assert!(matches!(
        m.finder_key(Key::Down)[..],
        [Effect::RevealFinder(1, 3)]
    ));
    m.finder_key(Key::Down);
    m.finder_key(Key::Down);
    assert_eq!(
        m.finding.finder().unwrap().selected,
        2,
        "clamped at the end"
    );
    assert!(m.finder_key(Key::Left).is_empty());
    let mut closed = ranked(&["a"]);
    closed.update(Msg::Escape);
    assert!(closed.finder_key(Key::Down).is_empty());
}

#[test]
fn enter_opens_the_selected_file_as_the_preview_and_closes() {
    let mut m = ranked(&["a.rs", "b.rs"]);
    m.finder_key(Key::Down);
    let fx = m.finder_key(Key::Enter);
    let tab = Tab::File("b.rs".into());
    assert_eq!(m.tabs.active(), Some(&tab));
    assert!(m.tabs.is_preview(&tab));
    assert!(m.finding.finder().is_none() && !m.takes_keys());
    assert!(kinds(&fx).contains(&"load-doc") && kinds(&fx).contains(&"focus"));
    assert!(m.tabs.is_preview(&tab));
}

#[test]
fn ctrl_enter_pins_the_file() {
    let mut m = ranked(&["a.rs"]);
    finder(&mut m, FinderMsg::PickSelected { pin: true });
    let tab = Tab::File("a.rs".into());
    assert_eq!(m.tabs.active(), Some(&tab));
    assert!(!m.tabs.is_preview(&tab));
}

#[test]
fn a_press_on_a_row_opens_it_unless_its_list_is_not_the_latest() {
    let mut m = ranked(&["a.rs", "b.rs"]);
    let fx = finder(
        &mut m,
        FinderMsg::Pick {
            generation: 0,
            path: "b.rs".into(),
            pin: false,
        },
    );
    assert!(
        fx.is_empty() && m.finding.finder().is_some(),
        "an older list is not acted on"
    );
    finder(
        &mut m,
        FinderMsg::Pick {
            generation: 1,
            path: "b.rs".into(),
            pin: false,
        },
    );
    assert_eq!(m.tabs.active(), Some(&Tab::File("b.rs".into())));
    let mut m = ranked(&["a.rs"]);
    let fx = finder(
        &mut m,
        FinderMsg::Pick {
            generation: 1,
            path: "/etc/passwd".into(),
            pin: false,
        },
    );
    assert!(fx.is_empty());
}

#[test]
fn enter_on_a_list_of_an_older_snapshot_does_nothing_until_the_new_list_is_ranked() {
    let mut m = ranked(&["a.rs"]);
    let fx = m.update(Msg::Changed(at(2)));
    assert!(fx.iter().any(|e| matches!(e, Effect::ListFiles(2))));
    assert!(m.finder_key(Key::Enter).is_empty());
    assert!(m.finding.finder().is_some());
    let fx = m.update(Msg::Search(super::super::SearchMsg::Listed(
        2,
        Ok(paths(&["a.rs", "n.rs"])),
    )));
    answer(&mut m, &rank_job(&fx));
    assert_eq!(rows_of(&m), ["a.rs", "n.rs"]);
    m.finder_key(Key::Enter);
    assert_eq!(m.tabs.active(), Some(&Tab::File("a.rs".into())));
}

#[test]
fn the_files_opened_are_remembered_newest_first_and_lead_an_empty_query() {
    let mut m = ranked(&["a.rs", "b.rs", "c.rs"]);
    m.update(Msg::OpenAt("c.rs".into(), 1));
    m.update(Msg::OpenAt("b.rs".into(), 1));
    m.update(Msg::OpenAt("c.rs".into(), 1));
    assert_eq!(
        m.finding.recent,
        ["c.rs", "b.rs"],
        "no duplicate, newest first"
    );
    let fx = finder(&mut m, FinderMsg::Query(String::new()));
    answer(&mut m, &rank_job(&fx));
    assert_eq!(rows_of(&m), ["c.rs", "b.rs", "a.rs"]);
}

#[test]
fn only_a_hundred_files_are_remembered() {
    let (mut m, _) = opened();
    for i in 0..(RECENT + 5) {
        m.finding.touch_recent(&format!("f{i}"));
    }
    assert_eq!(m.finding.recent.len(), RECENT);
    assert_eq!(m.finding.recent[0], format!("f{}", RECENT + 4));
}

#[test]
fn escape_and_close_dismiss_it_and_a_lost_job_closes_it() {
    let mut m = ranked(&["a"]);
    assert!(m.update(Msg::Escape).is_empty());
    assert!(m.finding.finder().is_none());
    finder(&mut m, FinderMsg::Open);
    finder(&mut m, FinderMsg::Close);
    assert!(m.finding.finder().is_none());
    finder(&mut m, FinderMsg::Open);
    finder(&mut m, FinderMsg::Lost);
    assert!(m.finding.finder().is_none());
    assert!(
        finder(&mut m, FinderMsg::Query("x".into())).is_empty(),
        "closed"
    );
    assert!(finder(&mut m, FinderMsg::PickSelected { pin: false }).is_empty());
}

#[test]
fn opening_the_branch_popover_closes_the_finder() {
    let (mut m, _) = opened();
    finder(&mut m, FinderMsg::Open);
    m.update(Msg::Pop(super::super::PopMsg::Toggle));
    assert!(m.finding.finder().is_none());
    assert!(m.branch_state.popover().is_some());
}
