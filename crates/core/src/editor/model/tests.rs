use super::saving::{Facts, Reaction, decide, trailing_fix};
use super::*;
use crate::editor::hunks::HunkKind;
use Reaction::{Ask, Ignore, Reload, Same};
use TrailingNewline::{Ensure, Keep, Strip};

fn model(text: &str, rel: &str) -> EditorModel {
    EditorModel::from_bytes(text.as_bytes(), rel).unwrap()
}

fn typed(m: &mut EditorModel, s: &str) {
    for c in s.chars() {
        m.command(Command::Type(c.to_string()));
    }
}

#[test]
fn a_rust_file_loads_parsed_with_its_language_and_indent() {
    let m = model("fn main() {\n    let x = 1;\n}\n", "src/main.rs");
    assert_eq!(m.syntax_state.lang, Some(Lang::Rust));
    assert!(m.syntax_state.tree.is_some());
    assert_eq!(m.indent(), Indent::Spaces(4));
    assert!(!m.read_only() && !m.is_dirty());
    let plain = model("notes\n", "notes.txt");
    assert_eq!(plain.syntax_state.lang, None);
    let mut plain = plain;
    assert!(plain.parse_job(0..10).is_none(), "no grammar, no parse");
    let map = plain.minimap_job().expect("plain text still has bars");
    plain.minimap_done(map.run());
    assert!(plain.minimap_job().is_none(), "current");
    assert!(plain.highlighted(0..10), "nothing to wait for");
    assert!(plain.symbols().is_none(), "plain text has no symbols");
    assert!(matches!(
        EditorModel::from_bytes(b"\0\x01", "a.bin"),
        Err(LoadError::Binary)
    ));
}

#[test]
fn a_lossy_file_is_read_only() {
    let mut m = EditorModel::from_bytes(b"\xEF\xBB\xBFa\xFF", "a.txt").unwrap();
    assert!(m.read_only());
    assert!(!m.command(Command::Type("x".into())));
    assert!(!m.command(Command::Move(Motion::Right, false)));
    assert_eq!(m.doc().selection().head, 1, "moving still works");
    assert!(m.save_job(TrailingNewline::Keep).is_err());
}

fn save(m: &mut EditorModel, path: &std::path::Path) -> Result<Option<SaveJob>, SaveError> {
    let job = m
        .save_job(TrailingNewline::Keep)
        .unwrap()
        .expect("no save in flight");
    m.saved(job.run(path))
}

#[test]
fn saving_writes_the_original_encoding_and_line_ending_and_marks_clean() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode("«±»\r\n§°\r\n");
    std::fs::write(&path, &bytes).unwrap();
    let mut m = EditorModel::load(&path, "a.txt").unwrap();
    m.command(Command::Move(Motion::DocEnd, false));
    typed(&mut m, "©®");
    assert!(m.is_dirty());
    let job = m.save_job(TrailingNewline::Keep).unwrap().unwrap();
    typed(&mut m, "!");
    assert!(matches!(m.saved(job.run(&path)), Ok(None)));
    assert!(m.is_dirty(), "typed after the save was asked");
    let (want, _, _) = encoding_rs::WINDOWS_1251.encode("«±»\r\n§°\r\n©®");
    assert_eq!(std::fs::read(&path).unwrap(), want.as_ref());
    m.command(Command::Undo);
    assert!(!m.is_dirty(), "undo back to the saved step");
    typed(&mut m, "日");
    let err = save(&mut m, &path).unwrap_err().to_string();
    assert!(err.contains("windows-1251"), "{err}");
    m.command(Command::Undo);
    let gone = dir.path().join("no/such/dir/a.txt");
    let err = save(&mut m, &gone).unwrap_err().to_string();
    assert!(err.contains("no/such/dir"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), want.as_ref());
    std::fs::remove_file(&path).unwrap();
    typed(&mut m, "!");
    assert!(matches!(save(&mut m, &path), Ok(None)));
    assert!(path.exists() && !m.is_dirty());
}

#[test]
fn saves_go_one_at_a_time_and_the_one_asked_meanwhile_follows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "a\n").unwrap();
    let mut m = EditorModel::load(&path, "a.txt").unwrap();
    typed(&mut m, "x");
    let first = m.save_job(TrailingNewline::Keep).unwrap().unwrap();
    typed(&mut m, "y");
    assert!(
        m.save_job(TrailingNewline::Keep).unwrap().is_none(),
        "waits for the first"
    );
    let stray = first.lost();
    let next = m
        .saved(first.run(&path))
        .unwrap()
        .expect("the second save follows");
    assert!(m.saved(stray).unwrap().is_none());
    assert!(m.is_dirty(), "the second save has not landed");
    assert!(matches!(m.saved(next.run(&path)), Ok(None)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "xya\n");
    assert!(!m.is_dirty());
    typed(&mut m, "z");
    let job = m.save_job(TrailingNewline::Keep).unwrap().unwrap();
    assert!(m.save_job(TrailingNewline::Keep).unwrap().is_none());
    assert!(matches!(m.saved(job.lost()), Err(SaveError::Failed(e)) if e == "the save stopped"));
    assert!(
        m.save_job(TrailingNewline::Keep).unwrap().is_some(),
        "nothing is in flight now"
    );
}

#[test]
fn a_parse_job_runs_only_when_something_is_behind() {
    let mut m = model("fn a() {}\n", "a.rs");
    assert!(!m.highlighted(0..10));
    let job = m.parse_job(0..10).expect("no highlights yet");
    assert!(m.parse_job(0..10).is_none(), "one in flight");
    m.parsed(job.run());
    assert!(m.highlighted(0..2));
    assert!(m.parse_job(0..2).is_none(), "covered and current");
    assert!(!m.spans(0).is_empty());
    assert!(m.spans(50).is_empty());
    m.command(Command::Type("x".into()));
    assert!(m.parse_job(0..2).is_some(), "an edit makes it behind");
}

