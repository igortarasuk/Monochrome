use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use iced::Size;
use iced_test::selector::Candidate;
use mono_core::events::Bus;

use super::*;
use crate::pool::Pool;
use crate::testing::{drain, settings, simulator};
use crate::views::repo::model::RepoModel;
use crate::views::repo::model::fixtures::loaded;
use crate::views::session::agent::OwnWorktree;
use crate::views::session::model::Header;

const BRANCH: &str = "mc/0a0b0c0d";
const L: Look = Look::DEFAULT;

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

fn texts(el: Element<'_, Msg>, size: Size) -> Vec<String> {
    let mut ui = iced_test::Simulator::with_size(settings(), size, el);
    let mut seen = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content,
            visible_bounds: Some(_),
            ..
        } = c
            && !content.trim().is_empty()
        {
            seen.push(content.to_owned());
        }
        None::<iced_test::selector::Target>
    });
    seen
}

fn worktree() -> (tempfile::TempDir, Arc<jobs::Session>, PathBuf) {
    let dir = crate::testing::temp_repo();
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let root = dir.path().join("repo").canonicalize().unwrap();
    let wt = root.join(".monochrome-worktrees/0a0b0c0d");
    let at = wt.to_str().unwrap().to_owned();
    let argv = ["worktree", "add", "-q", "--no-track", "-b", BRANCH, &at];
    git.raw(&root, &argv, Duration::from_secs(30)).unwrap();
    crate::testing::put(wt.join("a.txt"), "changed\n");
    crate::testing::put(wt.join("b.txt"), "new\n");
    let s = jobs::start(&root, Bus::new(), None, None, git, None)
        .unwrap()
        .0;
    (dir, s, wt)
}

#[test]
fn a_read_names_the_branch_counts_changes_and_lists_open_folders() {
    let (_dir, s, wt) = worktree();
    let w = jobs::watch(&s, &wt).unwrap();
    let snap = w.handle.latest();
    let doc = read(&s.git, &wt, &snap, (&BTreeSet::new(), "main"), 3).unwrap();
    assert_eq!((doc.seq, doc.generation), (3, snap.generation));
    assert_eq!(doc.head, BRANCH);
    assert_eq!(doc.changed, 2, "a.txt and b.txt");
    let files: Vec<&str> = doc.tree.rows.iter().map(|r| r.label.as_str()).collect();
    assert!(
        files.contains(&"a.txt") && files.contains(&"b.txt"),
        "{files:?}"
    );
    let shown: Vec<&str> = doc.files.rows.iter().map(|r| r.id.path.as_str()).collect();
    assert!(
        shown.contains(&"src") && !shown.contains(&"src/lib.rs"),
        "{shown:?}"
    );
    let marked = doc.files.row("a.txt").and_then(|r| r.id.mark);
    assert!(marked.is_some(), "the worktree's own state");
    let open = BTreeSet::from(["src".to_owned(), "gone".to_owned()]);
    let doc = read(&s.git, &wt, &snap, (&open, "main"), 4).unwrap();
    assert!(
        doc.files.row("src/lib.rs").is_some(),
        "an open folder lists"
    );
    assert_eq!(changed_words(Some(&doc)).as_deref(), Some("2 changed"));
    assert_eq!(changed_words(None), None);
    let locked = wt.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let open = BTreeSet::from(["locked".to_owned()]);
    let bad = read(&s.git, &wt, &snap, (&open, "main"), 5);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let why = bad.unwrap_err();
    assert!(why.starts_with("cannot list \"locked\""), "{why}");
}

fn seat(v: &mut RepoView, wt: &Path) -> (TabId, SessionId) {
    let tab = v
        .session_page
        .seat_agent(Header::default(), None, Vec::new());
    let session = SessionId::new();
    let own = OwnWorktree {
        repo: mono_core::domain::RepoId::new(),
        session,
        path: wt.to_owned(),
        project: "/srv/acme/widget".into(),
        default_branch: "main".into(),
        branch: Some(BRANCH.into()),
    };
    v.session_page.model.set_worktree(tab, own);
    (tab, session)
}

fn show(v: &mut RepoView) {
    v.model.tabs.open(Tab::Session);
    let t = v.update(Msg::Model(model::Msg::FocusTab(Tab::Session)));
    settle(v, t);
}

fn settle(v: &mut RepoView, t: Task<Msg>) {
    let mut queue = drain(t);
    while let Some(m) = queue.pop() {
        queue.extend(drain(v.update(m)));
    }
}

#[test]
fn explorer_and_changes_follow_the_shown_session_and_come_back() {
    let (_dir, s, wt) = worktree();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    let (tab, session) = seat(&mut v, &wt);
    assert_eq!(v.follow_target(), None, "the session page is not shown");
    show(&mut v);
    let want = Target {
        tab,
        session,
        path: wt.clone(),
    };
    assert_eq!(v.follow_target(), Some(want));
    let f = v.session_state.follow.as_ref().expect("followed");
    let doc = f.doc.clone().expect("read");
    assert_eq!((doc.head.as_str(), doc.changed), (BRANCH, 2));
    let header = &v.session_page.model.agent(tab).unwrap().header;
    assert_eq!(header.changed, Some(2), "the header's count");
    let size = Size::new(320.0, 600.0);
    let _ = v.apply(model::Msg::Workspace(model::WorkspaceTab::Changes));
    let seen = texts(v.workspace(L), size);
    for t in [
        "Session worktree 0a0b0c0d",
        BRANCH,
        "2 changed",
        REVIEW,
        "b.txt",
    ] {
        assert!(seen.iter().any(|s| s == t), "{t}: {seen:?}");
    }
    let _ = v.apply(model::Msg::Workspace(model::WorkspaceTab::Explorer));
    let seen = texts(v.workspace(L), size);
    let label = format!("{LABEL} 0a0b0c0d");
    assert!(seen.contains(&"src".to_owned()) && seen.contains(&label));
    let back = v.update(Msg::Model(model::Msg::CloseTab(Tab::Session)));
    settle(&mut v, back);
    assert!(v.session_state.follow.is_none(), "the root again");
    let header = &v.session_page.model.agent(tab).unwrap().header;
    assert_eq!(header.changed, None);
    let seen = texts(v.workspace(L), size);
    assert!(!seen.iter().any(|s| s.starts_with(LABEL)), "{seen:?}");
}

