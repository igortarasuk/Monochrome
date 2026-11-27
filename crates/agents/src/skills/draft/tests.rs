use std::fs;

use mono_core::domain::{MergeRequest, MergeRequestState, Task, TaskId, TaskSource};
use mono_core::store::skill_review;
use time::macros::datetime;

use super::*;
use crate::harness::Recorder;
use crate::skills::tests::{Fixture, commit_all, fixture};

fn captured(name: &str) -> String {
    let p = format!(
        "{}/../../tests/fixtures/git/skills/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    fs::read_to_string(p).unwrap()
}

#[test]
fn parses_the_captured_log_of_a_merged_branch() {
    let got = parse_log(&captured("log-subjects-name-only.txt"));
    let subjects: Vec<&str> = got.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(
        subjects,
        [
            "Add the deploy script",
            "Wire deploy into CI",
            "Drop the notes"
        ]
    );
    assert_eq!(got[0].files, ["deploy/run.sh"]);
    assert_eq!(got[1].files, ["ci.yml", "my notes.md"]);
    assert!(parse_log("").is_empty());
}

#[test]
fn parses_the_captured_merge_parents() {
    let got = parse_parents(&captured("rev-list-merges-parents.txt"));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].len(), 3, "merge, first parent, branch tip");
    assert!(got[0].iter().all(|id| id.len() == 40));
    assert!(parse_parents("\n \n").is_empty());
}

#[test]
fn slugs_are_plain_lower_case_names() {
    assert_eq!(slug("ENG-1-Deploy/Fix CI"), "eng-1-deploy-fix-ci");
    assert_eq!(slug("--.x..y--"), "x..y");
    assert_eq!(slug("///"), "skill");
    assert_eq!(slug(&"a".repeat(80)).len(), NAME_CHARS);
    assert!(valid_name(&slug("feature/ünï")));
}

fn sources(messages: Vec<String>) -> Sources {
    Sources {
        title: "Deploy\nwith token=hunter2hunter2".into(),
        repo: "acme".into(),
        branch: "ENG-1-deploy".into(),
        commits: vec![Commit {
            subject: "Add the deploy script".into(),
            files: vec!["deploy/run.sh".into()],
        }],
        files: vec!["deploy/run.sh".into(), "ci.yml".into()],
        messages,
    }
}

#[test]
fn render_is_the_fixed_template() {
    let body = render(&sources(vec!["Done.\nRun it twice.".into()]));
    assert!(body.starts_with("# Deploy with token="), "{body}");
    assert!(!body.contains("hunter2hunter2"));
    for part in [
        "## When to use\n\nWhen a change touches `deploy/run.sh`, `ci.yml`. \
         Learned from branch `ENG-1-deploy` in acme.\n",
        "## Steps\n\n1. Add the deploy script\n",
        "## Files\n\n- `deploy/run.sh`\n- `ci.yml`\n",
        "## From the session\n\n> Done.\n> Run it twice.\n",
    ] {
        assert!(body.contains(part), "{part:?} in {body}");
    }
    assert_eq!(body, render(&sources(vec!["Done.\nRun it twice.".into()])));
    let mut empty = sources(vec![]);
    empty.commits.clear();
    empty.files.clear();
    let body = render(&empty);
    assert!(body.contains("the code of acme"));
    assert!(body.contains("No commits found.") && body.contains("None at HEAD."));
    assert!(!body.contains("From the session"));
}

fn merged(f: &Fixture) -> Workstream {
    let run = |argv: &[&str]| {
        f.git
            .run(f.dir.path(), argv, Duration::from_secs(20))
            .unwrap();
    };
    run(&["switch", "-q", "-c", "ENG-1-deploy"]);
    fs::create_dir_all(f.dir.path().join("deploy")).unwrap();
    fs::write(f.dir.path().join("deploy/run.sh"), "run\n").unwrap();
    commit_all(&f.git, f.dir.path());
    fs::write(f.dir.path().join("ci.yml"), "stages: [build, deploy]\n").unwrap();
    commit_all(&f.git, f.dir.path());
    run(&["switch", "-q", "main"]);
    run(&[
        "-c",
        "user.name=Alice Example",
        "-c",
        "user.email=alice@example.com",
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "merge",
        "ENG-1-deploy",
    ]);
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
    tasks::insert(f.store.conn(), &task).unwrap();
    let ws = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: f.repo.id,
        branch: "ENG-1-deploy".into(),
        merge_request: Some(MergeRequest {
            url: "https://example.com/mr/1".into(),
            number: 1,
            state: MergeRequestState::Merged,
        }),
        stage: Stage::Merged,
    };
    workstreams::insert(f.store.conn(), &ws).unwrap();
    ws
}

