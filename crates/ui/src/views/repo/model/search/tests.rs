use super::super::Msg;
use super::super::fixtures::{at, kinds, opened};
use super::super::{Doc, Tab};
use super::*;

fn text_of(n: u32) -> String {
    (1..=n)
        .map(|i| format!("line {i}\n"))
        .collect::<Vec<_>>()
        .concat()
}

fn hit(path: &str, line: u32, col: u32, len: u32) -> Hit {
    Hit {
        path: path.into(),
        line,
        col,
        len,
        text: format!("line {line}"),
    }
}

fn file_list(names: &[&str]) -> Arc<Vec<PathBuf>> {
    Arc::new(names.iter().map(PathBuf::from).collect())
}

fn search(m: &mut RepoModel, msg: SearchMsg) -> Vec<Effect> {
    m.update(Msg::Search(msg))
}

fn typed(m: &mut RepoModel, text: &str) {
    search(m, SearchMsg::Field(SearchField::Query, text.into()));
}

fn model() -> RepoModel {
    let (mut m, _) = opened();
    search(&mut m, SearchMsg::Open);
    search(
        &mut m,
        SearchMsg::Listed(1, Ok(file_list(&["a.rs", "docs/b.md", "c.txt"]))),
    );
    m
}

fn job(fx: &[Effect]) -> SearchJob {
    fx.iter()
        .find_map(|e| match e {
            Effect::Search(j) => Some((**j).clone()),
            _ => None,
        })
        .expect("a search job")
}

fn answer(job: &SearchJob, hits: Vec<Hit>) -> SearchMsg {
    let files = group(hits, |_| Some(text_of(20)));
    let rows = rows(&files, &HashSet::new());
    SearchMsg::Done {
        seq: job.seq,
        generation: job.generation,
        out: Ok(Arc::new(SearchOut {
            results: Results {
                fields: job.fields.clone(),
                files,
                stopped: false,
            },
            rows,
        })),
    }
}

fn found() -> RepoModel {
    let mut m = model();
    typed(&mut m, "line");
    let fx = search(&mut m, SearchMsg::Submit);
    let j = job(&fx);
    let hits = vec![
        hit("a.rs", 5, 1, 4),
        hit("a.rs", 12, 1, 4),
        hit("c.txt", 3, 6, 1),
    ];
    search(&mut m, answer(&j, hits));
    m
}

fn press(m: &mut RepoModel, path: &str, line: u32, col: u32) -> Vec<Effect> {
    let generation = m.latest();
    search(
        m,
        SearchMsg::Press {
            generation,
            path: path.into(),
            line,
            col,
        },
    )
}

#[test]
fn toggles_name_themselves_and_are_listed_as_the_empty_state_lists_them() {
    let chips: Vec<_> = Toggle::ALL.iter().map(|t| t.chip()).collect();
    assert_eq!(chips, ["Filters", "Replace", ".*", "Aa", "wd"]);
    let titles: Vec<_> = Toggle::ALL.iter().map(|t| t.title()).collect();
    assert_eq!(
        titles,
        [
            "Include/exclude paths",
            "Find and replace",
            "Match with regular expressions",
            "Match case",
            "Match whole words"
        ]
    );
}

#[test]
fn globs_split_on_commas_and_drop_blanks() {
    assert_eq!(globs(" src/**, *.rs ,,"), ["src/**", "*.rs"]);
    assert!(globs("  ").is_empty());
    let f = Fields {
        text: "x".into(),
        case: true,
        word: true,
        pattern: true,
        include: "a/**,b".into(),
        exclude: "c".into(),
    };
    let q = f.query();
    assert_eq!(
        (q.text.as_str(), q.case_sensitive, q.whole_word, q.pattern),
        ("x", true, true, true)
    );
    assert_eq!(
        (q.include, q.exclude),
        (vec!["a/**".into(), "b".into()], vec!["c".into()])
    );
}

#[test]
fn filters_apply_only_while_their_boxes_are_shown() {
    let mut s = Search::default();
    s.fields.include = "src/**".into();
    assert!(s.effective().include.is_empty());
    s.filters = true;
    assert_eq!(s.effective().include, "src/**");
}

#[test]
fn spans_are_found_per_line_and_excerpts_are_runs_of_known_lines() {
    let f = FileHits {
        spans: vec![
            Span {
                line: 3,
                col: 1,
                len: 1,
            },
            Span {
                line: 3,
                col: 5,
                len: 2,
            },
            Span {
                line: 9,
                col: 1,
                len: 1,
            },
        ],
        lines: [3, 4, 5, 6, 8, 9, 10]
            .into_iter()
            .map(|n| (n, String::new()))
            .collect(),
        ..FileHits::default()
    };
    assert_eq!(f.spans_on(3).len(), 2);
    assert_eq!(f.spans_on(9).len(), 1);
    assert!(f.spans_on(4).is_empty());
    assert_eq!(f.excerpts(), [(3, 6), (8, 10)]);
}