#[test]
fn a_followed_worktree_reads_again_on_its_events_and_folds() {
    let (_dir, s, wt) = worktree();
    let git = s.git.clone();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s.clone());
    let (_tab, _) = seat(&mut v, &wt);
    show(&mut v);
    crate::testing::put(wt.join("c.txt"), "more\n");
    let w = v
        .session_state
        .follow
        .as_ref()
        .and_then(|f| f.watched.clone())
        .unwrap();
    let g = w.handle.refresh(&git).unwrap().unwrap();
    let mine = Event::RepoChanged {
        repo: w.handle.id(),
        generation: g,
    };
    let t = v.follow_bus(&mine).expect("its own event");
    settle(&mut v, t);
    let changed = v
        .session_state
        .follow
        .as_ref()
        .and_then(|f| f.doc.as_ref())
        .map(|d| d.changed);
    assert_eq!(changed, Some(3));
    let other = Event::RepoChanged {
        repo: s.handle.id(),
        generation: 99,
    };
    assert!(v.follow_bus(&other).is_none(), "the main checkout's");
    let t = v.update(Msg::FollowToggle("src".into()));
    settle(&mut v, t);
    let f = v.session_state.follow.as_ref().unwrap();
    assert!(f.doc.as_ref().unwrap().files.row("src/lib.rs").is_some());
    let t = v.follow_lag();
    settle(&mut v, t);
    let epoch = v.session_state.follow.as_ref().unwrap().epoch;
    let stale = v.follow_done(epoch + 9, 1, Err("x".into()));
    assert!(drain(stale).is_empty());
    assert!(
        v.session_state.follow.as_ref().unwrap().error.is_none(),
        "another's read"
    );
    let seq = v.session_state.follow.as_ref().unwrap().seq;
    let old = v.follow_done(epoch, seq - 1, Err("x".into()));
    assert!(drain(old).is_empty());
    assert!(
        v.session_state.follow.as_ref().unwrap().error.is_none(),
        "an old read"
    );
}

#[test]
fn rows_press_review_at_their_file_and_fold_for_folders() {
    let (_dir, s, wt) = worktree();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    let (tab, _) = seat(&mut v, &wt);
    show(&mut v);
    let f = v.session_state.follow.as_ref().unwrap();
    let mut ui = simulator(v.follow_changes(L, f));
    ui.click("b.txt").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(&sent[..], [Msg::FollowReview(t, p)] if *t == tab && p == "b.txt"),
        "the review opens at the pressed file: {sent:?}"
    );
    let mut ui = simulator(v.follow_files(L, f));
    ui.click("src").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(&sent[..], [Msg::FollowToggle(d)] if d == "src"),
        "{sent:?}"
    );
    let mut ui = simulator(v.follow_files(L, f));
    ui.click(REVIEW).unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(matches!(&sent[..], [Msg::Session(session::Msg::Review(_))]));
}

#[test]
fn a_watch_that_fails_or_comes_late_is_said_or_dropped() {
    let (mut v, _rt) = view_with(loaded());
    let wt = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    let (_tab, _) = seat(&mut v, &wt);
    show(&mut v);
    assert!(v.session_state.follow.is_some(), "followed before any read");
    let epoch = v.session_state.follow.as_ref().unwrap().epoch;
    let seen = texts(
        v.follow_files(L, v.session_state.follow.as_ref().unwrap()),
        Size::new(320.0, 400.0),
    );
    assert!(
        seen.iter().any(|s| s == "listing the worktree…"),
        "{seen:?}"
    );
    let e = model::ErrorCard::plain("Cannot open the session's worktree", "gone");
    let _ = v.follow_watched(epoch + 9, Err(e.clone()));
    assert!(
        v.session_state.follow.as_ref().unwrap().error.is_none(),
        "another's"
    );
    let _ = v.follow_watched(epoch, Err(e));
    let f = v.session_state.follow.as_ref().unwrap();
    assert!(f.error.as_deref().is_some_and(|e| e.ends_with("gone")));
    for el in [v.follow_changes(L, f), v.follow_files(L, f)] {
        let seen = texts(el, Size::new(320.0, 400.0));
        assert!(seen.iter().any(|s| s.ends_with("gone")), "{seen:?}");
        let busy = ["reading the worktree…", "listing the worktree…", "reading…"];
        assert!(!seen.iter().any(|s| busy.contains(&s.as_str())), "{seen:?}");
    }
    assert!(drain(v.follow_lag()).is_empty(), "no watcher, no read");
    assert!(drain(v.follow_toggle("src".into())).is_empty());
}

#[test]
fn closing_or_focusing_away_ends_the_follow_and_a_review_tab_follows() {
    let (mut v, _rt) = view_with(loaded());
    let wt = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    let (tab, session) = seat(&mut v, &wt);
    show(&mut v);
    assert!(v.session_state.follow.is_some());
    let review = Tab::Diff(DiffKey::Session(session));
    v.model.tabs.open(review.clone());
    let _ = v.apply(model::Msg::FocusTab(review));
    let f = v
        .session_state
        .follow
        .as_ref()
        .expect("the review's session");
    assert_eq!((f.target.tab, f.target.session), (tab, session));
    v.model.tabs.open(Tab::Search);
    let _ = v.apply(model::Msg::FocusTab(Tab::Search));
    assert!(
        v.session_state.follow.is_some(),
        "Project Search keeps the tree"
    );
    v.model.tabs.open(Tab::History);
    let _ = v.apply(model::Msg::FocusTab(Tab::History));
    assert!(
        v.session_state.follow.is_none(),
        "a focus through apply ends it"
    );
    let _ = v.apply(model::Msg::FocusTab(Tab::Search));
    assert!(
        v.session_state.follow.is_none(),
        "Search does not bring it back"
    );
    let _ = v.apply(model::Msg::FocusTab(Tab::Session));
    assert!(v.session_state.follow.is_some());
    let _ = v.session_close().expect("a tab to close");
    assert!(v.session_state.follow.is_none(), "Ctrl+W ends it");
}