#[test]
fn a_late_parse_for_an_older_version_neither_wins_nor_touches_undo() {
    let mut m = model("fn a() {}\n", "a.rs");
    m.command(Command::Move(Motion::DocEnd, false));
    typed(&mut m, "let");
    let old = m.parse_job(0..10).unwrap();
    let old_version = m.doc().version();
    typed(&mut m, " x = 1;");
    m.command(Command::Undo);
    m.command(Command::Redo);
    m.syntax_state.parsing = false;
    let new = m.parse_job(0..10).unwrap();
    let newest = m.doc().version();
    m.parsed(new.run());
    let spans_before: Vec<Span> = m.spans(1).to_vec();
    let undo_before = m.doc().can_undo();
    let text_before = m.doc().text().to_string();
    m.parsed(old.run());
    assert_eq!(m.spans(1), spans_before.as_slice(), "older spans dropped");
    assert_eq!(m.syntax_state.tree_version, newest);
    assert!(old_version < newest);
    assert_eq!(m.doc().can_undo(), undo_before);
    assert_eq!(m.doc().text().to_string(), text_before);
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), "fn a() {}\n");
}

#[test]
fn an_older_tree_is_kept_as_a_base_and_newer_edits_stay_pending() {
    let mut m = model("fn a() {}\n", "a.rs");
    m.command(Command::Move(Motion::DocEnd, false));
    typed(&mut m, "fn");
    let job = m.parse_job(0..5).unwrap();
    let v = m.doc().version();
    typed(&mut m, " b() {}");
    m.parsed(job.run());
    assert_eq!(m.syntax_state.tree_version, v);
    assert!(m.syntax_state.pending.iter().all(|(pv, _)| *pv > v));
    assert!(!m.syntax_state.pending.is_empty());
    let next = m.parse_job(0..5).unwrap().run();
    m.parsed(next);
    assert!(m.syntax_state.pending.is_empty());
    let full = syntax::parse(Lang::Rust, m.doc().text(), None).unwrap();
    assert_eq!(
        m.syntax_state.tree.as_ref().unwrap().root_node().to_sexp(),
        full.root_node().to_sexp()
    );
}

#[test]
fn spans_stay_on_their_lines_while_a_new_line_is_being_parsed() {
    let mut m = model("// a\nfn b() {}\n// c\n", "a.rs");
    let job = m.parse_job(0..3).unwrap();
    m.parsed(job.run());
    let comment = m.spans(2).to_vec();
    assert!(!comment.is_empty());
    m.command(Command::Click(0, false));
    m.command(Command::Newline);
    assert_eq!(
        m.spans(3),
        comment.as_slice(),
        "the comment moved down with its line"
    );
    m.command(Command::Backspace);
    assert_eq!(m.spans(2), comment.as_slice(), "and back up");
}

#[test]
fn highlight_windows_follow_edits_above_and_drop_when_cut_through() {
    let spans = |n: usize| {
        (0..n)
            .map(|i| {
                vec![Span {
                    range: 0..1,
                    class: i,
                }]
            })
            .collect()
    };
    let mut h = Highlights {
        version: 1,
        lines: 10..13,
        spans: spans(3),
    };
    let edit = |row: usize, old: usize, new: usize| InputEdit {
        start_byte: 0,
        old_end_byte: 0,
        new_end_byte: 0,
        start_position: tree_sitter::Point::new(row, 0),
        old_end_position: tree_sitter::Point::new(old, 0),
        new_end_position: tree_sitter::Point::new(new, 0),
    };
    assert!(h.shift(&edit(2, 2, 4)), "two lines added above");
    assert_eq!(h.lines, 12..15);
    assert!(h.shift(&edit(0, 3, 0)), "three removed above");
    assert_eq!(h.lines, 9..12);
    assert!(h.shift(&edit(20, 20, 25)), "below: nothing");
    assert_eq!(h.lines, 9..12);
    assert!(h.shift(&edit(5, 5, 5)), "same lines");
    assert!(
        !h.shift(&edit(8, 10, 8)),
        "an edit through the top edge drops it"
    );
    assert!(
        h.shift(&edit(10, 12, 10)),
        "a removal inside, past the bottom"
    );
    assert_eq!(h.lines, 9..11);
}

#[test]
fn a_line_changed_in_a_local_commit_is_a_committed_hunk_and_not_an_uncommitted_one() {
    let mut m = model("a\nB\nc\n", "a.txt");
    m.set_base(1, Some("a\nB\nc\n".into()));
    m.set_committed_base(Some("a\nb\nc\n".into()));
    let job = m.hunk_job().unwrap();
    m.hunks_done(job.run());
    assert!(m.hunks().is_empty(), "nothing since HEAD");
    assert_eq!(
        m.committed_hunks(),
        [Hunk {
            kind: HunkKind::Modified,
            lines: 1..2,
        }]
    );
    assert!(m.hunk_job().is_none(), "current");
    m.set_committed_base(None);
    let job = m.hunk_job().expect("a new committed base asks again");
    m.hunks_done(job.run());
    assert!(m.committed_hunks().is_empty(), "pushed: no committed bars");
}

#[test]
fn hunks_carry_the_version_and_the_head_generation() {
    let mut m = model("a\nb\n", "a.txt");
    assert!(m.hunk_job().is_none(), "no base yet");
    m.set_base(3, Some("a\n".into()));
    let job = m.hunk_job().unwrap();
    assert!(m.hunk_job().is_none(), "one in flight");
    m.hunks_done(job.run());
    assert_eq!(m.hunks()[0].kind, HunkKind::Added);
    assert!(m.hunk_job().is_none(), "current");
    m.set_base(2, Some(String::new()));
    assert!(m.hunk_job().is_none());
    m.set_base(4, Some("a\nb\n".into()));
    let newer = m.hunk_job().unwrap();
    typed(&mut m, "x");
    m.hunks_done(newer.run());
    assert!(m.hunks().is_empty(), "no change against the new HEAD");
    let late = HunksDone {
        version: 0,
        generation: 3,
        list: vec![Hunk {
            kind: HunkKind::Added,
            lines: 0..1,
        }],
        committed: Vec::new(),
        seq: 0,
    };
    m.hunks_done(late);
    assert!(m.hunks().is_empty(), "older result dropped");
    let job = m.hunk_job().unwrap();
    m.hunks_done(job.run());
    assert_eq!(m.hunks()[0].kind, HunkKind::Modified);
    m.set_base(5, None);
    assert!(m.hunks().is_empty() && m.hunk_job().is_none());
}

