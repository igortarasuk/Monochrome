use super::*;

fn at(tab: TabId) -> Target {
    Target::Session {
        repo: RepoId::new(),
        tab,
    }
}

#[test]
fn a_tag_names_the_session_and_reads_back_without_the_sequence() {
    let t = at(7);
    let tag = t.tag(42);
    assert!(tag.starts_with("monochrome-session:"), "{tag}");
    assert_eq!(Target::from_tag(&tag), Some(t));
    assert_ne!(t.tag(1), t.tag(2), "each banner keeps its own tag");
    for bad in [
        "monochrome-session:x:7:1",
        "monochrome-session:01a2:7",
        "other:tag",
        &format!("monochrome-session:{}:7:1:9", t.repo().0),
        &format!("monochrome-session:{}:seven:1", t.repo().0),
    ] {
        assert_eq!(Target::from_tag(bad), None, "{bad}");
    }
}

#[test]
fn a_turn_that_ends_or_asks_is_an_event_once() {
    let (a, b, c, d) = (at(1), at(2), at(3), at(4));
    let before = HashMap::from([
        (a, State::Working),
        (b, State::Working),
        (c, State::Waiting),
        (d, State::Idle),
    ]);
    let now = [
        (a, State::Done),
        (b, State::Question),
        (c, State::Idle),
        (d, State::Idle),
        (at(5), State::Waiting),
    ];
    assert_eq!(
        events(&before, &now),
        [
            (a, Event::Finished),
            (b, Event::Input),
            (c, Event::Finished)
        ],
        "a new tab is only seen; an idle one stays quiet"
    );
    let again: HashMap<_, _> = now.into_iter().collect();
    assert!(events(&again, &now).is_empty(), "nothing fires twice");
    let stopped = [(a, State::Stopped)];
    let busy = HashMap::from([(a, State::Working)]);
    assert!(events(&busy, &stopped).is_empty(), "a stop is not a finish");
    let ended = [(a, State::Ended)];
    assert_eq!(events(&busy, &ended), [(a, Event::Finished)]);
    let asked = HashMap::from([(a, State::Waiting)]);
    assert!(
        events(&asked, &[(a, State::Question)]).is_empty(),
        "still asking"
    );
}

#[test]
fn the_badge_counts_sessions_that_wait_for_an_answer() {
    let now = [
        (at(1), State::Waiting),
        (at(2), State::Question),
        (at(3), State::Working),
        (at(4), State::Done),
    ];
    assert_eq!(badge(&now), 2);
    assert_eq!(badge(&[]), 0);
}

#[test]
fn a_banner_shows_unless_the_session_is_in_sight() {
    assert!(banner(true, false, true), "the window is away");
    assert!(banner(true, true, false), "another session is shown");
    assert!(!banner(true, true, true), "in sight: only a sound");
    assert!(!banner(false, false, false), "banners off");
}

#[test]
fn the_body_is_the_first_paragraph_clipped() {
    assert_eq!(clip_body("  one\n two  \n\nthree"), "one two");
    let long = "ä".repeat(300);
    let clipped = clip_body(&long);
    assert_eq!(clipped.chars().count(), 240);
    assert!(clipped.ends_with('…'));
    assert_eq!(clip_body(""), "");
}

fn pipeline(number: u64, status: Status) -> (u64, mono_agents::forge::Pipeline) {
    (
        1,
        mono_agents::forge::Pipeline {
            number,
            url: String::new(),
            branch: "main".into(),
            status,
            stages: Vec::new(),
            jobs: Vec::new(),
        },
    )
}

#[test]
fn a_pipeline_tag_reads_back_as_a_pipeline() {
    let t = Target::Pipeline {
        repo: RepoId::new(),
        number: 812,
    };
    let tag = t.tag(3);
    assert!(tag.starts_with("monochrome-pipeline:"), "{tag}");
    assert_eq!(Target::from_tag(&tag), Some(t));
    assert_ne!(Target::from_tag(&tag), Some(at(812)), "not a session");
}

fn on(branch: &str, number: u64, status: Status) -> (u64, mono_agents::forge::Pipeline) {
    let (n, mut p) = pipeline(number, status);
    p.branch = branch.into();
    (n, p)
}

