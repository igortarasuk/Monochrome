use super::super::explorer_ops::{FsDone, FsOp};
use super::super::fixtures::{kinds, loaded};
use super::super::{EditorInput, Input, Msg};
use super::*;
use mono_core::editor::Command;
use mono_core::layout::splits::Dir;

const MD: &str = "docs/a.md";

fn file(rel: &str) -> Tab {
    Tab::File(rel.into())
}

fn preview(rel: &str) -> Tab {
    Tab::Preview(rel.into())
}

fn opened(rel: &str, body: &str) -> RepoModel {
    let mut m = loaded();
    m.update(Msg::OpenAt(rel.into(), 1));
    let model = Arc::new(crate::testing::editor_model(rel, body));
    m.update(Msg::DocLoaded(rel.into(), Ok(model)));
    m
}

fn slots(m: &RepoModel) -> Vec<Tab> {
    let all = m.tabs.list().iter();
    all.filter(|t| matches!(t, Tab::File(_) | Tab::Preview(_)))
        .cloned()
        .collect()
}

fn open(m: &mut RepoModel, rel: &str, split: bool) -> Vec<Effect> {
    let group = m.tabs.focus_group();
    m.update(Msg::Preview(PreviewMsg::Open {
        rel: rel.into(),
        group,
        split,
    }))
}

fn jobs(fx: Vec<Effect>) -> Vec<PreviewJob> {
    fx.into_iter()
        .filter_map(|e| match e {
            Effect::PreviewParse(j) => Some(j),
            _ => None,
        })
        .collect()
}

fn answer(m: &mut RepoModel, job: &PreviewJob) -> Vec<Effect> {
    m.update(Msg::Preview(PreviewMsg::Parsed {
        rel: job.rel.clone(),
        version: job.version,
        doc: Some(Arc::new(job.run())),
    }))
}

fn typed(m: &mut RepoModel, rel: &str, s: &str) -> Vec<Effect> {
    let group = m.tabs.focus_group();
    m.update(Msg::Edit {
        group,
        rel: rel.into(),
        input: EditorInput {
            input: Input::Command(Command::Type(s.into())),
            rows: 10,
            cols: 40,
        },
    })
}

fn drawn(m: &RepoModel, rel: &str) -> Option<String> {
    let doc = m.previews.get(rel)?.doc.as_ref()?;
    match doc.blocks.first()? {
        markdown::Block::Heading(_, runs) | markdown::Block::Para(runs) => {
            Some(runs.iter().map(|r| r.text.as_str()).collect())
        }
        _ => None,
    }
}

#[test]
fn only_markdown_files_have_a_preview() {
    assert!(is_markdown("docs/a.md") && is_markdown("README.MD") && is_markdown("x.markdown"));
    assert!(!is_markdown("src/main.rs") && !is_markdown("md"));
    let mut m = opened("src/a.rs", "fn a() {}\n");
    assert!(open(&mut m, "src/a.rs", false).is_empty());
    assert!(!m.tabs.shows(&preview("src/a.rs")));
}

#[test]
fn opening_parses_the_buffer_and_a_second_request_focuses_it() {
    let mut m = opened(MD, "# Title\n");
    let fx = jobs(open(&mut m, MD, false));
    assert_eq!(m.tabs.active(), Some(&preview(MD)));
    assert_eq!(slots(&m), [preview(MD)], "the file tab's slot");
    let [job] = &fx[..] else { panic!("{fx:?}") };
    assert_eq!(job.rel, MD);
    answer(&mut m, job);
    assert_eq!(drawn(&m, MD).as_deref(), Some("Title"));
    assert!(jobs(open(&mut m, MD, false)).is_empty(), "nothing to parse");
    assert_eq!(m.tabs.active(), Some(&preview(MD)));
    assert_eq!(slots(&m).len(), 1);
}

fn source(m: &mut RepoModel, rel: &str, split: bool) -> Vec<Effect> {
    let group = m.tabs.focus_group();
    m.update(Msg::Preview(PreviewMsg::Source {
        rel: rel.into(),
        group,
        split,
    }))
}