#[test]
fn every_command_reaches_the_document() {
    let mut m = model("fn f() {\n    x\n}\n", "a.rs");
    let cases: Vec<(Command, &str)> = vec![
        (Command::Click(14, false), "fn f() {\n    x\n}\n"),
        (Command::Newline, "fn f() {\n    x\n    \n}\n"),
        (Command::Type("y".into()), "fn f() {\n    x\n    y\n}\n"),
        (Command::Backspace, "fn f() {\n    x\n    \n}\n"),
        (Command::Indent, "fn f() {\n    x\n        \n}\n"),
        (Command::Outdent, "fn f() {\n    x\n    \n}\n"),
        (Command::Paste("z".into()), "fn f() {\n    x\n    z\n}\n"),
        (
            Command::Move(Motion::Left, true),
            "fn f() {\n    x\n    z\n}\n",
        ),
        (Command::Cut, "fn f() {\n    x\n    \n}\n"),
        (Command::Undo, "fn f() {\n    x\n    z\n}\n"),
        (Command::Redo, "fn f() {\n    x\n    \n}\n"),
        (
            Command::Move(Motion::DocStart, false),
            "fn f() {\n    x\n    \n}\n",
        ),
        (Command::Delete, "n f() {\n    x\n    \n}\n"),
        (Command::Word(0), "n f() {\n    x\n    \n}\n"),
        (Command::SelectAll, "n f() {\n    x\n    \n}\n"),
    ];
    for (cmd, want) in cases {
        let label = format!("{cmd:?}");
        m.command(cmd);
        assert_eq!(m.doc().text().to_string(), want, "{label}");
    }
    assert_eq!(m.doc().selection().range(), 0..m.doc().text().len_chars());
}

#[test]
fn brackets_follow_the_cursor_and_go_to_line_lands_on_the_line() {
    let mut m = model("fn f() {\n    x\n}\n", "a.rs");
    assert_eq!(m.brackets(), None);
    m.command(Command::Click(7, false));
    assert_eq!(m.brackets(), Some((7, 15)));
    m.go_to_line(1);
    assert_eq!(m.doc().selection(), Selection::cursor(9));
    m.go_to_line(99);
    assert_eq!(m.doc().line_col(m.doc().selection().head).0, 3);
}

#[test]
fn a_save_does_not_clobber_a_file_changed_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "mine\n").unwrap();
    let mut m = EditorModel::load(&path, "a.txt").unwrap();
    std::fs::write(&path, "an agent's\n").unwrap();
    typed(&mut m, "x");
    assert!(
        matches!(save(&mut m, &path), Err(SaveError::ChangedOnDisk)),
        "saved over a change made on disk"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "an agent's\n");
    assert!(m.is_dirty(), "the edits are kept");
}

#[test]
fn an_old_highlight_result_lands_on_the_lines_its_text_moved_to() {
    let mut m = model("// a\nfn b() {}\n// c\n", "a.rs");
    let first = m.parse_job(0..3).unwrap();
    m.parsed(first.run());
    let comment = m.spans(2).to_vec();
    m.command(Command::Type("x".into()));
    let late = m.parse_job(0..3).unwrap();
    m.command(Command::Click(0, false));
    m.command(Command::Newline);
    m.parsed(late.run());
    assert_eq!(
        m.spans(3),
        comment.as_slice(),
        "the comment's colours moved down with it"
    );
}

#[test]
fn ctrl_d_and_ctrl_slash_follow_the_language() {
    let mut m = model("let a = a;\n", "a.rs");
    m.command(Command::Click(4, false));
    assert!(
        !m.command(Command::SelectNext),
        "a selection change, no edit"
    );
    assert_eq!(m.doc().selection().range(), 4..5);
    m.command(Command::SelectNext);
    assert_eq!(m.doc().selection().range(), 8..9);
    assert!(m.command(Command::ToggleComment));
    assert_eq!(m.doc().text().to_string(), "// let a = a;\n");
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), "let a = a;\n");
    let mut json = model("{}\n", "a.json");
    assert!(
        !json.command(Command::ToggleComment),
        "JSON has no comments"
    );
    let mut plain = model("x\n", "notes.txt");
    assert!(
        !plain.command(Command::ToggleComment),
        "no language, no token"
    );
    let mut yaml = model("a: 1\n", "a.yml");
    yaml.command(Command::ToggleComment);
    assert_eq!(yaml.doc().text().to_string(), "# a: 1\n");
}

#[test]
fn go_to_clamps_line_and_column() {
    let mut m = model("ab\ncdef\n", "a.txt");
    m.go_to(1, 2);
    assert_eq!(m.doc().selection(), Selection::cursor(5));
    m.go_to(1, 99);
    assert_eq!(m.doc().selection(), Selection::cursor(7));
    m.go_to(99, 0);
    assert_eq!(m.doc().line_col(m.doc().selection().head), (2, 0));
    m.select_range(3..5);
    assert_eq!(m.doc().selection().range(), 3..5);
}

#[test]
fn a_language_picked_reparses_and_drops_the_old_parse() {
    let mut m = model("# x\n", "a.txt");
    assert_eq!(m.lang(), None);
    m.set_lang(Some(Lang::Python));
    let job = m.parse_job(0..5).expect("parsed in the picked language");
    m.set_lang(Some(Lang::Shell));
    m.set_lang(Some(Lang::Shell));
    let fresh = m.parse_job(0..5).expect("a parse in the new language");
    m.parsed(job.run());
    assert!(!m.highlighted(0..1), "the Python parse was not taken");
    m.parsed(fresh.run());
    assert!(m.highlighted(0..1));
    assert_eq!(m.lang(), Some(Lang::Shell));
    m.set_lang(None);
    assert!(m.highlighted(0..1));
    let folds = m.parse_job(0..5).expect("plain text folds by indentation");
    m.parsed(folds.run());
    assert!(m.parse_job(0..5).is_none());
}

