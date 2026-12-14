use crate::wiring::Trust;
use std::collections::HashMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use mono_core::domain::{Repo, RepoId, Skill, SkillId, SkillSource, WorkstreamId};
use mono_core::line_diff::{DiffLine, LineKind};
use mono_core::store::skill_review::{self, Proposal, Review};
use mono_core::store::{Store, repos, skills as store_skills};
use time::macros::datetime;

use super::model::{Effect, Msg as M, Op, SkillRow, SkillsDoc, SourceRow, Status};
use super::view::{Line, body_look, lines, op_label, stacked, status_tone};
use super::*;
use crate::testing::{drain, isolated_git, put};
use crate::theme;

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

fn same(text: &str) -> DiffLine {
    DiffLine {
        kind: LineKind::Same,
        text: text.into(),
    }
}

fn row(name: &str, status: Status) -> SkillRow {
    SkillRow {
        id: SkillId::new(),
        name: name.into(),
        status,
        proposal: false,
        workstreams: vec!["ENG-1-deploy".into()],
        materialised: false,
        regenerated: "2026-10-30 14:02".into(),
        sources: vec![SourceRow {
            path: "ci.yml".into(),
            blob: "abcdef12".into(),
            changed: status == Status::Stale,
        }],
        lines: vec![same("# Deploy"), same("run the pipeline")],
        seen: "# Deploy\nrun the pipeline\n".into(),
        mark: crate::views::share::Mark::default(),
    }
}

fn doc(repo: RepoId, rows: Vec<SkillRow>) -> Arc<SkillsDoc> {
    Arc::new(SkillsDoc { repo, rows })
}

fn shown(rows: Vec<SkillRow>) -> (SkillsView, tokio::runtime::Runtime, RepoId) {
    let (pool, rt) = pool();
    let mut v = SkillsView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let fx = v.model.update(M::Opened);
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 1,
            repo
        }]
    );
    let _ = v.apply(M::Loaded {
        generation: 1,
        repo,
        result: Ok(doc(repo, rows)),
    });
    (v, rt, repo)
}

fn sees(v: &SkillsView, text: &str) -> bool {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.find(text).is_ok()
}

fn messages(v: &SkillsView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    act(&mut ui);
    ui.into_messages().collect()
}

#[test]
fn status_follows_the_flag_and_the_review() {
    assert_eq!(Status::of(false, false), Status::Current);
    assert_eq!(Status::of(true, false), Status::Stale);
    assert_eq!(Status::of(false, true), Status::Proposed);
    assert_eq!(Status::of(true, true), Status::Proposed);
    assert_eq!(
        [Status::Proposed, Status::Stale, Status::Current].map(Status::word),
        ["proposed", "stale", "current"]
    );
    assert_eq!(status_tone(Look::DEFAULT, Status::Stale), theme::MODIFIED);
    assert_eq!(status_tone(Look::DEFAULT, Status::Proposed), theme::ADDED);
    assert_eq!(
        status_tone(Look::DEFAULT, Status::Current),
        theme::TEXT_MUTED
    );
}

#[test]
fn ops_depend_on_the_review_state() {
    let mut r = row("deploy", Status::Current);
    assert_eq!(r.ops(), [Op::Materialise, Op::Share, Op::Delete]);
    r.materialised = true;
    assert_eq!(r.ops(), [Op::Share, Op::Delete]);
    r.status = Status::Stale;
    assert_eq!(r.ops(), [Op::Review, Op::Regenerate, Op::Share, Op::Delete]);
    r.workstreams.clear();
    assert_eq!(
        r.ops(),
        [Op::Review, Op::Share, Op::Delete],
        "nothing to rebuild from"
    );
    r.proposal = true;
    assert_eq!(r.ops(), [Op::Accept, Op::Reject]);
    r.proposal = false;
    r.status = Status::Proposed;
    assert!(r.pending());
    assert_eq!(r.ops(), [Op::Accept, Op::Reject]);
    assert_eq!(op_label(Op::Delete, true), "Delete? Press again");
    assert_eq!(op_label(Op::Review, true), "Mark reviewed");
}