#[test]
fn a_late_watcher_of_an_earlier_follow_is_dropped_and_not_kept() {
    let (_dir, s, wt) = worktree();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s.clone());
    let (a, _) = seat(&mut v, &wt);
    let other = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/1a2b3c4d");
    let (b, _) = seat(&mut v, &other);
    v.model.tabs.open(Tab::Session);
    let _ = v.update(Msg::Session(session::Msg::Select(a)));
    let _ = v.apply(model::Msg::FocusTab(Tab::Session));
    let first = v.session_state.follow.as_ref().unwrap().epoch;
    let _ = v.update(Msg::Session(session::Msg::Select(b)));
    let _ = v.update(Msg::Session(session::Msg::Select(a)));
    let now = v.session_state.follow.as_ref().unwrap().epoch;
    assert!(now > first + 1, "A, B, then A again");
    let w1 = Arc::new(jobs::watch(&s, &wt).unwrap());
    let _ = v.follow_watched(first, Ok(w1));
    assert!(
        v.session_state.follow.as_ref().unwrap().watched.is_none(),
        "the old one's"
    );
    let w2 = Arc::new(jobs::watch(&s, &wt).unwrap());
    let _ = v.follow_watched(now, Ok(w2.clone()));
    let w3 = Arc::new(jobs::watch(&s, &wt).unwrap());
    let _ = v.follow_watched(now, Ok(w3));
    let kept = v
        .session_state
        .follow
        .as_ref()
        .and_then(|f| f.watched.clone())
        .unwrap();
    assert!(Arc::ptr_eq(&kept, &w2), "the first of its own stays");
}

#[test]
fn reads_are_coalesced_while_one_is_in_flight() {
    let (_dir, s, wt) = worktree();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    let _ = seat(&mut v, &wt);
    show(&mut v);
    let first = v.follow_read();
    assert!(drain(v.follow_read()).is_empty(), "one in flight");
    assert!(drain(v.follow_read()).is_empty());
    let f = v.session_state.follow.as_ref().unwrap();
    let (seq, reading) = (f.seq, f.reading);
    assert_eq!(reading, Some(seq - 2), "the first ask runs");
    let landed = drain(first);
    let [Msg::FollowRead(epoch, got, _)] = &landed[..] else {
        panic!("{landed:?}")
    };
    let (epoch, got) = (*epoch, *got);
    assert_eq!(got, seq - 2);
    let more = v.update(landed.into_iter().next().unwrap());
    let next = drain(more);
    let last = next.iter().find_map(|m| match m {
        Msg::FollowRead(e, s, _) if *e == epoch => Some(*s),
        _ => None,
    });
    assert_eq!(last, Some(seq), "one more read, for the newest");
}

mod acts {
    use super::*;
    use mono_git::state::{HeadState, Op};

    use crate::views::repo::follow_act::{self, FollowMsg, STALE};
    use crate::widgets::menu::Item;

    fn git_out(s: &jobs::Session, dir: &Path, argv: &[&str]) -> String {
        let o = s.git.raw(dir, argv, Duration::from_secs(30)).unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    }

    fn reread(v: &mut RepoView) {
        let s = v.session.clone().unwrap();
        let w = v
            .session_state
            .follow
            .as_ref()
            .and_then(|f| f.watched.clone())
            .unwrap();
        for _ in 0..10 {
            let generation = w.handle.refresh(&s.git).unwrap().unwrap_or(0);
            let e = Event::RepoChanged {
                repo: w.handle.id(),
                generation,
            };
            if let Some(t) = v.follow_bus(&e) {
                settle(v, t);
            }
            if w.handle.latest().generation == generation_of(v) {
                return;
            }
        }
        panic!("the worktree never settled");
    }

    fn generation_of(v: &RepoView) -> u64 {
        v.session_state
            .follow
            .as_ref()
            .unwrap()
            .doc
            .as_ref()
            .unwrap()
            .generation
    }

    fn generation(v: &RepoView) -> u64 {
        v.session_state
            .follow
            .as_ref()
            .unwrap()
            .doc
            .as_ref()
            .unwrap()
            .generation
    }

    fn act(v: &mut RepoView, m: FollowMsg) {
        let t = v.update(Msg::Follow(m));
        settle(v, t);
        reread(v);
    }

    fn acts(v: &RepoView) -> &follow_act::Acts {
        &v.session_state.follow.as_ref().unwrap().act
    }

    fn shown(v: &RepoView) -> Vec<String> {
        let f = v.session_state.follow.as_ref().unwrap();
        texts(v.follow_changes(L, f), Size::new(360.0, 900.0))
    }

    fn followed() -> (
        tempfile::TempDir,
        RepoView,
        tokio::runtime::Runtime,
        PathBuf,
    ) {
        let (dir, s, wt) = worktree();
        let (mut v, rt) = view_with(RepoModel::default());
        v.session = Some(s);
        let _ = seat(&mut v, &wt);
        show(&mut v);
        (dir, v, rt, wt)
    }

    fn epoch(v: &RepoView) -> u64 {
        v.session_state.follow.as_ref().unwrap().epoch()
    }

    fn card(v: &RepoView) -> &RepoModel {
        &v.session_state.follow.as_ref().unwrap().model
    }

    fn send(v: &mut RepoView, m: model::Msg) {
        let t = v.update(Msg::FollowModel(epoch(v), m));
        settle(v, t);
        reread(v);
    }