#[test]
fn context_is_two_lines_each_side_and_touching_contexts_merge() {
    let text = text_of(30);
    let (lines, total) = context_lines(&text, &[10, 14]);
    assert_eq!(total, 30);
    let known: Vec<u32> = lines.keys().copied().collect();
    assert_eq!(known, (8..=16).collect::<Vec<_>>(), "12 is shared: one run");
    assert_eq!(lines[&10], "line 10", "no terminator");
    let (lines, _) = context_lines(&text, &[10, 15]);
    let f = FileHits {
        lines,
        ..FileHits::default()
    };
    assert_eq!(f.excerpts(), [(8, 17)]);
    let (lines, _) = context_lines(&text, &[10, 16]);
    let f = FileHits {
        lines,
        ..FileHits::default()
    };
    assert_eq!(f.excerpts(), [(8, 12), (14, 18)]);
}

#[test]
fn context_stops_at_the_file_edges_and_ignores_lines_that_are_gone() {
    let (lines, total) = context_lines(&text_of(4), &[1, 4, 99]);
    assert_eq!(total, 4);
    assert_eq!(lines.keys().copied().collect::<Vec<_>>(), [1, 2, 3, 4]);
    let (lines, total) = context_lines("", &[1]);
    assert!(lines.is_empty());
    assert_eq!(total, 0);
}

#[test]
fn context_is_capped_per_file_but_every_match_line_stays() {
    let text = text_of(2_000);
    let hits: Vec<u32> = (0..100).map(|i| 10 + i * 10).collect();
    let (lines, _) = context_lines(&text, &hits);
    let context = lines.keys().filter(|n| !hits.contains(n)).count();
    assert_eq!(context, CONTEXT_CAP);
    assert!(hits.iter().all(|h| lines.contains_key(h)));
}

#[test]
fn lines_lose_crlf_and_are_cut_to_500_characters() {
    let long = "x".repeat(900);
    let text = format!("a\r\nb\n{long}\nlone\r");
    let (lines, total) = context_lines(&text, &[2]);
    assert_eq!(total, 4);
    assert_eq!(lines[&1], "a", "CRLF goes");
    let (lines, _) = context_lines(&text, &[3]);
    assert_eq!(lines[&3].chars().count(), LINE_CHARS);
    let (lines, _) = context_lines(&text, &[4]);
    assert_eq!(lines[&4], "lone\r", "a lone CR stays");
}

#[test]
fn a_line_range_is_clamped_to_the_file() {
    let (lines, total) = line_range(&text_of(5), 3, 9);
    assert_eq!(total, 5);
    assert_eq!(
        lines,
        [
            (3, "line 3".into()),
            (4, "line 4".into()),
            (5, "line 5".into())
        ]
    );
    assert!(line_range(&text_of(5), 0, 0).0.is_empty());
    assert_eq!(line_range(&text_of(5), 0, 1).0.len(), 1);
}

#[test]
fn a_markdown_crumb_names_the_headings_above_the_hit() {
    let text = "# Top\nintro\n## Sub\ntext\n### Deep\nbody\n## Next\nmore\n";
    assert_eq!(md_crumb(text, 6).as_deref(), Some("Top › Sub › Deep"));
    assert_eq!(md_crumb(text, 8).as_deref(), Some("Top › Next"));
    assert_eq!(md_crumb(text, 1).as_deref(), Some("Top"));
    assert_eq!(md_crumb("no heading\n", 1), None);
    assert_eq!(md_crumb("#hash\n", 1), None, "a heading needs a space");
}

#[test]
fn fenced_code_holds_no_headings() {
    let text = "# Real\n```sh\n# comment\n```\nafter\n~~~\n# more\n~~~\nend\n";
    assert_eq!(md_crumb(text, 5).as_deref(), Some("Real"));
    assert_eq!(md_crumb(text, 9).as_deref(), Some("Real"));
    assert_eq!(
        md_crumb("# A ##\n", 1).as_deref(),
        Some("A"),
        "closing hashes"
    );
}

#[test]
fn hits_group_by_file_with_context_total_and_the_crumb_of_markdown_only() {
    let doc = "# T\nfind\nx\n";
    let hits = vec![
        hit("a.rs", 3, 1, 1),
        hit("docs/b.md", 2, 1, 4),
        hit("docs/b.md", 2, 3, 1),
    ];
    let files = group(hits, |p| match p {
        "docs/b.md" => Some(doc.into()),
        "a.rs" => Some(text_of(10)),
        _ => None,
    });
    assert_eq!(files.len(), 2);
    assert_eq!((files[0].path.as_str(), files[0].total), ("a.rs", 10));
    assert_eq!(files[0].excerpts(), [(1, 5)]);
    assert_eq!(files[0].crumb, None);
    assert_eq!(files[1].spans.len(), 2);
    assert_eq!(files[1].crumb.as_deref(), Some("T"));
    assert_eq!(files[1].lines.len(), 3);
}