#[test]
fn meta_names_status_workstreams_file_and_time() {
    let mut r = row("deploy", Status::Stale);
    assert_eq!(
        r.meta(),
        [
            "stale",
            "ENG-1-deploy",
            "not materialised",
            "regenerated 2026-10-30 14:02"
        ]
    );
    r.proposal = true;
    r.workstreams.clear();
    r.materialised = true;
    r.regenerated.clear();
    assert_eq!(
        r.meta(),
        ["stale", "proposal waits", "no workstream", "materialised"]
    );
}

#[test]
fn detail_lines_are_sources_workstreams_then_body_or_proposal() {
    let mut r = row("deploy", Status::Current);
    let got = lines(&r);
    assert_eq!(got[0], Line::Section("Sources"));
    assert!(matches!(got[1], Line::Source(s) if s.path == "ci.yml"));
    assert_eq!(got[2], Line::Section("Workstreams"));
    assert_eq!(got[3], Line::Branch("ENG-1-deploy"));
    assert_eq!(got[4], Line::Section("Body"));
    assert!(matches!(got[5], Line::Body(_, false)));
    r.proposal = true;
    r.sources.clear();
    r.workstreams.clear();
    r.lines.clear();
    assert_eq!(
        lines(&r),
        [
            Line::Section("Sources"),
            Line::Faint("none"),
            Line::Section("Workstreams"),
            Line::Faint("none"),
            Line::Section("Proposal"),
            Line::Faint("empty"),
        ]
    );
}

#[test]
fn body_lines_are_marked_only_in_a_diff() {
    let add = DiffLine {
        kind: LineKind::Added,
        text: "x".into(),
    };
    let gone = DiffLine {
        kind: LineKind::Removed,
        text: "x".into(),
    };
    assert_eq!(body_look(Look::DEFAULT, &add, true), ("+ ", theme::ADDED));
    assert_eq!(
        body_look(Look::DEFAULT, &gone, true),
        ("- ", theme::REMOVED)
    );
    assert_eq!(
        body_look(Look::DEFAULT, &same("x"), true),
        ("  ", theme::TEXT)
    );
    assert_eq!(body_look(Look::DEFAULT, &add, false), ("", theme::TEXT));
}

#[test]
fn the_page_says_what_it_waits_for() {
    let (pool, _rt) = pool();
    let mut v = SkillsView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    assert!(sees(&v, "No projects yet."));
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    assert!(sees(&v, "reading skills…"));
    assert!(sees(&v, "acme"));
    let _ = v.model.update(M::Opened);
    let _ = v.apply(M::Loaded {
        generation: 1,
        repo,
        result: Ok(doc(repo, vec![])),
    });
    assert!(sees(
        &v,
        "No skills yet. Make one from a merged workstream on the Board."
    ));
    assert!(sees(&v, "0 skills"));
}

#[test]
fn a_failed_read_says_why_only_for_the_newest_read() {
    let (mut v, _rt, repo) = shown(vec![]);
    let _ = v.model.update(M::Reload);
    let _ = v.model.update(M::Loaded {
        generation: 1,
        repo,
        result: Err("old".into()),
    });
    assert_eq!(v.model.notice, None);
    let _ = v.model.update(M::Loaded {
        generation: 2,
        repo,
        result: Err("the project is gone".into()),
    });
    assert_eq!(v.model.notice.as_ref().unwrap().text, "the project is gone");
    let _ = v.model.update(M::Dismiss);
    assert_eq!(v.model.notice, None);
}