#[test]
fn the_swap_keeps_the_slot_the_order_and_the_group() {
    let mut m = opened("a.txt", "a\n");
    for rel in [MD, "z.txt"] {
        m.update(Msg::OpenAt(rel.into(), 1));
        let doc = Arc::new(crate::testing::editor_model(rel, "# T\n"));
        m.update(Msg::DocLoaded(rel.into(), Ok(doc)));
    }
    m.tabs.focus(&file(MD));
    let group = m.tabs.focus_group();
    open(&mut m, MD, false);
    assert_eq!(slots(&m), [file("a.txt"), preview(MD), file("z.txt")]);
    assert_eq!(m.tabs.active(), Some(&preview(MD)));
    assert_eq!(m.tabs.focus_group(), group);
    source(&mut m, MD, false);
    assert_eq!(slots(&m), [file("a.txt"), file(MD), file("z.txt")]);
    assert_eq!(m.tabs.active(), Some(&file(MD)));
    assert_eq!(m.tabs.layout().groups().len(), 1);
}

#[test]
fn the_swap_touches_only_the_group_pressed_in() {
    let mut m = opened(MD, "# T\n");
    let left = m.tabs.focus_group();
    m.update(Msg::Split(SplitAct::Split(Axis::Row)));
    m.update(Msg::Preview(PreviewMsg::Open {
        rel: MD.into(),
        group: left,
        split: false,
    }));
    let groups = m.tabs.layout().groups();
    assert!(groups[0].tabs.contains(&preview(MD)) && !groups[0].tabs.contains(&file(MD)));
    assert_eq!(groups[1].tabs, [file(MD)], "the other group keeps its tab");
}

fn left_with_md_right_without() -> (RepoModel, u32, u32) {
    let mut m = opened(MD, "# T\n");
    let left = m.tabs.focus_group();
    m.update(Msg::OpenAt("other.txt".into(), 1));
    m.update(Msg::Split(SplitAct::Split(Axis::Row)));
    let right = m.tabs.focus_group();
    assert_ne!(left, right);
    let rows = |m: &RepoModel, g: u32| m.tabs.layout().group(g).unwrap().tabs.clone();
    assert!(rows(&m, left).contains(&file(MD)));
    assert!(!rows(&m, right).contains(&file(MD)));
    (m, left, right)
}

#[test]
fn a_press_from_a_group_that_lost_the_tab_does_nothing_even_with_alt() {
    for split in [false, true] {
        let (mut m, _, right) = left_with_md_right_without();
        let before = m.tabs.layout().clone();
        let fx = m.update(Msg::Preview(PreviewMsg::Open {
            rel: MD.into(),
            group: right,
            split,
        }));
        assert!(jobs(fx).is_empty(), "split {split}");
        assert_eq!(*m.tabs.layout(), before, "split {split}");
    }
}

#[test]
fn a_source_press_from_a_group_without_the_preview_does_nothing_even_with_alt() {
    for split in [false, true] {
        let (mut m, left, right) = left_with_md_right_without();
        m.update(Msg::Preview(PreviewMsg::Open {
            rel: MD.into(),
            group: left,
            split: false,
        }));
        let before = m.tabs.layout().clone();
        let fx = m.update(Msg::Preview(PreviewMsg::Source {
            rel: MD.into(),
            group: right,
            split,
        }));
        assert!(fx.is_empty(), "split {split}");
        assert_eq!(*m.tabs.layout(), before, "split {split}");
    }
}

#[test]
fn a_swap_back_restores_the_editor_scroll_and_the_preview_keeps_its_own() {
    let mut m = opened(MD, "# T\n");
    let group = m.tabs.focus_group();
    m.editors.view_mut(group, MD).top = 7;
    open(&mut m, MD, false);
    m.update(Msg::Preview(PreviewMsg::Scrolled {
        rel: MD.into(),
        y: 120.0,
    }));
    source(&mut m, MD, false);
    assert_eq!(m.editors.view(group, MD).top, 7, "the editor scroll");
    assert!(m.editors.model(MD).is_some(), "the file stayed open");
    assert_eq!(m.previews.get(MD).map(|p| p.scroll), Some(120.0));
    open(&mut m, MD, false);
    assert_eq!(m.previews.get(MD).map(|p| p.scroll), Some(120.0));
}

