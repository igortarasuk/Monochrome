use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::advanced::renderer::Headless;
use iced_test::runtime::user_interface::{Cache, UserInterface};

use super::*;
use crate::pool::Pool;
use crate::views::repo::diff::{DiffDoc, DiffKey};
use crate::views::repo::jobs;
use crate::views::repo::model::fixtures::loaded;
use crate::widgets::virtual_list::Port;

const WINDOW: iced::Size = iced::Size::new(1600.0, 900.0);

fn synthetic(edit: bool) -> String {
    let mut out = String::new();
    for i in 0..2_000 {
        let n = if edit && matches!(i, 10 | 900 | 1_500) {
            i + 7
        } else {
            i
        };
        let _ = writeln!(
            out,
            "export function f{i}(a: number): number {{ return a + {n}; }}"
        );
    }
    for k in 0..5 {
        let mut line = String::new();
        let mut r = 0;
        while line.len() < 200_000 {
            let tone = if edit && (k == 1 || k == 3) && r == 3_000 {
                "fff"
            } else {
                "a0b"
            };
            let _ = write!(line, ".c{k}r{r}{{color:#{tone};margin:0 1px}}");
            r += 1;
        }
        line.truncate(200_000);
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn repo(dir: &Path) -> (mono_git::run::Git, String) {
    let (root, home) = (dir.join("repo"), dir.join("home"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let git = crate::testing::isolated_git(&home);
    let g = |argv: &[&str]| {
        git.raw(&root, argv, Duration::from_secs(60))
            .unwrap_or_else(|e| panic!("{argv:?}: {e}"))
    };
    g(&["init", "-q", "-b", "main"]);
    for (edit, msg) in [(false, "base"), (true, "edit")] {
        crate::testing::put(root.join("bundle.ts"), synthetic(edit));
        g(&["add", "-A"]);
        g(&["commit", "-q", "-m", msg]);
    }
    let head = g(&["rev-parse", "HEAD"]).stdout;
    (git, String::from_utf8(head).unwrap().trim().to_owned())
}

fn diff_job(git: mono_git::run::Git, root: &Path, oid: &str) -> (DiffDoc, Duration) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let pool = Pool::new(rt.handle().clone());
    let (root, oid) = (root.to_owned(), oid.to_owned());
    let at = Instant::now();
    let doc = iced::futures::executor::block_on(pool.run(move || {
        let key = DiffKey::Commit(oid.clone());
        jobs::commit_diff(
            &git,
            &root,
            (&key, &oid),
            (
                crate::views::repo::diff::LONG_LINE,
                &crate::pool::Lane::default().token(0),
            ),
        )
    }))
    .unwrap()
    .unwrap()
    .unwrap();
    (doc, at.elapsed())
}

fn longest_row(m: &RepoModel) -> usize {
    let doc = m.diff_state.diff.get().unwrap();
    let shown = m.shown().unwrap();
    let len = |r: usize| match &doc.rows(m.diff_state.mode())[r] {
        Row::Pair { left, right } => [left, right]
            .iter()
            .filter_map(|c| c.map(|c| doc.lines[c.line].text.len()))
            .max()
            .unwrap_or(0),
        Row::Line { line, .. } => doc.lines[*line].text.len(),
        _ => 0,
    };
    (0..shown.count())
        .max_by_key(|&ix| shown.doc_row(ix).map_or(0, len))
        .unwrap()
}

struct Frame {
    chars: usize,
    view: Duration,
    layout: Duration,
    render: Duration,
}

impl std::fmt::Display for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let (v, l, r) = (ms(self.view), ms(self.layout), ms(self.render));
        let n = self.chars;
        write!(
            f,
            "{n} chars, view {v:.2} ms, layout {l:.2} ms, render {r:.2} ms"
        )
    }
}

fn frame(v: &RepoView, renderer: &mut iced::Renderer, cache: Cache) -> (Frame, Cache) {
    super::SHAPED.with(|n| n.set(0));
    let at = Instant::now();
    let el = v.diff_pane(Look::DEFAULT);
    let view = at.elapsed();
    let chars = super::SHAPED.with(std::cell::Cell::get);
    let at = Instant::now();
    let mut ui = UserInterface::build(el, WINDOW, cache, renderer);
    let layout = at.elapsed();
    let at = Instant::now();
    let theme = Look::DEFAULT.iced_theme();
    let style = iced::advanced::renderer::Style {
        text_color: color(Look::DEFAULT.ink()),
    };
    ui.draw(renderer, &theme, &style, iced::mouse::Cursor::Unavailable);
    let size = iced::Size::new(1600, 900);
    let _ = Headless::screenshot(renderer, size, 1.0, color(theme::SURFACE));
    let render = at.elapsed();
    let frame = Frame {
        chars,
        view,
        layout,
        render,
    };
    (frame, ui.into_cache())
}

fn assert_cut(doc: &DiffDoc, cap: usize) {
    let source = doc
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .flat_map(|h| &h.lines);
    let mut long = 0;
    for (src, line) in source.map(|l| l.text()).zip(&doc.lines) {
        let n = src.chars().count();
        assert_eq!(line.cut, n.saturating_sub(cap), "kept at most the cap");
        if !src.contains('\t') {
            assert!(line.text.chars().count() <= cap);
        }
        if n > cap {
            long += 1;
            assert!(line.spans.is_empty() && line.word.is_empty(), "plain");
        }
    }
    assert!(long > 0, "the diff has lines past the cap");
}

fn measure(name: &str, doc: DiffDoc, job: Duration) {
    assert_cut(&doc, crate::views::repo::diff::LONG_LINE);
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut m = loaded();
    let key = doc.key.clone();
    m.update(model::Msg::Select(key.clone()));
    m.update(model::Msg::Diff(m.latest(), key, Ok(Arc::new(doc))));
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        "/r".into(),
        None,
        Pool::new(rt.handle().clone()),
        mono_core::events::Bus::new(),
        crate::testing::wiring(),
    );
    v.model = m;
    crate::testing::load_fonts();
    let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        theme::ui_font(),
        iced::Pixels(16.0),
        None,
    ))
    .expect("a headless renderer");
    for (wrap, mode) in [
        (true, Mode::Mirror),
        (true, Mode::Stacked),
        (false, Mode::Mirror),
        (false, Mode::Stacked),
    ] {
        let on = model::DiffMsg::Wrap {
            on: wrap,
            top: None,
        };
        v.model.update(model::Msg::DiffView(on));
        v.model.diff_state.diff_tabs.default = mode;
        let n = v.model.diff_rows();
        let row = longest_row(&v.model);
        v.lists.diff.scrolled(Port {
            offset: 0.0,
            height: WINDOW.height,
            width: WINDOW.width,
            content: 0.0,
        });
        v.refresh_cards();
        let extra = v.diff_extras(&v.model.shown().unwrap());
        let to = |v: &mut RepoView, ix: usize| {
            let _: iced::Task<()> = v.lists.diff.scroll_to_sparse(ix, n, &extra);
        };
        to(&mut v, 0);
        let (top, cache) = frame(&v, &mut renderer, Cache::default());
        to(&mut v, row.saturating_sub(5));
        let (arrive, _) = frame(&v, &mut renderer, cache);
        let (cold, cache) = frame(&v, &mut renderer, Cache::default());
        let (warm, cache) = frame(&v, &mut renderer, cache);
        to(&mut v, row.saturating_sub(4));
        let (step, _) = frame(&v, &mut renderer, cache);
        eprintln!(
            "{name} {mode:?}, wrap {wrap}: job {job:?}, rows {n}, longest row {row}, \
             wrapped rows {}\n  \
             top, nothing cached {top}\n  scrolled from the top {arrive}\n  \
             long rows, nothing cached {cold}\n  same again {warm}\n  \
             one row on {step}",
            extra.len()
        );
        if wrap {
            assert!(
                cold.chars < crate::views::repo::diff::LONG_LINE,
                "{name} {mode:?}: long rows {cold}"
            );
        } else {
            assert!(
                cold.chars <= 2 * top.chars,
                "{name} {mode:?}: long rows {cold}, top {top}"
            );
        }
    }
}

#[test]
fn slow_a_commit_with_minified_lines_diffs_and_draws() {
    let dir = tempfile::tempdir().unwrap();
    let (git, head) = repo(dir.path());
    let (doc, job) = diff_job(git, &dir.path().join("repo"), &head);
    measure("synthetic", doc, job);
}

#[test]
fn slow_a_named_commit_diffs_and_draws() {
    let (Some(root), Some(oid)) = (
        option_env!("MONO_PERF_REPO"),
        option_env!("MONO_PERF_COMMIT"),
    ) else {
        eprintln!("MONO_PERF_REPO and MONO_PERF_COMMIT unset: skipped");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let git = crate::testing::isolated_git(home.path()).with_env("GIT_OPTIONAL_LOCKS", "0");
    let (doc, job) = diff_job(git, Path::new(root), oid);
    measure("named", doc, job);
}
