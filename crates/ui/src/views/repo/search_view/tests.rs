use std::collections::HashSet;
use std::fs;
use std::sync::Arc;

use iced::{Element, Task};
use mono_core::events::Bus;
use mono_git::search::Hit;

use super::super::model::fixtures::{at, loaded};
use super::super::tests::{pump, real_view};
use super::*;
use crate::pool::Pool;
use crate::tabs::Tab;
use crate::testing::ph;

fn view_with(m: model::RepoModel) -> (RepoView, tokio::runtime::Runtime) {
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
    v.model = m;
    (v, rt)
}

fn hit(path: &str, line: u32, col: u32, len: u32) -> Hit {
    Hit {
        path: path.into(),
        line,
        col,
        len,
        text: format!("row {line}"),
    }
}

fn text_of(n: u32) -> String {
    (1..=n)
        .map(|i| format!("row {i}\n"))
        .collect::<Vec<_>>()
        .concat()
}

fn with_results(generation: u64, hits: Vec<Hit>) -> model::RepoModel {
    let mut m = loaded();
    m.tabs.open(Tab::Search);
    let files = model::group(hits, |_| Some(text_of(40)));
    let rows = model::search_rows(&files, &HashSet::new());
    m.search.fields.text = "row".into();
    m.search.current = Some(0);
    m.search.done = Some(model::Done {
        seq: 1,
        generation,
        out: model::SearchOut {
            results: model::Results {
                fields: m.search.effective(),
                files,
                stopped: false,
            },
            rows,
        },
    });
    m
}