#[test]
fn a_file_that_cannot_be_read_keeps_only_its_match_lines() {
    let files = group(vec![hit("gone.rs", 7, 1, 1)], |_| None);
    assert_eq!(files[0].lines.keys().copied().collect::<Vec<_>>(), [7]);
    assert_eq!(files[0].total, 0);
    let rows = rows(&files, &HashSet::new());
    assert_eq!(
        rows,
        [Row::File(0), Row::Line { file: 0, line: 7 }],
        "no length, no edges to press"
    );
}

#[test]
fn rows_have_a_header_edges_and_lines_and_edges_vanish_at_the_file_ends() {
    let files = group(vec![hit("a.rs", 2, 1, 1), hit("a.rs", 9, 1, 1)], |_| {
        Some(text_of(10))
    });
    let r = rows(&files, &HashSet::new());
    assert_eq!(r[0], Row::File(0));
    assert_eq!(r[1], Row::Line { file: 0, line: 1 });
    let edges: Vec<_> = r.iter().filter(|x| matches!(x, Row::Edge { .. })).collect();
    assert_eq!(
        edges,
        [
            &Row::Edge {
                file: 0,
                above: false,
                line: 4
            },
            &Row::Edge {
                file: 0,
                above: true,
                line: 7
            },
        ]
    );
    assert_eq!(r.len(), 1 + 4 + 1 + 1 + 4);
}

#[test]
fn a_collapsed_file_keeps_only_its_header() {
    let files = group(vec![hit("a.rs", 5, 1, 1), hit("b.rs", 5, 1, 1)], |_| {
        Some(text_of(20))
    });
    let collapsed: HashSet<String> = ["a.rs".to_owned()].into();
    let r = rows(&files, &collapsed);
    assert_eq!(r[0], Row::File(0));
    assert_eq!(r[1], Row::File(1));
    assert!(r.len() > 2);
}

#[test]
fn results_count_locate_and_number_matches() {
    let files = group(
        vec![
            hit("a.rs", 5, 1, 1),
            hit("a.rs", 5, 9, 1),
            hit("b.rs", 2, 3, 1),
        ],
        |_| Some(text_of(20)),
    );
    let r = Results {
        files,
        ..Results::default()
    };
    assert_eq!(r.hits(), 3);
    assert_eq!(r.locate(0), Some((0, 0)));
    assert_eq!(r.locate(2), Some((1, 0)));
    assert_eq!(r.locate(3), None);
    assert_eq!(r.number_of("a.rs", 5, 9), Some(1));
    assert_eq!(r.number_of("a.rs", 5, 0), Some(0), "col 0: the first");
    assert_eq!(r.number_of("b.rs", 2, 3), Some(2));
    assert_eq!(r.number_of("b.rs", 2, 4), None);
    assert_eq!(r.number_of("zzz", 1, 1), None);
}

#[test]
fn the_replace_line_says_files_count_skipped_and_failure() {
    let mut r = Replaced {
        files: vec!["a".into(), "b".into()],
        count: 5,
        ..Replaced::default()
    };
    assert_eq!(replace_line(&r), "Replaced 5 matches in 2 files");
    r.files.truncate(1);
    r.count = 1;
    r.skipped = vec!["bin".into()];
    r.failed = Some(("x.rs".into(), "read-only".into()));
    assert_eq!(
        replace_line(&r),
        "Replaced 1 match in 1 file, skipped 1 file (not UTF-8), failed at x.rs: read-only"
    );
}

#[test]
fn opening_the_tab_focuses_the_box_reads_the_files_and_keeps_one_tab() {
    let (mut m, _) = opened();
    let fx = search(&mut m, SearchMsg::Open);
    assert_eq!(kinds(&fx), ["focus", "list-files"]);
    assert!(matches!(fx[1], Effect::ListFiles(1)));
    assert_eq!(m.tabs.active(), Some(&Tab::Search));
    assert!(m.tabs.search_shown());
    let fx = search(&mut m, SearchMsg::Open);
    assert_eq!(kinds(&fx), ["focus"], "one read per generation");
    assert_eq!(
        m.tabs.list().iter().filter(|t| **t == Tab::Search).count(),
        1
    );
}

