use super::super::Msg;
use super::super::fixtures::{kinds, loaded};
use super::*;

const DAY: i64 = 86_400;
const NOW: i64 = 1_760_000_000;
const OID: &str = "c0ffee0000000000000000000000000000000001";

fn line(n: u32, oid: Option<&str>, author: &str, time: i64, summary: &str) -> BlameLine {
    BlameLine {
        oid: oid.map(Into::into),
        author: author.into(),
        author_mail: "a@example.com".into(),
        author_time: time,
        summary: summary.into(),
        previous: None,
        line: n,
    }
}

fn key(blob: &str) -> BlameKey {
    BlameKey {
        head: "c0ffee".into(),
        blob: blob.into(),
    }
}

fn three() -> Arc<Vec<BlameLine>> {
    Arc::new(vec![
        line(1, Some(OID), "Ann", NOW - 330 * DAY, "Add the parser"),
        line(2, Some(OID), "Ann", NOW - 3 * DAY, "Fix the parser"),
        line(3, None, "Not Committed Yet", NOW, "Version of a.rs"),
    ])
}

#[test]
fn the_age_wording_table() {
    let cases = [
        (0, "today"),
        (DAY - 1, "today"),
        (DAY, "1 day ago"),
        (3 * DAY, "3 days ago"),
        (29 * DAY, "29 days ago"),
        (30 * DAY, "1 month ago"),
        (65 * DAY, "2 months ago"),
        (364 * DAY, "12 months ago"),
        (365 * DAY, "1 year ago"),
        (3 * 365 * DAY, "3 years ago"),
        (-5 * DAY, "today"),
    ];
    for (ago, want) in cases {
        assert_eq!(blame_age(NOW, NOW - ago), want, "{ago}");
    }
}

#[test]
fn a_result_older_than_the_one_taken_is_dropped() {
    let mut b = Blames::default();
    let first = b.ask("a.rs").unwrap();
    assert!(!b.answered("a.rs"));
    let second = b.ask("a.rs").unwrap();
    assert!(second.seq > first.seq);
    assert_eq!(second.known, None);
    assert!(b.done("a.rs", second.seq, NOW, BlameOut::Fresh(key("b2"), three())));
    assert!(b.answered("a.rs"));
    let late = BlameOut::Fresh(key("b1"), Arc::new(Vec::new()));
    assert!(!b.done("a.rs", first.seq, NOW, late), "older request");
    assert_eq!(b.of("a.rs").map(|(l, _)| l.len()), Some(3));
    let again = b.ask("a.rs").unwrap();
    assert_eq!(
        again.known,
        Some(key("b2")),
        "the cache key goes to the job"
    );
    assert!(b.done("a.rs", again.seq, NOW + DAY, BlameOut::Same(key("b2"))));
    assert_eq!(
        b.of("a.rs").map(|(_, at)| at),
        Some(NOW + DAY),
        "ages count anew"
    );
    let failed = b.ask("a.rs").unwrap();
    assert!(b.done(
        "a.rs",
        failed.seq,
        NOW,
        BlameOut::Failed("untracked".into())
    ));
    assert!(b.of("a.rs").is_none());
    b.forget("a.rs");
    assert!(
        b.done("a.rs", 0, NOW, BlameOut::Same(key("x"))),
        "forgotten"
    );
    b.enabled = false;
    assert_eq!(b.ask("a.rs"), None, "off: no job");
}

#[test]
fn blame_follows_the_saved_line_and_hides_on_touched_or_stale_lines() {
    use mono_core::editor::Command;
    let mut m = crate::testing::editor_model("a.rs", "a\nb\nc\n");
    assert_eq!(blame_line(&m, 1, 3), Some(1), "clean: the same line");
    assert_eq!(blame_line(&m, 1, 5), None, "a blame of another version");
    m.go_to(1, 1);
    m.command(Command::Type("x".into()));
    assert_eq!(blame_line(&m, 1, 3), None, "the line just typed on");
    assert_eq!(blame_line(&m, 2, 3), Some(2));
    let mut d = crate::testing::editor_model("a.rs", "a\nb\nc\n");
    d.select_range(0..2);
    d.command(Command::Delete);
    d.go_to(2, 0);
    d.command(Command::Paste("z\n".into()));
    assert_eq!(d.doc().text().len_lines(), 4);
    assert_eq!(blame_line(&d, 0, 3), Some(1), "b came from line 1");
    assert_eq!(blame_line(&d, 1, 3), Some(2));
    assert_eq!(blame_line(&d, 2, 3), None, "the new line");
}

#[test]
fn the_cursor_line_shows_author_and_age_and_a_card() {
    let mut m = crate::testing::editor_model("a.rs", "x\ny\nz\n");
    let utc2 = LocalZone::fixed(time::UtcOffset::from_hms(2, 0, 0).unwrap());
    let mut blames = Blames::default();
    let b = inline_blame(&m, &blames, &three(), NOW, &utc2).unwrap();
    assert_eq!(b.text, "Ann, 11 months ago");
    assert_eq!(b.line, 0);
    let card = b.card.unwrap();
    assert_eq!(card.author, "Ann");
    assert_eq!(card.email, "a@example.com");
    assert_eq!(card.message, "Add the parser", "the subject at once");
    assert_eq!(card.date, card_date(NOW - 330 * DAY, &utc2));
    assert_eq!(card.short(), "c0ffee0");
    assert_eq!(card.oid, OID);
    blames.ask_message(OID).unwrap();
    blames.message_done(OID, Some("Add the parser\n\nWith a body.\n".into()));
    let b = inline_blame(&m, &blames, &three(), NOW, &utc2).unwrap();
    assert_eq!(b.card.unwrap().message, "Add the parser\n\nWith a body.");
    m.go_to(2, 0);
    let b = inline_blame(&m, &blames, &three(), NOW, &utc2).unwrap();
    assert_eq!(b.text, "Not committed yet");
    assert_eq!(b.card, None, "no card for an uncommitted line");
    m.go_to(3, 0);
    assert_eq!(
        inline_blame(&m, &blames, &three(), NOW, &utc2),
        None,
        "past the blame"
    );
    m.go_to(0, 0);
    let wrong = vec![line(7, Some(OID), "Ann", NOW, "s")];
    assert_eq!(inline_blame(&m, &blames, &wrong, NOW, &utc2), None);
}