fn click(el: Element<'_, Msg>, label: &str) -> Vec<model::Msg> {
    let mut ui = crate::testing::simulator(el);
    ui.click(label).unwrap();
    ui.into_messages()
        .filter_map(|m| match m {
            Msg::Model(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn shown(el: Element<'_, Msg>, label: &str) -> bool {
    crate::testing::simulator(el).find(label).is_ok()
}

const L: Look = Look::DEFAULT;

#[test]
fn text_is_cut_into_matched_and_plain_runs_by_one_based_character_columns() {
    let run = |t: &str, s: &[Span]| segments(t, s);
    let sp = |col, len| Span { line: 1, col, len };
    assert_eq!(
        run("hello world", &[sp(1, 5)]),
        [("hello".into(), true), (" world".into(), false)]
    );
    assert_eq!(
        run("a bc d", &[sp(3, 2)]),
        [
            ("a ".into(), false),
            ("bc".into(), true),
            (" d".into(), false)
        ]
    );
    assert_eq!(
        run("héllo", &[sp(2, 1)])[1],
        ("é".into(), true),
        "characters, not bytes"
    );
    assert_eq!(
        run("ab", &[sp(2, 9)]),
        [("a".into(), false), ("b".into(), true)]
    );
    assert_eq!(
        run("ab", &[sp(9, 1)]),
        [("ab".into(), false)],
        "past the end"
    );
    assert_eq!(
        run("ab", &[sp(1, 1), sp(2, 1)]),
        [("ab".into(), true)],
        "adjacent runs join"
    );
    assert!(run("", &[sp(1, 1)]).is_empty());
    assert_eq!(
        run("ab", &[sp(0, 1)])[0],
        ("a".into(), true),
        "column 0 is 1"
    );
}

#[test]
fn a_path_is_cut_into_accented_and_plain_runs() {
    assert_eq!(
        accent_runs("src/lib.rs", &[0, 1, 4]),
        [
            ("sr".into(), true),
            ("c/".into(), false),
            ("l".into(), true),
            ("ib.rs".into(), false)
        ]
    );
    assert_eq!(accent_runs("ab", &[]), [("ab".into(), false)]);
    assert!(accent_runs("", &[0]).is_empty());
}

#[test]
fn a_path_splits_into_directory_and_name() {
    assert_eq!(
        dir_and_name("crates/ui/src/lib.rs"),
        ("crates/ui/src/", "lib.rs")
    );
    assert_eq!(dir_and_name("README.md"), ("", "README.md"));
    assert_eq!(dir_and_name("a/b"), ("a/", "b"));
}

#[test]
fn thousands_are_separated_by_a_space() {
    assert_eq!(thousands(10_000), "10 000");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(1_234_567), "1 234 567");
    assert_eq!(thousands(0), "0");
}

#[test]
fn every_text_box_has_its_own_widget_id() {
    let ids: HashSet<_> = [
        SearchField::Query,
        SearchField::Include,
        SearchField::Exclude,
        SearchField::Replace,
    ]
    .into_iter()
    .map(field_id)
    .collect();
    assert_eq!(ids.len(), 4);
}

#[test]
fn the_empty_state_says_what_to_do_and_lists_the_toggles_with_their_keys() {
    let mut m = loaded();
    m.tabs.open(Tab::Search);
    let (v, _rt) = view_with(m);
    for label in [
        "Search All Files",
        "Start typing to search. For more options:",
        "Include/exclude paths",
        crate::keymap::keys("Alt+F").as_str(),
        "Find and replace",
        crate::keymap::keys("Ctrl+Alt+Shift+H").as_str(),
        "Match with regular expressions",
        crate::keymap::keys("Alt+R").as_str(),
        "Match case",
        crate::keymap::keys("Alt+C").as_str(),
        "Match whole words",
        crate::keymap::keys("Alt+W").as_str(),
    ] {
        assert!(shown(v.search_tab(L), label), "{label}");
    }
    let sent = click(v.search_tab(L), "Match case");
    assert!(matches!(
        sent[..],
        [model::Msg::Search(model::SearchMsg::Toggle(
            model::Toggle::Case
        ))]
    ));
}

#[test]
fn the_query_row_has_the_chips_the_arrows_and_the_mode_bar() {
    let mut m = loaded();
    m.tabs.open(Tab::Search);
    let (v, _rt) = view_with(m);
    let [case, word, pattern] = [Ui::TextAa, Ui::TextUnderline, Ui::Asterisk].map(ph);
    for label in [
        case.as_str(),
        word.as_str(),
        pattern.as_str(),
        "Filters",
        "Replace",
        "‹",
        "›",
        "Text",
        "Symbols",
        "needs LSP",
    ] {
        assert!(shown(v.search_tab(L), label), "{label}");
    }
    for word in ["Aa", "wd", ".*"] {
        assert!(!shown(v.search_tab(L), word), "a glyph, no word: {word}");
    }
    for (label, want) in [
        (case.as_str(), model::Toggle::Case),
        (word.as_str(), model::Toggle::Word),
        (pattern.as_str(), model::Toggle::Pattern),
        ("Filters", model::Toggle::Filters),
    ] {
        let sent = click(v.search_tab(L), label);
        assert!(
            matches!(&sent[..], [model::Msg::Search(model::SearchMsg::Toggle(t))] if *t == want),
            "{label}: {sent:?}"
        );
    }
    let sent = click(v.search_tab(L), "›");
    assert!(matches!(
        sent[..],
        [model::Msg::Search(model::SearchMsg::Step { back: false })]
    ));
    let sent = click(v.search_tab(L), "‹");
    assert!(matches!(
        sent[..],
        [model::Msg::Search(model::SearchMsg::Step { back: true })]
    ));
    assert!(
        click(v.search_tab(L), "Symbols").is_empty(),
        "disabled: needs LSP"
    );
}

#[test]
fn the_filter_and_replace_boxes_appear_with_their_toggles() {
    let mut m = loaded();
    m.tabs.open(Tab::Search);
    let (mut v, _rt) = view_with(m);
    assert!(!shown(v.search_tab(L), "Replace all"));
    assert!(!shown(v.search_tab(L), "Files to include: src/**, *.rs"));
    v.model.search.replace = true;
    v.model.search.filters = true;
    assert!(shown(v.search_tab(L), "Replace all"));
    assert!(shown(v.search_tab(L), "Replace with"));
    assert!(shown(v.search_tab(L), "Files to include: src/**, *.rs"));
    assert!(shown(v.search_tab(L), "Files to exclude: target/**"));
    let sent = click(v.search_tab(L), "Replace all");
    assert!(
        matches!(
            sent[..],
            [model::Msg::Search(model::SearchMsg::ReplaceAll(1))]
        ),
        "{sent:?}"
    );
    v.model.search.replacing = true;
    assert!(
        click(v.search_tab(L), "Replace all").is_empty(),
        "one at a time"
    );
}

#[test]
fn results_show_the_header_the_lines_and_the_count() {
    let m = with_results(1, vec![hit("src/a.rs", 5, 1, 3), hit("src/a.rs", 20, 2, 1)]);
    let (v, _rt) = view_with(m);
    let glyphs = [
        Ui::ArrowSquareOut,
        Ui::CaretDown,
        Ui::ArrowLineUp,
        Ui::ArrowLineDown,
    ]
    .map(ph);
    for label in ["a.rs", "src/", "5", "20", "1/2"] {
        assert!(shown(v.search_tab(L), label), "{label}");
    }
    for g in &glyphs {
        assert!(shown(v.search_tab(L), g), "{g:?}");
    }
    assert!(
        !shown(
            v.search_tab(L),
            crate::keymap::keys("Open File Alt+Enter").as_str()
        ),
        "a tool, no words"
    );
}

#[test]
fn the_results_say_when_the_cap_stopped_the_search_and_when_nothing_matched() {
    let mut m = with_results(1, vec![hit("a.rs", 5, 1, 3)]);
    m.search.done.as_mut().unwrap().out.results.stopped = true;
    let (mut v, _rt) = view_with(m);
    assert!(shown(v.search_tab(L), "stopped at 10 000"));
    let d = v.model.search.done.as_mut().unwrap();
    d.out.results.files.clear();
    d.out.rows.clear();
    assert!(shown(v.search_tab(L), "No matches"));
    assert!(shown(v.search_tab(L), "0/0"));
    v.model.search.done = None;
    v.model.search.running = true;
    assert!(shown(v.search_tab(L), "Searching…"));
}

#[test]
fn an_error_notice_and_the_last_replace_show_under_the_box() {
    let mut m = with_results(1, vec![hit("a.rs", 5, 1, 3)]);
    m.search.error = Some("invalid pattern: unclosed group".into());
    m.search.notice = Some(model::SearchMsg::Lost).map(|_| "refused".to_owned());
    let (mut v, _rt) = view_with(m);
    assert!(shown(v.search_tab(L), "invalid pattern: unclosed group"));
    assert!(shown(v.search_tab(L), "refused"));
    v.model.search.notice = None;
    v.model.search.replaced = Some("Replaced 2 matches in 1 file".into());
    assert!(shown(v.search_tab(L), "Replaced 2 matches in 1 file"));
}

#[test]
fn a_press_on_a_line_the_header_button_and_the_chevron_send_their_messages() {
    let m = with_results(1, vec![hit("a.rs", 5, 2, 3), hit("a.rs", 20, 1, 1)]);
    let (v, _rt) = view_with(m);
    let sent = click(v.search_tab(L), "20");
    assert!(
        matches!(&sent[..], [model::Msg::Search(model::SearchMsg::Press { generation: 1, path, line: 20, col: 1 })] if path == "a.rs"),
        "{sent:?}"
    );
    let sent = click(v.search_tab(L), &ph(Ui::ArrowSquareOut));
    assert!(
        matches!(&sent[..], [model::Msg::Search(model::SearchMsg::OpenFile { generation: 1, path })] if path == "a.rs"),
        "{sent:?}"
    );
    let sent = click(v.search_tab(L), &ph(Ui::CaretDown));
    assert!(matches!(&sent[..], [model::Msg::Search(model::SearchMsg::Fold(p))] if p == "a.rs"));
}

#[test]
fn a_context_line_press_carries_column_zero_and_the_edges_reveal() {
    let m = with_results(1, vec![hit("a.rs", 10, 4, 1)]);
    let (v, _rt) = view_with(m);
    let sent = click(v.search_tab(L), "11");
    assert!(
        matches!(
            &sent[..],
            [model::Msg::Search(model::SearchMsg::Press {
                line: 11,
                col: 0,
                ..
            })]
        ),
        "{sent:?}"
    );
    let sent = click(v.search_tab(L), &ph(Ui::ArrowLineUp));
    assert!(
        matches!(
            &sent[..],
            [model::Msg::Search(model::SearchMsg::Reveal {
                generation: 1,
                above: true,
                anchor: 8,
                ..
            })]
        ),
        "{sent:?}"
    );
    let sent = click(v.search_tab(L), &ph(Ui::ArrowLineDown));
    assert!(
        matches!(
            &sent[..],
            [model::Msg::Search(model::SearchMsg::Reveal {
                above: false,
                anchor: 12,
                ..
            })]
        ),
        "{sent:?}"
    );
}

#[test]
fn results_of_an_older_snapshot_are_drawn_but_not_clickable() {
    let mut m = with_results(1, vec![hit("a.rs", 10, 4, 1)]);
    m.update(model::Msg::Changed(at(4)));
    assert!(m.search_live().is_none());
    let (v, _rt) = view_with(m);
    assert!(shown(v.search_tab(L), "a.rs"), "still drawn");
    assert!(shown(v.search_tab(L), "11"));
    let [up, down, open] = [Ui::ArrowLineUp, Ui::ArrowLineDown, Ui::ArrowSquareOut].map(ph);
    for label in ["11", up.as_str(), down.as_str(), open.as_str()] {
        assert!(click(v.search_tab(L), label).is_empty(), "{label}");
    }
    assert!(!click(v.search_tab(L), &ph(Ui::CaretDown)).is_empty());
}

#[test]
fn the_file_header_offers_replace_in_file_only_with_the_replace_box() {
    let m = with_results(1, vec![hit("a.rs", 10, 4, 1)]);
    let (mut v, _rt) = view_with(m);
    assert!(!shown(v.search_tab(L), "Replace in file"));
    v.model.search.replace = true;
    assert!(shown(v.search_tab(L), "Replace in file"));
    assert!(
        !shown(v.search_tab(L), "replace"),
        "no chip on a match line"
    );
    let sent = click(v.search_tab(L), "Replace in file");
    assert!(
        matches!(&sent[..], [model::Msg::Search(model::SearchMsg::ReplaceIn { generation: 1, path })] if path == "a.rs"),
        "{sent:?}"
    );
    v.model.update(model::Msg::Changed(at(5)));
    assert!(
        click(v.search_tab(L), "Replace in file").is_empty(),
        "stale: not pressable"
    );
}

#[test]
fn a_collapsed_file_shows_its_header_and_a_closed_chevron() {
    let mut m = with_results(1, vec![hit("a.rs", 10, 4, 1)]);
    m.search.collapsed.insert("a.rs".into());
    m.update(model::Msg::Search(model::SearchMsg::Fold("zzz".into())));
    m.update(model::Msg::Search(model::SearchMsg::Fold("zzz".into())));
    let (v, _rt) = view_with(m);
    assert!(shown(v.search_tab(L), &ph(Ui::CaretRight)));
    assert!(!shown(v.search_tab(L), "11"));
}

#[test]
fn only_the_rows_in_view_are_built() {
    let hits: Vec<Hit> = (0..4_000)
        .map(|i| hit("big.txt", i * 3 + 1, 1, 3))
        .collect();
    let mut m = with_results(1, hits);
    for r in &mut m.search.done.as_mut().unwrap().out.rows {
        let _ = r;
    }
    let n = m.search.rows().len();
    assert!(n > 4_000);
    let (v, _rt) = view_with(m);
    assert!(shown(v.search_tab(L), "big.txt"));
    assert!(
        !shown(v.search_tab(L), "11998"),
        "a row far below is not built"
    );
    assert!(v.lists.search.visible(n).len() < 200);
}

fn finder_over(generation: u64, names: &[&str]) -> model::RepoModel {
    let mut m = loaded();
    m.update(model::Msg::Finder(model::FinderMsg::Open));
    let files = Arc::new(names.iter().map(std::path::PathBuf::from).collect());
    let fx = m.update(model::Msg::Search(model::SearchMsg::Listed(
        generation,
        Ok(files),
    )));
    let job = fx
        .iter()
        .find_map(|e| match e {
            model::Effect::Rank(j) => Some((**j).clone()),
            _ => None,
        })
        .expect("a rank job");
    m.update(model::Msg::Finder(model::FinderMsg::Ranked {
        seq: job.seq,
        generation: job.generation,
        order: Arc::new(model::rank(&job.query, &job.files, &job.recent)),
        files: job.files,
    }));
    m
}

#[test]
fn the_finder_lists_ranked_files_and_a_press_opens_one_with_the_list_generation() {
    let mut m = loaded();
    m.update(model::Msg::Finder(model::FinderMsg::Open));
    let (v, _rt) = view_with(m);
    assert!(shown(v.finder_view(L).unwrap(), "reading files…"));
    let (v, _rt) = view_with(finder_over(1, &["src/a.rs", "docs/b.md"]));
    assert!(shown(v.finder_view(L).unwrap(), "Go to file…"));
    assert!(shown(v.finder_view(L).unwrap(), "src/a.rs"));
    let sent = click(v.finder_view(L).unwrap(), "docs/b.md");
    assert!(
        matches!(&sent[..], [model::Msg::Finder(model::FinderMsg::Pick { generation: 1, path, pin: false })] if path == "docs/b.md"),
        "{sent:?}"
    );
}

#[test]
fn a_finder_list_of_an_older_snapshot_is_drawn_but_not_clickable_and_a_miss_is_said() {
    let (v, _rt) = view_with(finder_over(0, &["a.rs"]));
    assert!(shown(v.finder_view(L).unwrap(), "a.rs"));
    assert!(
        click(v.finder_view(L).unwrap(), "a.rs").is_empty(),
        "list of generation 0, latest 1"
    );
    let (v, _rt) = view_with(finder_over(1, &[]));
    assert!(shown(v.finder_view(L).unwrap(), "no file matches"));
    let (closed, _rt2) = view_with(loaded());
    assert!(closed.finder_view(L).is_none());
}

#[test]
fn project_search_runs_in_the_pool_of_a_real_repository_and_replaces_in_its_files() {
    let dir = crate::testing::temp_repo();
    let root = dir.path().join("repo");
    let big = text_of(30);
    fs::write(root.join("big.txt"), big).unwrap();
    fs::write(root.join("notes.md"), "# Top\n\n## Part\nfind me\n").unwrap();
    let (mut v, _rt) = real_view(dir.path());
    let send = |v: &mut RepoView, m: model::SearchMsg| pump(v, |v| v.apply(model::Msg::Search(m)));
    send(&mut v, model::SearchMsg::Open);
    let files = v
        .model
        .search
        .files
        .get()
        .expect("the list was read")
        .clone();
    let names: Vec<_> = files
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "README.md",
            "a.txt",
            "big.txt",
            "new.txt",
            "notes.md",
            "src/lib.rs"
        ],
        "tracked and untracked, sorted"
    );
    let field = |v: &mut RepoView, f, t: &str| {
        pump(v, |v| {
            v.apply(model::Msg::Search(model::SearchMsg::Field(f, t.into())))
        });
    };
    field(&mut v, model::SearchField::Query, "find me");
    send(&mut v, model::SearchMsg::Submit);
    let d = v.model.search.done.as_ref().expect("a result");
    let f = &d.out.results.files[0];
    assert_eq!(
        (f.path.as_str(), f.spans.len(), f.total),
        ("notes.md", 1, 4)
    );
    assert_eq!(f.crumb.as_deref(), Some("Top › Part"));
    assert_eq!(f.lines[&2], "", "context");
    assert_eq!(v.model.search.search_hits(), Some(1));
    send(&mut v, model::SearchMsg::Toggle(model::Toggle::Pattern));
    field(&mut v, model::SearchField::Query, "(");
    send(&mut v, model::SearchMsg::Submit);
    let e = v.model.search.error.clone().expect("a pattern error");
    assert!(e.starts_with("invalid pattern"), "{e}");
    assert!(v.model.search.done.is_none());
    send(&mut v, model::SearchMsg::Toggle(model::Toggle::Pattern));
    field(&mut v, model::SearchField::Query, "row 15");
    send(&mut v, model::SearchMsg::Submit);
    let g = v.model.latest();
    let before = v.model.search.rows().len();
    send(
        &mut v,
        model::SearchMsg::Reveal {
            generation: g,
            path: "big.txt".into(),
            above: false,
            anchor: 17,
        },
    );
    assert!(v.model.search.rows().len() > before, "ten more lines below");
    let f = &v.model.search.done.as_ref().unwrap().out.results.files[0];
    assert!(f.lines.contains_key(&27) && f.lines.contains_key(&17));
    field(&mut v, model::SearchField::Query, "one");
    send(&mut v, model::SearchMsg::Submit);
    field(&mut v, model::SearchField::Replace, "uno");
    let g = v.model.latest();
    let seen = send(
        &mut v,
        model::SearchMsg::ReplaceIn {
            generation: g,
            path: "a.txt".into(),
        },
    );
    let replaced = seen
        .iter()
        .find_map(|m| match m {
            Msg::Model(model::Msg::Search(model::SearchMsg::Replaced { out, wait_for })) => {
                Some((out.clone().unwrap(), *wait_for))
            }
            _ => None,
        })
        .expect("the replace ended");
    assert_eq!(replaced.0.count, 1);
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "uno\n2\nthree\nfour\n"
    );
    let snap = v.session.as_ref().unwrap().handle.latest();
    assert!(
        snap.generation >= replaced.1,
        "the replace announced a snapshot"
    );
    pump(&mut v, |v| v.apply(model::Msg::Changed(snap)));
    let d = v.model.search.done.as_ref().expect("searched again");
    assert_eq!(d.generation, v.model.latest());
    assert_eq!(d.out.results.hits(), 0, "nothing named `one` is left");
    assert_eq!(
        v.model.search.replaced.as_deref(),
        Some("Replaced 1 match in 1 file")
    );
    field(&mut v, model::SearchField::Query, "uno");
    send(&mut v, model::SearchMsg::Submit);
    field(&mut v, model::SearchField::Replace, "one");
    let g = v.model.latest();
    send(&mut v, model::SearchMsg::ReplaceAll(g));
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\n2\nthree\nfour\n"
    );
    pump(&mut v, |v| {
        v.apply(model::Msg::OpenAt("src/lib.rs".into(), 1))
    });
    pump(&mut v, |v| {
        v.apply(model::Msg::Finder(model::FinderMsg::Open))
    });
    let f = v.model.finding.finder().unwrap();
    assert_eq!(
        f.path(0).unwrap().to_string_lossy(),
        "src/lib.rs",
        "opened last"
    );
    assert!(f.rows() >= 6);
}