#[test]
fn alt_on_source_splits_the_file_to_the_right() {
    let mut m = opened(MD, "# T\n");
    open(&mut m, MD, false);
    let left = m.tabs.focus_group();
    source(&mut m, MD, true);
    let groups = m.tabs.layout().groups();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].id, left);
    assert!(groups[0].tabs.contains(&preview(MD)));
    assert_eq!(groups[1].tabs, [file(MD)], "the copied preview tab went");
    assert_eq!(m.tabs.focus_group(), groups[1].id);
}

#[test]
fn source_with_the_file_open_elsewhere_focuses_it() {
    let mut m = opened(MD, "# T\n");
    open(&mut m, MD, true);
    let groups = m.tabs.layout().groups().len();
    source(&mut m, MD, false);
    assert_eq!(m.tabs.active(), Some(&file(MD)));
    assert_eq!(m.tabs.layout().groups().len(), groups);
    assert!(m.tabs.shows(&preview(MD)));
}

#[test]
fn closing_the_preview_forgets_a_clean_file_and_asks_about_a_dirty_one() {
    let mut m = opened(MD, "# T\n");
    open(&mut m, MD, false);
    m.update(Msg::CloseTab(preview(MD)));
    assert!(slots(&m).is_empty());
    assert!(m.editors.model(MD).is_none(), "forgotten");
    assert!(m.previews.get(MD).is_none());
    let mut m = opened(MD, "# T\n");
    open(&mut m, MD, false);
    typed(&mut m, MD, "x");
    m.update(Msg::CloseTab(preview(MD)));
    assert!(m.ask.is_some(), "unsaved edits: asked first");
    assert!(m.tabs.shows(&preview(MD)));
}

#[test]
fn closing_the_split_copy_leaves_the_file_tab_and_its_document() {
    let mut m = opened(MD, "# T\n");
    open(&mut m, MD, true);
    let right = m.tabs.focus_group();
    m.update(Msg::Split(SplitAct::Close {
        group: right,
        ix: 0,
    }));
    assert!(m.tabs.shows(&file(MD)));
    assert!(m.editors.model(MD).is_some());
}

#[test]
fn an_edit_parses_again_and_an_older_result_is_dropped() {
    let mut m = opened(MD, "one\n");
    let first = jobs(open(&mut m, MD, false)).remove(0);
    assert!(
        jobs(typed(&mut m, MD, "two ")).is_empty(),
        "one job at a time"
    );
    let again = jobs(answer(&mut m, &first));
    assert_eq!(drawn(&m, MD).as_deref(), Some("one"));
    let [second] = &again[..] else {
        panic!("{again:?}")
    };
    assert!(second.version > first.version);
    answer(&mut m, second);
    assert_eq!(drawn(&m, MD).as_deref(), Some("two one"));
    answer(&mut m, &first);
    assert_eq!(drawn(&m, MD).as_deref(), Some("two one"));
    assert_eq!(m.previews.get(MD).unwrap().version, Some(second.version));
    let stray = Msg::Preview(PreviewMsg::Parsed {
        rel: "x.md".into(),
        version: 9,
        doc: None,
    });
    assert!(m.update(stray).is_empty());
    assert!(m.errors.is_empty());
}

#[test]
fn a_lost_parse_is_a_card_and_only_a_newer_version_asks_again() {
    let mut m = opened(MD, "one\n");
    let job = jobs(open(&mut m, MD, false)).remove(0);
    let lost = Msg::Preview(PreviewMsg::Parsed {
        rel: MD.into(),
        version: job.version,
        doc: None,
    });
    assert!(
        jobs(m.update(lost)).is_empty(),
        "the same text is not asked again"
    );
    assert_eq!(m.errors.len(), 1);
    assert!(
        jobs(m.update(Msg::Escape)).is_empty(),
        "nor on the next message"
    );
    let again = jobs(typed(&mut m, MD, "x"));
    assert_eq!(again.len(), 1);
    assert!(again[0].version > job.version);
}

fn rename(m: &mut RepoModel, from: &str, name: &str, to: &str) -> Vec<Effect> {
    let op = FsOp::Rename {
        from: from.into(),
        name: name.into(),
    };
    let done = FsDone {
        made: Some(to.into()),
        open: false,
    };
    m.update(Msg::FsDone(op, Ok(done)))
}