    fn type_message(v: &mut RepoView, text: &str) {
        let e = epoch(v);
        for c in text.chars() {
            let a =
                iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Insert(c));
            let t = v.update(Msg::FollowEditor(e, a));
            settle(v, t);
        }
    }

    fn open_commit_menu(v: &mut RepoView) {
        let t = v.update(Msg::FollowModel(
            epoch(v),
            model::Msg::ChangesMenu {
                target: model::ChangesTarget::Commit,
                at: (0.0, 0.0),
            },
        ));
        settle(v, t);
    }

    fn commit_block(v: &RepoView) -> Option<&'static str> {
        let p = card(v).panel().unwrap();
        p.buttons
            .iter()
            .find(|b| b.op == Op::Commit)
            .unwrap()
            .blocked
    }

    #[test]
    fn the_worktree_stages_and_discards_on_its_rows() {
        let (_dir, mut v, _rt, wt) = followed();
        let s = v.session.clone().unwrap();
        let g = generation(&v);
        act(&mut v, FollowMsg::Stage(g, "b.txt".into()));
        assert_eq!(
            git_out(&s, &wt, &["diff", "--cached", "--name-only"]),
            "b.txt"
        );
        act(&mut v, FollowMsg::Stage(g, "a.txt".into()));
        assert_eq!(acts(&v).notice.as_deref(), Some(STALE), "an older snapshot");
        let g = generation(&v);
        act(&mut v, FollowMsg::Unstage(g, "b.txt".into()));
        assert_eq!(git_out(&s, &wt, &["diff", "--cached", "--name-only"]), "");
        let g = generation(&v);
        act(&mut v, FollowMsg::Discard(g, "a.txt".into()));
        assert!(
            shown(&v)
                .iter()
                .any(|t| t == "Discard the changes to a.txt?")
        );
        let g = generation(&v);
        act(&mut v, FollowMsg::DiscardYes(g));
        assert_eq!(
            git_out(&s, &wt, &["status", "--porcelain"]),
            "?? b.txt",
            "a.txt back"
        );
        let g = generation(&v);
        act(&mut v, FollowMsg::StageAll(g));
        assert_eq!(
            git_out(&s, &wt, &["diff", "--cached", "--name-only"]),
            "b.txt"
        );
    }

    #[test]
    fn the_worktree_commits_with_the_project_commit_card_on_its_branch() {
        let (_dir, mut v, _rt, wt) = followed();
        let s = v.session.clone().unwrap();
        git_out(&s, &wt, &["add", "b.txt"]);
        reread(&mut v);
        assert_eq!(commit_block(&v), Some("message is empty"));
        type_message(&mut v, "add b");
        assert_eq!(commit_block(&v), None);
        assert_eq!(v.model.message(), "", "the project's box is its own");
        let g = card(&v).latest();
        send(
            &mut v,
            model::Msg::Panel {
                generation: g,
                act: model::PanelAct::Op(Op::Commit),
            },
        );
        let subject = git_out(&s, &wt, &["log", "-1", "--format=%s %D"]);
        assert!(
            subject.starts_with("add b") && subject.contains(BRANCH),
            "{subject}"
        );
        assert_ne!(git_out(&s, &s.root, &["log", "-1", "--format=%s"]), "add b");
        assert_eq!(
            v.session_state
                .follow
                .as_ref()
                .unwrap()
                .message
                .text()
                .trim(),
            ""
        );
        assert_eq!(card(&v).message(), "", "the box empties");
    }

    #[test]
    fn the_worktree_commit_menu_is_the_project_menu_and_answers_the_worktree() {
        let (_dir, mut v, _rt, wt) = followed();
        let s = v.session.clone().unwrap();
        git_out(&s, &wt, &["add", "b.txt"]);
        reread(&mut v);
        type_message(&mut v, "add b");
        open_commit_menu(&mut v);
        let labels: Vec<String> = card(&v)
            .changes_menu_items()
            .unwrap()
            .into_iter()
            .map(|i| match i {
                Item::Act { label, .. } => label,
                _ => "-".to_owned(),
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Commit",
                "Commit & Push",
                "Commit, Push & Create MR",
                "-",
                "Amend"
            ]
        );
        assert!(
            v.model.changes.changes_menu.is_none(),
            "the project's menu stays shut"
        );
        let mut ui = simulator(v.changes_menu_view(L).unwrap());
        ui.click("Commit & Push").unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        let e = epoch(&v);
        assert!(
            matches!(
                &sent[..],
                [Msg::FollowModel(at, model::Msg::ChangesPick(model::ChangesAct::CommitPush))] if *at == e
            ),
            "{sent:?}"
        );
    }

    #[test]
    fn commit_push_and_mr_commits_in_the_worktree_then_pushes_from_it() {
        let (_dir, mut v, _rt, wt) = followed();
        let s = v.session.clone().unwrap();
        git_out(&s, &wt, &["add", "b.txt"]);
        reread(&mut v);
        type_message(&mut v, "add b");
        open_commit_menu(&mut v);
        send(
            &mut v,
            model::Msg::ChangesPick(model::ChangesAct::CommitPushMr),
        );
        reread(&mut v);
        assert_eq!(git_out(&s, &wt, &["log", "-1", "--format=%s"]), "add b");
        assert_eq!(
            git_out(&s, &wt, &["status", "--porcelain"]),
            "M a.txt",
            "only the staged file was committed; the output is trimmed"
        );
        assert!(
            !card(&v).errors.is_empty(),
            "no remote here: the push and the merge request fail out loud"
        );
        assert!(card(&v).mr_link().is_none());
        assert!(v.model.errors.is_empty(), "the project's card saw nothing");
    }

    #[test]
    fn the_card_follows_the_worktree_when_its_branch_changes() {
        let (_dir, mut v, _rt, wt) = followed();
        let s = v.session.clone().unwrap();
        let head = |v: &RepoView| card(v).snapshot.as_ref().map(|s| s.head.clone());
        assert_eq!(
            head(&v),
            Some(HeadState::OnBranch {
                name: BRANCH.into()
            })
        );
        git_out(&s, &wt, &["switch", "-q", "-c", "feat-y"]);
        reread(&mut v);
        assert_eq!(
            head(&v),
            Some(HeadState::OnBranch {
                name: "feat-y".into()
            })
        );
    }

    #[test]
    fn the_worktree_sparkle_asks_its_own_session_and_answers_its_own_card() {
        let (_dir, mut v, _rt, wt) = followed();
        let s = v.session.clone().unwrap();
        git_out(&s, &wt, &["add", "b.txt"]);
        reread(&mut v);
        let mut ui = simulator(v.follow_changes(L, v.session_state.follow.as_ref().unwrap()));
        ui.click(crate::testing::ph(Ui::Sparkle).as_str()).unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        let e = epoch(&v);
        assert!(
            matches!(
                &sent[..],
                [Msg::FollowModel(at, model::Msg::Generate(model::Generate::Commit))] if *at == e
            ),
            "{sent:?}"
        );
        send(&mut v, model::Msg::Generate(model::Generate::Commit));
        let note = card(&v).commit.generate_note(model::Generate::Commit);
        assert!(
            note.is_some_and(|n| n.starts_with("No session to ask")),
            "{note:?}"
        );
        assert_eq!(v.model.commit.generate_note(model::Generate::Commit), None);
    }

    #[test]
    fn escape_closes_the_worktree_card_menu_through_the_project_handler() {
        let (_dir, mut v, _rt, _wt) = followed();
        open_commit_menu(&mut v);
        assert!(card(&v).changes.changes_menu.is_some());
        let t = v.apply(model::Msg::Escape);
        settle(&mut v, t);
        assert!(card(&v).changes.changes_menu.is_none());
        assert!(v.changes_menu_view(L).is_none());
    }

    #[test]
    fn a_reply_for_an_earlier_follow_is_dropped() {
        let (_dir, mut v, _rt, _wt) = followed();
        let e = epoch(&v);
        let t = v.update(Msg::FollowModel(
            e + 1,
            model::Msg::ChangesMenu {
                target: model::ChangesTarget::Commit,
                at: (0.0, 0.0),
            },
        ));
        settle(&mut v, t);
        assert!(card(&v).changes.changes_menu.is_none());
    }

    #[test]
    fn a_refresh_with_nothing_new_is_the_same_state() {
        let a = model::fixtures::snap();
        let mut b = a.clone();
        b.generation += 5;
        assert!(follow_act::same_state(&a, &b));
        b.untracked.push("new.txt".into());
        assert!(!follow_act::same_state(&a, &b));
    }

    #[test]
    fn change_rows_carry_their_actions() {
        use model::{Group, Section};
        let file = |section| TreeId::File {
            section,
            path: "a.txt".into(),
            marker: "M",
            note: None,
        };
        let has = |id: &TreeId| follow_act::row_actions(L, id, 1).is_some();
        assert!(has(&file(Section::Staged)) && has(&file(Section::Unstaged)));
        assert!(has(&TreeId::Section(Group::Changes)));
        assert!(!has(&file(Section::Conflicted)));
        assert!(!has(&TreeId::Dir(Group::Changes, "src".into())));
        let el = follow_act::row_actions(L, &file(Section::Untracked), 4).unwrap();
        let mut ui = simulator(el);
        ui.click(crate::testing::ph(Ui::Plus).as_str()).unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        assert!(matches!(&sent[..], [Msg::Follow(FollowMsg::Stage(4, p))] if p == "a.txt"));
    }
}