#[test]
#[allow(clippy::float_cmp, reason = "the offsets are exact")]
fn the_finder_starts_at_the_top_each_time_and_the_search_tab_keeps_its_place() {
    let (mut v, _rt) = view_with(loaded());
    let _: Task<Msg> = v.lists.finder.scroll_to_row(50, 100);
    assert!(v.lists.finder.offset() > 0.0);
    let _ = v.effect(model::Effect::Focus(model::Focus::Finder));
    assert_eq!(
        v.lists.finder.offset(),
        0.0,
        "a new opening starts at the top"
    );
    let _: Task<Msg> = v.lists.finder.scroll_to_row(50, 100);
    let _ = v.effect(model::Effect::Focus(model::Focus::Finder));
    assert_eq!(v.lists.finder.offset(), 0.0);
    let _ = v.apply(model::Msg::Search(model::SearchMsg::Open));
    assert!(v.last_shown.search_was_shown);
    let _: Task<Msg> = v.lists.search.scroll_to_row(30, 100);
    let before = v.lists.search.offset();
    let _ = v.apply(model::Msg::OpenAt("a.txt".into(), 1));
    assert!(!v.last_shown.search_was_shown, "another tab is shown");
    let _ = v.apply(model::Msg::FocusTab(Tab::Search));
    assert!(v.last_shown.search_was_shown);
    assert_eq!(v.lists.search.offset(), before);
}