#[test]
fn a_merged_workstream_becomes_a_proposed_draft_on_head_blobs() {
    let f = fixture();
    let ws = merged(&f);
    let id = make_skill(&f.git, &f.store, None, ws.id).unwrap();
    let k = skills::get(f.store.conn(), id).unwrap().unwrap();
    assert_eq!(k.name, "eng-1-deploy");
    assert!(!k.stale, "sources at HEAD");
    assert!(skill_review::get(f.store.conn(), id).unwrap().proposed);
    assert!(k.body.starts_with("# Deploy from CI\n"));
    assert!(k.body.contains("1. change\n2. change\n"));
    let paths: Vec<&str> = k.sources.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, ["deploy/run.sh", "ci.yml"]);
    assert_eq!(k.sources[1].blob, f.blob("ci.yml"));
    let review = skill_review::get(f.store.conn(), id).unwrap();
    assert_eq!(review.workstreams, vec![ws.id]);
    let again = make_skill(&f.git, &f.store, None, ws.id).unwrap();
    let k2 = skills::get(f.store.conn(), again).unwrap().unwrap();
    assert_eq!(k2.name, "eng-1-deploy-2", "a taken name gets a suffix");
}

#[test]
fn an_unmerged_or_unknown_workstream_is_refused() {
    let f = fixture();
    let mut ws = merged(&f);
    ws.stage = Stage::Review;
    ws.merge_request = None;
    workstreams::update(f.store.conn(), &ws).unwrap();
    let err = make_skill(&f.git, &f.store, None, ws.id).unwrap_err();
    assert_eq!(err.to_string(), "the workstream has not merged");
    let err = make_skill(&f.git, &f.store, None, WorkstreamId::new()).unwrap_err();
    assert_eq!(err.to_string(), "the workstream is gone");
    ws.stage = Stage::Merged;
    ws.branch = "gone-branch".into();
    let err = build(&f.git, &f.store, None, &ws).unwrap_err();
    assert_eq!(err.to_string(), "the branch is gone; nothing to read");
}

#[test]
fn a_merge_request_merged_counts_while_the_stage_lags() {
    let f = fixture();
    let mut ws = merged(&f);
    ws.stage = Stage::Review;
    workstreams::update(f.store.conn(), &ws).unwrap();
    assert!(make_skill(&f.git, &f.store, None, ws.id).is_ok());
}

#[test]
fn a_fast_forwarded_or_open_branch_reads_its_own_commits() {
    let f = fixture();
    let run = |argv: &[&str]| {
        f.git
            .run(f.dir.path(), argv, Duration::from_secs(20))
            .unwrap();
    };
    run(&["switch", "-q", "-c", "open"]);
    fs::write(f.dir.path().join("a.txt"), "a\n").unwrap();
    commit_all(&f.git, f.dir.path());
    fs::write(f.dir.path().join("b.txt"), "b\n").unwrap();
    commit_all(&f.git, f.dir.path());
    run(&["switch", "-q", "main"]);
    let open = commits(&f.git, &f.repo, "open").unwrap();
    assert_eq!(open.len(), 2, "fork point to tip");
    run(&["merge", "-q", "--ff-only", "open"]);
    let ff = commits(&f.git, &f.repo, "open").unwrap();
    assert_eq!(ff.len(), 1, "the tip alone");
    assert_eq!(ff[0].files, ["b.txt"]);
}

#[test]
fn regenerating_a_stale_skill_proposes_the_body_at_the_new_head() {
    let f = fixture();
    let ws = merged(&f);
    let id = make_skill(&f.git, &f.store, None, ws.id).unwrap();
    fs::write(f.dir.path().join("ci.yml"), "stages: [test]\n").unwrap();
    commit_all(&f.git, f.dir.path());
    regenerate(&f.git, &f.store, None, id).unwrap();
    let p = skill_review::get(f.store.conn(), id)
        .unwrap()
        .proposal
        .unwrap();
    let ci = p.sources.iter().find(|s| s.path == "ci.yml").unwrap();
    assert_eq!(ci.blob, f.blob("ci.yml"));
    let lone = f.add_skill("lone", "b", &["ci.yml"]);
    let err = regenerate(&f.git, &f.store, None, lone.id).unwrap_err();
    assert_eq!(err.to_string(), "the skill has no source workstream");
}

#[test]
fn the_newest_sessions_last_messages_are_quoted() {
    let f = fixture();
    let ws = merged(&f);
    let dir = tempfile::tempdir().unwrap();
    assert!(last_messages(&f.store, None, ws.id).is_empty());
    let t0 = datetime!(2026-11-01 10:00 UTC);
    let rec = Recorder::begin(&f.store, dir.path(), Some(ws.id), "h", "m", t0).unwrap();
    for line in captured_claude("two-turns.jsonl").lines() {
        rec.append(line).unwrap();
    }
    let got = last_messages(&f.store, Some(dir.path()), ws.id);
    assert_eq!(got, ["one", "two"]);
    let id = make_skill(&f.git, &f.store, Some(dir.path()), ws.id).unwrap();
    let k = skills::get(f.store.conn(), id).unwrap().unwrap();
    assert!(
        k.body.contains("## From the session\n\n> one\n\n> two\n"),
        "{}",
        k.body
    );
}

fn captured_claude(name: &str) -> String {
    let p = format!(
        "{}/../../tests/fixtures/claude/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    fs::read_to_string(p).unwrap()
}