fn hit_paths(v: &RepoView) -> Vec<String> {
    let done = v.model.search_live();
    done.map(|d| d.out.results.files.iter().map(|f| f.path.clone()).collect())
        .unwrap_or_default()
}

fn search_for(v: &mut RepoView, text: &str) {
    use model::{SearchField, SearchMsg};
    let t = v.update(Msg::Model(model::Msg::Search(SearchMsg::Open)));
    settle(v, t);
    let field = SearchMsg::Field(SearchField::Query, text.into());
    let t = v.update(Msg::Model(model::Msg::Search(field)));
    settle(v, t);
    let t = v.update(Msg::Model(model::Msg::Search(SearchMsg::Submit)));
    settle(v, t);
}

#[test]
fn search_and_the_finder_cover_the_followed_worktree_hidden_files_included() {
    let (_dir, s, wt) = worktree();
    crate::testing::put(wt.join(".env.example"), "needle=1\n");
    std::fs::create_dir_all(wt.join(".hid")).unwrap();
    crate::testing::put(wt.join(".hid/f"), "needle\n");
    crate::testing::put(wt.join(".gitignore"), "skip.txt\n");
    crate::testing::put(wt.join("skip.txt"), "needle\n");
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    let (tab, _) = seat(&mut v, &wt);
    show(&mut v);
    assert!(v.session_state.follow.is_some(), "followed");
    search_for(&mut v, "needle");
    assert!(
        v.session_state.follow.is_some(),
        "the Search tab keeps the follow"
    );
    let prefix = ".monochrome-worktrees/0a0b0c0d/";
    let want = [".env.example", ".hid/f"].map(|p| format!("{prefix}{p}"));
    let got = hit_paths(&v);
    for p in &want {
        assert!(got.contains(p), "{p}: {got:?}");
    }
    assert!(
        !got.iter().any(|p| p.ends_with("skip.txt")),
        "ignored: {got:?}"
    );
    let t = v.update(Msg::Model(model::Msg::Finder(model::FinderMsg::Open)));
    settle(&mut v, t);
    let finder = v.model.finding.finder().expect("open");
    let listed: Vec<String> = (0..finder.rows())
        .filter_map(|ix| finder.path(ix))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert!(listed.contains(&want[0]), "{listed:?}");
    v.model.tabs.open(Tab::History);
    let t = v.update(Msg::Model(model::Msg::FocusTab(Tab::History)));
    settle(&mut v, t);
    let t = v.update(Msg::Model(model::Msg::FocusTab(Tab::Search)));
    settle(&mut v, t);
    assert!(v.session_state.follow.is_none());
    let _ = tab;
    search_for(&mut v, "needle");
    assert!(
        !hit_paths(&v).iter().any(|p| p.starts_with(prefix)),
        "{:?}",
        hit_paths(&v)
    );
    let late = vec![PathBuf::from(&want[0])];
    let g = v.model.latest();
    let listed = model::SearchMsg::Listed(g, Ok(Arc::new(late)));
    let old = Msg::Scoped(v.search_stamp - 1, Box::new(model::Msg::Search(listed)));
    let t = v.update(old);
    settle(&mut v, t);
    let files = v.model.search.files.get().cloned().unwrap_or_default();
    assert!(!files.iter().any(|f| f.starts_with(prefix)), "{files:?}");
    let s = v.session.clone().unwrap();
    let away = jobs::list_files_in(&s, Some(Path::new("/elsewhere")));
    assert!(away.unwrap_err().contains("outside the project"));
}