#[test]
fn a_finder_whose_list_failed_says_why_instead_of_reading() {
    let mut m = loaded();
    m.update(model::Msg::Finder(model::FinderMsg::Open));
    m.update(model::Msg::Search(model::SearchMsg::Listed(
        1,
        Err("git failed".into()),
    )));
    let (v, _rt) = view_with(m);
    assert!(shown(v.finder_view(L).unwrap(), "git failed"));
    assert!(!shown(v.finder_view(L).unwrap(), "reading files…"));
}

fn typed(el: Element<'_, Msg>, hint: &str, text: &str) -> Vec<model::Msg> {
    let mut ui = crate::testing::simulator(el);
    ui.click(hint).unwrap();
    ui.typewrite(text);
    ui.into_messages()
        .filter_map(|m| match m {
            Msg::Model(m) => Some(m),
            _ => None,
        })
        .collect()
}

#[test]
fn the_query_and_filter_boxes_send_what_is_typed() {
    let mut m = with_results(1, vec![hit("a.rs", 5, 2, 3)]);
    m.search.replace = true;
    m.search.filters = true;
    let (v, _rt) = view_with(m);
    for hint in ["row", "Replace with", "Files to include: src/**, *.rs"] {
        let sent = typed(v.search_tab(L), hint, "q");
        assert!(
            matches!(&sent[..], [model::Msg::Search(model::SearchMsg::Field(_, t))] if t.ends_with('q')),
            "{hint}: {sent:?}"
        );
    }
}