#[test]
fn typing_does_not_search_and_enter_does() {
    let mut m = model();
    typed(&mut m, "line");
    assert!(!m.search.running);
    let fx = search(&mut m, SearchMsg::Submit);
    assert_eq!(kinds(&fx), ["search"]);
    let j = job(&fx);
    assert_eq!((j.generation, j.fields.text.as_str()), (1, "line"));
    assert_eq!(j.files.len(), 3, "the cached list");
    assert!(m.search.running);
}

#[test]
fn a_run_waits_for_the_file_list_of_the_latest_snapshot() {
    let (mut m, _) = opened();
    search(&mut m, SearchMsg::Open);
    typed(&mut m, "x");
    let fx = search(&mut m, SearchMsg::Submit);
    assert!(fx.is_empty(), "the list is already on its way");
    let fx = search(&mut m, SearchMsg::Listed(1, Ok(file_list(&["a.rs"]))));
    assert_eq!(kinds(&fx), ["search"], "the run starts when the list is in");
    m.update(Msg::Changed(at(2)));
    typed(&mut m, "y");
    let fx = search(&mut m, SearchMsg::Submit);
    assert!(matches!(fx[..], [Effect::ListFiles(2)]), "{fx:?}");
    let fx = search(&mut m, SearchMsg::Listed(1, Ok(file_list(&["old"]))));
    assert!(fx.is_empty());
    let fx = search(
        &mut m,
        SearchMsg::Listed(2, Ok(file_list(&["a.rs", "b.rs"]))),
    );
    assert_eq!(job(&fx).files.len(), 2);
}

#[test]
fn a_new_query_cancels_the_running_one_and_its_answer_is_dropped() {
    let mut m = model();
    typed(&mut m, "one");
    let first = job(&search(&mut m, SearchMsg::Submit));
    typed(&mut m, "two");
    let second = job(&search(&mut m, SearchMsg::Submit));
    assert!(
        first.cancel.load(Ordering::Relaxed),
        "the old job is told to stop"
    );
    assert!(!second.cancel.load(Ordering::Relaxed));
    assert_eq!(second.seq, first.seq + 1);
    search(&mut m, answer(&first, vec![hit("a.rs", 1, 1, 1)]));
    assert!(m.search.done.is_none(), "the old answer is not shown");
    assert!(m.search.running, "the new run goes on");
    search(&mut m, answer(&second, vec![hit("c.txt", 2, 1, 1)]));
    assert_eq!(m.search.search_hits(), Some(1));
    assert!(!m.search.running);
}

#[test]
fn an_answer_carries_its_generation_and_acts_only_while_it_is_the_latest() {
    let mut m = found();
    assert_eq!(m.search.search_hits(), Some(3));
    assert!(m.search_live().is_some());
    m.update(Msg::Changed(at(2)));
    assert!(m.search_live().is_none(), "drawn, not acted on");
    assert_eq!(m.search.search_hits(), Some(3), "the count is still shown");
    let fx = press(&mut m, "a.rs", 5, 1);
    assert!(fx.is_empty());
    assert_eq!(m.search.notice.as_deref(), Some(STALE));
    assert!(m.tabs.active() == Some(&Tab::Search), "nothing opened");
    let fx = search(&mut m, SearchMsg::Submit);
    assert!(matches!(fx[..], [Effect::ListFiles(2)]));
    assert!(m.search.notice.is_none());
}

#[test]
fn a_press_from_an_older_frame_is_refused_even_when_the_results_are_live() {
    let mut m = found();
    let fx = search(
        &mut m,
        SearchMsg::Press {
            generation: 0,
            path: "a.rs".into(),
            line: 5,
            col: 1,
        },
    );
    assert!(fx.is_empty());
    assert_eq!(m.search.notice.as_deref(), Some(STALE));
}

#[test]
fn a_bad_pattern_shows_under_the_box_and_clears_when_typing() {
    let mut m = model();
    typed(&mut m, "(");
    let j = job(&search(&mut m, SearchMsg::Submit));
    search(
        &mut m,
        SearchMsg::Done {
            seq: j.seq,
            generation: j.generation,
            out: Err("invalid pattern: unclosed group".into()),
        },
    );
    assert_eq!(
        m.search.error.as_deref(),
        Some("invalid pattern: unclosed group")
    );
    assert!(m.search.done.is_none() && !m.search.running);
    typed(&mut m, "()");
    assert!(m.search.error.is_none());
}

#[test]
fn a_blank_query_clears_the_results_and_cancels() {
    let mut m = found();
    typed(&mut m, "x");
    let j = job(&search(&mut m, SearchMsg::Submit));
    typed(&mut m, "");
    let fx = search(&mut m, SearchMsg::Submit);
    assert!(fx.is_empty());
    assert!(j.cancel.load(Ordering::Relaxed));
    assert!(m.search.done.is_none() && m.search.current.is_none());
    assert_eq!(m.search.search_hits(), None);
}