#[test]
fn explorer_opens_worktree_files_in_the_editor_with_the_sessions_changes() {
    let (_dir, s, wt) = worktree();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        s.root.clone(),
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = loaded();
    v.session = Some(s);
    let _ = seat(&mut v, &wt);
    show(&mut v);
    let _ = v.apply(model::Msg::Workspace(model::WorkspaceTab::Explorer));
    let open = |v: &mut RepoView, name: &str| {
        let f = v.session_state.follow.as_ref().unwrap();
        let mut ui = simulator(v.follow_files(L, f));
        ui.click(name).unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        assert!(
            matches!(&sent[..], [Msg::FollowOpen(p)] if p == name),
            "{sent:?}"
        );
        for m in sent {
            let t = v.update(m);
            settle(v, t);
        }
        format!(".monochrome-worktrees/0a0b0c0d/{name}")
    };
    let readme = open(&mut v, "README.md");
    assert_eq!(v.model.tabs.active(), Some(&Tab::File(readme.clone())));
    assert!(
        v.session_state.follow.is_some(),
        "the panel stays on the worktree"
    );
    let m = v
        .model
        .editors
        .model(&readme)
        .expect("opened in the editor");
    assert!(m.hunks().is_empty(), "an untouched file shows no change");
    let edited = open(&mut v, "a.txt");
    let m = v
        .model
        .editors
        .model(&edited)
        .expect("opened in the editor");
    assert!(!m.hunks().is_empty(), "the session's edit is marked");
    assert!(v.session_state.follow.is_some());
}

fn run_state(v: &mut RepoView, tab: TabId, state: crate::views::session::model::RunState) {
    use crate::views::session::model::Kind;
    let t = v.session_page.model.tabs.iter_mut().find(|t| t.id == tab);
    let Some(Kind::Agent(a)) = t.map(|t| &mut t.kind) else {
        panic!("not an agent tab");
    };
    a.state = state;
}

#[test]
fn the_rail_counts_the_running_sessions_branch_or_says_parallel() {
    use crate::views::projects::Counter;
    use crate::views::session::model::RunState;
    let (_dir, s, wt) = worktree();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    let main = v.model.dirty_lines().map(Counter::lines);
    let (one, _) = seat(&mut v, &wt);
    run_state(&mut v, one, RunState::Done(true));
    assert_eq!(v.rail_counter(), main, "nothing runs: the main checkout");
    run_state(&mut v, one, RunState::Running);
    let t = v.count_lines(one);
    settle(&mut v, t);
    let branch = Counter::lines((2, 3));
    assert_eq!(
        v.rail_counter(),
        Some(branch),
        "a.txt +1 -3 against the fork point, untracked b.txt +1"
    );
    let (two, _) = seat(&mut v, &wt);
    run_state(&mut v, two, RunState::Starting);
    let both = v.rail_counter().expect("a note even when main is clean");
    assert!(both.parallel, "two run at once");
    let lines = main.map_or((0, 0), |m| (m.added, m.removed));
    assert_eq!((both.added, both.removed), lines, "the main checkout's");
}

#[test]
fn a_tool_result_recounts_the_sessions_lines_once_at_a_time() {
    use crate::views::session::agent::Out;
    use crate::views::session::model::RunState;
    use mono_agents::harness::SessionEvent;
    let (_dir, s, wt) = worktree();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    let (tab, _) = seat(&mut v, &wt);
    run_state(&mut v, tab, RunState::Running);
    let result = SessionEvent::ToolResult {
        id: "t".into(),
        content: String::new(),
        is_error: false,
    };
    let msg = session::Msg::Agent(tab, 0, 1, std::time::Instant::now(), Out::Event(result));
    let first = v.update(Msg::Session(msg.clone()));
    let again = v.update(Msg::Session(msg));
    assert_eq!(
        v.session_state.lines_reading.get(&tab),
        Some(&true),
        "one read, one owed"
    );
    crate::testing::put(wt.join("c.txt"), "x\ny\n");
    settle(&mut v, first);
    settle(&mut v, again);
    assert!(v.session_state.lines_reading.is_empty());
    let c = v.rail_counter().unwrap();
    assert_eq!((c.added, c.removed), (4, 3), "the owed read saw c.txt");
}

#[test]
fn changes_list_what_the_session_committed_and_open_the_review_there() {
    let (_dir, s, wt) = worktree();
    let git = s.git.clone();
    crate::testing::put(wt.join("d.txt"), "done\n");
    crate::testing::put(wt.join("src/lib.rs"), "pub fn g() {}\n");
    let wait = Duration::from_secs(30);
    git.raw(&wt, &["add", "d.txt", "src/lib.rs"], wait).unwrap();
    git.raw(&wt, &["commit", "-q", "-m", "work"], wait).unwrap();
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    let (tab, _) = seat(&mut v, &wt);
    show(&mut v);
    let f = v.session_state.follow.as_ref().unwrap();
    let doc = f.doc.as_ref().unwrap();
    assert!(
        !doc.tree.rows.iter().any(|r| r.label == "d.txt"),
        "committed, not in the open changes"
    );
    let done: Vec<&str> = doc.committed.iter().map(|r| r.label.as_str()).collect();
    assert!(
        done.contains(&COMMITTED) && done.contains(&"d.txt") && done.contains(&"lib.rs"),
        "{done:?}"
    );
    let seen = texts(v.follow_changes(L, f), Size::new(320.0, 800.0));
    for t in ["b.txt", COMMITTED, "d.txt", "lib.rs"] {
        assert!(seen.iter().any(|s| s == t), "{t}: {seen:?}");
    }
    let mut ui = simulator(v.follow_changes(L, f));
    ui.click("d.txt").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(&sent[..], [Msg::FollowReview(t, p)] if *t == tab && p == "d.txt"),
        "{sent:?}"
    );
}