#[test]
fn indent_line_ending_and_encoding_are_picked_for_the_next_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "a\r\nb\n\tc\n").unwrap();
    let mut m = EditorModel::load(&path, "a.txt").unwrap();
    assert_eq!(
        (m.line_ending_name(), m.encoding_name().as_str()),
        ("Mixed", "UTF-8")
    );
    assert!(!m.is_dirty());
    m.set_indent(Indent::Spaces(2));
    assert_eq!(m.indent(), Indent::Spaces(2));
    assert!(m.set_line_ending(true));
    assert_eq!(m.line_ending_name(), "CRLF");
    assert!(m.is_dirty(), "the file has other line endings");
    assert!(m.set_encoding(SaveEncoding::Utf8Bom));
    assert_eq!(m.encoding_name(), "UTF-8 BOM");
    assert!(matches!(save(&mut m, &path), Ok(None)));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"\xEF\xBB\xBFa\r\nb\r\n\tc\r\n"
    );
    assert!(!m.is_dirty(), "the file now has what was picked");
    assert!(m.set_encoding(SaveEncoding::AsOpened));
    assert_eq!(m.opened_encoding_name(), "UTF-8");
    assert!(m.is_dirty());
    assert!(m.set_line_ending(false));
    assert_eq!(m.line_ending_name(), "LF");
    let mut lossy = EditorModel::from_bytes(b"\xEF\xBB\xBFa\xFF", "a.txt").unwrap();
    assert!(!lossy.set_line_ending(true) && !lossy.set_encoding(SaveEncoding::Utf8));
    let names = [
        (
            Encoding::Utf16 {
                little: true,
                bom: true,
            },
            "UTF-16 LE",
        ),
        (
            Encoding::Utf16 {
                little: false,
                bom: false,
            },
            "UTF-16 BE",
        ),
        (Encoding::Legacy(encoding_rs::WINDOWS_1251), "windows-1251"),
        (Encoding::Utf8 { bom: false }, "UTF-8"),
    ];
    for (e, name) in names {
        assert_eq!(encoding_name(e), name);
    }
}

#[test]
fn the_trailing_newline_policy_is_an_edit_before_the_save() {
    let fix = |t: &str, p| trailing_fix(&Rope::from_str(t), p);
    assert_eq!(fix("a", Keep), None);
    assert_eq!(fix("a", Ensure), Some((1..1, "\n".into())));
    assert_eq!(fix("a\n", Ensure), None);
    assert_eq!(fix("", Ensure), None, "an empty file stays empty");
    assert_eq!(fix("a\n\n\n", Strip), Some((1..4, String::new())));
    assert_eq!(fix("a", Strip), None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "x").unwrap();
    let mut m = EditorModel::load(&path, "a.txt").unwrap();
    let job = m.save_job(Ensure).unwrap().unwrap();
    assert_eq!(
        m.doc().text().to_string(),
        "x\n",
        "the buffer holds what is written"
    );
    assert!(m.saved(job.run(&path)).unwrap().is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\n");
    assert!(!m.is_dirty());
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), "x", "the policy's edit undoes");
    let job = m.save_job(Strip).unwrap().unwrap();
    m.saved(job.run(&path)).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x");
}

fn found(m: &EditorModel, text: &str) -> Found {
    m.find_job(Query {
        text: text.into(),
        case: true,
        word: false,
    })
    .run()
}

#[test]
fn replace_one_steps_through_and_replace_all_is_one_undo() {
    let mut m = model("a b a b a\n", "a.txt");
    let f = found(&m, "a");
    assert_eq!(f.matches.len(), 3);
    assert_eq!(m.replace_one(&f, "xyz"), Some(false));
    assert_eq!(m.doc().selection().range(), 0..1);
    assert_eq!(m.replace_one(&f, "xyz"), Some(true));
    assert_eq!(m.doc().text().to_string(), "xyz b a b a\n");
    assert_eq!(m.doc().selection().range(), 6..7, "the next match, moved");
    assert_eq!(
        m.replace_one(&f, "xyz"),
        None,
        "found is of an older version"
    );
    let f = found(&m, "a");
    m.select_range(10..11);
    assert_eq!(m.replace_one(&f, "q"), Some(true));
    assert_eq!(m.doc().selection().range(), 6..7, "wrapped to the first");
    let f = found(&m, "b");
    assert_eq!(m.replace_all(&f, "BB"), Some(2));
    assert_eq!(m.doc().text().to_string(), "xyz BB a BB q\n");
    assert_eq!(m.replace_all(&f, "BB"), None, "stale");
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), "xyz b a b q\n", "one step");
    let mut one = model("a\n", "a.txt");
    let f = found(&one, "a");
    one.select_range(0..1);
    assert_eq!(one.replace_one(&f, "b"), Some(true));
    assert_eq!(one.doc().selection().range(), 1..1);
}

#[test]
fn a_big_replace_all_drops_the_highlights_until_the_next_parse() {
    let text = "x\n".repeat(SHIFT_LIMIT + 5);
    let mut m = model(&text, "a.py");
    let job = m.parse_job(0..40).unwrap();
    m.parsed(job.run());
    assert!(m.highlighted(0..40));
    let f = found(&m, "x");
    m.replace_all(&f, "y");
    assert!(m.syntax_state.highlights.is_none());
    let job = m.parse_job(0..40).unwrap();
    m.parsed(job.run());
    assert!(m.highlighted(0..40), "undo survives and parsing goes on");
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), text);
}

