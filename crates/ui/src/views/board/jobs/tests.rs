use std::io::Write as _;
use std::net::TcpListener;
use std::path::Path;
use std::thread::JoinHandle;

use mono_core::domain::{Repo, RepoMeta, Workstream, WorkstreamId};
use mono_core::settings::{Scope, Setting};

use super::*;
use crate::testing::{isolated_git, put, read, temp_repo};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/linear");

pub(in crate::views) fn fixture(name: &str) -> String {
    read(format!("{FIXTURES}/{name}")).unwrap()
}

pub(in crate::views) fn serve(replies: Vec<(u16, String)>) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/graphql", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in replies {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_millis(500)))
                .unwrap();
            seen.push(request(&mut s));
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(body.as_bytes()).unwrap();
        }
        seen
    });
    (endpoint, handle)
}

fn request(s: &mut impl std::io::Read) -> String {
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = s.read(&mut chunk).unwrap_or(0);
        data.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&data).into_owned();
        let done = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
            let want = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            body.len() >= want
        });
        if done || n == 0 {
            return text;
        }
    }
}

pub(in crate::views) fn db() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("m.db");
    (d, p)
}

fn repo_at(path: &Path) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.to_owned(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    }
}

pub(in crate::views) fn set(db: &Path, setting: Setting, value: &str) {
    let s = Settings::open_at(db).unwrap();
    s.write(&Scope::Global, setting, &setting.parse(value).unwrap())
        .unwrap();
}

#[test]
fn a_missing_data_directory_is_an_error() {
    assert!(open(None).err().unwrap().contains("no data directory"));
    assert!(load(None, &Expanded::default()).is_err());
}