#[test]
fn a_rename_during_a_parse_asks_again_under_the_new_path() {
    let mut m = opened(MD, "# T\n");
    let job = jobs(open(&mut m, MD, false)).remove(0);
    let to = "docs/b.md";
    let fx = jobs(rename(&mut m, MD, "b.md", to));
    let [again] = &fx[..] else { panic!("{fx:?}") };
    assert_eq!(again.rel, to);
    answer(&mut m, &job);
    assert_eq!(drawn(&m, to), None);
    answer(&mut m, again);
    assert_eq!(drawn(&m, to).as_deref(), Some("T"));
    assert_eq!(jobs(typed(&mut m, to, "x")).len(), 1);
}

#[test]
fn a_rename_away_from_markdown_turns_the_preview_into_its_source() {
    let mut m = opened(MD, "# T\n");
    open(&mut m, MD, false);
    rename(&mut m, MD, "a.txt", "docs/a.txt");
    assert_eq!(slots(&m), [file("docs/a.txt")], "in the same slot");
    assert!(!m.tabs.shows(&preview("docs/a.txt")));
    assert!(m.previews.get("docs/a.txt").is_none());
}

#[test]
fn alt_click_splits_right_and_shows_only_the_preview_there() {
    let mut m = opened(MD, "# T\n");
    let left = m.tabs.focus_group();
    let fx = open(&mut m, MD, true);
    assert_eq!(jobs(fx).len(), 1);
    let groups = m.tabs.layout().groups();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].id, left);
    assert!(groups[0].tabs.contains(&file(MD)));
    assert_eq!(groups[1].tabs, [preview(MD)], "the copied file tab went");
    assert_eq!(m.tabs.focus_group(), groups[1].id);
    m.update(Msg::Split(SplitAct::Focus(Dir::Left)));
    open(&mut m, MD, true);
    assert_eq!(m.tabs.layout().groups().len(), 2);
    assert_eq!(m.tabs.active(), Some(&preview(MD)));
}

#[test]
fn the_toggle_acts_in_the_group_it_was_pressed_in() {
    let mut m = opened(MD, "# T\n");
    let left = m.tabs.focus_group();
    m.update(Msg::Split(SplitAct::Split(Axis::Row)));
    let right = m.tabs.focus_group();
    assert_ne!(left, right);
    m.update(Msg::Preview(PreviewMsg::Open {
        rel: MD.into(),
        group: left,
        split: false,
    }));
    let g = m.tabs.layout().group(left).unwrap();
    assert!(g.tabs.contains(&preview(MD)));
    assert_eq!(m.tabs.focus_group(), left);
}

#[test]
fn a_rename_takes_the_preview_along() {
    let mut m = opened(MD, "# T\n");
    let job = jobs(open(&mut m, MD, false)).remove(0);
    answer(&mut m, &job);
    let to = "docs/b.md";
    let op = FsOp::Rename {
        from: MD.into(),
        name: "b.md".into(),
    };
    let done = FsDone {
        made: Some(to.into()),
        open: false,
    };
    m.update(Msg::FsDone(op, Ok(done)));
    assert!(m.tabs.shows(&preview(to)) && !m.tabs.shows(&preview(MD)));
    assert_eq!(
        drawn(&m, to).as_deref(),
        Some("T"),
        "its document came along"
    );
    assert!(m.previews.get(MD).is_none());
}