#[test]
fn the_reload_decision_table() {
    let a = Some(DiskStamp::of(b"a"));
    let b = Some(DiskStamp::of(b"b"));
    let table = [
        ((false, true, a, b, true, false), Ignore),
        ((false, false, a, a, true, false), Same),
        ((true, false, None, None, true, false), Same),
        ((false, false, a, None, true, false), Ask(External::Deleted)),
        ((true, false, a, None, true, true), Ask(External::Deleted)),
        ((false, false, a, b, true, false), Reload),
        ((true, false, a, b, true, false), Ask(External::Changed)),
        ((true, false, a, b, true, true), Reload),
        ((false, false, a, b, false, false), Ask(External::Changed)),
        ((false, false, None, b, true, false), Reload),
    ];
    for ((dirty, saving, known, now, ok, asked), want) in table {
        let facts = Facts {
            dirty,
            saving,
            known,
            now,
            decodable: ok,
            asked,
        };
        assert_eq!(
            decide(facts),
            want,
            "{dirty} {saving} {known:?} {now:?} {ok} {asked}"
        );
    }
}

fn on_disk(text: &str) -> (tempfile::TempDir, std::path::PathBuf, EditorModel) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, text).unwrap();
    let m = EditorModel::load(&path, "a.txt").unwrap();
    (dir, path, m)
}

#[test]
fn an_unmodified_buffer_reloads_silently_and_undo_gets_the_old_text() {
    let (_d, path, mut m) = on_disk("one\ntwo\nthree\n");
    m.go_to(2, 3);
    std::fs::write(&path, "one\nTWO\nthree\n").unwrap();
    m.checked(m.check_job(5, false).run(&path));
    assert_eq!(m.doc().text().to_string(), "one\nTWO\nthree\n");
    assert_eq!(m.doc().line_col(m.doc().selection().head), (2, 3));
    assert!(!m.is_dirty() && m.external() == External::None);
    m.checked(m.check_job(6, false).run(&path));
    assert_eq!(m.doc().text().to_string(), "one\nTWO\nthree\n");
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), "one\ntwo\nthree\n");
    assert!(m.is_dirty());
    assert!(matches!(save(&mut m, &path), Ok(None)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\nthree\n");
}

#[test]
fn a_dirty_buffer_asks_and_keep_mine_lets_the_save_overwrite() {
    let (_d, path, mut m) = on_disk("mine\n");
    typed(&mut m, "x");
    std::fs::write(&path, "theirs\n").unwrap();
    m.checked(m.check_job(3, false).run(&path));
    assert_eq!(m.external(), External::Changed);
    assert_eq!(m.doc().text().to_string(), "xmine\n", "the edits are kept");
    std::fs::write(&path, "mine\n").unwrap();
    let old = m.check_job(2, false).run(&path);
    m.checked(old);
    assert_eq!(m.external(), External::Changed);
    std::fs::write(&path, "theirs\n").unwrap();
    m.keep_mine();
    assert_eq!(m.external(), External::None);
    assert!(
        matches!(save(&mut m, &path), Ok(None)),
        "an explicit overwrite"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "xmine\n");
}

#[test]
fn reload_from_the_bar_takes_the_file_and_undo_keeps_the_edits() {
    let (_d, path, mut m) = on_disk("mine\n");
    typed(&mut m, "x");
    std::fs::write(&path, "theirs\n").unwrap();
    m.checked(m.check_job(1, false).run(&path));
    assert_eq!(m.external(), External::Changed);
    m.checked(m.check_job(1, true).run(&path));
    assert_eq!(m.doc().text().to_string(), "theirs\n");
    assert!(!m.is_dirty() && m.external() == External::None);
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), "xmine\n", "nothing is lost");
}

