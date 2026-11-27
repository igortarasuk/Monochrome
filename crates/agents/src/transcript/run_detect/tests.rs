use super::*;
use crate::transcript::fixture;
use crate::transcript::markdown::{Piece, pieces};
use serde_json::Value;

fn run_buttons(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in pieces(text) {
        match piece {
            Piece::Fence { info, code, closed } => {
                let block = CodeBlock {
                    language: info.to_string(),
                    code: code.to_string(),
                    complete: closed,
                };
                out.extend(runnable(&block).map(|r| r.command));
            }
            Piece::Inline { text, .. } => out.extend(bang_command(text).map(String::from)),
            Piece::Prose(_) => {}
        }
    }
    out
}

fn text<'a>(input: &'a Value, key: &str) -> &'a str {
    input[key].as_str().unwrap()
}

#[test]
fn fixture_cases() {
    let cases = fixture::cases("run_detect");
    for case in &cases {
        let input = &case["input"];
        let want = &case["expected"];
        let name = &case["name"];
        match input["fn"].as_str().unwrap() {
            "bangCommand" => {
                let got = bang_command(text(input, "text"));
                assert_eq!(got, want.as_str(), "{name}");
            }
            "shellCommandFromCode" => {
                let got = shell_command_from_code(text(input, "code"));
                assert_eq!(got, want.as_str().unwrap(), "{name}");
            }
            "isShellLanguage" => {
                assert_eq!(
                    is_shell_language(text(input, "language")),
                    want.as_bool().unwrap(),
                    "{name}"
                );
            }
            "isBangBlock" => {
                assert_eq!(
                    is_bang_block(text(input, "code")),
                    want.as_bool().unwrap(),
                    "{name}"
                );
            }
            "isCommandBlock" => {
                assert_eq!(
                    is_command_block(text(input, "code")),
                    want.as_bool().unwrap(),
                    "{name}"
                );
            }
            "runButtons" => {
                let wanted: Vec<&str> = want
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect();
                assert_eq!(run_buttons(text(input, "text")), wanted, "{name}");
            }
            other => panic!("unknown fn {other}"),
        }
    }
    assert_eq!(cases.len(), 28);
}

#[test]
fn common_commands_match_the_fixture_list() {
    let fixture = fixture::load("run_detect");
    let listed: Vec<&str> = fixture["common_commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(COMMON_COMMANDS.to_vec(), listed);
}

fn block(language: &str, code: &str, complete: bool) -> CodeBlock {
    CodeBlock {
        language: language.into(),
        code: code.into(),
        complete,
    }
}

#[test]
fn streaming_block_gets_no_button() {
    assert_eq!(runnable(&block("bash", "ls", false)), None);
}

#[test]
fn language_decides_between_shell_plain_and_other() {
    let ls = |lang| runnable(&block(lang, "ls -la", true)).map(|r| r.command);
    assert_eq!(ls("SH"), Some("ls -la".into()));
    assert_eq!(ls("bash title=x"), Some("ls -la".into()));
    assert_eq!(ls("text"), Some("ls -la".into()));
    assert_eq!(ls(""), Some("ls -la".into()));
    assert_eq!(ls("python"), None);
    assert_eq!(ls("rust"), None);
}

#[test]
fn untagged_bang_block_runs_any_word() {
    let b = block("", "! mytool --go\n", true);
    assert_eq!(runnable(&b).unwrap().command, "mytool --go");
}

#[test]
fn blank_shell_block_has_no_command() {
    assert_eq!(runnable(&block("bash", "\n\n", true)), None);
}

#[test]
fn first_word_skips_marker_sudo_and_env() {
    assert_eq!(first_word("$ sudo FOO=1 BAR_2=x git push"), "git");
    assert_eq!(first_word("! ls"), "ls");
    assert_eq!(first_word("sudo"), "");
    assert_eq!(first_word("A=b"), "");
}

#[test]
fn env_assignment_shape() {
    assert!(is_env_assignment("NODE_ENV=test"));
    assert!(is_env_assignment("_x=1"));
    assert!(!is_env_assignment("1X=1"));
    assert!(!is_env_assignment("=1"));
    assert!(!is_env_assignment("a-b=1"));
    assert!(!is_env_assignment("plain"));
}

#[test]
fn known_command_accepts_relative_scripts_only_with_a_name() {
    assert!(is_known_command("./run.sh"));
    assert!(is_known_command("../x"));
    assert!(!is_known_command("./"));
    assert!(!is_known_command("../"));
    assert!(!is_known_command("nope"));
    assert!(is_known_command("kubectl"));
}

#[test]
fn continuation_endings() {
    assert!(continues("a \\"));
    assert!(continues("a |"));
    assert!(continues("a &&"));
    assert!(!continues("a"));
}

#[test]
fn command_block_edge_cases() {
    assert!(!is_command_block(""));
    assert!(!is_command_block("\n  \n"));
    assert!(is_command_block("git status\n\ngit diff"));
}

#[test]
fn command_like_covers_bang_and_plain_commands() {
    assert!(is_command_like("! whatever"));
    assert!(is_command_like("git log"));
    assert!(!is_command_like("hello world"));
}

#[test]
fn shell_command_keeps_indentation_of_unprompted_lines() {
    assert_eq!(shell_command_from_code("a \\\n  b\n\n"), "a \\\n  b");
    assert_eq!(shell_command_from_code(""), "");
}