#[test]
fn pushed_commits_leave_the_committed_block() {
    let (dir, s, wt) = worktree();
    let git = s.git.clone();
    let wait = Duration::from_secs(30);
    let bare = dir.path().join("origin.git");
    let url = bare.to_str().unwrap();
    git.raw(dir.path(), &["init", "-q", "--bare", url], wait)
        .unwrap();
    git.raw(&wt, &["remote", "add", "origin", url], wait)
        .unwrap();
    git.raw(&wt, &["push", "-q", "origin", "main"], wait)
        .unwrap();
    crate::testing::put(wt.join("d.txt"), "done\n");
    git.raw(&wt, &["add", "d.txt"], wait).unwrap();
    git.raw(&wt, &["commit", "-q", "-m", "work"], wait).unwrap();
    let doc = |generation| {
        let snap = Arc::new(mono_git::snapshot::snapshot(&git, &wt, generation).unwrap());
        read(&git, &wt, &snap, (&BTreeSet::new(), "main"), generation).unwrap()
    };
    let before = doc(1).committed_changes;
    assert_eq!(before.len(), 1, "unpushed: since origin/main, {before:?}");
    git.raw(&wt, &["push", "-q", "-u", "origin", BRANCH], wait)
        .unwrap();
    let after = doc(2).committed_changes;
    assert!(after.is_empty(), "pushed to its upstream: {after:?}");
}

#[test]
fn the_session_files_box_what_its_branch_committed_and_ring_their_folder() {
    let (_dir, s, wt) = worktree();
    let git = s.git.clone();
    crate::testing::put(wt.join("d.txt"), "done\n");
    crate::testing::put(wt.join("src/lib.rs"), "pub fn g() {}\n");
    let wait = Duration::from_secs(30);
    git.raw(&wt, &["add", "d.txt", "src/lib.rs"], wait).unwrap();
    git.raw(&wt, &["commit", "-q", "-m", "work"], wait).unwrap();
    let w = jobs::watch(&s, &wt).unwrap();
    let snap = w.handle.latest();
    let doc = read(&s.git, &wt, &snap, (&BTreeSet::new(), "main"), 3).unwrap();
    let marks = &doc.committed_marks;
    let id = |p: &str| doc.files.row(p).map(|r| r.id.clone()).unwrap();
    assert_eq!(committed_letter(&id("d.txt"), marks), Some(Mark::Added));
    assert_eq!(committed_letter(&id("b.txt"), marks), None, "not committed");
    assert!(has_ring(&id("src"), marks));
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    seat(&mut v, &wt);
    show(&mut v);
    let f = v.session_state.follow.as_ref().unwrap();
    let shown = &f.doc.as_ref().unwrap().committed_marks;
    assert!(
        shown.contains_key("d.txt") && shown.contains_key("src/lib.rs"),
        "{shown:?}"
    );
}

#[test]
fn a_folder_in_the_session_changes_folds_on_a_click_and_only_in_its_block() {
    let (_dir, s, wt) = worktree();
    let git = s.git.clone();
    crate::testing::put(wt.join("src/lib.rs"), "pub fn g() {}\n");
    std::fs::create_dir_all(wt.join("docs")).unwrap();
    crate::testing::put(wt.join("docs/notes.txt"), "done\n");
    let wait = Duration::from_secs(30);
    git.raw(&wt, &["add", "src/lib.rs", "docs/notes.txt"], wait)
        .unwrap();
    git.raw(&wt, &["commit", "-q", "-m", "work"], wait).unwrap();
    crate::testing::put(wt.join("src/lib.rs"), "pub fn h() {}\n");
    let (mut v, _rt) = view_with(loaded());
    v.session = Some(s);
    seat(&mut v, &wt);
    show(&mut v);
    let labels = |v: &RepoView| {
        let d = v
            .session_state
            .follow
            .as_ref()
            .unwrap()
            .doc
            .clone()
            .unwrap();
        let open: Vec<String> = d.tree.rows.iter().map(|r| r.label.clone()).collect();
        let done: Vec<String> = d.committed.iter().map(|r| r.label.clone()).collect();
        (open, done)
    };
    let (open, done) = labels(&v);
    assert!(open.contains(&"lib.rs".to_owned()), "{open:?}");
    assert!(done.contains(&"notes.txt".to_owned()), "{done:?}");
    let f = v.session_state.follow.as_ref().unwrap();
    let mut ui = simulator(v.follow_changes(L, f));
    let sent: Vec<Msg> = {
        let rows = &f.doc.as_ref().unwrap().committed;
        assert!(
            rows.iter()
                .any(|r| r.label == "docs" && matches!(r.id, TreeId::Dir(..)))
        );
        ui.click("docs").unwrap();
        ui.into_messages().collect()
    };
    let fold = sent
        .into_iter()
        .rev()
        .find(|m| matches!(m, Msg::FollowFold(Fold::Done, _)))
        .expect("a click on a committed folder folds it");
    let _ = v.update(fold);
    let (open, done) = labels(&v);
    assert!(!done.contains(&"notes.txt".to_owned()), "folded: {done:?}");
    assert!(
        done.contains(&"lib.rs".to_owned()),
        "only that folder: {done:?}"
    );
    assert!(
        open.contains(&"lib.rs".to_owned()),
        "the open changes keep theirs: {open:?}"
    );
    let t = v.follow_lag();
    settle(&mut v, t);
    let (_, done) = labels(&v);
    assert!(
        !done.contains(&"notes.txt".to_owned()),
        "a fresh read keeps the fold: {done:?}"
    );
}