#[test]
fn a_deleted_file_asks_and_keep_writes_it_again() {
    let (_d, path, mut m) = on_disk("a\n");
    std::fs::remove_file(&path).unwrap();
    m.checked(m.check_job(1, false).run(&path));
    assert_eq!(m.external(), External::Deleted);
    m.keep_mine();
    m.checked(m.check_job(2, false).run(&path));
    assert_eq!(m.external(), External::None, "gone, as kept");
    assert!(matches!(save(&mut m, &path), Ok(None)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    m.checked(m.check_job(3, false).run(&path));
    assert_eq!(m.external(), External::Changed);
}

#[test]
fn a_check_during_a_save_is_left_to_the_save() {
    let (_d, path, mut m) = on_disk("a\n");
    typed(&mut m, "x");
    let check = m.check_job(1, false);
    let job = m.save_job(TrailingNewline::Keep).unwrap().unwrap();
    std::fs::write(&path, "b\n").unwrap();
    m.checked(check.run(&path));
    assert_eq!(m.external(), External::None, "ignored while saving");
    assert!(matches!(
        m.saved(job.run(&path)),
        Err(SaveError::ChangedOnDisk)
    ));
    m.checked(m.check_job(2, false).run(&path));
    assert_eq!(m.external(), External::Changed);
    let (_d, path, mut m) = on_disk("a\n");
    let check = m.check_job(1, false).run(&path);
    typed(&mut m, "x");
    assert!(matches!(save(&mut m, &path), Ok(None)));
    m.checked(check);
    assert_eq!(m.doc().text().to_string(), "xa\n");
}

#[test]
fn a_reload_asked_while_typing_patches_the_newer_text() {
    let (_d, path, mut m) = on_disk("mine\n");
    typed(&mut m, "x");
    std::fs::write(&path, "theirs\n").unwrap();
    let job = m.check_job(1, true);
    typed(&mut m, "y");
    assert_eq!(m.checked(job.run(&path)), CheckEnd::Again { reload: true });
    assert_eq!(m.doc().text().to_string(), "xymine\n");
    assert_eq!(m.checked(m.check_job(1, true).run(&path)), CheckEnd::Done);
    assert_eq!(m.doc().text().to_string(), "theirs\n");
    m.command(Command::Undo);
    assert_eq!(m.doc().text().to_string(), "xymine\n", "both edits kept");
}

fn unreadable(path: &std::path::Path) {
    std::fs::remove_file(path).unwrap();
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(made.success());
}

#[test]
fn a_file_that_stops_being_readable_still_shows_the_bar() {
    let (_d, path, mut m) = on_disk("mine\n");
    typed(&mut m, "x");
    unreadable(&path);
    assert!(matches!(save(&mut m, &path), Err(SaveError::ChangedOnDisk)));
    m.checked(m.check_job(1, false).run(&path));
    assert_eq!(m.external(), External::Changed, "the refusal is on screen");
    let (_d, path, mut m) = on_disk("mine\n");
    unreadable(&path);
    m.checked(m.check_job(1, false).run(&path));
    assert_eq!(m.external(), External::Changed);
}

#[test]
fn a_reload_press_lands_after_a_newer_snapshots_check() {
    let (_d, path, mut m) = on_disk("mine\n");
    typed(&mut m, "x");
    std::fs::write(&path, "theirs\n").unwrap();
    m.checked(m.check_job(1, false).run(&path));
    assert_eq!(m.external(), External::Changed);
    let pressed = m.check_job(1, true).run(&path);
    m.checked(m.check_job(2, false).run(&path));
    m.checked(pressed);
    assert_eq!(m.doc().text().to_string(), "theirs\n", "the press counted");
}

#[test]
fn a_reload_that_cannot_read_the_file_says_why_and_keep_mine_overwrites() {
    let (_d, path, mut m) = on_disk("mine\n");
    typed(&mut m, "x");
    unreadable(&path);
    m.checked(m.check_job(1, false).run(&path));
    let end = m.checked(m.check_job(1, true).run(&path));
    assert!(
        matches!(end, CheckEnd::Refused(ref why) if why.contains("regular")),
        "{end:?}"
    );
    assert_eq!(m.doc().text().to_string(), "xmine\n");
    m.keep_mine();
    assert!(
        matches!(save(&mut m, &path), Ok(None)),
        "an explicit overwrite"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "xmine\n");
    std::fs::write(&path, b"\0\x01\x02").unwrap();
    m.checked(m.check_job(2, false).run(&path));
    let end = m.checked(m.check_job(2, true).run(&path));
    assert!(
        matches!(end, CheckEnd::Refused(ref why) if why.contains("binary")),
        "{end:?}"
    );
    assert_eq!(m.external(), External::Changed);
    let job = m.save_job(TrailingNewline::Keep).unwrap().unwrap();
    unreadable(&path);
    m.disk_state.external = External::None;
    assert_eq!(m.checked(m.check_job(3, false).run(&path)), CheckEnd::Done);
    assert_eq!(m.external(), External::None);
    drop(job);
}

#[test]
fn the_trailing_newline_policy_writes_the_files_line_ending() {
    let cases: [(&[u8], TrailingNewline, &[u8]); 7] = [
        (b"a\r\nb", Ensure, b"a\r\nb\r\n"),
        (b"a\r\nb\r\n", Ensure, b"a\r\nb\r\n"),
        (b"a\r\nb\r\n\r\n", Strip, b"a\r\nb"),
        (b"a\r\nb\r\n", Keep, b"a\r\nb\r\n"),
        (b"a\r\nb\nc", Ensure, b"a\nb\nc\n"),
        (b"a\r\nb\r\nc\n\n", Strip, b"a\nb\nc"),
        (b"a\r\nb\r\nc\r\nd\n\n", Strip, b"a\r\nb\r\nc\r\nd"),
    ];
    for (bytes, policy, want) in cases {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, bytes).unwrap();
        let mut m = EditorModel::load(&path, "a.txt").unwrap();
        if let Some(job) = m.save_job(policy).unwrap() {
            m.saved(job.run(&path)).unwrap();
        }
        assert_eq!(
            std::fs::read(&path).unwrap(),
            want,
            "{:?} {policy:?}",
            String::from_utf8_lossy(bytes)
        );
    }
}

const FOLDS_RS: &str = "fn a() {\n    x;\n    y;\n}\nfn b() {\n    z;\n}\n";

#[test]
fn a_file_loads_with_its_fold_ranges_and_nothing_folded() {
    let m = model(FOLDS_RS, "a.rs");
    let starts: Vec<(usize, usize)> = m
        .fold_ranges()
        .iter()
        .map(|r| (r.start_line, r.end_line))
        .collect();
    assert_eq!(starts, vec![(0, 3), (4, 6)]);
    assert_eq!(m.fold_range_at(4).map(|r| r.end_line), Some(6));
    assert_eq!(m.fold_range_at(1), None);
    assert_eq!(m.folded_at(0), None);
    assert_eq!(m.visible_rows(0, 3), vec![0, 1, 2]);
    let plain = model("a\n  b\n", "notes.txt");
    assert_eq!(
        plain.fold_ranges().len(),
        1,
        "indentation without a grammar"
    );
}

#[test]
fn folding_moves_a_hidden_cursor_to_the_header_and_maps_rows() {
    let mut m = model(FOLDS_RS, "a.rs");
    m.go_to(2, 3);
    assert!(m.fold(2), "the innermost range holding line 2");
    assert_eq!(m.doc().line_col(m.doc().selection().head), (0, 3));
    assert_eq!(m.folded_at(0).map(|r| r.hidden()), Some(3));
    assert_eq!(m.visible_rows(0, 10), vec![0, 4, 5, 6, 7]);
    assert_eq!(m.visible_line(2), 0);
    assert_eq!(m.step_rows(0, 1), 4);
    assert_eq!(m.rows_between(0, 5), 2);
    assert!(!m.fold(0), "already folded, nothing outside it");
    assert!(m.unfold(0));
    assert!(!m.unfold(0));
    assert_eq!(m.visible_rows(0, 2), vec![0, 1]);
}

#[test]
fn toggles_and_fold_all_unfold_all() {
    let mut m = model(FOLDS_RS, "a.rs");
    assert!(m.toggle(4));
    assert!(m.folded_at(4).is_some());
    assert!(m.toggle(4));
    assert!(m.folded_at(4).is_none());
    assert!(m.toggle_at_cursor(), "the cursor is on line 0, a header");
    assert!(m.folded_at(0).is_some());
    assert!(m.fold_all());
    assert!(!m.fold_all());
    assert_eq!(m.visible_rows(0, 10), vec![0, 4, 7]);
    assert!(m.unfold_all());
    assert!(!m.unfold_all());
    m.go_to(5, 0);
    assert!(m.fold_all());
    assert_eq!(m.doc().line_col(m.doc().selection().head).0, 4);
}

#[test]
fn moving_selecting_finding_and_going_to_a_line_unfold_where_they_land() {
    let mut m = model(FOLDS_RS, "a.rs");
    m.fold_all();
    m.command(Command::Move(Motion::End, false));
    m.command(Command::Move(Motion::Right, false));
    assert!(m.folded_at(0).is_none(), "a horizontal move into a body");
    assert!(m.folded_at(4).is_some());
    m.go_to_line(5);
    assert!(m.folded_at(4).is_none(), "go to line unfolds");
    m.fold_all();
    let at = m.doc().text().line_to_char(2);
    m.select_range(at..at + 1);
    assert!(m.folded_at(0).is_none(), "a find step unfolds");
    m.fold_all();
    m.command(Command::Move(Motion::DocEnd, true));
    assert!(m.folded_at(4).is_some(), "the end line is not hidden");
    m.command(Command::Click(m.doc().text().line_to_char(6), false));
    assert!(m.folded_at(4).is_none(), "a click inside unfolds");
}

#[test]
fn folds_follow_edits_and_a_vanished_range_drops_its_fold() {
    let mut m = model(FOLDS_RS, "a.rs");
    m.fold(4);
    m.go_to(0, 0);
    m.command(Command::Newline);
    assert!(m.folded_at(5).is_some(), "moved down with the new line");
    let job = m.parse_job(0..10).expect("behind");
    m.parsed(job.run());
    assert!(
        m.folded_at(5).is_some(),
        "the parse keeps a range that stays"
    );
    let from = m.doc().text().line_to_char(5);
    let to = m.doc().text().len_chars();
    let edits = m.doc.replace_ranges(&[(from..to, "fn b();\n".into())]);
    m.record(m.version() - 1, edits);
    let job = m.parse_job(0..10).expect("behind");
    m.parsed(job.run());
    assert!(m.folded_at(5).is_none());
    assert!(m.fold_range_at(5).is_none());
}

#[test]
fn plain_text_folds_by_indentation_through_a_parse_job() {
    let mut m = model("a\nb\n", "notes.txt");
    assert!(m.fold_ranges().is_empty());
    m.go_to(0, 1);
    typed(&mut m, "\n  c");
    let job = m.parse_job(0..10).expect("the folds are behind");
    assert!(m.parse_job(0..10).is_none(), "one at a time");
    let done = job.run();
    m.parsed(done);
    assert_eq!(m.fold_range_at(0).map(|r| r.end_line), Some(1));
    assert!(m.parse_job(0..10).is_none(), "current now");
    assert!(m.syntax_state.pending.is_empty(), "no tree keeps no edits");
    m.set_lang(Some(Lang::Rust));
    m.set_lang(None);
    assert!(m.parse_job(0..10).is_some(), "a language change asks again");
}

#[test]
fn an_older_fold_result_replays_later_edits() {
    let mut m = model(FOLDS_RS, "a.rs");
    m.go_to(0, 0);
    typed(&mut m, "x");
    let job = m.parse_job(0..10).unwrap();
    m.command(Command::Move(Motion::DocStart, false));
    m.command(Command::Newline);
    m.parsed(job.run());
    assert_eq!(
        m.fold_range_at(1).map(|r| r.end_line),
        Some(4),
        "the ranges moved down with the newline typed after the job"
    );
    m.fold(1);
    let stale = Parsed {
        version: 0,
        epoch: m.epoch,
        tree: None,
        lines: 0..0,
        spans: Vec::new(),
        folds: Some(Vec::new()),
        highlight: true,
        symbols: None,
    };
    m.parsed(stale);
    assert!(m.folded_at(1).is_some(), "an older result changes nothing");
}

#[test]
fn a_replace_all_over_many_folds_stays_cheap() {
    let src = (0..20_000).fold(String::new(), |t, i| {
        let body = if i % 3 == 0 { "ab" } else { "x" };
        t + &format!("fn f{i}() {{\n    {body}\n}}\n")
    });
    let mut m = model(&src, "big.rs");
    assert!(m.fold_ranges().len() >= 20_000);
    m.fold_all();
    let hits = found(&m, "ab");
    assert!(hits.matches.len() > SHIFT_LIMIT);
    let at = std::time::Instant::now();
    assert!(m.replace_all(&hits, "abc\nd").is_some());
    let took = at.elapsed();
    assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
    assert!(m.folded_at(0).is_none(), "ranges wait for the next parse");
    let job = m.parse_job(0..10).unwrap();
    m.parsed(job.run());
    assert!(m.folded_at(0).is_some(), "the headers came through");
}

#[test]
fn vertical_moves_step_over_folded_bodies() {
    let mut m = model(FOLDS_RS, "a.rs");
    m.fold(0);
    m.go_to(0, 3);
    let line = |m: &EditorModel| m.doc().line_col(m.doc().selection().head);
    m.command(Command::Move(Motion::Down, false));
    assert_eq!(line(&m), (4, 3), "over the body, the column kept");
    assert!(m.folded_at(0).is_some());
    m.command(Command::Move(Motion::Up, false));
    assert_eq!(line(&m), (0, 3));
    m.command(Command::Move(Motion::PageDown(2), false));
    assert_eq!(line(&m).0, 5, "two visible rows: 4, then 5");
    m.command(Command::Move(Motion::PageUp(5), false));
    assert_eq!(line(&m).0, 0);
    m.command(Command::Move(Motion::Up, false));
    assert_eq!(line(&m), (0, 0), "up on the first line: its start");
    m.unfold_all();
    m.fold(4);
    m.go_to(4, 0);
    m.command(Command::Move(Motion::Down, false));
    assert_eq!(line(&m).0, 7, "the empty last line follows the fold");
    let mut end = model("a\nb:\n  c\n  d", "notes.txt");
    end.fold(1);
    end.go_to(1, 0);
    end.command(Command::Move(Motion::Down, false));
    assert_eq!(line(&end), (1, 2), "a fold to the end: the header's end");
    assert!(end.folded_at(1).is_some());
}

#[test]
fn buffer_lines_map_back_to_the_saved_file() {
    let text: String = (0..12).fold(String::new(), |t, i| t + &format!("l{i}\n"));
    let mut m = model(&text, "a.txt");
    assert_eq!(m.saved_line(5), Some(5), "clean: the same line");
    let from = m.doc().text().line_to_char(2);
    m.select_range(from..from + 3);
    m.command(Command::Delete);
    let at = m.doc().text().line_to_char(9);
    m.go_to(9, 0);
    m.command(Command::Paste("new\n".into()));
    assert_eq!(m.doc().text().line_to_char(9), at);
    assert_eq!(m.saved_lines(), Some(13));
    assert_eq!(m.saved_line(1), Some(1));
    assert_eq!(m.saved_line(2), Some(3), "line 3 moved up");
    assert_eq!(m.saved_line(8), Some(9));
    assert_eq!(m.saved_line(9), None, "the typed line");
    assert_eq!(m.saved_line(10), Some(10), "after the insert, intact");
    m.go_to(0, 2);
    typed(&mut m, "x");
    assert_eq!(m.saved_line(0), None, "a line typed on");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, &text).unwrap();
    m.disk_state.disk = Some(crate::editor::file::DiskStamp::of(text.as_bytes()));
    save(&mut m, &path).unwrap();
    assert_eq!(m.saved_line(9), Some(9), "saved: the file is the buffer");
    assert_eq!(m.saved_lines(), Some(13));
}