#[test]
fn links_open_the_browser_check_a_file_or_say_why_not() {
    let mut m = opened(MD, "x\n");
    open(&mut m, MD, false);
    let press = |m: &mut RepoModel, url: &str| {
        m.update(Msg::Preview(PreviewMsg::Link {
            rel: MD.into(),
            url: url.into(),
        }))
    };
    let notice = |m: &RepoModel| m.previews.get(MD).unwrap().notice.clone();
    let fx = press(&mut m, "https://example.com/x");
    assert!(matches!(&fx[..], [Effect::OpenUrl(u)] if u == "https://example.com/x"));
    let fx = press(&mut m, "../README.md");
    assert!(
        matches!(&fx[..], [Effect::PreviewCheck { rel, target }] if rel == MD && target == "README.md"),
        "{fx:?}"
    );
    let found = Msg::Preview(PreviewMsg::Checked {
        rel: MD.into(),
        target: "README.md".into(),
        file: true,
    });
    let fx = m.update(found);
    assert!(kinds(&fx).contains(&"load-doc"), "{:?}", kinds(&fx));
    assert_eq!(m.tabs.active(), Some(&file("README.md")));
    assert!(m.tabs.is_preview(&file("README.md")));
    let missing = Msg::Preview(PreviewMsg::Checked {
        rel: MD.into(),
        target: "gone.md".into(),
        file: false,
    });
    assert!(m.update(missing).is_empty());
    assert_eq!(
        notice(&m).as_deref(),
        Some("gone.md is not a file in this repository")
    );
    assert!(press(&mut m, "#usage").is_empty());
    assert!(notice(&m).unwrap().contains("within the document"));
    press(&mut m, "https://example.com");
    assert_eq!(notice(&m), None);
    let other = Msg::Preview(PreviewMsg::Link {
        rel: "z.md".into(),
        url: "https://example.com".into(),
    });
    assert!(m.update(other).is_empty());
    let late = Msg::Preview(PreviewMsg::Checked {
        rel: "z.md".into(),
        target: "README.md".into(),
        file: true,
    });
    assert!(m.update(late).is_empty());
}

#[test]
fn the_scroll_is_kept_per_file() {
    let mut m = opened(MD, "x\n");
    open(&mut m, MD, false);
    m.update(Msg::Preview(PreviewMsg::Scrolled {
        rel: MD.into(),
        y: 120.0,
    }));
    #[allow(clippy::float_cmp, reason = "stored as given")]
    {
        assert_eq!(m.previews.get(MD).unwrap().scroll, 120.0);
    }
    m.update(Msg::Preview(PreviewMsg::Scrolled {
        rel: "z.md".into(),
        y: 1.0,
    }));
    assert!(m.previews.get("z.md").is_none());
}

#[test]
fn ctrl_shift_v_previews_the_focused_markdown_file_only() {
    use super::super::RepoAction;
    let mut m = opened(MD, "x\n");
    assert!(m.available(RepoAction::PreviewMarkdown, 0));
    m.update(Msg::Action {
        action: RepoAction::PreviewMarkdown,
        top: 0,
    });
    assert_eq!(m.tabs.active(), Some(&preview(MD)));
    assert!(m.available(RepoAction::PreviewMarkdown, 0));
    m.update(Msg::Action {
        action: RepoAction::PreviewMarkdown,
        top: 0,
    });
    assert_eq!(m.tabs.active(), Some(&file(MD)));
    assert_eq!(slots(&m), [file(MD)]);
    let mut rs = opened("src/a.rs", "fn a() {}\n");
    assert!(!rs.available(RepoAction::PreviewMarkdown, 0));
    assert!(
        rs.update(Msg::Action {
            action: RepoAction::PreviewMarkdown,
            top: 0,
        })
        .is_empty()
    );
}

#[test]
fn a_restored_preview_reads_its_file() {
    let mut m = loaded();
    m.tabs.open(file(MD));
    m.tabs.open(preview(MD));
    m.tabs.focus(&preview(MD));
    let fx = m.update(Msg::Split(SplitAct::FocusGroup(0)));
    assert!(kinds(&fx).contains(&"load-doc"), "{:?}", kinds(&fx));
    let model = Arc::new(crate::testing::editor_model(MD, "# R\n"));
    let fx = m.update(Msg::DocLoaded(MD.into(), Ok(model)));
    assert_eq!(jobs(fx).len(), 1);
    assert!(
        jobs(m.update(Msg::Escape)).is_empty(),
        "one job out at a time"
    );
}

#[test]
fn a_job_prints_without_its_text() {
    let mut m = opened(MD, "secret words\n");
    let job = jobs(open(&mut m, MD, false)).remove(0);
    let shown = format!("{job:?}");
    assert!(
        shown.contains("docs/a.md") && !shown.contains("secret"),
        "{shown}"
    );
}

#[test]
fn closing_the_last_file_tab_keeps_the_preview_and_its_document() {
    let mut m = opened(MD, "# T\n");
    let job = jobs(open(&mut m, MD, true)).remove(0);
    answer(&mut m, &job);
    m.update(Msg::CloseTab(file(MD)));
    assert!(!m.tabs.shows(&file(MD)));
    assert!(m.tabs.shows(&preview(MD)), "the preview stays");
    assert!(m.editors.model(MD).is_some(), "the file stays open");
    assert_eq!(drawn(&m, MD).as_deref(), Some("T"), "its document too");
}

