use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;

use super::super::codec::{Result, opt_uuid_col, path_col, ts_col, uuid_col};
use crate::domain::{RepoId, SessionId};
use crate::redact::redact_text;

pub const MAX_TRANSCRIPT: u64 = 4 << 20;
const AROUND: usize = 40;

#[derive(Clone, PartialEq, Eq)]
pub struct Excerpt {
    pub text: String,
    pub start: usize,
    pub len: usize,
}

impl std::fmt::Debug for Excerpt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.text.chars().count();
        write!(f, "Excerpt({n} chars, hidden)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SessionHit {
    pub id: SessionId,
    pub title: String,
    pub repo: Option<RepoId>,
    pub repo_name: Option<String>,
    pub harness: String,
    pub started_at: i64,
    pub excerpt: Option<Excerpt>,
}

impl std::fmt::Debug for SessionHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionHit")
            .field("id", &self.id)
            .field("title", &"hidden")
            .field("repo", &self.repo)
            .field("excerpt", &self.excerpt)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub hits: Vec<SessionHit>,
    pub capped: bool,
    pub truncated: usize,
    pub skipped: usize,
}

fn find_ci(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    (0..=hay.len() - needle.len())
        .find(|i| needle.iter().zip(&hay[*i..]).all(|(n, h)| same(*n, *h)))
}

fn excerpt(text: &str, needle: &[char]) -> Option<Excerpt> {
    let starred = needle.contains(&'*');
    for line in text.lines() {
        if !starred && find_ci(&line.chars().collect::<Vec<_>>(), needle).is_none() {
            continue;
        }
        let chars: Vec<char> = redact_text(line).chars().collect();
        let Some(at) = find_ci(&chars, needle) else {
            continue;
        };
        let from = at.saturating_sub(AROUND);
        let to = (at + needle.len() + AROUND).min(chars.len());
        let mut out = String::new();
        let lead = usize::from(from > 0);
        if lead == 1 {
            out.push('…');
        }
        out.extend(
            chars[from..to]
                .iter()
                .map(|c| if c.is_control() { ' ' } else { *c }),
        );
        if to < chars.len() {
            out.push('…');
        }
        return Some(Excerpt {
            text: out,
            start: at - from + lead,
            len: needle.len(),
        });
    }
    None
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Scan {
    excerpt: Option<Excerpt>,
    truncated: bool,
    skipped: bool,
}

fn scan(path: &Path, root: &Path, needle: &[char], cancel: &AtomicBool) -> Scan {
    let skipped = Scan {
        skipped: true,
        ..Scan::default()
    };
    let (Ok(real), Ok(base)) = (path.canonicalize(), root.canonicalize()) else {
        return skipped;
    };
    if !real.starts_with(&base) {
        return skipped;
    }
    let Ok(file) = std::fs::File::open(&real) else {
        return skipped;
    };
    let Ok(meta) = file.metadata() else {
        return skipped;
    };
    if !meta.is_file() {
        return skipped;
    }
    let mut reader = BufReader::new(file.take(MAX_TRANSCRIPT));
    let mut buf = Vec::new();
    while !cancel.load(Ordering::Relaxed) {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return skipped,
        }
        let line = String::from_utf8_lossy(&buf);
        if let Some(e) = excerpt(&line, needle) {
            return Scan {
                excerpt: Some(e),
                ..Scan::default()
            };
        }
    }
    Scan {
        truncated: meta.len() > MAX_TRANSCRIPT,
        ..Scan::default()
    }
}