#[test]
fn too_many_unsaved_edits_map_nothing_back() {
    let mut m = model("a\nb\n", "a.txt");
    m.go_to(1, 0);
    for _ in 0..=UNSAVED_CAP {
        m.command(Command::Type("x".into()));
    }
    assert_eq!(m.saved_line(0), None);
    assert_eq!(m.saved_lines(), None);
}

#[test]
fn a_scroll_only_parse_skips_the_fold_walk() {
    let mut m = model(FOLDS_RS, "a.rs");
    let scroll = m.parse_job(0..5).expect("nothing highlighted yet").run();
    assert!(scroll.folds.is_none(), "no edits: no walk");
    m.parsed(scroll);
    assert_eq!(m.fold_ranges().len(), 2, "the ranges stay");
    m.go_to(0, 0);
    typed(&mut m, "x");
    let p = m.parse_job(0..10).unwrap().run();
    assert!(p.folds.is_some(), "an edit: the folds again");
}

#[test]
fn a_cursor_move_asks_for_its_symbol_path_and_nothing_else() {
    let src = "fn a() {}\nfn b() {\n    let x = 1;\n}\n";
    let mut m = model(src, "a.rs");
    let first = m.parse_job(0..10).unwrap().run();
    m.parsed(first);
    let s = m.symbols().expect("the path at the cursor");
    assert_eq!((s.version, s.offset), (m.version(), 0));
    assert_eq!(
        s.path.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["a"]
    );
    assert!(m.parse_job(0..10).is_none(), "all current");
    let x = src.find("x =").unwrap();
    m.command(Command::Click(x, false));
    let job = m.parse_job(0..10).expect("the path is behind the cursor");
    assert!(!job.highlight, "only the path is redone");
    let spans = m.spans(0).to_vec();
    m.parsed(job.run());
    assert_eq!(m.spans(0), spans.as_slice(), "the window stays");
    let s = m.symbols().unwrap();
    assert_eq!((s.offset, s.path[0].name.as_str()), (x, "b"));
    assert_eq!(s.siblings[0].len(), 2, "a and b");
}