#[test]
fn card_dates_are_day_month_year_at_the_offset() {
    let utc2 = LocalZone::fixed(time::UtcOffset::from_hms(2, 0, 0).unwrap());
    assert_eq!(card_date(1_760_000_000, &utc2), "09/10/2025 10:53");
    assert_eq!(card_date(i64::MAX, &utc2), "", "out of range");
}

#[test]
fn a_message_is_read_once_per_commit_and_kept() {
    let mut b = Blames::default();
    assert_eq!(b.ask_message(OID).as_deref(), Some(OID));
    assert_eq!(b.ask_message(OID), None, "in flight");
    assert_eq!(b.ask_message("--help"), None, "not a commit id");
    b.message_done("ffff", Some("never asked".into()));
    assert_eq!(b.message("ffff"), None);
    b.message_done(OID, None);
    assert_eq!(b.message(OID), None, "failed: the subject stays");
    assert_eq!(b.ask_message(OID), None, "not asked again");
    let other = "c0ffee0000000000000000000000000000000002";
    b.ask_message(other);
    b.message_done(other, Some("Subject\n".into()));
    assert_eq!(b.message(other), Some("Subject"));
}

#[test]
fn the_card_opens_copies_and_reads_its_message_through_the_model() {
    use super::super::{EditorInput, Input};
    let mut m = loaded();
    m.update(Msg::OpenAt("a.rs".into(), 1));
    let doc = Arc::new(crate::testing::editor_model("a.rs", "x\ny\nz\n"));
    m.update(Msg::DocLoaded("a.rs".into(), Ok(doc)));
    let input = |input| Msg::Edit {
        group: 0,
        rel: "a.rs".into(),
        input: EditorInput {
            input,
            rows: 10,
            cols: 40,
        },
    };
    let fx = m.update(input(Input::BlameCard(OID.into())));
    assert!(matches!(fx.as_slice(), [Effect::CommitMessage(o)] if o == OID));
    assert!(
        m.update(input(Input::BlameCard(OID.into()))).is_empty(),
        "once"
    );
    m.update(Msg::CommitMessage {
        oid: OID.into(),
        text: Some("Full\n\nbody".into()),
    });
    assert_eq!(m.editors.blames.message(OID), Some("Full\n\nbody"));
    let fx = m.update(input(Input::CopySha(OID.into())));
    assert!(matches!(fx.as_slice(), [Effect::CopyText(o)] if o == OID));
    m.update(input(Input::OpenCommit(OID.into())));
    let tab = super::super::Tab::Diff(super::super::super::diff::DiffKey::Commit(OID.into()));
    assert_eq!(m.tabs.active(), Some(&tab), "the commit's diff tab");
}

#[test]
fn blame_is_asked_on_open_after_a_save_and_when_head_moves() {
    let mut m = loaded();
    m.update(Msg::OpenAt("a.rs".into(), 1));
    let doc = Arc::new(crate::testing::editor_model("a.rs", "x\ny\nz\n"));
    let fx = m.update(Msg::DocLoaded("a.rs".into(), Ok(doc)));
    assert_eq!(kinds(&fx), ["minimap", "blame"], "the bars, then blame");
    let Some(Effect::Blame(job)) = fx.into_iter().find(|e| matches!(e, Effect::Blame(_))) else {
        unreachable!("checked above")
    };
    let out = Arc::new(BlameOut::Fresh(key("b"), three()));
    let fx = m.update(Msg::Blamed {
        rel: "a.rs".into(),
        seq: job.seq,
        now_unix: NOW,
        out,
    });
    assert!(fx.is_empty());
    let group = m.tabs.focus_group();
    let shown = m.inline_blame_of(group, "a.rs", &LocalZone::utc());
    assert_eq!(shown.map(|b| b.text), Some("Ann, 11 months ago".into()));
    assert_eq!(
        m.inline_blame_of(group + 1, "a.rs", &LocalZone::utc()),
        None
    );
    assert!(m.update(Msg::InlineBlame(false)).is_empty());
    assert_eq!(m.inline_blame_of(group, "a.rs", &LocalZone::utc()), None);
    assert_eq!(kinds(&m.update(Msg::InlineBlame(true))), ["blame"]);
    assert!(m.update(Msg::InlineBlame(true)).is_empty(), "already on");
    let rels = m.editors.open_files();
    assert_eq!(rels, ["a.rs"]);
}

#[test]
fn card_dates_wear_the_offset_of_their_own_side_of_a_switch() {
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    assert_eq!(card_date(1_784_116_800, &kyiv), "15/07/2026 15:00");
    assert_eq!(card_date(1_768_478_400, &kyiv), "15/01/2026 14:00");
}