#[test]
fn the_match_chips_flip_and_rerun_a_search_that_has_results() {
    let mut m = found();
    let fx = search(&mut m, SearchMsg::Toggle(Toggle::Case));
    assert!(m.search.fields.case);
    assert!(job(&fx).fields.case);
    search(&mut m, SearchMsg::Toggle(Toggle::Word));
    search(&mut m, SearchMsg::Toggle(Toggle::Pattern));
    assert!(m.search.fields.word && m.search.fields.pattern);
    search(&mut m, SearchMsg::Toggle(Toggle::Case));
    assert!(!m.search.fields.case);
    let mut fresh = model();
    let fx = search(&mut fresh, SearchMsg::Toggle(Toggle::Case));
    assert!(fx.is_empty());
}

#[test]
fn filters_and_replace_reveal_their_boxes_and_take_the_keyboard() {
    let mut m = model();
    let fx = search(&mut m, SearchMsg::Toggle(Toggle::Filters));
    assert!(m.search.filters);
    assert!(matches!(
        fx[..],
        [Effect::Focus(Focus::Search(SearchField::Include))]
    ));
    let fx = search(&mut m, SearchMsg::Toggle(Toggle::Replace));
    assert!(m.search.replace);
    assert!(matches!(
        fx[..],
        [Effect::Focus(Focus::Search(SearchField::Replace))]
    ));
    search(&mut m, SearchMsg::Toggle(Toggle::Filters));
    search(&mut m, SearchMsg::Toggle(Toggle::Replace));
    assert!(!m.search.filters && !m.search.replace);
}

#[test]
fn filters_are_parsed_into_the_job_and_hiding_them_reruns_without() {
    let mut m = found();
    search(&mut m, SearchMsg::Toggle(Toggle::Filters));
    search(
        &mut m,
        SearchMsg::Field(SearchField::Include, "src/**, *.rs".into()),
    );
    search(
        &mut m,
        SearchMsg::Field(SearchField::Exclude, "target/**".into()),
    );
    let j = job(&search(&mut m, SearchMsg::Submit));
    let q = j.fields.query();
    assert_eq!(q.include, ["src/**", "*.rs"]);
    assert_eq!(q.exclude, ["target/**"]);
    search(&mut m, answer(&j, vec![hit("a.rs", 1, 1, 1)]));
    let fx = search(&mut m, SearchMsg::Toggle(Toggle::Filters));
    let q = job(&fx).fields.query();
    assert!(
        q.include.is_empty() && q.exclude.is_empty(),
        "hidden: not applied"
    );
}

#[test]
fn the_first_match_is_current_and_the_count_runs_from_one() {
    let m = found();
    assert_eq!(m.search.current, Some(0));
    assert_eq!(m.search.count_text(), "1/3");
    assert_eq!(Search::default().count_text(), "");
}

#[test]
fn stepping_wraps_around_and_scrolls_to_the_match_row() {
    let mut m = found();
    let fx = search(&mut m, SearchMsg::Step { back: false });
    assert_eq!(m.search.current, Some(1));
    let row = m.search.row_of(1).unwrap();
    assert!(matches!(fx[..], [Effect::RevealSearch(r)] if r == row));
    search(&mut m, SearchMsg::Step { back: false });
    search(&mut m, SearchMsg::Step { back: false });
    assert_eq!(m.search.current, Some(0), "after the last, the first");
    search(&mut m, SearchMsg::Step { back: true });
    assert_eq!(m.search.current, Some(2), "before the first, the last");
    assert_eq!(m.search.count_text(), "3/3");
    let mut none = model();
    assert!(search(&mut none, SearchMsg::Step { back: true }).is_empty());
}

#[test]
fn stepping_onto_a_collapsed_file_opens_it() {
    let mut m = found();
    search(&mut m, SearchMsg::Fold("c.txt".into()));
    assert!(m.search.collapsed.contains("c.txt"));
    search(&mut m, SearchMsg::Step { back: true });
    assert_eq!(m.search.current, Some(2));
    assert!(!m.search.collapsed.contains("c.txt"));
    assert!(m.search.row_of(2).is_some());
}

#[test]
fn folding_one_file_and_all_files() {
    let mut m = found();
    let all = m.search.rows().len();
    search(&mut m, SearchMsg::Fold("a.rs".into()));
    assert!(m.search.rows().len() < all);
    search(&mut m, SearchMsg::Fold("a.rs".into()));
    assert_eq!(m.search.rows().len(), all);
    search(&mut m, SearchMsg::FoldAll);
    assert_eq!(m.search.collapsed.len(), 2);
    assert_eq!(m.search.rows().len(), 2, "only the headers");
    search(&mut m, SearchMsg::FoldAll);
    assert!(m.search.collapsed.is_empty());
    assert_eq!(m.search.rows().len(), all);
    search(&mut m, SearchMsg::Fold("a.rs".into()));
    search(&mut m, SearchMsg::FoldAll);
    assert_eq!(m.search.collapsed.len(), 2);
}