#[test]
fn only_a_pipeline_that_runs_or_starts_while_we_watch_fails_aloud() {
    let (a, b, c) = (RepoId::new(), RepoId::new(), RepoId::new());
    let mut seen = Seen::default();
    let first: Pipelines = HashMap::from([
        (a, pipeline(10, Status::Running)),
        (b, pipeline(20, Status::Failed)),
    ]);
    assert!(ci_failures(&mut seen, &first).is_empty(), "history");
    let now: Pipelines = HashMap::from([
        (a, pipeline(10, Status::Failed)),
        (b, pipeline(20, Status::Failed)),
        (c, pipeline(30, Status::Failed)),
    ]);
    assert_eq!(
        ci_failures(&mut seen, &now),
        [Target::Pipeline {
            repo: a,
            number: 10
        }],
        "a ran while watched; b was red already; c is new to us"
    );
    assert!(ci_failures(&mut seen, &now).is_empty(), "nothing twice");
    let next: Pipelines = HashMap::from([(b, pipeline(21, Status::Failed))]);
    assert_eq!(
        ci_failures(&mut seen, &next),
        [Target::Pipeline {
            repo: b,
            number: 21
        }],
        "a pipeline started on the same branch since is news"
    );
    let green: Pipelines = HashMap::from([(a, pipeline(11, Status::Success))]);
    assert!(ci_failures(&mut seen, &green).is_empty());
}

#[test]
fn switching_branches_does_not_replay_old_failures() {
    let a = RepoId::new();
    let mut seen = Seen::default();
    let at = |p| HashMap::from([(a, p)]);
    let _ = ci_failures(&mut seen, &at(on("main", 10, Status::Success)));
    let old = ci_failures(&mut seen, &at(on("feat/x", 8, Status::Failed)));
    assert!(old.is_empty(), "feat/x was red before we looked");
    let newer = ci_failures(&mut seen, &at(on("feat/y", 12, Status::Failed)));
    assert!(
        newer.is_empty(),
        "a higher number on another branch is no news"
    );
    let _ = ci_failures(&mut seen, &at(on("main", 10, Status::Failed)));
    let _ = ci_failures(&mut seen, &at(on("feat/x", 8, Status::Success)));
    let back = ci_failures(&mut seen, &at(on("main", 10, Status::Failed)));
    assert!(back.is_empty(), "main's red is not said again");
    let _ = ci_failures(&mut seen, &at(on("main", 13, Status::Running)));
    let _ = ci_failures(&mut seen, &at(on("feat/x", 8, Status::Success)));
    let red = ci_failures(&mut seen, &at(on("main", 13, Status::Failed)));
    assert_eq!(
        red,
        [Target::Pipeline {
            repo: a,
            number: 13
        }],
        "one we saw run fails aloud even after a detour"
    );
}

fn item(tab: TabId) -> Item {
    Item {
        target: at(tab),
        title: format!("t{tab}"),
        body: "Agent finished".into(),
        at: 0,
        read: false,
    }
}

#[test]
fn the_feed_keeps_the_newest_first_counts_unread_and_forgets_past_its_cap() {
    let mut f = Feed::default();
    for tab in 0..(FEED_MAX as u64 + 5) {
        f.push(item(tab));
    }
    let tabs: Vec<String> = f.items().take(2).map(|i| i.title.clone()).collect();
    assert_eq!(
        tabs,
        [format!("t{}", FEED_MAX + 4), format!("t{}", FEED_MAX + 3)]
    );
    assert_eq!(f.items().count(), FEED_MAX);
    assert_eq!(f.unread(), FEED_MAX);
    assert_eq!(f.read(0), Some(at_of(&f, 0)));
    assert_eq!(f.unread(), FEED_MAX - 1);
    assert_eq!(f.read(FEED_MAX + 9), None);
    f.read_all();
    assert_eq!(f.unread(), 0);
    f.clear();
    assert_eq!(f.items().count(), 0);
}

fn at_of(f: &Feed, ix: usize) -> Target {
    f.items().nth(ix).unwrap().target
}

#[test]
fn ago_reads_in_the_largest_whole_unit() {
    assert_eq!(ago(-5), "now");
    assert_eq!(ago(59), "now");
    assert_eq!(ago(61), "1m");
    assert_eq!(ago(7_200), "2h");
    assert_eq!(ago(200_000), "2d");
}
