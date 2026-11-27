use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

struct Fake {
    answer: Mutex<Option<bool>>,
    asked: AtomicUsize,
}

impl Fake {
    fn new(answer: Option<bool>) -> Self {
        Self {
            answer: Mutex::new(answer),
            asked: AtomicUsize::new(0),
        }
    }
    fn say(&self, answer: Option<bool>) {
        *self.answer.lock().unwrap() = answer;
    }
}

impl ModeSource for Fake {
    fn can_push_default(&self, _: &Path, _: &str) -> Option<bool> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        *self.answer.lock().unwrap()
    }
}

fn read(c: &ModeCache, id: RepoId, f: &Fake, at: Instant) -> Mode {
    c.read(id, Path::new("/src/acme"), "main", f, at)
}

#[test]
fn nothing_known_is_direct_and_a_protected_default_is_mr() {
    let (c, id, now) = (ModeCache::new(), RepoId::new(), Instant::now());
    assert_eq!(c.mode(id, false), Mode::Direct, "before any read");
    assert_eq!(read(&c, id, &Fake::new(Some(false)), now), Mode::Mr);
    assert_eq!(c.mode(id, false), Mode::Mr);
    assert_eq!(read(&c, id, &Fake::new(Some(true)), now), Mode::Direct);
    assert_eq!(c.mode(id, false), Mode::Direct);
}

#[test]
fn only_a_true_allow_direct_commits_overrides_what_the_forge_says() {
    let (c, id, now) = (ModeCache::new(), RepoId::new(), Instant::now());
    read(&c, id, &Fake::new(Some(false)), now);
    assert_eq!(c.mode(id, false), Mode::Mr, "false is not set: detect");
    assert_eq!(c.mode(id, true), Mode::Direct, "true overrides");
}

#[test]
fn an_unreadable_forge_is_direct_until_the_first_refused_push() {
    let (c, id, now) = (ModeCache::new(), RepoId::new(), Instant::now());
    let none = Fake::new(None);
    assert_eq!(read(&c, id, &none, now), Mode::Direct, "no tool, no rights");
    c.push_refused(id);
    assert_eq!(c.mode(id, false), Mode::Mr, "the refusal flips it");
    assert_eq!(
        read(&c, id, &none, now),
        Mode::Mr,
        "still unreadable: it stays"
    );
    assert_eq!(c.mode(id, true), Mode::Direct, "the override still wins");
}

#[test]
fn a_refused_push_asks_for_a_read_and_a_readable_answer_clears_it() {
    let (c, id, now) = (ModeCache::new(), RepoId::new(), Instant::now());
    let ttl = Duration::from_secs(600);
    let f = Fake::new(Some(true));
    assert!(c.wants_read(id, now, ttl), "never asked");
    read(&c, id, &f, now);
    assert!(
        !c.wants_read(id, now + Duration::from_secs(1), ttl),
        "fresh"
    );
    assert!(c.wants_read(id, now + ttl, ttl), "stale");
    c.push_refused(id);
    assert!(
        c.wants_read(id, now + Duration::from_secs(1), ttl),
        "refusal"
    );
    assert_eq!(read(&c, id, &f, now + Duration::from_secs(2)), Mode::Direct);
    assert!(!c.wants_read(id, now + Duration::from_secs(3), ttl));
    f.say(Some(false));
    assert_eq!(read(&c, id, &f, now + ttl * 2), Mode::Mr);
    assert_eq!(f.asked.load(Ordering::SeqCst), 3);
}

#[test]
fn projects_are_cached_apart() {
    let (c, a, b) = (ModeCache::new(), RepoId::new(), RepoId::new());
    read(&c, a, &Fake::new(Some(false)), Instant::now());
    assert_eq!(
        (c.mode(a, false), c.mode(b, false)),
        (Mode::Mr, Mode::Direct)
    );
}

#[test]
fn a_restored_mode_stands_until_the_forge_answers() {
    let (c, id, now) = (ModeCache::new(), RepoId::new(), Instant::now());
    assert!(!c.knows(id));
    c.restore(id, true);
    assert!(c.knows(id));
    assert_eq!(c.mode(id, false), Mode::Mr, "stays MR after a restart");
    assert!(
        c.wants_read(id, now, Duration::from_secs(600)),
        "still asked"
    );
    assert_eq!(
        read(&c, id, &Fake::new(None), now),
        Mode::Mr,
        "unreadable: kept"
    );
    assert_eq!(
        read(&c, id, &Fake::new(Some(true)), now),
        Mode::Direct,
        "forge wins"
    );
    c.restore(id, true);
    assert_eq!(
        c.mode(id, false),
        Mode::Direct,
        "a restore never overwrites"
    );
}

#[test]
fn one_cache_serves_the_whole_app() {
    let id = RepoId::new();
    shared().push_refused(id);
    assert_eq!(shared().mode(id, false), Mode::Mr);
}

#[test]
fn unknown_and_unreadable_are_direct_until_a_refused_push_or_a_read_mr() {
    let (c, id, now) = (ModeCache::new(), RepoId::new(), Instant::now());
    assert!(c.direct_allowed(id, false), "nothing known");
    read(&c, id, &Fake::new(None), now);
    assert!(c.direct_allowed(id, false), "unreadable");
    c.push_refused(id);
    assert!(!c.direct_allowed(id, false), "a refused push flips it");
    assert!(c.direct_allowed(id, true), "the override");
    read(&c, id, &Fake::new(Some(true)), now);
    assert!(c.direct_allowed(id, false), "a read Direct clears the flip");
    read(&c, id, &Fake::new(Some(false)), now);
    assert!(!c.direct_allowed(id, false), "read as MR");
    let other = RepoId::new();
    c.restore(other, true);
    assert!(!c.direct_allowed(other, false), "a stored MR stays MR");
}