#[test]
fn ctrl_s_on_a_dirty_preview_saves_its_file_and_otherwise_does_nothing() {
    use super::super::RepoAction;
    let mut m = opened(MD, "# T\n");
    open(&mut m, MD, false);
    let save = |m: &mut RepoModel| {
        m.update(Msg::Action {
            action: RepoAction::SavePreview,
            top: 0,
        })
    };
    assert!(!m.available(RepoAction::SavePreview, 0), "clean");
    assert!(save(&mut m).is_empty());
    typed(&mut m, MD, "x");
    assert!(m.available(RepoAction::SavePreview, 0));
    let fx = save(&mut m);
    assert!(
        matches!(&fx[..], [Effect::Save(rel, _)] if rel == MD),
        "{fx:?}"
    );
    source(&mut m, MD, false);
    assert!(!m.available(RepoAction::SavePreview, 0), "the editor saves");
}

#[test]
fn a_second_lost_parse_keeps_the_newest_failed_version() {
    let mut m = opened(MD, "one\n");
    let job = jobs(open(&mut m, MD, false)).remove(0);
    let lost = |version| {
        Msg::Preview(PreviewMsg::Parsed {
            rel: MD.into(),
            version,
            doc: None,
        })
    };
    m.update(lost(job.version));
    let again = jobs(typed(&mut m, MD, "x")).remove(0);
    assert!(jobs(m.update(lost(again.version))).is_empty());
    assert!(!m.errors.is_empty());
    assert!(jobs(m.update(lost(job.version))).is_empty(), "an old loss");
}

fn two_open() -> RepoModel {
    let mut m = opened(MD, "# T\n");
    m.update(Msg::OpenAt("docs/c.md".into(), 1));
    let model = Arc::new(crate::testing::editor_model("docs/c.md", "c\n"));
    m.update(Msg::DocLoaded("docs/c.md".into(), Ok(model)));
    m
}

fn cut_both() -> FsOp {
    FsOp::Paste {
        paths: vec![MD.into(), "docs/c.md".into()],
        into: String::new(),
        mode: crate::views::repo::model::explorer_ops::ClipMode::Cut,
    }
}

#[test]
fn a_cut_paste_takes_open_files_to_their_new_paths() {
    use crate::views::repo::model::explorer_ops::ClipMode;
    let mut m = two_open();
    m.explorer.clipboard = Some((ClipMode::Cut, vec![MD.into(), "docs/c.md".into()]));
    m.update(Msg::FsDone(
        cut_both(),
        Ok(FsDone {
            made: Some("c.md".into()),
            open: false,
        }),
    ));
    let tabs = slots(&m);
    assert!(
        tabs.contains(&file("a.md")) && tabs.contains(&file("c.md")),
        "{tabs:?}"
    );
    assert!(!tabs.contains(&file(MD)) && !tabs.contains(&file("docs/c.md")));
    for old in [MD, "docs/c.md"] {
        assert!(m.editors.model(old).is_none(), "{old} is re-keyed");
    }
    assert!(m.editors.model("a.md").is_some() && m.editors.model("c.md").is_some());
    assert_eq!(m.explorer.clipboard, None);
}

#[test]
fn a_cut_paste_that_stopped_halfway_follows_only_what_moved() {
    use crate::views::repo::model::explorer_ops::{ClipMode, FsError};
    let mut m = two_open();
    m.explorer.clipboard = Some((ClipMode::Cut, vec![MD.into(), "docs/c.md".into()]));
    let err = FsError::Partway {
        moved: 1,
        cause: Box::new(FsError::Exists("c.md".into())),
    };
    m.update(Msg::FsDone(cut_both(), Err(err)));
    assert!(m.editors.model("a.md").is_some() && m.editors.model(MD).is_none());
    assert!(
        m.editors.model("docs/c.md").is_some(),
        "the unmoved file stays"
    );
    assert_eq!(m.explorer.notice.as_deref(), Some("c.md already exists"));
    assert_eq!(
        m.explorer.clipboard,
        Some((ClipMode::Cut, vec!["docs/c.md".into()])),
        "only the rest is left to paste"
    );
}