#[test]
fn load_reads_tasks_workstreams_and_repositories() {
    let (_d, db) = db();
    let parent = create_task(Some(&db), None, "parent").unwrap();
    let kid = create_task(Some(&db), Some(parent), "kid").unwrap();
    let store = Store::open(&db).unwrap();
    let r = repo_at(Path::new("/src/acme"));
    repos::insert(store.conn(), &r).unwrap();
    let w = Workstream {
        id: WorkstreamId::new(),
        task: kid,
        repo: r.id,
        branch: "local/kid".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(store.conn(), &w).unwrap();
    let (doc, laid) = load(Some(&db), &Expanded::default()).unwrap();
    assert_eq!(doc.tasks.len(), 2);
    assert_eq!(doc.repos.len(), 1);
    assert_eq!(laid.rows.len(), 1, "the kid is folded");
    assert_eq!(doc.task(&parent).unwrap().stage, Stage::Doing, "rolled up");
    let open: Expanded<TaskId> = [parent].into_iter().collect();
    let (_, laid) = load(Some(&db), &open).unwrap();
    assert_eq!(laid.rows.len(), 2);
    assert_eq!(doc.task(&kid).unwrap().chips[0].repo_name, "acme");
}

#[test]
fn purpose_and_stage_are_written_to_the_store() {
    let (_d, db) = db();
    let id = create_task(Some(&db), None, "t").unwrap();
    save_purpose(Some(&db), id, "why").unwrap();
    let t = write_stage(Some(&db), id, Stage::Doing).unwrap();
    assert_eq!((t.purpose.as_str(), t.stage), ("why", Stage::Doing));
    let stored = tasks::get(Store::open(&db).unwrap().conn(), id)
        .unwrap()
        .unwrap();
    assert_eq!(stored, t);
    assert_eq!(stored.source, TaskSource::Local);
    let gone = TaskId::new();
    assert_eq!(
        save_purpose(Some(&db), gone, "x").unwrap_err(),
        "the task is gone"
    );
    assert!(write_stage(Some(&db), gone, Stage::Doing).is_err());
    assert!(create_task(Some(&db), Some(gone), "orphan").is_err());
}

#[test]
fn a_purpose_write_and_a_stage_write_keep_each_other() {
    let (_d, db) = db();
    let id = create_task(Some(&db), None, "t").unwrap();
    let (a, b) = (db.clone(), db.clone());
    let purpose = std::thread::spawn(move || {
        for n in 0..20 {
            save_purpose(Some(&a), id, &format!("why {n}")).unwrap();
        }
    });
    let stage = std::thread::spawn(move || {
        for _ in 0..20 {
            write_stage(Some(&b), id, Stage::Doing).unwrap();
        }
    });
    purpose.join().unwrap();
    stage.join().unwrap();
    let t = tasks::get(Store::open(&db).unwrap().conn(), id)
        .unwrap()
        .unwrap();
    assert_eq!((t.purpose.as_str(), t.stage), ("why 19", Stage::Doing));
}

#[test]
fn a_workstream_is_a_branch_from_the_default_branch_and_its_row() {
    let dir = temp_repo();
    let git = isolated_git(&dir.path().join("home"));
    let (_d, db) = db();
    let r = repo_at(&dir.path().join("repo"));
    repos::insert(Store::open(&db).unwrap().conn(), &r).unwrap();
    let id = create_task(Some(&db), None, "Board view").unwrap();
    let branch = create_workstream(Some(&db), &git, id, r.id, "local/board-view").unwrap();
    assert_eq!(branch, "local/board-view");
    let (doc, _) = load(Some(&db), &Expanded::default()).unwrap();
    let chip = &doc.task(&id).unwrap().chips[0];
    assert_eq!(chip.workstream.branch, "local/board-view");
    assert_eq!(chip.workstream.stage, Stage::Doing);
    let again = create_workstream(Some(&db), &git, id, r.id, "local/board-view").unwrap_err();
    assert!(again.contains("belongs to a workstream"), "{again}");
    let unknown = create_workstream(Some(&db), &git, id, RepoId::new(), "x").unwrap_err();
    assert_eq!(unknown, "the repository is not registered");
    assert!(git_for(Some(&db)).is_ok());
    assert!(git_for(None).is_ok());
}

#[test]
fn the_key_file_is_read_with_care() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(read_key(Path::new("")).unwrap_err(), NO_KEY);
    assert!(
        read_key(Path::new("key"))
            .unwrap_err()
            .contains("not an absolute path")
    );
    let missing = d.path().join("missing");
    assert!(read_key(&missing).unwrap_err().contains("missing"));
    let empty = d.path().join("empty");
    put(&empty, "  \n");
    assert!(read_key(&empty).unwrap_err().ends_with("empty"));
    let big = d.path().join("big");
    put(&big, "k".repeat(5000));
    assert!(read_key(&big).unwrap_err().contains("larger than"));
    let good = d.path().join("good");
    put(&good, "lin_api_secret\n");
    let key = read_key(&good).unwrap();
    assert!(!format!("{key:?}").contains("lin_api_secret"));
}

#[test]
fn the_endpoint_defaults_to_linear_and_the_key_file_to_none() {
    let (_d, db) = db();
    let cfg = linear_config(&Settings::open_at(&db).unwrap()).unwrap();
    assert_eq!(cfg.endpoint, DEFAULT_ENDPOINT);
    assert!(cfg.key_file.as_os_str().is_empty());
    set(&db, Setting::LinearEndpoint, "https://example.com/graphql");
    set(&db, Setting::LinearKeyFile, "/keys/linear");
    let cfg = linear_config(&Settings::open_at(&db).unwrap()).unwrap();
    assert_eq!(cfg.endpoint, "https://example.com/graphql");
    assert_eq!(cfg.key_file, PathBuf::from("/keys/linear"));
    assert_eq!(
        pull(Some(&db)).unwrap_err(),
        "Linear key file /keys/linear: No such file or directory (os error 2)"
    );
    let store = Store::open(&db).unwrap();
    mono_core::store::settings::set_text(store.conn(), "global", "linear.endpoint", "5").unwrap();
    assert!(
        linear_config(&Settings::open_at(&db).unwrap()).is_err(),
        "a corrupt row"
    );
}

#[test]
fn a_pull_without_a_key_file_asks_for_one() {
    let (_d, db) = db();
    assert_eq!(pull(Some(&db)).unwrap_err(), NO_KEY);
    let t = Task {
        source: TaskSource::Linear {
            identifier: "ENG-1".into(),
            url: "https://example.com/ENG-1".into(),
        },
        ..tasks::get(
            Store::open(&db).unwrap().conn(),
            create_task(Some(&db), None, "t").unwrap(),
        )
        .unwrap()
        .unwrap()
    };
    assert_eq!(push_stage(Some(&db), &t, Stage::Doing).unwrap_err(), NO_KEY);
}

