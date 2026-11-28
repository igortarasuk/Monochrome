use super::*;

fn add_c(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("ALTER TABLE t ADD COLUMN c")
}

const STEPS: &[Step] = &[
    Step::Sql("CREATE TABLE t (a)"),
    Step::Sql("ALTER TABLE t ADD COLUMN b"),
    Step::Run(add_c),
];

const LADDER: Ladder = Ladder {
    name: "the test database",
    base: 10,
    steps: STEPS,
};

fn columns(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM pragma_table_info('t')")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_fresh_file_climbs_from_the_base_to_the_top_once() {
    let mut conn = Connection::open_in_memory().unwrap();
    assert_eq!(LADDER.latest(), 12);
    LADDER.apply(&mut conn).unwrap();
    assert_eq!(version(&conn).unwrap(), 12);
    assert_eq!(columns(&conn), ["a", "b", "c"]);
    LADDER.apply(&mut conn).unwrap();
    assert_eq!(
        columns(&conn),
        ["a", "b", "c"],
        "a second run changes nothing"
    );
}

#[test]
fn a_file_part_way_up_runs_only_the_steps_above_it() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE t (a, b); PRAGMA user_version = 11;")
        .unwrap();
    LADDER.apply(&mut conn).unwrap();
    assert_eq!(version(&conn).unwrap(), 12);
    assert_eq!(columns(&conn), ["a", "b", "c"]);
}

#[test]
fn a_newer_file_is_refused_by_name_and_left_alone() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA user_version = 13").unwrap();
    let said = LADDER.apply(&mut conn).unwrap_err().to_string();
    assert_eq!(
        said,
        "the test database is at schema 13, newer than this build understands (12); \
         update Monochrome before opening it"
    );
    assert_eq!(version(&conn).unwrap(), 13);
    assert!(columns(&conn).is_empty());
}

#[test]
fn a_file_below_the_base_is_refused() {
    for found in [5, -1] {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", found).unwrap();
        let err = LADDER.apply(&mut conn).unwrap_err();
        assert!(matches!(err, Error::Older { found: f, base: 10, .. } if f == found));
    }
}

#[test]
fn a_failing_step_rolls_back_alone_and_names_its_number() {
    const BROKEN: &[Step] = &[
        Step::Sql("CREATE TABLE t (a)"),
        Step::Sql("ALTER TABLE t ADD COLUMN b; ALTER TABLE nowhere ADD COLUMN x"),
    ];
    let ladder = Ladder {
        name: "the test database",
        base: 1,
        steps: BROKEN,
    };
    let mut conn = Connection::open_in_memory().unwrap();
    let err = ladder.apply(&mut conn).unwrap_err();
    assert!(matches!(err, Error::Step { step: 2, .. }), "{err}");
    assert_eq!(version(&conn).unwrap(), 1, "the first step stays");
    assert_eq!(columns(&conn), ["a"], "the second step left nothing");
}

#[test]
fn concurrent_first_runs_on_one_file_all_succeed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let runs: Vec<_> = (0..4)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut conn = Connection::open(&path).unwrap();
                conn.busy_timeout(std::time::Duration::from_secs(10))
                    .unwrap();
                LADDER.apply(&mut conn).map_err(|e| e.to_string())
            })
        })
        .collect();
    for run in runs {
        assert_eq!(run.join().unwrap(), Ok(()));
    }
    let conn = Connection::open(&path).unwrap();
    assert_eq!(version(&conn).unwrap(), 12);
    assert_eq!(columns(&conn), ["a", "b", "c"]);
}