#[test]
fn a_press_on_a_match_opens_the_preview_tab_at_its_line_and_column() {
    let mut m = found();
    let fx = press(&mut m, "c.txt", 3, 6);
    assert_eq!(m.tabs.active(), Some(&Tab::File("c.txt".into())));
    assert!(m.tabs.is_preview(&Tab::File("c.txt".into())));
    assert_eq!(m.search.current, Some(2), "the pressed match is current");
    assert!(kinds(&fx).contains(&"load-doc"));
    assert!(matches!(
        m.editors.docs.get("c.txt"),
        Some(Doc::Loading {
            goto: Some((2, 5)),
            ..
        })
    ));
    assert_eq!(m.explorer.selected.as_deref(), Some("c.txt"));
}

#[test]
fn a_press_on_a_context_line_opens_there_without_moving_the_current_match() {
    let mut m = found();
    press(&mut m, "a.rs", 6, 0);
    assert_eq!(m.search.current, Some(0));
    assert!(matches!(
        m.editors.docs.get("a.rs"),
        Some(Doc::Loading {
            goto: Some((5, 0)),
            ..
        })
    ));
}

#[test]
fn the_next_preview_replaces_the_last_and_a_path_outside_the_tree_opens_nothing() {
    let mut m = found();
    press(&mut m, "a.rs", 5, 1);
    press(&mut m, "c.txt", 3, 6);
    assert!(!m.tabs.shows(&Tab::File("a.rs".into())), "replaced");
    assert!(m.tabs.shows(&Tab::File("c.txt".into())));
    let fx = press(&mut m, "../etc/passwd", 1, 1);
    assert!(fx.is_empty());
    assert!(!m.tabs.shows(&Tab::File("../etc/passwd".into())));
}

#[test]
fn enter_opens_the_current_match_when_the_results_are_current_else_searches() {
    let mut m = found();
    search(&mut m, SearchMsg::Step { back: false });
    let fx = search(&mut m, SearchMsg::Submit);
    assert!(kinds(&fx).contains(&"load-doc"), "{:?}", kinds(&fx));
    assert!(m.tabs.shows(&Tab::File("a.rs".into())));
    assert!(matches!(
        m.editors.docs.get("a.rs"),
        Some(Doc::Loading {
            goto: Some((11, 0)),
            ..
        })
    ));
    typed(&mut m, "other");
    let fx = search(&mut m, SearchMsg::Submit);
    assert_eq!(kinds(&fx), ["search"]);
}

#[test]
fn open_file_pins_the_tab_at_the_files_first_match() {
    let mut m = found();
    let generation = m.latest();
    search(
        &mut m,
        SearchMsg::OpenFile {
            generation,
            path: "a.rs".into(),
        },
    );
    let tab = Tab::File("a.rs".into());
    assert_eq!(m.tabs.active(), Some(&tab));
    assert!(!m.tabs.is_preview(&tab), "pinned");
    search(&mut m, SearchMsg::Step { back: true });
    search(&mut m, SearchMsg::OpenCurrent);
    let c = Tab::File("c.txt".into());
    assert_eq!(m.tabs.active(), Some(&c));
    assert!(!m.tabs.is_preview(&c));
    let fx = search(
        &mut m,
        SearchMsg::OpenFile {
            generation: 0,
            path: "zzz".into(),
        },
    );
    assert!(fx.is_empty());
}

#[test]
fn a_reveal_reads_ten_more_lines_and_the_answer_extends_the_excerpt() {
    let mut m = found();
    let generation = m.latest();
    let before = m.search.rows().len();
    let fx = search(
        &mut m,
        SearchMsg::Reveal {
            generation,
            path: "a.rs".into(),
            above: false,
            anchor: 7,
        },
    );
    let Effect::ReadContext(read) = &fx[0] else {
        panic!("{fx:?}")
    };
    assert_eq!((read.from, read.to, read.path.as_str()), (8, 17, "a.rs"));
    let (seq, g) = (read.seq, read.generation);
    let (lines, total) = line_range(&text_of(20), 8, 17);
    search(
        &mut m,
        SearchMsg::Context {
            seq,
            generation: g,
            path: "a.rs".into(),
            lines,
            total,
        },
    );
    assert!(m.search.rows().len() > before);
    let fx = search(
        &mut m,
        SearchMsg::Reveal {
            generation,
            path: "a.rs".into(),
            above: true,
            anchor: 3,
        },
    );
    assert!(matches!(&fx[0], Effect::ReadContext(r) if (r.from, r.to) == (1, 2)));
    let fx = search(
        &mut m,
        SearchMsg::Reveal {
            generation,
            path: "a.rs".into(),
            above: true,
            anchor: 1,
        },
    );
    assert!(fx.is_empty(), "nothing above line 1");
}