#[test]
fn the_finder_box_sends_what_is_typed() {
    let (v, _rt) = view_with(finder_over(1, &["src/a.rs"]));
    let sent = typed(v.finder_view(L).unwrap(), "Go to file…", "a");
    assert!(
        matches!(&sent[..], [model::Msg::Finder(model::FinderMsg::Query(t))] if t == "a"),
        "{sent:?}"
    );
}

#[test]
fn chips_and_lists_are_drawn_lit_and_scroll_by_their_own_message() {
    let hits = (1..120).map(|n| hit("a.rs", n, 1, 1)).collect();
    let mut m = with_results(1, hits);
    m.search.fields.case = true;
    let (v, _rt) = view_with(m);
    let theme = L.iced_theme();
    assert!(
        crate::testing::simulator(v.search_tab(L))
            .snapshot(&theme)
            .is_ok()
    );
    let size = iced::Size::new(600.0, 400.0);
    let at = iced::Point::new(300.0, 200.0);
    let seen = crate::testing::scroll(v.search_tab(L), size, at);
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Scrolled(List::Search, _)))
    );
    let rows: Vec<&str> = (0..30).map(|_| "src/a.rs").collect();
    let (v, _rt) = view_with(finder_over(1, &rows));
    let mut ui = crate::testing::simulator(v.finder_view(L).unwrap());
    assert!(ui.snapshot(&theme).is_ok(), "the panel and its lit row");
    let seen = crate::testing::scroll(v.finder_view(L).unwrap(), size, at);
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Scrolled(List::Finder, _)))
    );
}