#[test]
fn a_row_press_selects_and_the_detail_shows_body_and_actions() {
    let r = row("deploy", Status::Current);
    let id = r.id;
    let (mut v, _rt, _) = shown(vec![r]);
    assert!(sees(&v, "Select a skill to see its body and sources."));
    assert!(sees(&v, "current"));
    let msgs = messages(&v, |ui| {
        ui.click("deploy").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::Select(s))] if *s == id));
    for m in msgs {
        let _ = v.update(m);
    }
    for text in [
        "# Deploy",
        "run the pipeline",
        "ci.yml",
        "abcdef12",
        "ENG-1-deploy",
        "Materialise",
        "Delete",
        "Body",
    ] {
        assert!(sees(&v, text), "{text}");
    }
}

#[test]
fn a_stale_source_is_marked_changed() {
    let r = row("deploy", Status::Stale);
    let id = r.id;
    let (mut v, _rt, _) = shown(vec![r]);
    let _ = v.apply(M::Select(id));
    assert!(sees(&v, "changed · abcdef12"));
    assert!(sees(&v, "Mark reviewed"));
    assert!(sees(&v, "Regenerate"));
}

#[test]
fn a_proposal_draws_as_a_diff_with_accept_and_reject() {
    let mut r = row("deploy", Status::Stale);
    r.proposal = true;
    r.lines = vec![
        same("# Deploy"),
        DiffLine {
            kind: LineKind::Removed,
            text: "old step".into(),
        },
        DiffLine {
            kind: LineKind::Added,
            text: "new step".into(),
        },
    ];
    let id = r.id;
    let (mut v, _rt, _) = shown(vec![r]);
    let _ = v.apply(M::Select(id));
    for text in ["Proposal", "- old step", "+ new step", "  # Deploy"] {
        assert!(sees(&v, text), "{text}");
    }
    let msgs = messages(&v, |ui| {
        ui.click("Accept").unwrap();
    });
    assert!(matches!(
        msgs.as_slice(),
        [Msg::Model(M::Act {
            generation: 1,
            op: Op::Accept,
            ..
        })]
    ));
    let fx = v.model.update(M::Act {
        generation: 1,
        id,
        op: Op::Accept,
    });
    assert!(matches!(
        fx.as_slice(),
        [Effect::Run { op: Op::Accept, .. }]
    ));
    assert!(v.model.busy);
    let again = v.model.update(M::Act {
        generation: 1,
        id,
        op: Op::Reject,
    });
    assert!(again.is_empty(), "one op at a time");
    let fx = v.model.update(M::Done(Ok("accepted".into())));
    assert!(!v.model.busy);
    assert_eq!(v.model.notice.as_ref().unwrap().text, "accepted");
    assert!(matches!(
        fx.as_slice(),
        [Effect::Load { generation: 2, .. }]
    ));
}

#[test]
fn a_press_on_an_older_read_is_refused_and_reads_again() {
    let r = row("deploy", Status::Current);
    let id = r.id;
    let (mut v, _rt, repo) = shown(vec![r]);
    let _ = v.model.update(M::Reload);
    let fx = v.model.update(M::Act {
        generation: 1,
        id,
        op: Op::Materialise,
    });
    assert_eq!(v.model.notice.as_ref().unwrap().text, model::STALE);
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 3,
            repo
        }]
    );
    let off = v.model.update(M::Act {
        generation: 3,
        id: SkillId::new(),
        op: Op::Delete,
    });
    assert!(
        matches!(off.as_slice(), [Effect::Load { .. }]),
        "no doc yet"
    );
}

#[test]
fn delete_asks_with_a_second_press_and_an_unoffered_op_is_dropped() {
    let r = row("deploy", Status::Current);
    let id = r.id;
    let (mut v, _rt, repo) = shown(vec![r]);
    let act = |op| M::Act {
        generation: 1,
        id,
        op,
    };
    assert!(v.model.update(act(Op::Accept)).is_empty(), "not offered");
    assert!(v.model.update(act(Op::Delete)).is_empty());
    assert_eq!(v.model.confirm, Some(id));
    let _ = v.apply(M::Select(id));
    assert!(sees(&v, "Delete? Press again"));
    assert_eq!(
        v.model.update(act(Op::Delete)),
        vec![Effect::Run {
            repo,
            id,
            op: Op::Delete,
            seen: "# Deploy\nrun the pipeline\n".into(),
        }]
    );
    assert_eq!(v.model.confirm, None);
}

