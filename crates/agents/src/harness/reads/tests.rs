use std::fmt::Write as _;

use super::*;

const SESSION: &str = include_str!("../../../../../tests/fixtures/claude/session.jsonl");

fn read_pair(path: &str, body: &str) -> (String, String) {
    let lines: Vec<&str> = SESSION.lines().collect();
    let mut numbered = String::new();
    for (i, l) in body.lines().enumerate() {
        let _ = writeln!(numbered, "{}\t{l}", i + 1);
    }
    let to_json = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let call = lines[6].replace("/home/alice/acme/repo/notes.txt", path);
    let result = lines[7]
        .replace("/home/alice/acme/repo/notes.txt", path)
        .replace(r#""1\tnotes\n2\t""#, &to_json(&numbered))
        .replace(
            r#""content": "notes\n""#,
            &format!("\"content\": {}", to_json(body)),
        );
    assert!(result.contains("API_"), "the fixture shape changed");
    (call, result)
}

#[test]
fn a_dotenv_read_loses_its_values_in_content_and_tool_use_result() {
    let (call, result) = read_pair(
        "/home/alice/acme/repo/.env",
        "API_HOST=db.example.com\nAPI_MODE=fast\n",
    );
    let mut r = Reads::default();
    let rules = Rules::builtin();
    assert_eq!(r.line(rules, call.clone()), call);
    let out = r.line(rules, result);
    assert!(!out.contains("API_MODE=fast"), "{out}");
    assert!(
        out.contains("API_HOST=db.example.com"),
        "a host is no secret: {out}"
    );
    assert!(
        out.contains("API_HOST=") && out.contains("tool_use_result"),
        "{out}"
    );
    assert!(r.pending.is_empty());
}

#[test]
fn a_plain_file_read_and_a_shell_reader_are_told_apart() {
    let (call, result) = read_pair("/home/alice/acme/repo/notes.txt", "API_MODE=fast\n");
    let mut r = Reads::default();
    let rules = Rules::builtin();
    let _ = r.line(rules, call);
    assert_eq!(r.line(rules, result.clone()), result);
    let bash = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cat -n .env.local"}}]}}"#;
    let out = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"MODE=fast"}]}]}}"#;
    let _ = r.line(rules, bash.to_owned());
    assert_eq!(r.pending.get("t1").map(String::as_str), Some(".env.local"));
    let masked = r.line(rules, out.to_owned());
    assert!(masked.contains("MODE=********"), "{masked}");
    assert_eq!(
        r.line(rules, "not json \"tool_use\"".into()),
        "not json \"tool_use\""
    );
}

#[test]
fn pending_reads_are_bounded() {
    let mut r = Reads::default();
    let rules = Rules::builtin();
    for i in 0..=PENDING_MAX {
        let l = format!(
            r#"{{"message":{{"content":[{{"type":"tool_use","id":"t{i}","input":{{"file_path":".env"}}}}]}}}}"#
        );
        let _ = r.line(rules, l);
    }
    assert!(r.pending.len() <= PENDING_MAX);
}