#[test]
fn revealed_lines_for_another_run_or_snapshot_are_dropped() {
    let mut m = found();
    let seq = m.search.done.as_ref().unwrap().seq;
    let lines = vec![(30, "late".to_owned())];
    let ctx = |seq, generation| SearchMsg::Context {
        seq,
        generation,
        path: "a.rs".into(),
        lines: lines.clone(),
        total: 99,
    };
    search(&mut m, ctx(seq + 1, 1));
    search(&mut m, ctx(seq, 7));
    assert!(
        !m.search.done.as_ref().unwrap().out.results.files[0]
            .lines
            .contains_key(&30)
    );
    m.update(Msg::Changed(at(2)));
    search(&mut m, ctx(seq, 1));
    assert!(
        !m.search.done.as_ref().unwrap().out.results.files[0]
            .lines
            .contains_key(&30)
    );
}

#[test]
fn replace_all_runs_the_shown_query_over_the_files_with_shown_hits() {
    let mut m = found();
    search(
        &mut m,
        SearchMsg::Field(SearchField::Replace, "text".into()),
    );
    let fx = search(&mut m, SearchMsg::ReplaceAll(1));
    let Effect::Replace(work) = &fx[0] else {
        panic!("{fx:?}")
    };
    assert_eq!(work.fields.text, "line");
    assert_eq!(work.replacement, "text");
    let shown: Vec<PathBuf> = m
        .search
        .done
        .as_ref()
        .unwrap()
        .out
        .results
        .files
        .iter()
        .map(|f| PathBuf::from(&f.path))
        .collect();
    assert_eq!(*work.files, shown, "not the whole searched list");
    assert!(m.search.replacing);
    assert!(search(&mut m, SearchMsg::ReplaceAll(1)).is_empty());
}

#[test]
fn replace_all_is_refused_when_the_results_were_cut_at_the_cap() {
    let mut m = found();
    m.search.done.as_mut().unwrap().out.results.stopped = true;
    search(
        &mut m,
        SearchMsg::Field(SearchField::Replace, "text".into()),
    );
    assert!(search(&mut m, SearchMsg::ReplaceAll(1)).is_empty());
    assert!(!m.search.replacing);
    assert!(
        m.search
            .notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Replace all refused"))
    );
    let generation = m.latest();
    let one = SearchMsg::ReplaceIn {
        generation,
        path: "a.rs".into(),
    };
    assert_eq!(search(&mut m, one).len(), 1, "one file is still allowed");
}

#[test]
fn a_hits_replace_is_one_call_restricted_to_its_file() {
    let mut m = found();
    let generation = m.latest();
    let fx = search(
        &mut m,
        SearchMsg::ReplaceIn {
            generation,
            path: "a.rs".into(),
        },
    );
    let Effect::Replace(work) = &fx[0] else {
        panic!("{fx:?}")
    };
    assert_eq!(*work.files, [PathBuf::from("a.rs")]);
}

#[test]
fn replace_is_refused_for_stale_results_or_another_query() {
    let mut m = found();
    typed(&mut m, "different");
    assert!(search(&mut m, SearchMsg::ReplaceAll(1)).is_empty());
    assert_eq!(m.search.notice.as_deref(), Some(SEARCH_FIRST));
    assert!(!m.search.replacing);
    let mut m = found();
    m.update(Msg::Changed(at(2)));
    assert!(search(&mut m, SearchMsg::ReplaceAll(1)).is_empty());
    assert_eq!(m.search.notice.as_deref(), Some(STALE));
    let mut none = model();
    assert!(search(&mut none, SearchMsg::ReplaceAll(1)).is_empty());
}

#[test]
fn a_replace_reports_and_searches_again_once_its_snapshot_is_in() {
    let mut m = found();
    search(&mut m, SearchMsg::ReplaceAll(1));
    let r = Replaced {
        files: vec!["a.rs".into()],
        count: 2,
        ..Replaced::default()
    };
    let fx = search(
        &mut m,
        SearchMsg::Replaced {
            out: Ok(r),
            wait_for: 2,
        },
    );
    assert!(fx.is_empty(), "the snapshot of the replace is not in yet");
    assert!(!m.search.replacing);
    assert_eq!(
        m.search.replaced.as_deref(),
        Some("Replaced 2 matches in 1 file")
    );
    let fx = m.update(Msg::Changed(at(2)));
    assert!(kinds(&fx).contains(&"list-files"), "{:?}", kinds(&fx));
    let fx = search(&mut m, SearchMsg::Listed(2, Ok(file_list(&["a.rs"]))));
    let j = job(&fx);
    assert_eq!((j.generation, j.fields.text.as_str()), (2, "line"));
    assert_eq!(
        m.search.replaced.as_deref(),
        Some("Replaced 2 matches in 1 file"),
        "the line stays through the re-search"
    );
    search(&mut m, answer(&j, vec![]));
    search(&mut m, SearchMsg::Submit);
    assert!(m.search.replaced.is_none());
}