#[test]
fn stale_events_read_the_shown_repo_again() {
    let (mut v, _rt, repo) = shown(vec![]);
    assert!(v.model.update(M::Stale(RepoId::new())).is_empty());
    assert_eq!(
        v.model.update(M::Stale(repo)),
        vec![Effect::Load {
            generation: 2,
            repo
        }]
    );
    let other = RepoId::new();
    let skill = SkillId::new();
    let fx = v.model.update(M::Show { repo: other, skill });
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 3,
            repo: other
        }]
    );
    assert_eq!(
        (v.model.repo(), v.model.selected),
        (Some(other), Some(skill))
    );
    let _ = v.model.update(M::Loaded {
        generation: 3,
        repo,
        result: Ok(doc(repo, vec![])),
    });
    assert!(
        v.model.doc.get().is_none(),
        "another repo's read is dropped"
    );
    let event = mono_core::events::Event::SkillsStale {
        repo: other,
        generation: 1,
        count: 1,
    };
    assert_eq!(drain(v.on_bus(&event)).len(), 1, "one read started");
}

#[test]
fn picking_a_project_reads_it_and_projects_sort_by_name() {
    let (pool, _rt) = pool();
    let mut v = SkillsView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let (a, b) = (RepoId::new(), RepoId::new());
    v.set_projects(vec![(b, "beta".into()), (a, "acme".into())], Some(b));
    assert_eq!(v.model.repo(), Some(b));
    assert_eq!(v.model.projects()[0].name, "acme");
    assert!(v.model.update(M::Pick(b)).is_empty());
    assert_eq!(
        v.model.update(M::Pick(a)),
        vec![Effect::Load {
            generation: 1,
            repo: a
        }]
    );
    let msgs = messages(&v, |ui| {
        ui.click("beta").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::Pick(r))] if *r == b));
    assert!(!stacked(Look::DEFAULT, Look::DEFAULT.row_h() * 40.0));
}

#[test]
fn local_time_and_plain_lines() {
    let t = datetime!(2026-10-30 12:02 UTC);
    let kyiv = LocalZone::fixed(time::UtcOffset::from_hms(2, 0, 0).unwrap());
    assert_eq!(jobs::local_time(t, &kyiv), "2026-10-30 14:02");
    assert_eq!(jobs::plain("a\nb\n"), vec![same("a"), same("b")]);
}

#[test]
fn a_row_diffs_a_proposal_and_marks_changed_sources() {
    let repo = RepoId::new();
    let mut k = Skill {
        id: SkillId::new(),
        repo: Some(repo),
        name: "deploy".into(),
        body: "a\nb\n".into(),
        sources: vec![SkillSource {
            repo,
            path: "ci.yml".into(),
            blob: "0123456789".into(),
        }],
        stale: true,
    };
    let ws = WorkstreamId::new();
    let mut review = Review::empty(k.id);
    review.workstreams = vec![ws, WorkstreamId::new()];
    review.reviewed_at = Some(datetime!(2026-10-30 12:00 UTC));
    k.stale = true;
    review.proposal = Some(Proposal {
        body: "a\nc\n".into(),
        sources: vec![],
    });
    let head: HashMap<String, Option<String>> = [("ci.yml".into(), Some("fff".into()))].into();
    let names = move |id: &WorkstreamId| (*id == ws).then(|| "ENG-1-deploy".to_owned());
    let r = jobs::row(
        &k,
        &review,
        &head,
        &names,
        true,
        &mono_core::zone::LocalZone::utc(),
    );
    assert_eq!(r.status, Status::Stale);
    assert!(r.proposal && r.materialised);
    assert_eq!(r.seen, "a\nc\n", "a press acts on the drawn proposal");
    assert_eq!(r.workstreams, ["ENG-1-deploy"], "a gone workstream drops");
    assert_eq!(r.sources[0].blob, "01234567");
    assert!(r.sources[0].changed);
    let kinds: Vec<LineKind> = r.lines.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [LineKind::Same, LineKind::Removed, LineKind::Added]);
    review.proposal = None;
    review.proposed = true;
    let draft = jobs::row(
        &k,
        &review,
        &HashMap::new(),
        &names,
        false,
        &mono_core::zone::LocalZone::utc(),
    );
    assert_eq!(draft.status, Status::Proposed);
    assert!(draft.lines.iter().all(|l| l.kind == LineKind::Added));
    assert!(!draft.sources[0].changed, "unknown at HEAD: no mark");
    assert_eq!(draft.seen, k.body);
}