#[test]
fn a_pull_sends_the_key_and_fills_the_store() {
    let d = tempfile::tempdir().unwrap();
    let (_dd, db) = db();
    let key = d.path().join("key");
    put(&key, "lin_api_test\n");
    let (endpoint, server) = serve(vec![(200, fixture("viewer_issues.json"))]);
    set(&db, Setting::LinearEndpoint, &endpoint);
    set(&db, Setting::LinearKeyFile, key.to_str().unwrap());
    let report = pull(Some(&db)).unwrap();
    let seen = server.join().unwrap();
    assert!(
        report.starts_with("Linear: ") && report.contains(" new"),
        "{report}"
    );
    assert!(seen[0].contains("lin_api_test"), "the key is the header");
    let (doc, _) = load(Some(&db), &Expanded::default()).unwrap();
    assert!(!doc.tasks.is_empty());
}

#[test]
fn a_rejected_key_is_named_without_the_key() {
    let d = tempfile::tempdir().unwrap();
    let (_dd, db) = db();
    let key = d.path().join("key");
    put(&key, "lin_api_wrong");
    let (endpoint, server) = serve(vec![(401, fixture("unauthorized.json"))]);
    set(&db, Setting::LinearEndpoint, &endpoint);
    set(&db, Setting::LinearKeyFile, key.to_str().unwrap());
    let err = pull(Some(&db)).unwrap_err();
    server.join().unwrap();
    assert_eq!(err, "Linear pull failed: linear rejected the api key");
    let store = Store::open(&db).unwrap();
    let url = "\"http://example.com/graphql\"";
    mono_core::store::settings::set_text(store.conn(), "global", "linear.endpoint", url).unwrap();
    assert_eq!(
        pull(Some(&db)).unwrap_err(),
        "Settings, Linear endpoint http://example.com/graphql: linear endpoint must be https"
    );
}

#[test]
fn a_local_task_is_not_pushed() {
    let d = tempfile::tempdir().unwrap();
    let (_dd, db) = db();
    let key = d.path().join("key");
    put(&key, "lin_api_test");
    set(&db, Setting::LinearKeyFile, key.to_str().unwrap());
    let id = create_task(Some(&db), None, "t").unwrap();
    let t = tasks::get(Store::open(&db).unwrap().conn(), id)
        .unwrap()
        .unwrap();
    assert_eq!(
        push_stage(Some(&db), &t, Stage::Doing).unwrap_err(),
        "task is not a linear issue"
    );
}

#[test]
fn stores_that_cannot_open_and_bad_git_settings_are_errors() {
    let d = tempfile::tempdir().unwrap();
    assert!(open(Some(d.path())).is_err());
    assert!(push_stage(Some(d.path()), &linear_task(), Stage::Doing).is_err());
    let (_dd, db) = db();
    crate::testing::corrupt_settings(&db);
    assert!(
        git_for(Some(&db))
            .unwrap_err()
            .starts_with("Cannot open the repository: ")
    );
}

fn linear_task() -> Task {
    Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Linear {
            identifier: "ENG-1".into(),
            url: "https://example.com/ENG-1".into(),
        },
        title: "t".into(),
        purpose: String::new(),
        stage: Stage::Todo,
        tags: vec![],
        blocked_by: vec![],
    }
}

#[test]
fn a_missing_data_directory_never_says_token_on_the_board() {
    let (_d, db) = db();
    let t = tasks::get(
        Store::open(&db).unwrap().conn(),
        create_task(Some(&db), None, "t").unwrap(),
    )
    .unwrap()
    .unwrap();
    for e in [
        pull(None).unwrap_err(),
        push_stage(None, &t, Stage::Doing).unwrap_err(),
    ] {
        assert!(e.starts_with("no data directory"), "{e}");
        assert!(!e.contains("token"), "{e}");
    }
}