#[test]
fn the_three_match_toggles_are_glyphs_and_the_two_panels_stay_words() {
    use model::Toggle;
    assert_eq!(toggle_icon(Toggle::Case), Some(Ui::TextAa));
    assert_eq!(toggle_icon(Toggle::Word), Some(Ui::TextUnderline));
    assert_eq!(toggle_icon(Toggle::Pattern), Some(Ui::Asterisk));
    assert_eq!(toggle_icon(Toggle::Filters), None);
    assert_eq!(toggle_icon(Toggle::Replace), None);
}

#[test]
fn a_match_on_non_ascii_text_is_tinted_from_its_measured_char() {
    use crate::views::repo::chrome::mono_width;
    let text = "ðřýŵíť row šŵíť";
    let at = Span {
        line: 1,
        col: 8,
        len: 3,
    };
    assert_eq!(span_bytes(text, &[at]), vec![13..16]);
    for l in [L, Look { mono: 17.0, ..L }] {
        let runs = match_runs(l, text, &[at]);
        assert_eq!(runs.len(), 1);
        let start = mono_width("ðřýŵíť ", l.mono);
        let end = mono_width("ðřýŵíť row", l.mono);
        assert!((runs[0].x - start).abs() < 0.01, "{:?} vs {start}", runs[0]);
        assert!((runs[0].x + runs[0].w - end).abs() < 0.01, "{end}");
        assert_eq!(runs[0].color, theme::hit_span());
    }
    let past = Span {
        line: 1,
        col: 14,
        len: 9,
    };
    assert_eq!(
        span_bytes(text, &[past]),
        vec![21..text.len()],
        "cut at the end"
    );
    assert!(match_runs(L, text, &[]).is_empty());
}