struct Scratch {
    dir: tempfile::TempDir,
    db: std::path::PathBuf,
    repo: Repo,
}

fn scratch() -> Scratch {
    let dir = tempfile::tempdir().unwrap();
    let (root, home) = (dir.path().join("repo"), dir.path().join("home"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let git = isolated_git(&home);
    let g = |argv: &[&str]| git.raw(&root, argv, Duration::from_secs(30)).unwrap();
    g(&["init", "-q", "-b", "main"]);
    put(root.join("ci.yml"), "stages: [build]\n");
    g(&["add", "-A"]);
    g(&["commit", "-q", "-m", "base"]);
    let db = dir.path().join("store.db");
    let store = Store::open(&db).unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: root,
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    Scratch { dir, db, repo }
}

impl Scratch {
    fn store(&self) -> Store {
        Store::open(&self.db).unwrap()
    }

    fn skill(&self, name: &str, blob: &str, stale: bool) -> Skill {
        let k = Skill {
            id: SkillId::new(),
            repo: Some(self.repo.id),
            name: name.into(),
            body: "# Deploy\n".into(),
            sources: vec![SkillSource {
                repo: self.repo.id,
                path: "ci.yml".into(),
                blob: blob.into(),
            }],
            stale,
        };
        store_skills::insert(self.store().conn(), &k).unwrap();
        k
    }

    fn draft(&self, name: &str, blob: &str) -> Skill {
        let k = self.skill(name, blob, false);
        store_skills::delete(self.store().conn(), k.id).unwrap();
        skill_review::insert_draft(self.store().conn(), &k, None).unwrap();
        k
    }

    fn run(&self, id: SkillId, op: Op) -> Result<String, String> {
        let d = jobs::load(
            Some(&self.db),
            (self.repo.id, &mono_core::store::profiles::Profiled::Any),
            (
                &mono_core::zone::LocalZone::utc(),
                &crate::testing::git_search(),
            ),
        )
        .unwrap();
        let seen = d.row(id).map(|r| r.seen.clone()).unwrap_or_default();
        jobs::run(
            Some(&self.db),
            (self.repo.id, &mono_core::store::profiles::Profiled::Any),
            id,
            op,
            &seen,
            &crate::testing::trust(),
        )
    }
}

#[test]
fn load_reads_rows_with_head_marks_and_cache_state() {
    let s = scratch();
    let k = s.draft("deploy", "0000000000000000000000000000000000000000");
    let d = jobs::load(
        Some(&s.db),
        (s.repo.id, &mono_core::store::profiles::Profiled::Any),
        (
            &mono_core::zone::LocalZone::utc(),
            &crate::testing::git_search(),
        ),
    )
    .unwrap();
    assert_eq!(d.repo, s.repo.id);
    let r = d.row(k.id).unwrap();
    assert_eq!(r.status, Status::Proposed);
    assert!(r.sources[0].changed);
    assert!(!r.materialised);
    let err = jobs::load(
        Some(&s.db),
        (RepoId::new(), &mono_core::store::profiles::Profiled::Any),
        (
            &mono_core::zone::LocalZone::utc(),
            &crate::testing::git_search(),
        ),
    )
    .unwrap_err();
    assert_eq!(err, "the project is gone");
    assert!(
        jobs::load(
            None,
            (s.repo.id, &mono_core::store::profiles::Profiled::Any),
            (
                &mono_core::zone::LocalZone::utc(),
                &crate::testing::git_search(),
            )
        )
        .is_err()
    );
    drop(s.dir);
}

#[test]
fn accepting_a_draft_reviews_it_and_materialise_writes_the_file() {
    let s = scratch();
    let k = s.draft("deploy", "0");
    assert_eq!(
        s.run(k.id, Op::Materialise).unwrap(),
        "materialised: 0 written, 0 unchanged"
    );
    assert_eq!(s.run(k.id, Op::Accept).unwrap(), "accepted");
    let now = store_skills::get(s.store().conn(), k.id).unwrap().unwrap();
    assert!(!now.stale);
    assert_eq!(now.sources[0].path, "ci.yml");
    assert_ne!(now.sources[0].blob, "0", "pinned to HEAD");
    let done = s.run(k.id, Op::Materialise).unwrap();
    assert_eq!(done, "materialised: 1 written, 0 unchanged");
    let d = jobs::load(
        Some(&s.db),
        (s.repo.id, &mono_core::store::profiles::Profiled::Any),
        (
            &mono_core::zone::LocalZone::utc(),
            &crate::testing::git_search(),
        ),
    )
    .unwrap();
    let r = d.row(k.id).unwrap();
    assert!(r.materialised && r.status == Status::Current);
    let exports = s.db.parent().unwrap().join(mono_agents::shadow::EXPORTS);
    let found = fs::read_dir(exports.join("default"))
        .unwrap()
        .map(|e| e.unwrap().path().join(".monochrome/skills/deploy.md"))
        .any(|p| p.exists());
    assert!(found, "exported into Monochrome's data folder");
    assert!(
        !s.repo.path.join(".monochrome").exists(),
        "nothing in the project"
    );
    assert_eq!(s.run(k.id, Op::Delete).unwrap(), "deleted");
    assert_eq!(s.run(k.id, Op::Delete).unwrap_err(), "the skill is gone");
}

#[test]
fn a_proposal_is_accepted_or_rejected_and_a_draft_rejected_is_gone() {
    let s = scratch();
    let k = s.skill("deploy", "0", false);
    let p = Proposal {
        body: "new\n".into(),
        sources: vec![],
    };
    skill_review::propose(s.store().conn(), k.id, &p).unwrap();
    assert_eq!(s.run(k.id, Op::Reject).unwrap(), "proposal rejected");
    assert_eq!(
        skill_review::get(s.store().conn(), k.id).unwrap().proposal,
        None
    );
    skill_review::propose(s.store().conn(), k.id, &p).unwrap();
    assert_eq!(s.run(k.id, Op::Accept).unwrap(), "accepted");
    let now = store_skills::get(s.store().conn(), k.id).unwrap().unwrap();
    assert_eq!(now.body, "new\n");
    let draft = s.draft("draft", "0");
    assert_eq!(s.run(draft.id, Op::Reject).unwrap(), "draft rejected");
    assert_eq!(store_skills::get(s.store().conn(), draft.id).unwrap(), None);
    let stale = s.skill("stale", "0", true);
    assert_eq!(s.run(stale.id, Op::Review).unwrap(), "marked reviewed");
}

#[test]
fn a_press_on_text_the_store_no_longer_holds_does_nothing() {
    let s = scratch();
    let k = s.skill("deploy", "0", true);
    let p = Proposal {
        body: "new\n".into(),
        sources: vec![],
    };
    skill_review::propose(s.store().conn(), k.id, &p).unwrap();
    let run = |op, seen: &str| {
        jobs::run(
            Some(&s.db),
            (s.repo.id, &mono_core::store::profiles::Profiled::Any),
            k.id,
            op,
            seen,
            &crate::testing::trust(),
        )
    };
    for op in [Op::Accept, Op::Reject] {
        assert_eq!(run(op, "older proposal").unwrap_err(), model::STALE);
    }
    assert_eq!(
        skill_review::get(s.store().conn(), k.id).unwrap().proposal,
        Some(p)
    );
    skill_review::reject(s.store().conn(), k.id, "new\n").unwrap();
    for op in [Op::Review, Op::Delete] {
        assert_eq!(run(op, "edited body").unwrap_err(), model::STALE);
    }
    assert!(store_skills::get(s.store().conn(), k.id).unwrap().is_some());
}

#[test]
fn a_draft_from_the_board_is_reviewed_goes_stale_and_comes_back_regenerated() {
    use mono_core::domain::{
        MergeRequest, MergeRequestState, Stage, Task, TaskId, TaskSource, Workstream,
    };
    use mono_core::events::Bus;
    use mono_core::store::{tasks, workstreams};
    let s = scratch();
    let home = s.dir.path().join("home");
    let git = isolated_git(&home);
    let g = |argv: &[&str]| {
        git.raw(&s.repo.path, argv, Duration::from_secs(30))
            .unwrap()
    };
    g(&["switch", "-q", "-c", "ENG-1-deploy"]);
    put(s.repo.path.join("ci.yml"), "stages: [build, deploy]\n");
    g(&["commit", "-q", "-am", "Wire deploy into CI"]);
    g(&["switch", "-q", "main"]);
    g(&["merge", "-q", "--no-ff", "-m", "merge", "ENG-1-deploy"]);
    let store = s.store();
    let task = Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "Deploy from CI".into(),
        purpose: String::new(),
        stage: Stage::Merged,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(store.conn(), &task).unwrap();
    let ws = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: s.repo.id,
        branch: "ENG-1-deploy".into(),
        merge_request: Some(MergeRequest {
            url: "https://example.com/mr/1".into(),
            number: 1,
            state: MergeRequestState::Merged,
        }),
        stage: Stage::Merged,
    };
    workstreams::insert(store.conn(), &ws).unwrap();
    let (repo, id) =
        crate::views::board::jobs::make_skill(Some(&s.db), &crate::testing::git_search(), ws.id)
            .unwrap();
    assert_eq!(repo, s.repo.id);
    let load = || {
        jobs::load(
            Some(&s.db),
            (s.repo.id, &mono_core::store::profiles::Profiled::Any),
            (
                &mono_core::zone::LocalZone::utc(),
                &crate::testing::git_search(),
            ),
        )
        .unwrap()
    };
    let d = load();
    let r = d.row(id).unwrap();
    assert_eq!(
        (r.name.as_str(), r.status),
        ("eng-1-deploy", Status::Proposed)
    );
    assert_eq!(r.workstreams, ["ENG-1-deploy"]);
    assert!(r.lines.iter().any(|l| l.text == "1. Wire deploy into CI"));
    assert_eq!(s.run(id, Op::Accept).unwrap(), "accepted");
    put(s.repo.path.join("ci.yml"), "stages: [test]\n");
    g(&["commit", "-q", "-am", "Rename the stage"]);
    let bus = Bus::new();
    let report = mono_agents::skills::check(&git, &store, &bus, &s.repo, 1).unwrap();
    assert_eq!(report.stale, vec![id]);
    let r = load().row(id).unwrap().clone();
    assert_eq!(r.status, Status::Stale);
    assert!(r.sources[0].changed);
    assert_eq!(r.ops(), [Op::Review, Op::Regenerate, Op::Share, Op::Delete]);
    assert_eq!(
        s.run(id, Op::Regenerate).unwrap(),
        "regenerated: review the proposal"
    );
    let r = load().row(id).unwrap().clone();
    assert!(r.proposal && r.pending());
    assert_eq!(s.run(id, Op::Accept).unwrap(), "accepted");
    let r = load().row(id).unwrap().clone();
    assert_eq!(r.status, Status::Current);
    assert!(!r.sources[0].changed);
}

#[test]
fn the_page_lists_only_the_window_profiles_skills_and_exports_under_it() {
    use mono_core::store::profiles::Profiled;
    let s = scratch();
    let make = |name: &str, profile: &str| {
        let k = Skill {
            id: SkillId::new(),
            repo: Some(s.repo.id),
            name: name.into(),
            body: "# Deploy\n".into(),
            sources: Vec::new(),
            stale: false,
        };
        store_skills::insert_as(s.store().conn(), &k, Some(profile)).unwrap();
        k
    };
    let (work, home) = (make("deploy", "/p/work"), make("backup", "/p/home"));
    let as_work = Profiled::Only(Some("/p/work".into()));
    let d = jobs::load(
        Some(&s.db),
        (s.repo.id, &as_work),
        (
            &mono_core::zone::LocalZone::utc(),
            &crate::testing::git_search(),
        ),
    )
    .unwrap();
    assert!(
        d.row(work.id).is_some() && d.row(home.id).is_none(),
        "one profile's skills"
    );
    let any = jobs::load(
        Some(&s.db),
        (s.repo.id, &Profiled::Any),
        (
            &mono_core::zone::LocalZone::utc(),
            &crate::testing::git_search(),
        ),
    )
    .unwrap();
    assert!(any.row(work.id).is_some() && any.row(home.id).is_some());
    let store = s.store();
    let git = mono_git::run::Git::locate().unwrap();
    let data = s.db.parent().unwrap();
    let root =
        crate::views::memory::jobs::exports(Some(data), &git, (&store, &as_work), &s.repo).unwrap();
    let want = mono_agents::shadow::export_dir(data, Some("/p/work"), &git, &s.repo.path);
    assert_eq!(
        root, want,
        "the window profile's export folder, not the shared default"
    );
    drop(s.dir);
}

#[test]
fn share_on_a_skill_opens_the_card_and_its_row_wears_the_team_badge() {
    use crate::views::share::{self, Badge, Mark};
    let mut r = row("review-mr", Status::Current);
    r.mark = Mark {
        badge: Some(Badge::Team),
        origin: None,
        shares: Vec::new(),
    };
    let (mut v, _rt, repo) = shown(vec![r.clone()]);
    assert!(sees(&v, share::TEAM), "AD1: the row's badge");
    let _ = v.apply(M::Select(r.id));
    let fx = v.model.update(M::Act {
        generation: v.model.doc.generation(),
        id: r.id,
        op: Op::Share,
    });
    assert_eq!(fx, [Effect::Preview { repo, id: r.id }]);
    assert!(sees(&v, share::TITLE));
    let _ = v.model.update(M::Select(SkillId::new()));
    assert!(v.model.share.is_none(), "another skill drops the card");
    let mut theirs = row("deploy", Status::Current);
    theirs.mark.origin = Some("alex · desktop-19c2".into());
    assert_eq!(theirs.meta()[0], "alex · desktop-19c2");
    assert!(!theirs.ops().contains(&Op::Share));
}

#[test]
fn local_time_wears_the_offset_of_its_own_side_of_a_switch() {
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    assert_eq!(
        jobs::local_time(datetime!(2026-07-15 12:00 UTC), &kyiv),
        "2026-07-15 15:00"
    );
    assert_eq!(
        jobs::local_time(datetime!(2026-01-15 12:00 UTC), &kyiv),
        "2026-01-15 14:00"
    );
}