fn stored(id: SessionId, wt: &Path) -> crate::views::repo::start::Stored {
    crate::views::repo::start::Stored {
        listed: mono_core::store::sessions::Listed {
            id,
            model: "opus".into(),
            title: Some("Work on this Linear issue".into()),
            branch: Some(BRANCH.into()),
            profile: None,
            started_at: time::OffsetDateTime::UNIX_EPOCH,
            ended_at: Some(time::OffsetDateTime::UNIX_EPOCH),
            worktree: Some(wt.to_owned()),
            removed_worktree: None,
            synced_tip: None,
            synced_head: None,
            interrupted: false,
            name: None,
            archived: false,
        },
        about: crate::views::repo::start::RowAbout::default(),
        age: "2 h ago".into(),
        audited: None,
        worktree: Some(wt.display().to_string()),
        kept: None,
    }
}

#[test]
fn a_session_opened_from_the_list_shows_its_own_folder_after_it_committed() {
    let (_dir, s, wt) = worktree();
    let mut s = s;
    let root = s.root.clone();
    let row = mono_core::domain::Repo {
        id: mono_core::domain::RepoId::new(),
        path: root.clone(),
        name: "repo".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    Arc::get_mut(&mut s).expect("one owner").repo_row = Some(row);
    let wait = Duration::from_secs(30);
    crate::testing::put(wt.join("d.txt"), "done\n");
    s.git.raw(&wt, &["add", "d.txt"], wait).unwrap();
    s.git
        .raw(&wt, &["commit", "-q", "-m", "work"], wait)
        .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        root,
        None,
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = loaded();
    v.session = Some(s);
    let id = SessionId::new();
    std::sync::Arc::make_mut(&mut v.start.loaded).stored = vec![stored(id, &wt)];
    let replayed = Ok(Arc::new(Vec::new()));
    let t = v.update(Msg::Start(crate::views::repo::start::Msg::Replayed(
        id,
        "Work on this Linear issue".into(),
        replayed,
    )));
    settle(&mut v, t);
    show(&mut v);
    let tab = v.session_page.model.tab_of(id).expect("opened");
    let target = v.follow_target().expect("the session's folder, not main");
    assert_eq!((target.tab, target.path), (tab, wt.clone()));
    let f = v.session_state.follow.as_ref().expect("followed");
    let doc = f.doc.as_ref().expect("read");
    assert_eq!(doc.head, BRANCH);
    assert!(
        doc.committed.iter().any(|r| r.label == "d.txt"),
        "the committed work is listed"
    );
    assert!(
        doc.files.row("d.txt").is_some(),
        "Explorer lists the session's files"
    );
    let t = v.update(Msg::FollowOpen("d.txt".into()));
    settle(&mut v, t);
    let rel = ".monochrome-worktrees/0a0b0c0d/d.txt";
    let m = v.model.editors.model(rel).expect("opened in the editor");
    assert!(
        m.hunks().is_empty() && !m.committed_hunks().is_empty(),
        "the committed file shows as the session's committed change"
    );
    let t = v.update(Msg::Session(session::Msg::Close(tab)));
    settle(&mut v, t);
    assert!(wt.is_dir(), "closing a reopened session keeps its folder");
}

#[test]
fn the_terminal_goes_to_the_sessions_folder_and_back() {
    use crate::views::session::model::Focus;
    let (_dir, s, wt) = worktree();
    let root = s.root.clone();
    let (v, _rt) = view_with(loaded());
    let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
    let env = crate::views::session::SessionEnv::default();
    let mut v = v.with_sessions(Arc::new(fake), env);
    v.session = Some(s);
    let _ = seat(&mut v, &wt);
    let t = v.toggle_terminal();
    settle(&mut v, t);
    let shell = |v: &RepoView| {
        let at = v.term_page.model.active.expect("a shell");
        v.session_state.term_dirs.get(&at).cloned()
    };
    assert_eq!(shell(&v), Some(root), "the project's folder");
    let first = v.term_page.model.active;
    v.term_page.model.set_focus(Focus::None);
    show(&mut v);
    assert_eq!(shell(&v), Some(wt.clone()), "the session's folder");
    assert_eq!(v.term_page.model.tabs.len(), 2);
    assert_eq!(v.term_page.model.focus, Focus::None, "no keys taken");
    let typing = v.term_page.model.active.unwrap();
    v.term_page.model.set_focus(Focus::Terminal(typing));
    let back = v.update(Msg::Model(model::Msg::CloseTab(Tab::Session)));
    settle(&mut v, back);
    assert_eq!(v.term_page.model.active, first, "the project's shell again");
    assert_eq!(
        v.term_page.model.focus,
        Focus::Terminal(first.unwrap()),
        "the keys go with the shown shell"
    );
    show(&mut v);
    assert_eq!(
        v.term_page.model.tabs.len(),
        2,
        "the session's shell reused"
    );
    assert_eq!(shell(&v), Some(wt));
}

#[test]
fn the_terminal_keeps_the_keys_in_the_split_pane_it_followed_to() {
    use crate::views::session::model::Focus;
    let (_dir, s, wt) = worktree();
    let (v, _rt) = view_with(loaded());
    let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
    let env = crate::views::session::SessionEnv::default();
    let mut v = v.with_sessions(Arc::new(fake), env);
    v.session = Some(s);
    let _ = seat(&mut v, &wt);
    let t = v.toggle_terminal();
    settle(&mut v, t);
    let root_shell = v.term_page.model.active.expect("a shell");
    v.term_page.model.set_focus(Focus::None);
    show(&mut v);
    let wt_shell = v.term_page.model.active.expect("the session's shell");
    assert_ne!(root_shell, wt_shell);
    let page = &mut v.term_page.model;
    page.split = Some((mono_core::layout::splits::Axis::Row, root_shell));
    page.set_focus(Focus::Terminal(root_shell));
    assert!(page.second, "the keys are in the split pane");
    let back = v.update(Msg::Model(model::Msg::CloseTab(Tab::Session)));
    settle(&mut v, back);
    let page = &v.term_page.model;
    assert_eq!(
        page.focus,
        Focus::Terminal(root_shell),
        "the keys stay with the project's shell"
    );
    assert!(page.second, "in the split pane");
}