#[test]
fn an_older_symbol_path_never_replaces_a_newer_one() {
    let mut m = model("fn a() {}\n", "a.rs");
    let old = m.parse_job(0..5).unwrap();
    typed(&mut m, "x");
    m.job_lost();
    let new = m.parse_job(0..5).unwrap().run();
    let version = m.version();
    m.parsed(new);
    m.parsed(old.run());
    assert_eq!(m.symbols().map(|s| s.version), Some(version));
}

#[test]
fn the_minimap_waits_for_the_parse_and_follows_the_version() {
    let mut m = model("fn a() {}\n\nlet b = 1;\n", "a.rs");
    let map = m.minimap_job().expect("the loaded tree matches the text");
    assert!(m.minimap_job().is_none(), "one in flight");
    m.minimap_done(map.run());
    let mm = m.minimap().expect("bars for the loaded text");
    assert_eq!((mm.version, mm.rows.len()), (m.version(), 4));
    assert_eq!(mm.rows[0][0].class, Some(0), "`fn` coloured");
    typed(&mut m, "y");
    assert!(m.minimap_job().is_none(), "the edit is not parsed yet");
    let parse = m.parse_job(0..5).unwrap().run();
    m.parsed(parse);
    let next = m.minimap_job().expect("behind the parsed version");
    let old = m.minimap().unwrap().version;
    m.job_lost();
    let again = m.minimap_job().expect("a lost job asks again");
    m.minimap_done(again.run());
    m.minimap_done(next.run());
    assert!(m.minimap().unwrap().version > old);
    m.set_lang(None);
    assert!(m.minimap().is_none() && m.symbols().is_none());
}

#[test]
fn a_path_for_the_cursor_beats_a_late_one_of_the_same_version() {
    let src = "fn a() {}\nfn b() {}\n";
    let mut m = model(src, "a.rs");
    let early = m.parse_job(0..5).unwrap();
    m.job_lost();
    let b = src.find("b()").unwrap();
    m.command(Command::Click(b, false));
    let now = m.parse_job(0..5).unwrap().run();
    m.parsed(now);
    m.parsed(early.run());
    let s = m.symbols().unwrap();
    assert_eq!((s.offset, s.path[0].name.as_str()), (b, "b"));
}