pub fn search(
    conn: &Connection,
    query: &str,
    cap: usize,
    cancel: &AtomicBool,
    root: &Path,
    profile_dir: Option<&str>,
) -> Result<Found> {
    let needle: Vec<char> = query.trim().chars().collect();
    let mut found = Found::default();
    if needle.is_empty() || cap == 0 {
        return Ok(found);
    }
    let mut stmt = conn.prepare(
        "SELECT s.id, s.harness, s.started_at, s.transcript_path, \
         COALESCE(s.name, s.title, t.title), r.id, r.name \
         FROM session s \
         LEFT JOIN workstream w ON s.workstream = w.id \
         LEFT JOIN task t ON w.task = t.id \
         LEFT JOIN repo r ON r.id = COALESCE(s.repo, w.repo) \
         WHERE ?1 IS NULL OR s.profile_dir = ?1 \
         ORDER BY s.started_at DESC, s.id",
    )?;
    let mut rows = stmt.query([profile_dir])?;
    while let Some(row) = rows.next()? {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let path = path_col(row, 3)?;
        let task_title: Option<String> = row.get(4)?;
        let title = redact_text(&task_title.unwrap_or_else(|| {
            path.file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
        }));
        let title_chars: Vec<char> = title.chars().collect();
        let in_title = find_ci(&title_chars, &needle).is_some();
        let read = scan(&path, root, &needle, cancel);
        if !in_title && read.excerpt.is_none() {
            found.truncated += usize::from(read.truncated);
            found.skipped += usize::from(read.skipped);
            continue;
        }
        if found.hits.len() == cap {
            found.capped = true;
            break;
        }
        found.skipped += usize::from(read.skipped);
        found.hits.push(SessionHit {
            id: SessionId(uuid_col(row, 0, "session.id")?),
            title,
            repo: opt_uuid_col(row, 5, "repo.id")?.map(RepoId),
            repo_name: row.get(6)?,
            harness: row.get(1)?,
            started_at: ts_col(row, 2, "session.started_at")?.unix_timestamp(),
            excerpt: read.excerpt,
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Session, Workstream};
    use crate::store::{Store, repos, sessions, tasks, workstreams};
    use time::macros::datetime;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn find_ci_ignores_case_and_counts_characters() {
        assert_eq!(find_ci(&chars("Fix the Ľóĝíń"), &chars("ľóĝíń")), Some(8));
        assert_eq!(find_ci(&chars("abc"), &chars("abcd")), None);
        assert_eq!(find_ci(&chars("abc"), &[]), None);
        assert_eq!(find_ci(&chars("aXb"), &chars("xb")), Some(1));
    }

    #[test]
    fn the_excerpt_is_one_line_around_the_first_match() {
        let text = "first\nsecond line has the NEEDLE inside\nNEEDLE again";
        let e = excerpt(text, &chars("needle")).unwrap();
        assert_eq!(e.text, "second line has the NEEDLE inside");
        let at: String = e.text.chars().skip(e.start).take(e.len).collect();
        assert_eq!(at, "NEEDLE");
        assert_eq!(excerpt("nothing here", &chars("needle")), None);
    }

    #[test]
    fn a_long_line_is_cut_with_ellipses_and_keeps_the_match_offset() {
        let line = format!("{}needle{}", "a".repeat(100), "b\t".repeat(100));
        let e = excerpt(&line, &chars("needle")).unwrap();
        assert!(e.text.starts_with('…') && e.text.ends_with('…'));
        assert!(!e.text.contains('\t'));
        let at: String = e.text.chars().skip(e.start).take(e.len).collect();
        assert_eq!(at, "needle");
        assert_eq!(e.text.chars().count(), 2 + 40 + 6 + 40);
    }

    #[test]
    fn a_secret_is_masked_in_the_excerpt_and_hidden_from_debug() {
        let fake = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
        let line = format!("tool result: deploy used {fake} today");
        let e = excerpt(&line, &chars("deploy")).unwrap();
        assert!(!e.text.contains(fake) && e.text.contains("********"));
        assert!(!format!("{e:?}").contains("deploy"), "Debug hides the text");
        assert_eq!(excerpt(&line, &chars("ghp_0123")), None, "not findable");
        let hit = SessionHit {
            id: SessionId::new(),
            title: "Fix the login".into(),
            repo: None,
            repo_name: None,
            harness: "h".into(),
            started_at: 0,
            excerpt: Some(e),
        };
        let shown = format!("{hit:?}");
        assert!(
            !shown.contains("login") && !shown.contains("deploy"),
            "{shown}"
        );
    }

    #[test]
    fn a_query_with_stars_still_finds_the_masked_text() {
        let line = "clone https://bob:hunter2@example.com/acme.git";
        let e = excerpt(line, &chars("***@example")).unwrap();
        assert!(e.text.contains("bob:********@example.com"), "{}", e.text);
        assert_eq!(excerpt(line, &chars("hunter2")), None, "not findable");
        let two = format!("{line}\nlater the example host again");
        let e = excerpt(&two, &chars("hunter2@example")).map(|e| e.text);
        assert_eq!(e, None, "a value masked on one line is not found");
    }

    #[test]
    fn a_secret_in_a_transcript_never_reaches_the_hit() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = seed(dir.path());
        let fake = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
        std::fs::write(
            dir.path().join("new.jsonl"),
            format!("{{\"out\":\"deploy token={fake}\"}}\n"),
        )
        .unwrap();
        let no = AtomicBool::new(false);
        let found = search(s.conn(), "deploy", 10, &no, dir.path(), None).unwrap();
        for h in &found.hits {
            let text = h.excerpt.as_ref().unwrap().text.clone();
            assert!(!text.contains("0123456789"), "{text}");
        }
        assert_eq!(found.hits.len(), 2);
    }

    #[test]
    fn a_profile_finds_only_its_own_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = seed(dir.path());
        let no = AtomicBool::new(false);
        let all = search(s.conn(), "deploy", 10, &no, dir.path(), None).unwrap();
        assert_eq!(all.hits.len(), 2);
        let first = all.hits[0].id;
        s.conn()
            .execute(
                "UPDATE session SET profile_dir = CASE WHEN id = ?1 THEN '/w' ELSE '/p' END",
                rusqlite::params![first.0.to_string()],
            )
            .unwrap();
        let work = search(s.conn(), "deploy", 10, &no, dir.path(), Some("/w")).unwrap();
        let ids: Vec<SessionId> = work.hits.iter().map(|h| h.id).collect();
        assert_eq!(ids, [first]);
        let none = search(s.conn(), "deploy", 10, &no, dir.path(), Some("/x")).unwrap();
        assert!(none.hits.is_empty());
    }

    #[test]
    fn a_long_title_stem_is_redacted_too() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = seed(dir.path());
        let stem = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
        let from = dir.path().join("old.jsonl");
        std::fs::rename(&from, dir.path().join(format!("{stem}.jsonl"))).unwrap();
        s.conn()
            .execute(
                "UPDATE session SET transcript_path = ?1 WHERE transcript_path = ?2",
                rusqlite::params![
                    dir.path().join(format!("{stem}.jsonl")).to_str().unwrap(),
                    from.to_str().unwrap()
                ],
            )
            .unwrap();
        let no = AtomicBool::new(false);
        let found = search(s.conn(), "deploy", 10, &no, dir.path(), None).unwrap();
        assert!(found.hits.iter().all(|h| !h.title.contains("0123456789")));
    }

    #[test]
    fn a_transcript_over_the_cap_is_counted_when_its_first_part_holds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = seed(dir.path());
        let big = usize::try_from(MAX_TRANSCRIPT).unwrap() + 10;
        let mut text = "x\n".repeat(big / 2);
        text.push_str("deploy past the cap\n");
        std::fs::write(dir.path().join("mid.jsonl"), text).unwrap();
        let no = AtomicBool::new(false);
        let found = search(s.conn(), "deploy", 10, &no, dir.path(), None).unwrap();
        assert_eq!((found.truncated, found.skipped), (1, 0));
        assert_eq!(found.hits.len(), 2, "the match past the cap is not seen");
    }

    #[test]
    fn a_missing_or_foreign_transcript_is_counted_as_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = seed(dir.path());
        std::fs::remove_file(dir.path().join("new.jsonl")).unwrap();
        let no = AtomicBool::new(false);
        let found = search(s.conn(), "deploy", 10, &no, dir.path(), None).unwrap();
        assert_eq!((found.hits.len(), found.skipped), (1, 1));
        let other = tempfile::tempdir().unwrap();
        let found = search(s.conn(), "deploy", 10, &no, other.path(), None).unwrap();
        assert!(found.hits.is_empty(), "nothing outside the root is read");
        assert_eq!(found.skipped, 3);
    }

    #[test]
    fn a_link_out_of_the_root_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let target = out.path().join("t.jsonl");
        std::fs::write(&target, "deploy\n").unwrap();
        let link = root.path().join("l.jsonl");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let no = AtomicBool::new(false);
        let r = scan(&link, root.path(), &chars("deploy"), &no);
        assert!(r.skipped && r.excerpt.is_none());
        let direct = scan(&target, out.path(), &chars("deploy"), &no);
        assert!(direct.excerpt.is_some());
        assert!(
            scan(root.path(), root.path(), &chars("x"), &no).skipped,
            "a directory"
        );
    }

    #[test]
    fn a_cancelled_scan_stops_between_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        std::fs::write(&p, "a\ndeploy\n").unwrap();
        let yes = AtomicBool::new(true);
        let r = scan(&p, dir.path(), &chars("deploy"), &yes);
        assert_eq!(r, Scan::default());
    }

    fn seed(dir: &Path) -> (Store, Workstream) {
        let s = Store::open_in_memory().unwrap();
        let r = repos::tests::sample("/src/acme");
        repos::insert(s.conn(), &r).unwrap();
        let t = tasks::tests::sample("Fix the login", None);
        tasks::insert(s.conn(), &t).unwrap();
        let w = workstreams::tests::sample(t.id, r.id, "b");
        workstreams::insert(s.conn(), &w).unwrap();
        let add = |name: &str, text: &str, ws, at| {
            let path = dir.join(format!("{name}.jsonl"));
            std::fs::write(&path, text).unwrap();
            let x = Session {
                id: SessionId::new(),
                workstream: ws,
                harness: "harness-a".into(),
                model: "model-a".into(),
                started_at: at,
                ended_at: None,
                transcript_path: path,
            };
            sessions::insert(s.conn(), &x).unwrap();
            x
        };
        add(
            "old",
            "we talked about the Deploy plan",
            None,
            datetime!(2026-01-01 00:00 UTC),
        );
        add(
            "mid",
            "nothing relevant",
            Some(w.id),
            datetime!(2026-01-02 00:00 UTC),
        );
        add(
            "new",
            "line one\nthe deploy failed twice",
            None,
            datetime!(2026-01-03 00:00 UTC),
        );
        (s, w)
    }

    #[test]
    fn hits_come_newest_first_with_excerpts_and_the_title_of_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let (s, w) = seed(dir.path());
        let no = AtomicBool::new(false);
        let found = search(s.conn(), "DEPLOY", 10, &no, dir.path(), None).unwrap();
        let titles: Vec<&str> = found.hits.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(
            titles,
            ["new", "old"],
            "the file stem stands in for a title"
        );
        assert!(!found.capped);
        let e = found.hits[0].excerpt.as_ref().unwrap();
        assert_eq!(e.text, "the deploy failed twice");
        let by_title = search(s.conn(), "login", 10, &no, dir.path(), None).unwrap();
        assert_eq!(by_title.hits.len(), 1);
        let h = &by_title.hits[0];
        assert_eq!(
            (h.title.as_str(), h.excerpt.as_ref()),
            ("Fix the login", None)
        );
        assert_eq!(h.repo, Some(w.repo));
        assert_eq!(h.repo_name.as_deref(), Some("acme"));
        assert_eq!(
            h.started_at,
            datetime!(2026-01-02 00:00 UTC).unix_timestamp()
        );
    }

    #[test]
    fn the_cap_the_cancel_flag_and_an_empty_query_stop_the_read() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = seed(dir.path());
        let no = AtomicBool::new(false);
        let one = search(s.conn(), "deploy", 1, &no, dir.path(), None).unwrap();
        assert_eq!((one.hits.len(), one.capped), (1, true));
        let yes = AtomicBool::new(true);
        assert_eq!(
            search(s.conn(), "deploy", 10, &yes, dir.path(), None).unwrap(),
            Found::default()
        );
        assert_eq!(
            search(s.conn(), "  ", 10, &no, dir.path(), None).unwrap(),
            Found::default()
        );
        assert_eq!(
            search(s.conn(), "deploy", 0, &no, dir.path(), None).unwrap(),
            Found::default()
        );
    }
}