#[test]
fn a_replace_that_is_already_current_searches_at_once_and_a_failure_is_a_line() {
    let mut m = found();
    search(&mut m, SearchMsg::ReplaceAll(1));
    let fx = search(
        &mut m,
        SearchMsg::Replaced {
            out: Err("cannot access /x".into()),
            wait_for: 1,
        },
    );
    assert_eq!(kinds(&fx), ["search"]);
    assert_eq!(
        m.search.replaced.as_deref(),
        Some("Replace failed: cannot access /x")
    );
}

#[test]
fn a_lost_job_is_an_error_and_unlocks_replace() {
    let mut m = found();
    search(&mut m, SearchMsg::Lost);
    assert!(!m.search.replacing && !m.search.running);
    assert_eq!(m.search.error.as_deref(), Some("the search job stopped"));
}

#[test]
fn a_lost_replace_says_so_and_searches_again_for_what_it_may_have_changed() {
    let mut m = found();
    search(&mut m, SearchMsg::ReplaceAll(1));
    let fx = search(&mut m, SearchMsg::Lost);
    assert!(!m.search.replacing);
    assert_eq!(kinds(&fx), ["search"], "the files may have changed");
    assert_eq!(
        m.search.replaced.as_deref(),
        Some("Replace failed: the job stopped")
    );
}

#[test]
fn a_failed_file_list_is_an_error_and_not_retried() {
    let (mut m, _) = opened();
    search(&mut m, SearchMsg::Open);
    typed(&mut m, "x");
    search(&mut m, SearchMsg::Submit);
    let fx = search(&mut m, SearchMsg::Listed(1, Err("git failed".into())));
    assert!(fx.is_empty());
    assert_eq!(m.search.error.as_deref(), Some("git failed"));
    assert!(
        m.update(Msg::Changed(at(2)))
            .iter()
            .all(|e| !matches!(e, Effect::ListFiles(_)))
    );
}

#[test]
fn the_hit_count_is_known_once_a_search_ended_and_the_cap_is_flagged() {
    let mut m = model();
    assert_eq!(m.search.search_hits(), None);
    typed(&mut m, "line");
    let j = job(&search(&mut m, SearchMsg::Submit));
    assert_eq!(m.search.search_hits(), None, "running");
    let mut done = answer(&j, vec![hit("a.rs", 1, 1, 1)]);
    if let SearchMsg::Done { out: Ok(o), .. } = &mut done {
        Arc::get_mut(o).unwrap().results.stopped = true;
    }
    search(&mut m, done);
    assert_eq!(m.search.search_hits(), Some(1));
    assert!(m.search.done.as_ref().unwrap().out.results.stopped);
    assert_eq!(MAX_HITS, 10_000);
}

#[test]
fn a_new_snapshot_reads_the_list_again_only_for_an_open_finder() {
    let mut m = model();
    let fx = m.update(Msg::Changed(at(2)));
    assert!(!kinds(&fx).contains(&"list-files"));
    m.update(Msg::Finder(super::super::FinderMsg::Open));
    let fx = m.update(Msg::Changed(at(3)));
    assert!(fx.iter().any(|e| matches!(e, Effect::ListFiles(3))));
}

#[test]
fn opening_the_tab_closes_the_popover_and_the_finder() {
    let (mut m, _) = opened();
    m.update(Msg::Finder(super::super::FinderMsg::Open));
    search(&mut m, SearchMsg::Open);
    assert!(m.finding.finder().is_none());
    m.update(Msg::Pop(super::super::PopMsg::Toggle));
    assert!(m.branch_state.popover().is_some());
    search(&mut m, SearchMsg::Open);
    assert!(m.branch_state.popover().is_none());
}

#[test]
fn opening_a_match_gives_the_editor_the_keyboard() {
    let mut m = found();
    let fx = press(&mut m, "a.rs", 5, 1);
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Focus(Focus::Editor(_)))),
        "{fx:?}"
    );
}

#[test]
fn a_failed_file_list_reaches_an_open_finder() {
    let (mut m, _) = opened();
    m.update(Msg::Finder(super::super::FinderMsg::Open));
    search(&mut m, SearchMsg::Listed(1, Err("git failed".into())));
    assert_eq!(
        m.finding.finder().unwrap().error.as_deref(),
        Some("git failed")
    );
}
