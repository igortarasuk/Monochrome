use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use mono_core::store::Store;
use time::macros::datetime;

use super::*;
use crate::harness::{EventKind as K, Recorder};

const FIXTURE: &str = include_str!("../../../../../tests/fixtures/claude/session.jsonl");
const IMAGE: &str = include_str!("../../../../../tests/fixtures/claude/image-message.jsonl");
const INIT: &str = include_str!("../../../../../tests/fixtures/claude/init-commands.jsonl");
const WAIT: Duration = Duration::from_secs(15);

fn lines() -> Vec<&'static str> {
    FIXTURE.lines().collect()
}

#[test]
fn every_fixture_line_maps_to_its_events() {
    let want: [(Option<K>, &[K]); 16] = [
        (None, &[]),
        (None, &[]),
        (Some(K::Started), &[K::Started]),
        (None, &[]),
        (None, &[]),
        (Some(K::Thinking), &[K::Thinking, K::Context]),
        (Some(K::ToolCall), &[K::ToolCall, K::Context]),
        (Some(K::ToolResult), &[K::ToolResult]),
        (Some(K::Limits), &[K::Limits]),
        (None, &[]),
        (None, &[]),
        (Some(K::Thinking), &[K::Thinking, K::Context]),
        (Some(K::ToolCall), &[K::ToolCall, K::Context]),
        (Some(K::ToolResult), &[K::ToolResult, K::Diff]),
        (Some(K::Text), &[K::Text, K::Context]),
        (Some(K::Cost), &[K::Cost, K::Context, K::Done]),
    ];
    let all = lines();
    assert_eq!(all.len(), want.len());
    for (i, (line, (first, kinds))) in all.iter().zip(want).enumerate() {
        assert_eq!(parse_line(line).map(|e| e.kind()), first, "line {i}");
        let got: Vec<K> = events_of(line)
            .unwrap()
            .iter()
            .map(SessionEvent::kind)
            .collect();
        assert_eq!(got, kinds, "line {i}");
    }
}

#[test]
fn init_carries_the_model_and_session_of_the_line() {
    let v: Value = serde_json::from_str(lines()[2]).unwrap();
    let Some(SessionEvent::Started {
        model,
        mode,
        session,
        commands,
    }) = parse_line(lines()[2])
    else {
        panic!("not started");
    };
    assert_eq!(model, v["model"].as_str().unwrap());
    assert_eq!(mode, v["permissionMode"].as_str().unwrap());
    assert_eq!(session, v["session_id"].as_str().unwrap());
    assert!(!model.is_empty() && !session.is_empty());
    assert_eq!(commands, ["commit", "review"]);
}

#[test]
fn init_carries_the_permission_mode_the_harness_reports() {
    let ask = include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");
    let bypass =
        include_str!("../../../../../tests/fixtures/claude/permission-bypass-launch.jsonl");
    for (captured, want) in [(ask, "default"), (bypass, "bypassPermissions")] {
        let mode = captured.lines().find_map(|l| match parse_line(l) {
            Some(SessionEvent::Started { mode, .. }) => Some(mode),
            _ => None,
        });
        assert_eq!(mode.as_deref(), Some(want));
    }
    let bare = r#"{"type":"system","subtype":"init","model":"m","session_id":"s"}"#;
    let Some(SessionEvent::Started { mode, .. }) = parse_line(bare) else {
        panic!("not started");
    };
    assert_eq!(mode, "", "an unreported mode is empty, never made up");
}

#[test]
fn a_launch_in_the_fallback_mode_reports_auto() {
    let auto = include_str!("../../../../../tests/fixtures/claude/permission-auto-launch.jsonl");
    let modes: Vec<String> = auto
        .lines()
        .filter_map(|l| match parse_line(l) {
            Some(SessionEvent::Started { mode, .. }) => Some(mode),
            _ => None,
        })
        .collect();
    assert_eq!(modes, [FALLBACK_MODE], "the CLI kept auto, no downgrade");
    let done = auto
        .lines()
        .filter_map(events_of)
        .flatten()
        .any(|e| matches!(e, SessionEvent::Done { success: true, .. }));
    assert!(done, "the run answered");
}

#[test]
fn init_carries_every_slash_command_the_harness_offers() {
    let v: Value = serde_json::from_str(INIT.trim()).unwrap();
    let Some(SessionEvent::Started { commands, .. }) = parse_line(INIT.trim()) else {
        panic!("not started");
    };
    let want: Vec<&str> = v["slash_commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert_eq!(commands, want);
    for name in ["ping", "ponytail:ponytail", "model", "clear", "compact"] {
        assert!(commands.iter().any(|c| c == name), "{name}");
    }
}

#[test]
fn a_line_without_slash_commands_starts_with_none() {
    let line = r#"{"type":"system","subtype":"init","model":"m","session_id":"s"}"#;
    let Some(SessionEvent::Started { commands, .. }) = parse_line(line) else {
        panic!("not started");
    };
    assert!(commands.is_empty());
}

#[test]
fn thinking_text_and_tool_calls_come_through() {
    assert_eq!(
        parse_line(lines()[5]),
        Some(SessionEvent::Thinking {
            text: String::new()
        })
    );
    let Some(SessionEvent::ToolCall { id, name, input }) = parse_line(lines()[12]) else {
        panic!("not a call");
    };
    assert_eq!((id.as_str(), name.as_str()), ("id_0019", "Edit"));
    assert_eq!(input["new_string"], "notes\nhello");
    let Some(SessionEvent::Text { text }) = parse_line(lines()[14]) else {
        panic!("not text");
    };
    assert!(text.starts_with("I appended"), "{text}");
}

#[test]
fn tool_results_pair_with_calls_and_the_edit_is_a_diff() {
    let Some(SessionEvent::ToolResult {
        id,
        content,
        is_error,
    }) = parse_line(lines()[7])
    else {
        panic!("not a result");
    };
    assert_eq!(
        (id.as_str(), content.as_str(), is_error),
        ("id_0011", "1\tnotes\n2\t", false)
    );
    let events = events_of(lines()[13]).unwrap();
    let SessionEvent::Diff { path, hunks } = &events[1] else {
        panic!("no diff");
    };
    assert_eq!(path, "/home/alice/acme/repo/notes.txt");
    assert_eq!(hunks.len(), 1);
    let h = &hunks[0];
    assert_eq!(
        (h.old_start, h.old_lines, h.new_start, h.new_lines),
        (1, 1, 1, 2)
    );
    assert_eq!(h.lines, [" notes", "+hello"]);
}

#[test]
fn result_line_gives_cost_context_then_done() {
    let events = events_of(lines()[15]).unwrap();
    let [
        SessionEvent::Cost { usd },
        SessionEvent::Context { used, window },
        SessionEvent::Done { success, text },
    ] = &events[..]
    else {
        panic!("{events:?}");
    };
    assert!((usd - 0.008_377_05).abs() < 1e-9, "{usd}");
    assert_eq!((*used, *window), (Some(36_760), Some(1_000_000)));
    assert!(*success);
    assert!(text.starts_with("I appended"), "{text}");
}

#[test]
fn an_error_result_is_a_failed_done() {
    let mut v: Value = serde_json::from_str(lines()[15]).unwrap();
    v["is_error"] = Value::Bool(true);
    let o = v.as_object_mut().unwrap();
    o.remove("total_cost_usd");
    o.remove("usage");
    o.remove("modelUsage");
    let events = events_of(&v.to_string()).unwrap();
    assert!(matches!(
        &events[..],
        [SessionEvent::Done { success: false, .. }]
    ));
}

#[test]
fn an_assistant_line_carries_the_prompt_it_sent() {
    let events = events_of(lines()[14]).unwrap();
    assert_eq!(
        events.last(),
        Some(&SessionEvent::Context {
            used: Some(36_760),
            window: None,
        })
    );
}

#[test]
fn a_subagent_line_and_a_line_without_usage_carry_no_context() {
    let mut v: Value = serde_json::from_str(lines()[14]).unwrap();
    v["parent_tool_use_id"] = "id_0011".into();
    assert_eq!(context_of(&v), None);
    let mut v: Value = serde_json::from_str(lines()[14]).unwrap();
    v["message"].as_object_mut().unwrap().remove("usage");
    assert_eq!(context_of(&v), None);
}

#[test]
fn the_window_is_the_model_that_read_the_most() {
    let mut v: Value = serde_json::from_str(lines()[15]).unwrap();
    let mut small = v["modelUsage"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    small["cacheReadInputTokens"] = 1.into();
    small["cacheCreationInputTokens"] = 1.into();
    small["contextWindow"] = 200_000.into();
    v["modelUsage"]["subagent-model"] = small;
    v["usage"].as_object_mut().unwrap().remove("iterations");
    assert_eq!(
        result_context(&v),
        Some(SessionEvent::Context {
            used: None,
            window: Some(1_000_000),
        })
    );
}

#[test]
fn prompt_tokens_sums_what_is_there() {
    let usage = serde_json::json!({"input_tokens": 2, "cache_read_input_tokens": 5});
    assert_eq!(prompt_tokens(&usage, WIRE_USAGE), Some(7));
    assert_eq!(prompt_tokens(&Value::Null, WIRE_USAGE), None);
}

#[test]
fn the_rate_limit_line_is_a_limits_event() {
    let Some(SessionEvent::Limits(limits)) = parse_line(lines()[8]) else {
        panic!("not limits");
    };
    assert_eq!(limits.summary(), "5h 47% · 7d 8%");
}

#[test]
fn tool_result_blocks_and_error_flag_are_read() {
    let mut v: Value = serde_json::from_str(lines()[7]).unwrap();
    v["message"]["content"][0]["content"] =
        serde_json::json!([{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]);
    v["message"]["content"][0]["is_error"] = Value::Bool(true);
    let Some(SessionEvent::ToolResult {
        content, is_error, ..
    }) = parse_line(&v.to_string())
    else {
        panic!("not a result");
    };
    assert_eq!((content.as_str(), is_error), ("a\nb", true));
    assert_eq!(result_text(&Value::Null), "null");
}

#[test]
fn a_result_without_a_patch_has_no_diff() {
    let mut v: Value = serde_json::from_str(lines()[13]).unwrap();
    v["tool_use_result"]["structuredPatch"] = serde_json::json!([]);
    assert_eq!(events_of(&v.to_string()).unwrap().len(), 1);
    v["tool_use_result"] = Value::Null;
    assert_eq!(events_of(&v.to_string()).unwrap().len(), 1);
}

#[test]
fn one_line_with_several_blocks_gives_all_events() {
    let mut v: Value = serde_json::from_str(lines()[14]).unwrap();
    let call = serde_json::from_str::<Value>(lines()[12]).unwrap()["message"]["content"][0].clone();
    v["message"]["content"].as_array_mut().unwrap().push(call);
    let kinds: Vec<K> = events_of(&v.to_string())
        .unwrap()
        .iter()
        .map(SessionEvent::kind)
        .collect();
    assert_eq!(kinds, [K::Text, K::ToolCall, K::Context]);
}

#[test]
fn unknown_and_foreign_lines_yield_none_without_error() {
    assert_eq!(parse_line(r#"{"type":"something_new","x":1}"#), None);
    assert_eq!(parse_line(r#"{"no_type":true}"#), None);
    assert_eq!(parse_line("{}"), None);
    assert_eq!(events_of(r#"{"type":"something_new"}"#), Some(vec![]));
}

#[test]
fn lines_that_are_not_json_objects_are_not_events() {
    for line in ["plain text", "42", "[1,2]", "\"s\"", "{broken", ""] {
        assert_eq!(events_of(line), None, "{line}");
        assert_eq!(parse_line(line), None, "{line}");
    }
}

#[test]
fn argv_is_stream_json_strict_mcp_and_model_only_when_picked() {
    let cwd = Path::new("/srv/acme");
    let base = SpawnSpec {
        mcp_config: PathBuf::from("/etc/x/mcp.json"),
        ..spec(cwd, OsStr::new(""), None)
    };
    let a = build_argv(&base, false);
    let a: Vec<&str> = a.iter().map(|s| s.to_str().unwrap()).collect();
    assert_eq!(
        a,
        [
            "-p",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--thinking-display",
            "summarized",
            "--permission-prompt-tool",
            "stdio",
            "--strict-mcp-config",
            "--mcp-config",
            "/etc/x/mcp.json",
            "--permission-mode=auto",
        ]
    );
    let model = |m: &str| {
        build_argv(
            &SpawnSpec {
                model: Some(m.into()),
                ..spec(cwd, OsStr::new(""), None)
            },
            false,
        )
    };
    assert!(model("alias-a").iter().any(|a| a == "--model=alias-a"));
    assert_eq!(model("  ").len(), a.len());
    assert_eq!(model("").len(), a.len());
    assert!(model("-x").iter().any(|a| a == "--model=-x"));
}

#[test]
fn argv_appends_the_launch_context_masked_and_capped() {
    let cwd = Path::new("/srv/acme");
    let with = |text: Option<&str>| {
        build_argv(
            &SpawnSpec {
                system: text.map(str::to_owned),
                ..spec(cwd, OsStr::new(""), None)
            },
            false,
        )
    };
    let plain = with(None);
    assert!(!plain.iter().any(|a| a == "--append-system-prompt"));
    assert_eq!(with(Some("  ")).len(), plain.len(), "blank: nothing");
    let secret = "ghp_0123456789abcdefghijABCDEFGHIJ012345";
    let text = format!("## Checkout\n- worktree: /srv/acme/w\n- token {secret}");
    let argv = with(Some(&text));
    let at = argv
        .iter()
        .position(|a| a == "--append-system-prompt")
        .unwrap();
    let value = argv[at + 1].to_str().unwrap();
    assert!(
        value.starts_with("## Checkout\n- worktree: /srv/acme/w"),
        "{value}"
    );
    assert!(!value.contains(secret), "masked: {value}");
    assert_eq!(argv.len(), plain.len() + 2, "one flag, one value");
    let long = "x".repeat(SYSTEM_MAX + 50);
    assert_eq!(system_text(&long).chars().count(), SYSTEM_MAX);
    assert_eq!(system_text("short"), "short");
}

#[test]
fn argv_resumes_the_named_conversation_only_when_one_is_known() {
    let cwd = Path::new("/srv/acme");
    let resume = |id: Option<&str>| {
        build_argv(
            &SpawnSpec {
                resume: id.map(str::to_owned),
                ..spec(cwd, OsStr::new(""), None)
            },
            false,
        )
    };
    let plain = resume(None);
    assert!(
        !plain
            .iter()
            .any(|a| a.to_string_lossy().starts_with("--resume"))
    );
    assert_eq!(resume(Some(" ")).len(), plain.len());
    let with = resume(Some("sess_0003"));
    assert!(with.iter().any(|a| a == "--resume=sess_0003"));
    assert_eq!(with.len(), plain.len() + 1);
}

#[test]
fn argv_forks_only_a_resumed_conversation() {
    let cwd = Path::new("/srv/acme");
    let argv = |resume: Option<&str>, fork: bool| {
        build_argv(
            &SpawnSpec {
                resume: resume.map(str::to_owned),
                fork,
                ..spec(cwd, OsStr::new(""), None)
            },
            false,
        )
    };
    let forked = argv(Some("sess_0003"), true);
    let at = |a: &[OsString], want: &str| a.iter().position(|x| x == want);
    assert!(at(&forked, "--fork-session") > at(&forked, "--resume=sess_0003"));
    assert_eq!(forked.len(), argv(Some("sess_0003"), false).len() + 1);
    assert_eq!(at(&argv(None, true), "--fork-session"), None);
}

#[test]
fn user_message_is_one_line_of_stream_json() {
    let line = user_message("say \"hi\"\nthen stop", &[]);
    assert!(!line.contains('\n'));
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["type"], "user");
    assert_eq!(v["message"]["role"], "user");
    assert_eq!(v["message"]["content"][0]["text"], "say \"hi\"\nthen stop");
}

fn fake_claude(dir: &Path, body: &str) -> std::ffi::OsString {
    let p = dir.join("claude");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:/usr/bin:/bin", dir.display()).into()
}

fn fixture_path() -> String {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/claude/session.jsonl"
    )
    .to_owned()
}

fn test_profile() -> crate::harness::Profile {
    crate::harness::Profile {
        name: "test".into(),
        config_dir: std::env::temp_dir(),
        git: None,
    }
}

fn spec<'a>(cwd: &'a Path, path_env: &'a OsStr, rec: Option<Recorder>) -> SpawnSpec<'a> {
    SpawnSpec {
        resume: None,
        fork: false,
        throwaway: false,
        mode: None,
        effort: None,
        cwd,
        project: cwd,
        model: None,
        profile: Some(test_profile()),
        mcp_config: PathBuf::from("/cfg/mcp.json"),
        path_env,
        recorder: rec,
        branch: None,
        allow: Vec::new(),
        system: None,
        plugins: Vec::new(),
    }
}

fn drain(s: &mut Session) -> Vec<SessionEvent> {
    let end = Instant::now() + WAIT;
    let mut out = Vec::new();
    loop {
        match s.events().try_recv() {
            Ok(e) => out.push(e),
            Err(mpsc::error::TryRecvError::Disconnected) => return out,
            Err(mpsc::error::TryRecvError::Empty) if Instant::now() > end => {
                panic!("session did not close: {out:?}")
            }
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn wait_for(path: &Path) -> String {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        if let Ok(t) = std::fs::read_to_string(path)
            && t.ends_with('\n')
        {
            return t;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("{} never written", path.display());
}

#[test]
fn locate_finds_the_binary_on_the_given_path_only() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(locate(dir.path().as_os_str()), None);
    let path = fake_claude(dir.path(), "exit 0");
    assert_eq!(locate(&path), Some(dir.path().join("claude")));
    assert_eq!(
        locate(dir.path().as_os_str()),
        Some(dir.path().join("claude"))
    );
}

#[test]
fn spawn_without_a_binary_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let err = spawn(spec(dir.path(), dir.path().as_os_str(), None)).unwrap_err();
    assert!(matches!(err, SpawnError::NotFound("claude")));
    assert_eq!(err.to_string(), "claude not found on PATH");
}

#[test]
fn spawn_in_a_missing_directory_is_a_start_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_claude(dir.path(), "exit 0");
    let err = spawn(spec(Path::new("/nonexistent/dir"), &path, None)).unwrap_err();
    assert!(
        matches!(
            err,
            SpawnError::Start {
                harness: "claude",
                ..
            }
        ),
        "{err}"
    );
}

#[test]
fn a_session_streams_events_takes_input_and_records_both() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let args = dir.path().join("args");
    let sent = dir.path().join("sent");
    let path = fake_claude(
        dir.path(),
        &format!(
            "printf '%s\\n' \"$@\" > '{}.tmp'; mv '{0}.tmp' '{0}'\necho plain line\n\
             IFS= read -r l; printf '%s\\n' \"$l\" > '{}'\ncat '{}'",
            args.display(),
            sent.display(),
            fixture_path()
        ),
    );
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "claude",
        "",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let mut s = ClaudeHarness
        .spawn(SpawnSpec {
            resume: None,
            mode: None,
            effort: None,
            model: Some("alias-a".into()),
            ..spec(work.path(), &path, Some(rec.clone()))
        })
        .unwrap();
    s.send("hello there").unwrap();
    let events = drain(&mut s);

    assert_eq!(
        events[0],
        SessionEvent::Text {
            text: "plain line".into()
        }
    );
    let mut turns = Turns::default();
    let from_fixture: Vec<SessionEvent> = FIXTURE
        .lines()
        .flat_map(|l| turns.events(l).unwrap())
        .collect();
    assert_eq!(&events[1..], &from_fixture[..]);

    let got_args = wait_for(&args);
    assert!(
        got_args.contains("--output-format\nstream-json\n"),
        "{got_args}"
    );
    assert!(
        got_args.contains("--strict-mcp-config\n--mcp-config\n/cfg/mcp.json\n--model=alias-a\n")
    );
    assert_eq!(wait_for(&sent).trim(), user_message("hello there", &[]));

    let log = std::fs::read_to_string(rec.path()).unwrap();
    let recorded: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(recorded.len(), 1 + FIXTURE.lines().count() + 1 + 1);
    assert!(
        recorded
            .iter()
            .any(|v| v["type"] == "raw" && v["text"] == "plain line")
    );
    assert!(
        recorded
            .iter()
            .any(|v| v["type"] == "user" && v["message"]["content"][0]["text"] == "hello there")
    );
}

#[test]
fn a_bad_exit_without_a_result_is_an_error_event() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_claude(dir.path(), "echo oops\nexit 3");
    let mut s = spawn(spec(dir.path(), &path, None)).unwrap();
    let events = drain(&mut s);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        events[0],
        SessionEvent::Text {
            text: "oops".into()
        }
    );
    assert_eq!(
        events[1],
        SessionEvent::Error {
            message: "claude exited with code 3".into()
        }
    );
}

#[test]
fn a_clean_exit_and_a_bad_exit_after_done_add_no_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_claude(dir.path(), "exit 0");
    let mut s = spawn(spec(dir.path(), &path, None)).unwrap();
    assert!(drain(&mut s).is_empty());
    assert!(!s.kill(), "a natural exit leaves nothing to signal");
    drop(s);
    let path = fake_claude(dir.path(), &format!("cat '{}'\nexit 3", fixture_path()));
    let mut s = spawn(spec(dir.path(), &path, None)).unwrap();
    assert!(drain(&mut s).iter().all(|e| e.kind() != K::Error));
}

#[test]
fn kill_ends_the_group_quietly() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_claude(dir.path(), "sleep 60 &\necho up\nwait");
    let mut s = spawn(spec(dir.path(), &path, None)).unwrap();
    let end = Instant::now() + WAIT;
    let first = loop {
        match s.events().try_recv() {
            Ok(e) => break e,
            Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => panic!("no first event: {e}"),
        }
    };
    assert_eq!(first, SessionEvent::Text { text: "up".into() });
    assert!(s.kill());
    assert!(drain(&mut s).is_empty());
    assert!(!s.kill(), "nothing is signalled after the child is reaped");
}

const STREAMED: usize = 4000;
const LARGE: usize = 1 << 20;

fn send_off_thread(mut s: Session, text: String) -> Session {
    let pid = s.pid().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let sent = s.send(&text);
        tx.send((s, sent)).unwrap();
    });
    let Ok((s, sent)) = rx.recv_timeout(Duration::from_secs(5)) else {
        crate::harness::pty::kill_group(pid);
        panic!("the send blocked while the session's events were unread");
    };
    sent.unwrap();
    s
}

#[test]
fn a_large_send_while_the_agent_streams_returns_before_the_agent_reads() {
    let dir = tempfile::tempdir().unwrap();
    let got = dir.path().join("got");
    let path = fake_claude(
        dir.path(),
        &format!(
            "i=0; while [ $i -lt {STREAMED} ]; do echo \"streamed line $i of the turn\"; \
             i=$((i+1)); done\nhead -n 1 | wc -c > '{}.tmp'; mv '{0}.tmp' '{0}'",
            got.display()
        ),
    );
    let s = spawn(spec(dir.path(), &path, None)).unwrap();
    let text = "x".repeat(LARGE);
    let wire = user_message(&text, &[]).len() + 1;
    let mut s = send_off_thread(s, text);
    let events = drain(&mut s);
    let streamed = events.iter().filter(|e| e.kind() == K::Text).count();
    assert_eq!(streamed, STREAMED, "{:?}", events.last());
    assert_eq!(wait_for(&got).trim(), wire.to_string());
}

fn first_event(s: &mut Session) -> SessionEvent {
    let end = Instant::now() + WAIT;
    loop {
        match s.events().try_recv() {
            Ok(e) => return e,
            Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => panic!("no first event: {e}"),
        }
    }
}

#[test]
fn a_kill_ends_the_session_while_a_large_send_waits_for_the_agent() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_claude(dir.path(), "echo up\nsleep 60");
    let mut s = spawn(spec(dir.path(), &path, None)).unwrap();
    assert_eq!(
        first_event(&mut s),
        SessionEvent::Text { text: "up".into() }
    );
    let mut s = send_off_thread(s, "x".repeat(LARGE));
    let began = Instant::now();
    assert!(s.kill());
    assert!(drain(&mut s).is_empty(), "a kill is quiet");
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn input_the_agent_never_gets_is_an_error_event_and_later_sends_fail() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_claude(dir.path(), "exec 0<&-\necho up\nsleep 60");
    let mut s = spawn(spec(dir.path(), &path, None)).unwrap();
    assert_eq!(
        first_event(&mut s),
        SessionEvent::Text { text: "up".into() }
    );
    s.send("hello").unwrap();
    let told = first_event(&mut s);
    assert_eq!(
        told,
        SessionEvent::Error {
            message: format!("{UNDELIVERED}: BrokenPipe")
        }
    );
    let end = Instant::now() + WAIT;
    let refused = loop {
        match s.send("again") {
            Err(e) => break e,
            Ok(()) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Ok(()) => panic!("sends kept being taken"),
        }
    };
    assert_eq!(refused.kind(), std::io::ErrorKind::BrokenPipe);
    assert!(s.kill());
}

#[test]
fn dropping_the_session_kills_the_child() {
    let dir = tempfile::tempdir().unwrap();
    let pid = dir.path().join("pid");
    let path = fake_claude(
        dir.path(),
        &format!(
            "echo $$ > '{}.tmp'; mv '{0}.tmp' '{0}'\nsleep 60",
            pid.display()
        ),
    );
    let s = spawn(spec(dir.path(), &path, None)).unwrap();
    let pid: i32 = wait_for(&pid).trim().parse().unwrap();
    let exists = || crate::testing::proc_state(pid).is_some();
    assert!(exists());
    drop(s);
    let end = Instant::now() + WAIT;
    while exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!exists());
}

#[test]
fn the_harness_names_itself() {
    assert_eq!(ClaudeHarness.name(), "claude");
}

#[test]
fn a_grandchild_holding_the_terminal_does_not_hold_the_session_open() {
    let dir = tempfile::tempdir().unwrap();
    let setsid = if cfg!(target_os = "macos") {
        "perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV'"
    } else {
        "setsid"
    };
    let held = dir.path().join("held");
    let body = format!(
        "{setsid} sleep 60 &\necho $! > '{0}.tmp'; mv '{0}.tmp' '{0}'\necho bye\nexit 0",
        held.display()
    );
    let path = fake_claude(dir.path(), &body);
    let mut s = spawn(spec(dir.path(), &path, None)).unwrap();
    let events = drain(&mut s);
    assert_eq!(events, [SessionEvent::Text { text: "bye".into() }]);
    let grandchild: i32 = wait_for(&held).trim().parse().unwrap();
    let still_holding = crate::testing::proc_state(grandchild).is_some_and(|s| !s.starts_with('Z'));
    let _ = std::process::Command::new("/bin/kill")
        .args(["-9", &grandchild.to_string()])
        .status();
    assert!(
        still_holding,
        "the grandchild ended first, nothing was proved"
    );
}

fn fake_wrapper(dir: &Path) -> PathBuf {
    let p = dir.join("monochrome");
    let body = "#!/bin/sh\n[ \"$1\" = exec-clean ] && [ \"$2\" = -- ] || exit 9\n\
                shift 2\nexec \"$@\"\n";
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn sandbox(bin: &Path, _tmp: &Path, _home: &Path) -> Sandbox {
    Sandbox {
        monochrome: fake_wrapper(bin),
        socket: Some(PathBuf::from("/run/acme/monochrome.sock")),
        gate: None,
        home: crate::harness::profiles::Home::default(),
        scan: false,
    }
}

fn project_with_worktree(dir: &Path, git: &mono_git::run::Git) -> PathBuf {
    let t = Duration::from_secs(30);
    git.raw(dir, &["init", "-q", "-b", "main"], t).unwrap();
    let id = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    let mut commit = id.to_vec();
    commit.extend(["commit", "-q", "--allow-empty", "-m", "base"]);
    git.raw(dir, &commit, t).unwrap();
    let wt = dir.join(mono_git::worktree::DIR).join("0a0b0c0d");
    let at = wt.to_str().unwrap();
    git.raw(dir, &["worktree", "add", "-q", "--detach", at], t)
        .unwrap();
    wt
}

#[test]
fn a_worktree_session_runs_there_under_the_projects_policy() {
    let bin = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let git = mono_git::run::Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1");
    let wt = project_with_worktree(&root, &git);
    let seen = bin.path().join("seen");
    let path = fake_claude(bin.path(), &format!("pwd > '{}'", seen.display()));
    let gate = Arc::new(crate::policy::Gatekeeper::new(None));
    let mut sb = sandbox(bin.path(), tmp.path(), root.as_path());
    sb.gate = Some(gate);
    let mut s = Sandboxed(sb)
        .spawn(SpawnSpec {
            resume: None,
            mode: None,
            effort: None,
            project: &root,
            ..spec(&wt, &path, None)
        })
        .unwrap();
    let _ = drain(&mut s);
    assert_eq!(
        wait_for(&seen).trim(),
        wt.to_str().unwrap(),
        "runs in the worktree"
    );
    let exclude = std::fs::read_to_string(root.join(".git/info/exclude")).unwrap_or_default();
    assert!(
        !exclude.lines().any(|l| l == ".monochrome"),
        "no .monochrome window to hide any more"
    );
}

#[test]
fn a_profiles_git_identity_signs_the_sessions_commits() {
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tempfile::tempdir().unwrap();
    let seen = bin.path().join("seen");
    let path = fake_claude(
        bin.path(),
        &format!(
            "printf '%s\\n' \"$GIT_AUTHOR_NAME\" \"$GIT_AUTHOR_EMAIL\" \"$GIT_COMMITTER_NAME\" \"$GIT_COMMITTER_EMAIL\" > '{0}.tmp'; mv '{0}.tmp' '{0}'",
            seen.display()
        ),
    );
    let git =
        mono_core::settings::GitIdentity::parse("Ann Lee <ann@users.noreply.example>").unwrap();
    let profile = crate::harness::Profile {
        name: "own".into(),
        config_dir: cfg.path().to_owned(),
        git: Some(git),
    };
    let harness = Sandboxed(sandbox(bin.path(), tmp.path(), work.path()));
    let mut s = harness
        .spawn(SpawnSpec {
            profile: Some(profile),
            ..spec(work.path(), &path, None)
        })
        .unwrap();
    let _ = drain(&mut s);
    let got = wait_for(&seen);
    let lines: Vec<&str> = got.lines().collect();
    assert_eq!(
        lines,
        [
            "Ann Lee",
            "ann@users.noreply.example",
            "Ann Lee",
            "ann@users.noreply.example"
        ]
    );
}

#[test]
fn a_sandboxed_session_runs_with_the_chosen_model_and_profile() {
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tempfile::tempdir().unwrap();
    let seen = bin.path().join("seen");
    let path = fake_claude(
        bin.path(),
        &format!(
            "printf '%s\\n' \"$CLAUDE_CONFIG_DIR\" \"$@\" > '{0}.tmp'; mv '{0}.tmp' '{0}'",
            seen.display()
        ),
    );
    let profile = crate::harness::Profile {
        name: "work".into(),
        config_dir: cfg.path().to_owned(),
        git: None,
    };
    let harness = Sandboxed(sandbox(bin.path(), tmp.path(), work.path()));
    let mut s = harness
        .spawn(SpawnSpec {
            resume: None,
            mode: None,
            effort: None,
            model: Some("alias-a".into()),
            profile: Some(profile.clone()),
            ..spec(work.path(), &path, None)
        })
        .unwrap();
    let _ = drain(&mut s);
    let got = wait_for(&seen);
    let mut lines = got.lines();
    assert_eq!(lines.next(), Some(cfg.path().to_str().unwrap()));
    assert!(lines.any(|a| a == "--model=alias-a"), "{got}");

    let gone = crate::harness::Profile {
        config_dir: cfg.path().join("nope"),
        ..profile
    };
    let err = harness
        .spawn(SpawnSpec {
            resume: None,
            mode: None,
            effort: None,
            profile: Some(gone.clone()),
            ..spec(work.path(), &path, None)
        })
        .unwrap_err();
    assert!(err.to_string().contains("nope"), "{err}");
    let err = spawn(SpawnSpec {
        resume: None,
        mode: None,
        effort: None,
        profile: Some(gone),
        ..spec(work.path(), &path, None)
    })
    .unwrap_err();
    assert!(err.to_string().contains("config dir"), "{err}");
}

#[test]
fn a_profile_dir_inside_the_repository_or_the_sandbox_root_is_refused() {
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = fake_claude(bin.path(), "exit 0");
    let harness = Sandboxed(sandbox(bin.path(), tmp.path(), work.path()));
    let (inside, what) = (work.path(), "the repository");
    let dir = inside.join("cfg");
    std::fs::create_dir(&dir).unwrap();
    let profile = crate::harness::Profile {
        name: "work".into(),
        config_dir: dir,
        git: None,
    };
    let err = harness
        .spawn(SpawnSpec {
            resume: None,
            mode: None,
            effort: None,
            profile: Some(profile),
            ..spec(work.path(), &path, None)
        })
        .unwrap_err()
        .to_string();
    assert!(err.contains("profile work") && err.contains(what), "{err}");
}

const REFUSES_A_TERMINAL: &str = "if [ -t 0 ]; then\n\
     echo 'Error: Input must be provided either through stdin or as a prompt \
     argument when using --print' >&2\nexit 1\nfi";

#[test]
fn a_sandboxed_claude_reads_its_input_from_stdin() {
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let seen = bin.path().join("seen");
    let path = fake_claude(
        bin.path(),
        &format!(
            "{REFUSES_A_TERMINAL}\nIFS= read -r l\nprintf '%s\\n' \"$l\" > '{}'\n\
             echo '{{\"type\":\"result\",\"result\":\"read\"}}'",
            seen.display()
        ),
    );
    let sb = sandbox(bin.path(), tmp.path(), work.path());
    let mut s = Sandboxed(sb).spawn(spec(work.path(), &path, None)).unwrap();
    s.send("say hi").unwrap();
    let events = drain(&mut s);
    let shown: Vec<String> = events
        .iter()
        .map(|e| match e {
            SessionEvent::Text { text } => text.clone(),
            SessionEvent::Error { message } => message.clone(),
            other => format!("{:?}", other.kind()),
        })
        .collect();
    assert!(!events.iter().any(|e| e.kind() == K::Error), "{shown:?}");
    assert!(
        events.contains(&SessionEvent::Done {
            success: true,
            text: "read".into()
        }),
        "{events:?}"
    );
    assert_eq!(wait_for(&seen).trim(), user_message("say hi", &[]));
}

const WRAPPED: &str = "MONO_TEST_WRAPPED";

#[test]
#[ignore = "run only as the wrapper's child"]
#[allow(clippy::disallowed_methods, reason = "the wrapper hands over its argv")]
fn exec_clean_child() {
    let Some(file) = std::env::var_os(WRAPPED) else {
        return;
    };
    let text = std::fs::read_to_string(file).unwrap();
    let words: Vec<&str> = text.lines().collect();
    assert_eq!(
        (words[0], words[1]),
        (crate::harness::clean::SUBCOMMAND, "--")
    );
    let argv: Vec<OsString> = words[2..].iter().map(OsString::from).collect();
    panic!("{}", crate::harness::clean::exec(&argv));
}

fn clean_wrapper(dir: &Path) -> PathBuf {
    let p = dir.join("monochrome-clean");
    let exe = std::env::current_exe().unwrap();
    let body = format!(
        "#!/bin/sh\n[ \"$1\" = exec-clean ] || exit 9\n\
         printf '%s\\n' \"$@\" > '{d}/wrapped'\n\
         {WRAPPED}='{d}/wrapped'; export {WRAPPED}\n\
         exec '{exe}' --exact harness::claude::tests::exec_clean_child \
         --ignored --nocapture --test-threads=1 -q\n",
        d = dir.display(),
        exe = exe.display()
    );
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

const LEAKED_FD: i32 = 237;

#[test]
fn a_sandboxed_claude_gets_only_stdio_and_no_terminal_prompt() {
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let seen = bin.path().join("seen");
    let file = std::fs::File::open(bin.path()).unwrap();
    let dup = nix::fcntl::FcntlArg::F_DUPFD(LEAKED_FD);
    let leaked = nix::fcntl::fcntl(&file, dup).unwrap();
    let path = fake_claude(
        bin.path(),
        &format!(
            "if [ -e /dev/fd/{leaked} ]; then s=open; else s=closed; fi\n\
             printf '%s %s\\n' \"$s\" \"$GIT_TERMINAL_PROMPT\" > '{}'\n\
             echo '{{\"type\":\"result\",\"result\":\"ok\"}}'",
            seen.display()
        ),
    );
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.monochrome = clean_wrapper(bin.path());
    let mut s = Sandboxed(sb).spawn(spec(work.path(), &path, None)).unwrap();
    let events = drain(&mut s);
    nix::unistd::close(leaked).unwrap();
    assert!(events.iter().any(|e| e.kind() == K::Done), "{events:?}");
    assert_eq!(wait_for(&seen), "closed 0\n");
}

#[test]
fn a_project_that_does_not_exist_is_judged_by_its_spelling() {
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = fake_claude(bin.path(), "exit 0");
    let harness = Sandboxed(sandbox(bin.path(), tmp.path(), work.path()));
    let cfg = work.path().join("cfg");
    std::fs::create_dir(&cfg).unwrap();
    let profile = crate::harness::Profile {
        name: "work".into(),
        config_dir: cfg,
        git: None,
    };
    let spec = SpawnSpec {
        resume: None,
        mode: None,
        effort: None,
        profile: Some(profile),
        project: Path::new("/nonexistent/acme"),
        ..spec(work.path(), &path, None)
    };
    let err = harness.spawn(spec).unwrap_err().to_string();
    assert!(err.contains("the session's checkout"), "{err}");
}

fn env_then(dir: &Path, body: &str) -> String {
    format!("env > '{}/env'\n{body}", dir.display())
}

fn child_env(dir: &Path) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(dir.join("env")).unwrap();
    let pair = |l: &str| l.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned()));
    text.lines().filter_map(pair).collect()
}

fn proxied_gate(
    rt: &tokio::runtime::Runtime,
    proxy: bool,
    upstream: &str,
) -> Arc<crate::policy::Gatekeeper> {
    let upstream = upstream.to_owned();
    let resolve: Arc<crate::proxy::Resolve> = Arc::new(move |_: &Path| {
        let mut rules = mono_core::redact::builtin_rules();
        let mut deny =
            mono_core::redact::Rule::new("no-scp", mono_core::redact::Match::Literal("scp".into()));
        deny.action = mono_core::redact::Action::Deny;
        rules.insert(0, deny);
        Ok((
            Some("r-1".into()),
            mono_core::settings::SessionAudit {
                proxy,
                upstream: upstream.clone(),
                rules,
                sensitive_files: mono_core::redact::SENSITIVE_FILES
                    .iter()
                    .map(|g| (*g).to_owned())
                    .collect(),
                env: Ok(mono_core::settings::EnvLoad::default()),
                default_branch: None,
                allow_bypass: false,
            },
        ))
    });
    let hub = crate::proxy::Hub::new(rt.handle().clone(), None, resolve)
        .with_vault(crate::broker::VaultSlot::default());
    Arc::new(crate::policy::Gatekeeper::new(None).with_proxy(Arc::new(hub)))
}

#[test]
fn a_proxied_session_gets_its_base_url_and_the_proxy_ends_with_it() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = fake_claude(
        bin.path(),
        &env_then(bin.path(), &format!("cat '{}'", fixture_path())),
    );
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        tmp.path(),
        None,
        "claude",
        "",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let gate = proxied_gate(&rt, true, "http://127.0.0.1:9");
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(gate);
    let mut s = Sandboxed(sb)
        .spawn(spec(work.path(), &path, Some(rec)))
        .unwrap();
    let events = drain(&mut s);
    let notices: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Error { message } => Some(message.clone()),
            _ => None,
        })
        .collect();
    let warnings: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Warning { message } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert!(
        warnings.contains(&crate::proxy::VAULT_CLOSED.to_owned()),
        "a start note is a warning: {warnings:?} {notices:?}"
    );
    assert!(
        !notices.contains(&crate::proxy::VAULT_CLOSED.to_owned()),
        "{notices:?}"
    );
    assert!(
        notices.contains(&crate::proxy::BYPASSED.to_owned()),
        "{notices:?}"
    );
    let plan = child_env(bin.path());
    let url = plan
        .iter()
        .find(|(k, _)| k == "ANTHROPIC_BASE_URL")
        .map(|(_, v)| v.clone())
        .unwrap();
    let rest = url.strip_prefix("http://127.0.0.1:").unwrap();
    let (port, token) = rest.split_once('/').unwrap();
    assert!(port.parse::<u16>().is_ok() && token.len() == 32, "{url}");
    let at: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    assert!(std::net::TcpStream::connect(at).is_ok(), "listening");
    assert_eq!(crate::proxy::listener_alive(at), Some(true));
    drop(s);
    let until = std::time::Instant::now() + Duration::from_secs(2);
    while crate::proxy::listener_alive(at) == Some(true) && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        crate::proxy::listener_alive(at),
        Some(false),
        "gone with the session"
    );
}

fn stored_gate(rt: &tokio::runtime::Runtime, db: PathBuf) -> Arc<crate::policy::Gatekeeper> {
    let resolve: Arc<crate::proxy::Resolve> = Arc::new(move |root: &Path| {
        let s = mono_core::settings::Settings::open_at(&db).map_err(|e| e.to_string())?;
        let (id, audit) =
            mono_core::settings::SessionAudit::for_project(&s, root).map_err(|e| e.to_string())?;
        Ok((id.map(|r| r.0.to_string()), audit))
    });
    let hub = crate::proxy::Hub::new(rt.handle().clone(), None, resolve);
    Arc::new(crate::policy::Gatekeeper::new(None).with_proxy(Arc::new(hub)))
}

#[test]
fn a_fresh_store_starts_a_proxied_session_on_the_default_upstream() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = fake_claude(
        bin.path(),
        &env_then(bin.path(), &format!("cat '{}'", fixture_path())),
    );
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(stored_gate(&rt, tmp.path().join("store.db")));
    let mut s = Sandboxed(sb)
        .spawn(spec(work.path(), &path, None))
        .map_err(|e| e.to_string())
        .unwrap();
    let _ = drain(&mut s);
    let plan = child_env(bin.path());
    assert!(plan.iter().any(|(k, _)| k == "ANTHROPIC_BASE_URL"));
}

#[test]
fn a_proxied_start_on_an_invalid_upstream_is_refused_and_an_off_switch_skips_it() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = fake_claude(
        bin.path(),
        &env_then(bin.path(), &format!("cat '{}'", fixture_path())),
    );
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(proxied_gate(&rt, true, "http://gw.example.com"));
    let err = Sandboxed(sb.clone())
        .spawn(spec(work.path(), &path, None))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(err.contains("plain http upstream"), "{err}");
    assert!(!err.contains("gw.example.com"), "{err}");
    sb.gate = Some(proxied_gate(&rt, false, "http://gw.example.com"));
    let mut s = Sandboxed(sb).spawn(spec(work.path(), &path, None)).unwrap();
    let _ = drain(&mut s);
    let plan = child_env(bin.path());
    assert!(!plan.iter().any(|(k, _)| k == "ANTHROPIC_BASE_URL"));
}

fn vaulted_gate(
    rt: &tokio::runtime::Runtime,
    db: PathBuf,
    slot: crate::broker::VaultSlot,
) -> Arc<crate::policy::Gatekeeper> {
    let resolve: Arc<crate::proxy::Resolve> = Arc::new(move |root: &Path| {
        let s = mono_core::settings::Settings::open_at(&db).map_err(|e| e.to_string())?;
        let (id, audit) =
            mono_core::settings::SessionAudit::for_project(&s, root).map_err(|e| e.to_string())?;
        Ok((id.map(|r| r.0.to_string()), audit))
    });
    let hub = crate::proxy::Hub::new(rt.handle().clone(), None, resolve).with_vault(slot);
    Arc::new(crate::policy::Gatekeeper::new(None).with_proxy(Arc::new(hub)))
}

#[test]
fn a_masked_session_variable_reaches_the_child_and_is_never_stored_plain() {
    use mono_core::settings::{
        Branches, EnvKind, EnvOp, EnvSettings, EnvValue, EnvVar, Scope, Settings,
    };
    const SECRET: &str = "s3cr3t-acme-9f2d";
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("store.db");
    let vault = Arc::new(crate::vault::Vault::open(&db, &crate::vault::mock()).unwrap());
    vault
        .set(
            "acme-token",
            SECRET,
            Vec::new(),
            mono_core::domain::SecretApproval::AlwaysAsk,
        )
        .unwrap();
    let slot = crate::broker::VaultSlot::default();
    slot.set(vault).unwrap();
    let settings = Settings::open_at(&db).unwrap();
    let ok: &dyn Fn(&EnvVar) -> Result<(), String> = &|_| Ok(());
    for v in [
        EnvVar {
            name: "TOKEN".into(),
            value: EnvValue::Vault("acme-token".into()),
            kind: EnvKind::Masked,
            branches: Branches::Any,
        },
        EnvVar {
            name: "RUST_LOG".into(),
            value: EnvValue::Plain("debug".into()),
            kind: EnvKind::Public,
            branches: Branches::Any,
        },
        EnvVar {
            name: "ENDPOINT".into(),
            value: EnvValue::Plain("https://api.example.com".into()),
            kind: EnvKind::Public,
            branches: Branches::Any,
        },
        EnvVar {
            name: "DEPLOY".into(),
            value: EnvValue::Plain("yes".into()),
            kind: EnvKind::Public,
            branches: Branches::default_only(),
        },
    ] {
        EnvSettings::edit(&settings, &Scope::Global, EnvOp::Put(v), ok).unwrap();
    }
    let path = fake_claude(
        bin.path(),
        r#"printf '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"%s %s %s %s"}]}}\n' "$TOKEN" "$RUST_LOG" "$ENDPOINT" "${DEPLOY:-none}""#,
    );
    let store = Store::open_in_memory().unwrap();
    let at = datetime!(2026-01-01 00:00 UTC);
    let rec = Recorder::begin(&store, tmp.path(), None, "claude", "", at).unwrap();
    let (id, transcript) = (rec.id().0.to_string(), rec.path().to_owned());
    let gate = vaulted_gate(&rt, db, slot);
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(gate.clone());
    let mut s = Sandboxed(sb)
        .spawn(spec(work.path(), &path, Some(rec)))
        .map_err(|e| e.to_string())
        .unwrap();
    let events = drain(&mut s);
    let result = events
        .iter()
        .find_map(|e| match e {
            SessionEvent::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        result.starts_with(&format!("{} debug ", "*".repeat(16)))
            && result.ends_with(" none")
            && !result.contains("api.example.com"),
        "masked, short public, long public, off its branch: {result}"
    );
    let off = events.iter().any(|e| {
        matches!(e, SessionEvent::Warning { message }
            if message == "session variable DEPLOY skipped: not allowed on a detached checkout")
    });
    assert!(off, "{events:?}");
    let wire = gate.rules_for(Some(&id)).apply(
        &format!("cat .env\nTOKEN={SECRET}"),
        &mono_core::redact::Ctx::wire(),
    );
    assert!(!wire.text.contains(SECRET), "{}", wire.text);
    assert_eq!(wire.hits[0].rule, "env-TOKEN");
    let wire = gate.rules_for(Some(&id)).apply(
        "curl https://api.example.com/v1",
        &mono_core::redact::Ctx::wire(),
    );
    assert!(!wire.text.contains("api.example.com"), "{}", wire.text);
    assert!(
        wire.hits[0].rule.starts_with("env-ENDPOINT"),
        "{:?}",
        wire.hits
    );
    drop(s);
    let stored = std::fs::read_to_string(&transcript).unwrap();
    assert!(stored.contains("toolu_1"), "{stored}");
    assert!(!stored.contains(SECRET), "{stored}");
    let given = settings.with_store(|st| {
        let policy = mono_core::store::secrets::get_by_name(st.conn(), "acme-token")
            .unwrap()
            .unwrap();
        mono_core::store::secrets::audit_for(st.conn(), policy.id).unwrap()
    });
    assert_eq!(given.len(), 1, "the start is the secret's last use");
    assert_eq!(given[0].action, mono_core::domain::SecretAction::Env);
    assert_eq!(given[0].session.map(|s| s.0.to_string()), Some(id));
}

#[test]
fn a_masked_variable_without_its_vault_entry_refuses_the_start_by_name() {
    use mono_core::settings::{EnvOp, EnvSettings, EnvValue, EnvVar, Scope, Settings};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("store.db");
    let settings = Settings::open_at(&db).unwrap();
    let v = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: mono_core::settings::EnvKind::Masked,
        branches: mono_core::settings::Branches::Any,
    };
    EnvSettings::edit(&settings, &Scope::Global, EnvOp::Put(v), &|_| Ok(())).unwrap();
    let path = fake_claude(bin.path(), "exit 0");
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(vaulted_gate(&rt, db, crate::broker::VaultSlot::default()));
    let err = Sandboxed(sb)
        .spawn(spec(work.path(), &path, None))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        err.contains("variable TOKEN: the vault is not open"),
        "{err}"
    );
}

#[test]
fn a_masked_variable_with_the_proxy_off_refuses_the_start_by_name() {
    use mono_core::settings::{EnvOp, EnvSettings, EnvValue, EnvVar, Scope, Setting, Settings};
    const SECRET: &str = "s3cr3t-acme-9f2d";
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("store.db");
    let vault = Arc::new(crate::vault::Vault::open(&db, &crate::vault::mock()).unwrap());
    vault
        .set(
            "acme-token",
            SECRET,
            Vec::new(),
            mono_core::domain::SecretApproval::AlwaysAsk,
        )
        .unwrap();
    let slot = crate::broker::VaultSlot::default();
    slot.set(vault).unwrap();
    let settings = Settings::open_at(&db).unwrap();
    let off = Setting::AuditProxy.parse("false").unwrap();
    settings
        .write(&Scope::Global, Setting::AuditProxy, &off)
        .unwrap();
    let v = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: mono_core::settings::EnvKind::Masked,
        branches: mono_core::settings::Branches::Any,
    };
    EnvSettings::edit(&settings, &Scope::Global, EnvOp::Put(v), &|_| Ok(())).unwrap();
    let path = fake_claude(bin.path(), r#"printf '%s\n' "$TOKEN""#);
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(vaulted_gate(&rt, db, slot));
    let err = Sandboxed(sb)
        .spawn(spec(work.path(), &path, None))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        err.contains("variable TOKEN") && err.contains("proxy"),
        "{err}"
    );
    assert!(!err.contains(SECRET), "{err}");
}

#[test]
fn an_unmasked_vault_variable_is_never_stored_or_shown_plain() {
    use mono_core::settings::{EnvOp, EnvSettings, EnvValue, EnvVar, Scope, Settings};
    const SECRET: &str = "s3cr3t-acme-9f2d";
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("store.db");
    let vault = Arc::new(crate::vault::Vault::open(&db, &crate::vault::mock()).unwrap());
    vault
        .set(
            "acme-token",
            SECRET,
            Vec::new(),
            mono_core::domain::SecretApproval::AlwaysAsk,
        )
        .unwrap();
    let slot = crate::broker::VaultSlot::default();
    slot.set(vault).unwrap();
    let settings = Settings::open_at(&db).unwrap();
    let v = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: mono_core::settings::EnvKind::Public,
        branches: mono_core::settings::Branches::Any,
    };
    EnvSettings::edit(&settings, &Scope::Global, EnvOp::Put(v), &|_| Ok(())).unwrap();
    let path = fake_claude(
        bin.path(),
        r#"printf '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"TOKEN=%s"}]}}\n' "$TOKEN""#,
    );
    let store = Store::open_in_memory().unwrap();
    let at = datetime!(2026-01-01 00:00 UTC);
    let rec = Recorder::begin(&store, tmp.path(), None, "claude", "", at).unwrap();
    let transcript = rec.path().to_owned();
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(vaulted_gate(&rt, db, slot));
    let mut s = Sandboxed(sb)
        .spawn(spec(work.path(), &path, Some(rec)))
        .map_err(|e| e.to_string())
        .unwrap();
    let events = drain(&mut s);
    let result = events
        .iter()
        .find_map(|e| match e {
            SessionEvent::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        result.starts_with("TOKEN=") && !result.contains(SECRET),
        "{result}"
    );
    drop(s);
    let stored = std::fs::read_to_string(&transcript).unwrap();
    assert!(stored.contains("toolu_1"), "{stored}");
    assert!(!stored.contains(SECRET), "{stored}");
}

fn store_env(db: &Path, list: &str) {
    let store = Store::open(db).unwrap();
    mono_core::store::settings::set_text(
        store.conn(),
        "global",
        "agents.env",
        &serde_json::to_string(list).unwrap(),
    )
    .unwrap();
}

#[test]
fn an_invalid_stored_variable_is_skipped_with_a_notice_unless_it_guards() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("store.db");
    store_env(
        &db,
        r#"[{"name":"NODE_OPTIONS","value":{"plain":"--require /tmp/x.js"}},{"name":"RUST_LOG","value":{"plain":"debug"}}]"#,
    );
    let path = fake_claude(
        bin.path(),
        r#"printf '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"%s %s"}]}}\n' "${NODE_OPTIONS:-unset}" "$RUST_LOG""#,
    );
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(stored_gate(&rt, db.clone()));
    let mut s = Sandboxed(sb.clone())
        .spawn(spec(work.path(), &path, None))
        .map_err(|e| e.to_string())
        .unwrap();
    let events = drain(&mut s);
    let said: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Warning { message } => Some(message.clone()),
            SessionEvent::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect();
    assert!(
        said.iter()
            .any(|m| m == "session variable skipped: NODE_OPTIONS is set by the session itself"),
        "{said:?}"
    );
    assert!(said.iter().any(|m| m == "unset debug"), "{said:?}");
    assert!(!said.iter().any(|m| m.contains("/tmp/x.js")), "{said:?}");
    drop(s);
    store_env(
        &db,
        r#"[{"name":"GIT_DIR","value":{"plain":"/tmp/x"},"protected":true}]"#,
    );
    let err = Sandboxed(sb)
        .spawn(spec(work.path(), &path, None))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        err.contains("GIT_DIR") && err.contains("masked or limited"),
        "{err}"
    );
}

#[test]
fn every_variable_a_start_sets_itself_is_a_reserved_name() {
    use mono_core::settings::check_name;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = fake_claude(bin.path(), &env_then(bin.path(), "exit 0"));
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(stored_gate(&rt, tmp.path().join("store.db")));
    let mut s = Sandboxed(sb)
        .spawn(spec(work.path(), &path, None))
        .map_err(|e| e.to_string())
        .unwrap();
    let _ = drain(&mut s);
    let parent: Vec<(String, String)> = std::env::vars().collect();
    let shell = ["PWD", "OLDPWD", "SHLVL", "_"];
    let plan = child_env(bin.path());
    let set = |(k, v): &&(String, String)| {
        !shell.contains(&k.as_str()) && !parent.iter().any(|(pk, pv)| pk == k && pv == v)
    };
    let mut names: Vec<String> = plan.iter().filter(set).map(|(k, _)| k.clone()).collect();
    assert!(names.iter().any(|k| k == "ANTHROPIC_BASE_URL"), "{names:?}");
    names.extend(
        [
            "PATH",
            "GIT_TERMINAL_PROMPT",
            crate::harness::profiles::CONFIG_ENV,
        ]
        .map(str::to_owned),
    );
    for k in &names {
        assert!(check_name(k).is_err(), "{k} can be shadowed by a variable");
    }
}

const CONTROL: &str = include_str!("../../../../../tests/fixtures/claude/control.jsonl");
const CONTROL_ASKED: &str =
    include_str!("../../../../../tests/fixtures/claude/control-requests.jsonl");

fn asked(id: &str) -> Value {
    CONTROL_ASKED
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|v| v["request_id"] == id)
        .unwrap()
}

#[test]
fn control_lines_ask_what_the_captured_requests_asked() {
    let line = |c: Change| serde_json::from_str::<Value>(&control_line(3, &c)).unwrap();
    let mode = line(Change::Mode("plan".into()));
    assert_eq!(mode["type"], "control_request");
    assert_eq!(mode["request_id"], "monochrome-3");
    assert_eq!(mode["request"], asked("r1")["request"]);
    let model = line(Change::Model(Some("sonnet".into())));
    assert_eq!(model["request"], asked("r2")["request"]);
    assert_eq!(line(Change::Model(None))["request"], asked("m3")["request"]);
    let effort = line(Change::Effort("low".into()));
    assert_eq!(effort["request"], asked("e3")["request"]);
    assert!(!control_line(1, &Change::Mode("a\nb".into())).contains('\n'));
}

#[test]
fn a_refused_control_request_is_an_error_and_an_accepted_one_is_nothing() {
    let events: Vec<SessionEvent> = CONTROL
        .lines()
        .flat_map(|l| events_of(l).unwrap())
        .collect();
    let errors: Vec<String> = events
        .iter()
        .map(|e| match e {
            SessionEvent::Error { message } => message.clone(),
            other => panic!("only refusals are events: {other:?}"),
        })
        .collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(
        errors[0].contains("Cannot set permission mode"),
        "{errors:?}"
    );
    assert!(errors[1].contains("no-such-model-x"), "{errors:?}");
}

#[test]
fn argv_always_names_a_mode_and_the_effort_only_when_picked() {
    let cwd = Path::new("/srv/acme");
    let plain = build_argv(&spec(cwd, OsStr::new(""), None), false);
    assert_eq!(plain.last().unwrap(), "--permission-mode=auto");
    assert!(plain.iter().all(|a| a != "--permission-mode=default"));
    let with = build_argv(
        &SpawnSpec {
            mode: Some("plan".into()),
            effort: Some("high".into()),
            ..spec(cwd, OsStr::new(""), None)
        },
        false,
    );
    assert_eq!(
        &with[plain.len() - 1..],
        ["--permission-mode=plan", "--effort=high"]
    );
    let blank = build_argv(
        &SpawnSpec {
            mode: Some(" ".into()),
            effort: Some(String::new()),
            ..spec(cwd, OsStr::new(""), None)
        },
        false,
    );
    assert_eq!(blank.len(), plain.len());
}

#[test]
fn bypass_is_launched_only_for_a_project_that_allows_it() {
    let cwd = Path::new("/srv/acme");
    let asked = SpawnSpec {
        mode: Some(BYPASS_MODE.into()),
        ..spec(cwd, OsStr::new(""), None)
    };
    let skip = "--allow-dangerously-skip-permissions";
    let off = build_argv(&asked, false);
    assert!(off.iter().all(|a| a != skip));
    assert_eq!(
        off.last().unwrap(),
        "--permission-mode=auto",
        "never bypass"
    );
    let on = build_argv(&asked, true);
    assert_eq!(
        &on[off.len() - 1..],
        ["--permission-mode=bypassPermissions", skip]
    );
    let plan = build_argv(
        &SpawnSpec {
            mode: Some("plan".into()),
            ..spec(cwd, OsStr::new(""), None)
        },
        true,
    );
    assert_eq!(&plan[off.len() - 1..], ["--permission-mode=plan", skip]);
    assert!(BYPASS_NOT_LAUNCHED.contains("Allow Bypass permissions"));
}

#[test]
fn canary_values_never_leave_unmasked_on_any_surface() {
    use mono_core::settings::{
        Branches, EnvKind, EnvOp, EnvSettings, EnvValue, EnvVar, Scope, Settings,
    };
    const VAULTED: &str = "Cnry-v4ult-7Qx2pLm9";
    const IN_FILE: &str = "Cnry#f1le!Rk8wZt3";
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join(".env"), format!("APP_COLOR={IN_FILE}\n")).unwrap();
    let db = tmp.path().join("store.db");
    let vault = Arc::new(crate::vault::Vault::open(&db, &crate::vault::mock()).unwrap());
    vault
        .set(
            "acme-token",
            VAULTED,
            Vec::new(),
            mono_core::domain::SecretApproval::AlwaysAsk,
        )
        .unwrap();
    let slot = crate::broker::VaultSlot::default();
    slot.set(vault).unwrap();
    let settings = Settings::open_at(&db).unwrap();
    let ok: &dyn Fn(&EnvVar) -> Result<(), String> = &|_| Ok(());
    let token = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: EnvKind::Masked,
        branches: Branches::Any,
    };
    EnvSettings::edit(&settings, &Scope::Global, EnvOp::Put(token), ok).unwrap();
    let path = fake_claude(
        bin.path(),
        concat!(
            r#"printf '{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_r","name":"Read","input":{"file_path":"/srv/acme/.env"}}]}}\n'; "#,
            r#"printf '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_r","content":"1\\t%s"}]}}\n' "$(cat .env)"; "#,
            r#"printf '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_e","content":"%s"}]}}\n' "$TOKEN""#,
        ),
    );
    let store = Store::open_in_memory().unwrap();
    let at = datetime!(2026-01-01 00:00 UTC);
    let rec = Recorder::begin(&store, tmp.path(), None, "claude", "", at).unwrap();
    let (id, transcript) = (rec.id().0.to_string(), rec.path().to_owned());
    let audit =
        Arc::new(crate::audit::AuditStore::open(&tmp.path().join("audit.db"), None).unwrap());
    let resolve: Arc<crate::proxy::Resolve> = {
        Arc::new(move |root: &Path| {
            let s = Settings::open_at(&db).map_err(|e| e.to_string())?;
            let (id, a) = mono_core::settings::SessionAudit::for_project(&s, root)
                .map_err(|e| e.to_string())?;
            Ok((id.map(|r| r.0.to_string()), a))
        })
    };
    let hub =
        crate::proxy::Hub::new(rt.handle().clone(), Some(audit.clone()), resolve).with_vault(slot);
    let gate = Arc::new(crate::policy::Gatekeeper::new(Some(audit)).with_proxy(Arc::new(hub)));
    let mut sb = sandbox(bin.path(), tmp.path(), work.path());
    sb.gate = Some(gate.clone());
    let mut s = Sandboxed(sb)
        .spawn(spec(work.path(), &path, Some(rec)))
        .map_err(|e| e.to_string())
        .unwrap();
    let events = drain(&mut s);
    let shown: String = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolResult { content, .. } => Some(format!("{content}\n")),
            _ => None,
        })
        .collect();
    assert!(
        shown.contains("APP_COLOR=") && shown.lines().count() == 2,
        "{shown}"
    );
    for v in [VAULTED, IN_FILE] {
        assert!(!shown.contains(v), "events (UI): {shown}");
    }
    let rules = gate.rules_for(Some(&id));
    let body = serde_json::json!({
        "model": "m",
        "messages": [
            {"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_r", "name": "Read", "input": {"file_path": "/srv/acme/.env"}}]},
            {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_r", "content": format!("1\tAPP_COLOR={IN_FILE}\n")}]},
            {"role": "user", "content": [{"type": "text", "text": format!("the token is {VAULTED}")}]},
        ]
    })
    .to_string();
    let r = crate::proxy::rewrite::apply(body.as_bytes(), &rules, None);
    let sent = String::from_utf8(r.body.clone().unwrap_or_default()).unwrap();
    let stored = String::from_utf8_lossy(&r.stored).into_owned();
    for v in [VAULTED, IN_FILE] {
        assert!(!sent.contains(v), "upstream: {sent}");
        assert!(!stored.contains(v), "stored copy: {stored}");
    }
    drop(s);
    let written = std::fs::read_to_string(&transcript).unwrap();
    assert!(written.contains("toolu_r"), "{written}");
    for v in [VAULTED, IN_FILE] {
        assert!(!written.contains(v), "transcript: {written}");
    }
}

#[test]
fn composer_secrets_go_to_the_vault_under_fresh_names() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("store.db");
    let vault = Arc::new(crate::vault::Vault::open(&db, &crate::vault::mock()).unwrap());
    vault
        .set(
            "COMPOSER_SECRET_1",
            "taken-before",
            Vec::new(),
            mono_core::domain::SecretApproval::AlwaysAsk,
        )
        .unwrap();
    let slot = crate::broker::VaultSlot::default();
    slot.set(vault.clone()).unwrap();
    let gate = vaulted_gate(&rt, db, slot);
    let names = gate
        .store_composer_secrets(
            Some("no-such-session"),
            &["Pw-one-1234".into(), "Pw-two-5678".into()],
        )
        .unwrap();
    assert_eq!(names, ["COMPOSER_SECRET_2", "COMPOSER_SECRET_3"]);
    let got = vault
        .get(
            "COMPOSER_SECRET_3",
            mono_core::store::secrets::VaultActor::App,
        )
        .unwrap()
        .unwrap();
    assert_eq!(got.as_str(), "Pw-two-5678");
    let shut = crate::policy::Gatekeeper::new(None);
    assert_eq!(
        shut.store_composer_secrets(None, &["x".into()]),
        Err("the vault is not open".into())
    );
}

fn captured_image() -> (Attachment, Value) {
    use base64::Engine as _;
    let line: Value = serde_json::from_str(IMAGE.lines().next().unwrap()).unwrap();
    let block = line["message"]["content"][0].clone();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(block["source"]["data"].as_str().unwrap())
        .unwrap();
    let image = Attachment {
        media_type: block["source"]["media_type"].as_str().unwrap().to_owned(),
        bytes,
    };
    (image, line)
}

#[test]
fn an_attached_image_is_the_block_the_harness_took() {
    let (image, captured) = captured_image();
    let built: Value = serde_json::from_str(&user_message(
        "In three words: what colour is this square?",
        std::slice::from_ref(&image),
    ))
    .unwrap();
    assert_eq!(built, captured, "the line the harness answered");
    let answered: Vec<String> = IMAGE
        .lines()
        .filter_map(events_of)
        .flatten()
        .filter_map(|e| match e {
            SessionEvent::Done { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(answered, ["Red and white."], "it saw the image");
}

#[test]
fn the_recorded_message_marks_an_image_and_never_its_bytes() {
    use base64::Engine as _;
    let (image, _) = captured_image();
    let data = base64::engine::general_purpose::STANDARD.encode(&image.bytes);
    let marked = marked_message("look", std::slice::from_ref(&image));
    assert!(!marked.contains(&data[..32]), "no bytes: {marked}");
    assert!(marked.contains(&image.mark()), "{marked}");
    let v: Value = serde_json::from_str(&marked).unwrap();
    assert_eq!(v["message"]["content"][1]["text"], "look");
    assert_eq!(format!("{image:?}"), image.mark(), "debug hides the bytes");
}

#[test]
fn a_message_without_an_image_is_one_text_block() {
    let v: Value = serde_json::from_str(&user_message("hi", &[])).unwrap();
    assert_eq!(v["message"]["content"].as_array().unwrap().len(), 1);
    assert_eq!(v["message"]["content"][0]["text"], "hi");
}

const ASK: &str = include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");
const ASK_IN: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-ask-stdin.jsonl");
const ASK_DENY: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-ask-deny.jsonl");
const ASK_DENY_IN: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-ask-deny-stdin.jsonl");
const DENIED: &str = include_str!("../../../../../tests/fixtures/claude/permission-denied.jsonl");
const DENIED_IN: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-denied-stdin.jsonl");
const BYPASS_REFUSED: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-bypass-refused.jsonl");
const BYPASS_REFUSED_IN: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-bypass-refused-stdin.jsonl");
const BYPASS_LAUNCH: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-bypass-launch.jsonl");
const BYPASS_LAUNCH_IN: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-bypass-launch-stdin.jsonl");

fn all_events(text: &str) -> Vec<SessionEvent> {
    text.lines().flat_map(|l| events_of(l).unwrap()).collect()
}

fn the_ask(text: &str) -> PermissionAsk {
    let asks: Vec<PermissionAsk> = all_events(text)
        .into_iter()
        .filter_map(|e| match e {
            SessionEvent::PermissionAsked(a) => Some(*a),
            _ => None,
        })
        .collect();
    assert_eq!(asks.len(), 1, "{asks:?}");
    asks.into_iter().next().unwrap()
}

fn ask_line(text: &str) -> &str {
    text.lines().find(|l| l.contains("can_use_tool")).unwrap()
}

#[test]
fn a_captured_ask_carries_every_field_of_the_request() {
    let a = the_ask(ASK);
    assert_eq!(a.request_id, "id_0012");
    assert_eq!(
        (a.tool_name.as_str(), a.display_name.as_str()),
        ("Bash", "Bash")
    );
    assert_eq!(a.input["command"], "touch marker.txt");
    assert_eq!(a.description, "Create marker.txt in the working directory");
    let kinds: Vec<&str> = a
        .suggestions
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["addRules", "addDirectories", "setMode"]);
    assert_eq!(
        a.blocked_path.as_deref(),
        Some("/home/acme/project/marker.txt")
    );
    assert_eq!(a.tool_use_id, "toolu_0008");
    let d = the_ask(ASK_DENY);
    assert_eq!((d.request_id, d.tool_name), (a.request_id, a.tool_name));
    assert_eq!(d.input["command"], a.input["command"]);
}

#[test]
fn every_permission_capture_parses_to_what_it_shows() {
    let kinds =
        |text: &str| -> Vec<K> { all_events(text).iter().map(SessionEvent::kind).collect() };
    for (name, text) in [("ask", ASK), ("deny", ASK_DENY)] {
        let k = kinds(text);
        let ask = k.iter().position(|k| *k == K::PermissionAsked).unwrap();
        let result = k.iter().position(|k| *k == K::ToolResult).unwrap();
        assert!(ask < result, "{name}: the ask comes before its result");
        assert!(!k.contains(&K::Error), "{name}: {k:?}");
    }
    let denied = all_events(DENIED);
    assert!(
        !kinds(DENIED).contains(&K::PermissionAsked),
        "no host, no ask"
    );
    assert!(
        denied
            .iter()
            .any(|e| matches!(e, SessionEvent::ToolResult { is_error: true, .. }))
    );
    let launch = kinds(BYPASS_LAUNCH);
    assert!(!launch.contains(&K::Error) && !launch.contains(&K::PermissionAnswered));
    assert!(launch.contains(&K::Done));
    for stdin in [DENIED_IN, BYPASS_LAUNCH_IN, BYPASS_REFUSED_IN] {
        assert_eq!(kinds(stdin), [], "requests we write are no events");
    }
}

#[test]
fn a_refused_bypass_is_a_readable_notice_naming_the_setting() {
    let errors: Vec<String> = all_events(BYPASS_REFUSED)
        .into_iter()
        .filter_map(|e| match e {
            SessionEvent::Error { message } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(errors, [BYPASS_NOT_LAUNCHED]);
    assert!(errors[0].contains("Allow Bypass permissions"));
    assert!(!errors[0].contains('{') && !errors[0].contains("bypass_not_launched"));
}

#[test]
fn an_answer_is_the_captured_response_field_for_field() {
    let want =
        |text: &str| -> Value { serde_json::from_str(text.lines().nth(1).unwrap()).unwrap() };
    let a = the_ask(ASK);
    let allow: Value = serde_json::from_str(&permission_line(
        &a.request_id,
        &Permission::Allow,
        &a.input,
    ))
    .unwrap();
    assert_eq!(allow, want(ASK_IN));
    let deny = Permission::Deny {
        message: "Denied by the wrapper.".into(),
    };
    let deny: Value =
        serde_json::from_str(&permission_line(&a.request_id, &deny, &a.input)).unwrap();
    assert_eq!(deny, want(ASK_DENY_IN));
    assert!(!permission_line("x", &Permission::Allow, &a.input).contains('\n'));
}

#[test]
fn a_written_answer_reads_back_as_the_decision() {
    let read = |text: &str| -> Vec<SessionEvent> {
        all_events(text)
            .into_iter()
            .filter(|e| e.kind() == K::PermissionAnswered)
            .collect()
    };
    let answered = |allowed| SessionEvent::PermissionAnswered {
        request_id: "id_0012".into(),
        allowed,
    };
    assert_eq!(read(ASK_IN), [answered(true)]);
    assert_eq!(read(ASK_DENY_IN), [answered(false)]);
}

#[test]
fn a_broken_ask_is_an_error_naming_control_request_and_others_pass() {
    for key in ["request_id", "tool_name", "input"] {
        let mut v: Value = serde_json::from_str(ask_line(ASK)).unwrap();
        match key {
            "request_id" => v.as_object_mut().unwrap().remove(key),
            _ => v["request"].as_object_mut().unwrap().remove(key),
        };
        let got = events_of(&v.to_string()).unwrap();
        assert!(
            matches!(&got[..], [SessionEvent::Error { message }] if message.contains("control_request")),
            "{key}: {got:?}"
        );
    }
    let mut extra: Value = serde_json::from_str(ask_line(ASK)).unwrap();
    extra["request"]["new_field"] = Value::Bool(true);
    assert_eq!(
        events_of(&extra.to_string()).unwrap()[0].kind(),
        K::PermissionAsked
    );
    let mode = BYPASS_REFUSED_IN.lines().next().unwrap();
    assert_eq!(events_of(mode).unwrap(), []);
}

#[test]
fn an_allow_echoes_the_unmasked_input_and_records_the_masked_one() {
    use mono_core::redact::{Match, Rule, Rules};
    let mask = Rules::compile(&[Rule::new("t", Match::Literal("marker".into()))], &[]).unwrap();
    let asks = Asks::default();
    let tap = |l: &str| assert_eq!(asks.raw_line(l), None);
    let mut events = Vec::new();
    let mut emit = |e: SessionEvent| {
        asks.shown(&e);
        events.push(e);
        true
    };
    let masks = crate::harness::Masks {
        vars: Some(&mask),
        files: None,
        raw: Some(&tap),
        overlong: None,
    };
    pump_masked(ASK.as_bytes(), None, &mut events_of, masks, &mut emit);
    let a = events
        .iter()
        .find_map(|e| match e {
            SessionEvent::PermissionAsked(a) => Some(a.clone()),
            _ => None,
        })
        .unwrap();
    assert!(!a.input.to_string().contains("marker"), "shown masked");
    let (wire, record) = asks.answer("id_0012", &Permission::Allow).unwrap();
    let wire: Value = serde_json::from_str(&wire).unwrap();
    assert_eq!(
        wire,
        serde_json::from_str::<Value>(ASK_IN.lines().nth(1).unwrap()).unwrap()
    );
    assert!(!record.contains("marker"), "{record}");
    let again = asks.answer("id_0012", &Permission::Allow).unwrap_err();
    assert_eq!(
        again.kind(),
        std::io::ErrorKind::NotFound,
        "one answer per ask"
    );
    let deny = Permission::Deny {
        message: DENIED.into(),
    };
    assert!(asks.answer("id_9999", &deny).is_err());
}

fn next_event(s: &mut Session) -> Option<SessionEvent> {
    let end = Instant::now() + WAIT;
    loop {
        match s.events().try_recv() {
            Ok(e) => return Some(e),
            Err(mpsc::error::TryRecvError::Disconnected) => return None,
            Err(mpsc::error::TryRecvError::Empty) if Instant::now() > end => return None,
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

#[test]
fn a_session_asks_and_the_answer_reaches_the_harness_and_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let got = dir.path().join("got");
    let head = dir.path().join("head.jsonl");
    let upto: Vec<&str> = ASK
        .lines()
        .take_while(|l| !l.contains("can_use_tool"))
        .collect();
    std::fs::write(&head, format!("{}\n{}\n", upto.join("\n"), ask_line(ASK))).unwrap();
    let path = fake_claude(
        dir.path(),
        &format!(
            "cat '{}'\nIFS= read -r l; printf '%s\\n' \"$l\" > '{}.tmp'; mv '{1}.tmp' '{1}'",
            head.display(),
            got.display()
        ),
    );
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "claude",
        "",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let mut s = ClaudeHarness
        .spawn(spec(work.path(), &path, Some(rec.clone())))
        .unwrap();
    let ask = loop {
        if let SessionEvent::PermissionAsked(a) = next_event(&mut s).expect("the ask arrives") {
            break a;
        }
    };
    s.answer_permission(&ask.request_id, &Permission::Allow)
        .unwrap();
    let wrote: Value = serde_json::from_str(wait_for(&got).trim()).unwrap();
    assert_eq!(
        wrote,
        serde_json::from_str::<Value>(ASK_IN.lines().nth(1).unwrap()).unwrap()
    );
    let log = std::fs::read_to_string(rec.path()).unwrap();
    assert!(
        log.lines().any(|l| l.contains("can_use_tool")),
        "the ask is recorded"
    );
    let answered = log.lines().filter_map(events_of).flatten().any(|e| {
        e == SessionEvent::PermissionAnswered {
            request_id: "id_0012".into(),
            allowed: true,
        }
    });
    assert!(answered, "{log}");
    assert!(
        s.answer_permission(&ask.request_id, &Permission::Allow)
            .is_err()
    );
}

#[test]
fn a_broken_ask_with_an_id_is_denied_and_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let got = dir.path().join("got");
    let head = dir.path().join("head.jsonl");
    let mut broken: Value = serde_json::from_str(ask_line(ASK)).unwrap();
    broken["request"]
        .as_object_mut()
        .unwrap()
        .remove("tool_name");
    std::fs::write(&head, format!("{broken}\n")).unwrap();
    let path = fake_claude(
        dir.path(),
        &format!(
            "cat '{}'\nIFS= read -r l; printf '%s\\n' \"$l\" > '{}.tmp'; mv '{1}.tmp' '{1}'",
            head.display(),
            got.display()
        ),
    );
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "claude",
        "",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let mut s = ClaudeHarness
        .spawn(spec(work.path(), &path, Some(rec.clone())))
        .unwrap();
    let wrote: Value = serde_json::from_str(wait_for(&got).trim()).unwrap();
    let deny = Permission::Deny {
        message: BROKEN_ASK.into(),
    };
    let want = permission_line("id_0012", &deny, &Value::Null);
    assert_eq!(wrote, serde_json::from_str::<Value>(&want).unwrap());
    let events = drain(&mut s);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SessionEvent::Error { message }
            if message.contains("control_request") && message.contains("denied"))),
        "{events:?}"
    );
    let log = std::fs::read_to_string(rec.path()).unwrap();
    assert!(log.contains(BROKEN_ASK), "the denial is recorded: {log}");
}

#[test]
fn an_overlong_ask_reads_its_request_id_out_of_the_kept_prefix() {
    let head = r#"{"type":"control_request","request_id":"id_7","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"xx"#;
    assert_eq!(overlong_ask_id(head).as_deref(), Some("id_7"));
    let escaped = r#"{"request":{"subtype":"can_use_tool"},"request_id":"a\"b","x":"#;
    assert_eq!(overlong_ask_id(escaped).as_deref(), Some("a\"b"));
    assert_eq!(
        overlong_ask_id(r#"{"request_id":"id_7","request":{"subtype":"other"}"#),
        None
    );
    assert_eq!(
        overlong_ask_id(r#"{"request":{"subtype":"can_use_tool"},"request_id":"cut"#),
        None
    );
}

fn overlong_ask_script(dir: &Path, got: &Path, id_first: bool) -> std::ffi::OsString {
    let head = if id_first {
        r#"{"type":"control_request","request_id":"id_7","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":""#
    } else {
        r#"{"type":"control_request","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":""#
    };
    fake_claude(
        dir,
        &format!(
            "printf '%s' '{head}'\nhead -c 17000000 /dev/zero | tr '\\0' x\nprintf '\"}}}}}}\\n'\n\
             IFS= read -r l; printf '%s\\n' \"$l\" > '{0}.tmp'; mv '{0}.tmp' '{0}'",
            got.display()
        ),
    )
}

#[test]
fn an_overlong_ask_is_denied_by_its_id_so_the_agent_is_not_left_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let got = dir.path().join("got");
    let path = overlong_ask_script(dir.path(), &got, true);
    let mut s = ClaudeHarness.spawn(spec(work.path(), &path, None)).unwrap();
    let wrote: Value = serde_json::from_str(wait_for(&got).trim()).unwrap();
    let deny = Permission::Deny {
        message: BROKEN_ASK.into(),
    };
    let want = permission_line("id_7", &deny, &Value::Null);
    assert_eq!(wrote, serde_json::from_str::<Value>(&want).unwrap());
    let events = drain(&mut s);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SessionEvent::Error { message } if message.contains("dropped"))),
        "{events:?}"
    );
}

#[test]
fn an_overlong_ask_without_a_readable_id_interrupts_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let got = dir.path().join("got");
    let path = overlong_ask_script(dir.path(), &got, false);
    let mut s = ClaudeHarness.spawn(spec(work.path(), &path, None)).unwrap();
    let wrote: Value = serde_json::from_str(wait_for(&got).trim()).unwrap();
    assert_eq!(wrote["request"]["subtype"], "interrupt");
    drain(&mut s);
}

const BACKGROUND: &str =
    include_str!("../../../../../tests/fixtures/claude/subagents-background.jsonl");
const FOREGROUND: &str = include_str!("../../../../../tests/fixtures/claude/subagents.jsonl");

fn read_all(text: &str) -> Vec<SessionEvent> {
    let mut turns = Turns::default();
    text.lines()
        .filter_map(|l| turns.events(l))
        .flatten()
        .collect()
}

#[test]
fn background_turns_keep_the_session_open_until_the_last_result() {
    let events = read_all(BACKGROUND);
    let costs: Vec<f64> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Cost { usd } => Some(*usd),
            _ => None,
        })
        .collect();
    let results: Vec<f64> = BACKGROUND
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == "result")
        .filter_map(|v| v["total_cost_usd"].as_f64())
        .collect();
    assert_eq!(results.len(), 3, "the capture has three turns");
    assert_eq!(costs, results, "each turn's cumulative cost, as given");
    assert!(costs.windows(2).all(|w| w[0] < w[1]));
    let done = events.iter().filter(|e| e.kind() == K::Done).count();
    assert_eq!(done, 1, "one Done, at the last result");
    assert_eq!(events.last().map(SessionEvent::kind), Some(K::Done));
    let started = events.iter().filter(|e| e.kind() == K::Started).count();
    assert_eq!(started, 1, "a follow-up turn's init is no new run");
}

#[test]
fn foreground_subagents_end_the_session_at_their_one_result() {
    let events = read_all(FOREGROUND);
    let done = events.iter().filter(|e| e.kind() == K::Done).count();
    assert_eq!(done, 1);
    assert_eq!(events.last().map(SessionEvent::kind), Some(K::Done));
}

fn deltas(events: &[SessionEvent], want: bool) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Delta { thinking, text } if *thinking == want => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn streamed_blocks_arrive_by_delta_and_the_final_line_adds_no_duplicate() {
    let events = read_all(FOREGROUND);
    let thinking = deltas(&events, true);
    let text = deltas(&events, false);
    assert!(
        thinking.starts_with("I'll use the Agent tool to launch"),
        "{thinking}"
    );
    assert!(text.starts_with("Subagent A ("), "{text}");
    let whole = |want: bool| -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                SessionEvent::Thinking { text } if want => Some(text.as_str()),
                SessionEvent::Text { text } if !want => Some(text.as_str()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(whole(true), [thinking.as_str()], "one block, as streamed");
    assert_eq!(whole(false), [text.as_str()], "one block, as streamed");
    let first = events
        .iter()
        .position(|e| e.kind() == K::Delta)
        .expect("a delta");
    let block = events
        .iter()
        .position(|e| matches!(e, SessionEvent::Thinking { .. }))
        .expect("the block");
    assert!(first < block, "the deltas come before the block closes");
}

#[test]
fn a_stateless_line_gives_the_final_block_and_no_delta() {
    let deltas = FOREGROUND
        .lines()
        .filter(|l| l.contains("thinking_delta"))
        .filter_map(events_of)
        .flatten()
        .count();
    assert_eq!(deltas, 0, "only a Turns reader follows a stream");
    let line = FOREGROUND
        .lines()
        .find(|l| l.contains(r#""type":"assistant""#) && l.contains(r#""type":"thinking""#))
        .expect("the assistant line");
    assert!(matches!(
        parse_line(line),
        Some(SessionEvent::Thinking { .. })
    ));
}

const TWO_TURNS: &str = include_str!("../../../../../tests/fixtures/claude/two-turns.jsonl");

fn folded(events: &[SessionEvent]) -> f64 {
    let (mut prior, mut run) = (0.0, 0.0);
    for e in events {
        match e {
            SessionEvent::Started { .. } => prior += std::mem::take(&mut run),
            SessionEvent::Cost { usd } => run = *usd,
            _ => {}
        }
    }
    prior + run
}

fn result_numbers(text: &str, key: &[&str]) -> Vec<f64> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == "result")
        .filter_map(|v| key.iter().fold(&v, |v, k| &v[*k]).as_f64())
        .collect()
}

#[test]
fn two_turns_in_one_process_fold_to_the_process_total() {
    let events = read_all(TWO_TURNS);
    let totals = result_numbers(TWO_TURNS, &["total_cost_usd"]);
    assert_eq!(totals.len(), 2, "the capture has two turns");
    assert!(totals[0] < totals[1], "the CLI's total is cumulative");
    let started = events.iter().filter(|e| e.kind() == K::Started).count();
    assert_eq!(started, 2, "each turn prints its own init");
    assert!((folded(&events) - totals[1]).abs() < 1e-12);
    let costs: Vec<f64> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Cost { usd } => Some(*usd),
            _ => None,
        })
        .collect();
    let since = result_numbers(
        TWO_TURNS,
        &[
            "model_usage_since_last_result",
            "claude-haiku-5-5",
            "costUSD",
        ],
    );
    assert_eq!(costs.len(), since.len());
    for (cost, own) in costs.iter().zip(&since) {
        assert!((cost - own).abs() < 1e-12, "{cost} vs the CLI's {own}");
    }
}

#[test]
fn a_second_process_in_one_transcript_counts_from_zero() {
    let total = result_numbers(TWO_TURNS, &["total_cost_usd"])[1];
    let twice = format!("{TWO_TURNS}{TWO_TURNS}");
    assert!((folded(&read_all(&twice)) - 2.0 * total).abs() < 1e-12);
    let unindexed: Vec<String> = twice
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            v.as_object_mut().unwrap().remove("result_index");
            v.to_string()
        })
        .collect();
    let unindexed = unindexed.join("\n");
    let events = read_all(&unindexed);
    assert!(
        (folded(&events) - 2.0 * total).abs() < 1e-12,
        "a fall in total"
    );
}

fn recorded_twice() -> Vec<f64> {
    use crate::harness::transcript::{Replayed, replay};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "h",
        "m",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    for _ in 0..2 {
        let mut turns = Turns::default();
        let mut emit = |_: SessionEvent| true;
        crate::harness::pump(
            std::io::Cursor::new(TWO_TURNS.to_owned()),
            Some(&rec),
            &mut |l| turns.events(l),
            &mut emit,
        );
    }
    replay(dir.path(), rec.path(), 1 << 20)
        .unwrap()
        .into_iter()
        .filter_map(|r| match r {
            Replayed::Event(SessionEvent::Cost { usd }) => Some(usd),
            _ => None,
        })
        .collect()
}

#[test]
fn a_replayed_transcript_shows_each_turn_its_own_cost() {
    let costs = recorded_twice();
    assert_eq!(costs.len(), 4, "two turns in each of two processes");
    let own = [0.006_705_3, 0.003_057_57];
    for (got, want) in costs.iter().zip(own.iter().cycle()) {
        assert!((got - want).abs() < 1e-9, "{costs:?}");
    }
    let totals = result_numbers(TWO_TURNS, &["total_cost_usd"]);
    let sum: f64 = costs.iter().sum();
    assert!((sum - 2.0 * totals[1]).abs() < 1e-9, "no sum across turns");
}

#[test]
fn turns_pass_a_line_that_is_no_object_on_as_events_of_does() {
    let mut turns = Turns::default();
    for line in ["not json", "[1]", "{}"] {
        assert_eq!(turns.events(line), events_of(line), "{line}");
    }
}

fn changes(events: &[SessionEvent], call: &str) -> Vec<TaskChange> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Task(t) if t.tool_use_id == call => Some(t.change.clone()),
            _ => None,
        })
        .collect()
}

fn agent_calls(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == "assistant")
        .flat_map(|v| {
            v["message"]["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|b| b["type"] == "tool_use" && b["name"] == "Agent")
        .map(|b| text_of(&b["id"]))
        .collect()
}

#[test]
fn every_event_of_a_child_line_keeps_its_parent() {
    for capture in [FOREGROUND, BACKGROUND] {
        let mut children = 0;
        for line in capture.lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            let events = events_of(line).unwrap_or_default();
            match v["parent_tool_use_id"].as_str() {
                Some(p) => {
                    for e in &events {
                        children += 1;
                        let ok = match e {
                            SessionEvent::Task(t) => t.tool_use_id == p,
                            e => e.parent() == Some(p),
                        };
                        assert!(ok, "{e:?} lost parent {p}");
                    }
                }
                None => assert!(events.iter().all(|e| e.parent().is_none())),
            }
        }
        assert!(children > 0, "the capture has child lines");
    }
}

#[test]
fn foreground_tasks_start_progress_complete_and_hand_back() {
    let events = read_all(FOREGROUND);
    let calls = agent_calls(FOREGROUND);
    assert_eq!(calls.len(), 2, "two parallel children");
    let model = FOREGROUND
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["type"] == "assistant" && v["parent_tool_use_id"].is_string())
        .map(|v| text_of(&v["message"]["model"]))
        .unwrap();
    let (a, b) = (&calls[0], &calls[1]);
    for (call, description, steps, report) in [
        (a, "Run echo a1 and a2", 2, "a1\na2"),
        (b, "Run echo b1", 1, "b1"),
    ] {
        let got = changes(&events, call);
        assert_eq!(
            got[0],
            TaskChange::Started {
                description: description.into(),
                subagent_type: "general-purpose".into(),
                background: false,
            },
            "{call}"
        );
        assert!(got.contains(&TaskChange::Model(model.clone())));
        let last = got.iter().rev().find_map(|c| match c {
            TaskChange::Progress { steps, last_tool } => Some((*steps, last_tool.clone())),
            _ => None,
        });
        assert_eq!(last, Some((steps, "Bash".into())), "{call}");
        let done = TaskChange::Status(TaskStatus::Completed);
        let completed = got.iter().filter(|c| **c == done).count();
        assert_eq!(
            completed, 2,
            "{call}: the update (by task id) and the notice"
        );
        assert_eq!(got.last(), Some(&TaskChange::Handback(report.into())));
    }
}

#[test]
fn an_update_names_only_its_task_so_a_lone_line_has_no_event() {
    let line = FOREGROUND
        .lines()
        .find(|l| l.contains("\"task_updated\""))
        .unwrap();
    assert_eq!(events_of(line), Some(vec![]));
    assert_eq!(Turns::default().events(line), Some(vec![]), "no start seen");
}

#[test]
fn background_tasks_start_backgrounded_and_say_their_own_report() {
    let events = read_all(BACKGROUND);
    for call in agent_calls(BACKGROUND) {
        let got = changes(&events, &call);
        assert!(
            matches!(
                &got[0],
                TaskChange::Started {
                    background: true,
                    ..
                }
            ),
            "{call}"
        );
        assert!(!got.iter().any(|c| matches!(c, TaskChange::Handback(_))));
        assert!(got.contains(&TaskChange::Status(TaskStatus::Completed)));
        let said = events
            .iter()
            .any(|e| e.parent() == Some(call.as_str()) && e.inner().kind() == K::Text);
        assert!(said, "{call}: a background child emits its final text");
    }
}

#[test]
fn a_handback_is_the_indented_report_and_nothing_else() {
    assert_eq!(handback("no frame"), None);
    let line = FOREGROUND
        .lines()
        .find(|l| l.contains("[Subagent hand-back]"))
        .unwrap();
    let v: Value = serde_json::from_str(line).unwrap();
    let content = result_text(&v["message"]["content"][0]["content"]);
    let report = handback(&content).unwrap();
    assert!(!report.contains("agentId") && !report.contains("hand-back"));
    assert!(!report.starts_with(' '));
}

#[test]
fn task_words_map_to_a_status() {
    assert_eq!(task_status("completed"), TaskStatus::Completed);
    assert_eq!(task_status("running"), TaskStatus::Running);
    assert_eq!(task_status("killed"), TaskStatus::Ended("killed".into()));
}

fn handback_line(edit: impl Fn(&mut Value)) -> String {
    let line = FOREGROUND
        .lines()
        .find(|l| l.contains("[Subagent hand-back]") && l.contains("\"tool_result\""))
        .unwrap();
    let mut v: Value = serde_json::from_str(line).unwrap();
    edit(&mut v);
    v.to_string()
}

fn quote_frame(v: &mut Value) {
    let at = &mut v["message"]["content"][0];
    at["tool_use_id"] = "toolu_read".into();
    let text = text_of(&at["content"][0]["text"]).replace("\n[Subagent", "\n602\t[Subagent");
    at["content"][0]["text"] = text.into();
}

#[test]
fn a_plain_result_quoting_the_frame_is_no_hand_back() {
    let quoted = handback_line(|v| {
        quote_frame(v);
        v["tool_use_result"] = serde_json::json!({"type": "text"});
    });
    let not_an_agent = handback_line(|v| {
        v["message"]["content"][0]["tool_use_id"] = "toolu_grep".into();
        v["tool_use_result"] = serde_json::json!({"mode": "content"});
    });
    let agent_but_quoted = handback_line(quote_frame);
    for line in [quoted, not_an_agent, agent_but_quoted] {
        let got = events_of(&line).unwrap();
        let kinds: Vec<K> = got.iter().map(SessionEvent::kind).collect();
        assert_eq!(kinds, [K::ToolResult], "only the result: {line}");
    }
    let captured = handback_line(|_| {});
    let kinds: Vec<K> = events_of(&captured)
        .unwrap()
        .iter()
        .map(SessionEvent::kind)
        .collect();
    assert_eq!(kinds, [K::ToolResult, K::Task], "the captured one is");
}

#[test]
fn an_empty_report_is_no_hand_back() {
    let framed = "[Subagent hand-back] The report follows:\nagentId: task_1";
    assert_eq!(handback(framed), None);
    assert_eq!(handback(&format!("x\n{framed}")), None);
    assert_eq!(handback("x [Subagent hand-back]\n  a1"), None, "mid-line");
    let good = "[Subagent hand-back] follows:\n  a1\n\n  a2\nagentId: t";
    assert_eq!(handback(good).as_deref(), Some("a1\n\na2"));
}

#[test]
fn a_mid_session_change_writes_one_numbered_control_line_each() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let sent = dir.path().join("sent");
    let path = fake_claude(
        dir.path(),
        &format!(
            "IFS= read -r a; IFS= read -r b\nprintf '%s\\n%s\\n' \"$a\" \"$b\" > '{0}.tmp'; mv '{0}.tmp' '{0}'",
            sent.display()
        ),
    );
    let mut s = ClaudeHarness.spawn(spec(work.path(), &path, None)).unwrap();
    let plan = Change::Mode("plan".into());
    let effort = Change::Effort("low".into());
    s.control(&plan).unwrap();
    s.control(&effort).unwrap();
    let _ = drain(&mut s);
    let want = format!("{}\n{}\n", control_line(1, &plan), control_line(2, &effort));
    assert_eq!(wait_for(&sent), want);
}

#[test]
fn a_session_keeps_its_ids_and_paths_whole() {
    let got = structural(
        "0f3c9a1e-fake",
        Path::new("/home/dev/acme"),
        Path::new("/home/dev/.monochrome-worktrees/eng-1-q2w7zx99"),
        Some("7d1e2b3c-fake"),
    );
    let want = [
        "0f3c9a1e-fake",
        "/home/dev/acme",
        "/home/dev/.monochrome-worktrees/eng-1-q2w7zx99",
        "eng-1-q2w7zx99",
        "7d1e2b3c-fake",
    ];
    assert_eq!(got, want);
    assert_eq!(
        structural("s", Path::new("/"), Path::new("/"), None).len(),
        3
    );
    let root = Path::new("/home/dev/acme-widgets");
    let at_root = structural("s", root, root, None);
    assert!(at_root.iter().all(|v| v != "acme-widgets"), "{at_root:?}");
}

const MEMORY_FIX: &str = include_str!("../../../../../tests/fixtures/claude/memory-fix.jsonl");

#[test]
fn each_main_thread_request_gives_one_usage_and_the_result_completes_the_last() {
    use crate::harness::Usage;
    let mut turns = Turns::default();
    let usages: Vec<Usage> = MEMORY_FIX
        .lines()
        .flat_map(|l| turns.events(l).unwrap())
        .filter_map(|e| match e {
            SessionEvent::Usage(u) => Some(*u),
            _ => None,
        })
        .collect();
    let first: Vec<&Usage> = usages.iter().filter(|u| u.output.is_none()).collect();
    let ids: Vec<&str> = first.iter().map(|u| u.message_id.as_str()).collect();
    assert_eq!(
        ids,
        ["msg_0001", "msg_0002", "msg_0003", "msg_0004", "msg_0005"]
    );
    assert_eq!(usages.len(), 6, "five first lines and one completion");
    let u = first[0];
    assert_eq!(
        (u.input, u.cache_read, u.cache_write),
        (2, 15021, 4127),
        "line 2 of the capture"
    );
    assert_eq!(u.request_id.as_deref(), Some("req_0001"));
    assert_eq!(u.at, Some(1_793_564_585_713), "2026-11-01T20:23:05.713Z");
    assert_eq!(first[4].cache_write, 113, "line 18");
    let done = usages.last().unwrap();
    assert_eq!(done.message_id, "msg_0005");
    assert_eq!(done.output, Some(146), "iterations, not the assistant line");
}

#[test]
fn tool_calls_and_results_carry_their_line_times_by_tool_id() {
    let mut turns = Turns::default();
    let at: Vec<(String, i64, bool)> = MEMORY_FIX
        .lines()
        .flat_map(|l| turns.events(l).unwrap())
        .filter_map(|e| match e {
            SessionEvent::At { id, at, result } => Some((id, at, result)),
            _ => None,
        })
        .collect();
    let calls: Vec<_> = at.iter().filter(|a| !a.2).collect();
    let results: Vec<_> = at.iter().filter(|a| a.2).collect();
    assert_eq!((calls.len(), results.len()), (7, 7));
    let first = calls[0];
    let back = results.iter().find(|r| r.0 == first.0).unwrap();
    assert_eq!(back.1 - first.1, 232, "20:23:05.945 minus 20:23:05.713");
    for (c, r) in calls.iter().zip(&results) {
        assert_eq!(c.0, r.0, "calls and results pair in order");
        assert!(r.1 >= c.1);
    }
}

const ASK_QUESTION: &str =
    include_str!("../../../../../tests/fixtures/claude/ask-user-question.jsonl");

fn question_ask() -> crate::harness::PermissionAsk {
    ASK_QUESTION
        .lines()
        .flat_map(|l| events_of(l).unwrap())
        .find_map(|e| match e {
            SessionEvent::PermissionAsked(a) => Some(*a),
            _ => None,
        })
        .expect("the capture holds one ask")
}

#[test]
fn an_ask_user_question_ask_is_a_question_with_its_options() {
    let ask = question_ask();
    assert!(ask.is_question());
    assert_eq!(ask.request_id, "id_0004");
    let qs = ask.questions();
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].question, "Do you prefer red or blue?");
    assert_eq!(qs[0].header, "Color");
    assert!(!qs[0].multi_select);
    let labels: Vec<&str> = qs[0].options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["Red", "Blue"]);
    assert_eq!(qs[0].options[0].description, "Choose red.");
}

#[test]
fn a_bash_ask_is_not_a_question() {
    let ask = ASK_PERMISSION_FOR_TEST
        .lines()
        .flat_map(|l| events_of(l).unwrap())
        .find_map(|e| match e {
            SessionEvent::PermissionAsked(a) => Some(*a),
            _ => None,
        })
        .unwrap();
    assert!(!ask.is_question());
    assert!(ask.questions().is_empty());
}

const ASK_PERMISSION_FOR_TEST: &str =
    include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");

#[test]
fn a_question_answer_is_allow_with_the_input_plus_answers() {
    let ask = question_ask();
    let line = permission_line(
        &ask.request_id,
        &Permission::Answer(vec![("Do you prefer red or blue?".into(), "Red".into())]),
        &ask.input,
    );
    let v: Value = serde_json::from_str(&line).unwrap();
    let r = &v["response"]["response"];
    assert_eq!(r["behavior"], "allow");
    assert_eq!(r["updatedInput"]["questions"], ask.input["questions"]);
    assert_eq!(
        r["updatedInput"]["answers"],
        serde_json::json!({ "Do you prefer red or blue?": "Red" })
    );
    assert_eq!(v["response"]["request_id"], "id_0004");
}

const ASK_ANSWERED: &str =
    include_str!("../../../../../tests/fixtures/claude/ask-user-question-answered.jsonl");

#[test]
fn an_answered_question_is_followed_by_its_tool_result_and_the_run_goes_on() {
    let mut turns = Turns::default();
    let events: Vec<SessionEvent> = ASK_ANSWERED
        .lines()
        .flat_map(|l| turns.events(l).unwrap())
        .collect();
    let at = |f: &dyn Fn(&SessionEvent) -> bool| events.iter().position(f).unwrap();
    let asked = at(&|e| matches!(e, SessionEvent::PermissionAsked(a) if a.is_question()));
    let result = at(&|e| {
        matches!(e, SessionEvent::ToolResult { id, content, is_error: false }
            if id == "toolu_0001" && content.contains("\"Do you prefer red or blue?\"=\"Red\""))
    });
    let said = at(&|e| matches!(e, SessionEvent::Text { text } if text == "Red"));
    let done = at(&|e| matches!(e, SessionEvent::Done { success: true, .. }));
    assert!(
        asked < result && result < said && said < done,
        "{events:#?}"
    );
    let SessionEvent::PermissionAsked(ask) = &events[asked] else {
        unreachable!();
    };
    assert_eq!(ask.tool_use_id, "toolu_0001", "the result answers this ask");
}

const APP_PARENT: &str = "MONO_TEST_APP_CONFIG_PARENT";
const APP_DIR: &str = "/home/acme/.claude-personal";

#[test]
fn a_session_runs_under_its_profile_not_the_apps_config_dir() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "harness::claude::tests::app_config_child",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
            "-q",
        ])
        .env(crate::harness::profiles::CONFIG_ENV, APP_DIR)
        .env(APP_PARENT, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[ignore = "run only by a_session_runs_under_its_profile_not_the_apps_config_dir"]
#[allow(
    clippy::disallowed_methods,
    reason = "the parent hands over its variable"
)]
fn app_config_child() {
    use crate::harness::profiles::CONFIG_ENV;
    if std::env::var_os(APP_PARENT).is_none() {
        return;
    }
    assert_eq!(std::env::var_os(CONFIG_ENV), Some(APP_DIR.into()));
    let bin = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let seen = bin.path().join("seen");
    let path = fake_claude(
        bin.path(),
        &format!(
            "printf '%s\\n' \"${{CLAUDE_CONFIG_DIR-unset}}\" > '{0}.tmp'; mv '{0}.tmp' '{0}'",
            seen.display()
        ),
    );
    let stored = tempfile::tempdir().unwrap();
    let stored_dir = stored.path().to_str().unwrap();
    let harness = Sandboxed(sandbox(bin.path(), tmp.path(), work.path()));
    let profile = crate::harness::Profile {
        name: "Work".into(),
        config_dir: stored.path().to_owned(),
        git: None,
    };
    let _ = std::fs::remove_file(&seen);
    let mut s = harness
        .spawn(SpawnSpec {
            profile: Some(profile),
            ..spec(work.path(), &path, None)
        })
        .unwrap();
    let events = drain(&mut s);
    assert_eq!(wait_for(&seen).trim(), stored_dir, "the profile's dir");
    assert!(!events.iter().any(|e| e.kind() == K::Error), "{events:?}");
    let refused = harness.spawn(SpawnSpec {
        profile: None,
        ..spec(work.path(), &path, None)
    });
    let Err(e) = refused else {
        panic!("a session without a profile started");
    };
    assert!(format!("{e:?}").contains("no Claude profile"), "{e:?}");

    let claude = bin.path().join("claude");
    let help = |config: Option<PathBuf>| {
        let _ = std::fs::remove_file(&seen);
        crate::lint::ToolRun::run(
            &crate::harness::models::HelpRunner { config },
            &claude,
            work.path(),
            &["--help"],
            &path,
            WAIT,
        )
        .unwrap();
        wait_for(&seen).trim().to_owned()
    };
    assert_eq!(help(Some(stored.path().to_owned())), stored_dir, "--help");
    assert_eq!(help(None), "unset", "--help without a dir");
}

#[test]
fn each_plugin_folder_goes_to_claude_as_its_own_plugin_dir() {
    let cwd = Path::new("/srv/acme");
    let spec = SpawnSpec {
        plugins: vec![PathBuf::from("/data/plugins/p/w")],
        ..spec(cwd, OsStr::new(""), None)
    };
    let argv = build_argv(&spec, false);
    let argv: Vec<&str> = argv.iter().map(|s| s.to_str().unwrap()).collect();
    let at = argv.iter().position(|a| *a == "--plugin-dir").unwrap();
    assert_eq!(argv[at + 1], "/data/plugins/p/w");
    assert_eq!(argv.iter().filter(|a| **a == "--plugin-dir").count(), 1);
    let none = build_argv(&spec_without_plugins(cwd), false);
    assert!(!none.iter().any(|a| a == "--plugin-dir"));
}

fn spec_without_plugins(cwd: &Path) -> SpawnSpec<'_> {
    spec(cwd, OsStr::new(""), None)
}

#[test]
fn a_replayed_user_message_reads_as_read_and_a_harness_note_does_not() {
    let echo = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"session_id":"s","uuid":"u","isReplay":true}"#;
    assert_eq!(events_of(echo), Some(vec![SessionEvent::Read]));
    let note = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]},"session_id":"s","uuid":"v"}"#;
    assert_eq!(events_of(note), Some(Vec::new()));
}

#[test]
fn an_interrupt_is_a_numbered_control_request() {
    let v: Value = serde_json::from_str(&interrupt_line(3)).unwrap();
    assert_eq!(v["type"], "control_request");
    assert_eq!(v["request_id"], "monochrome-3");
    assert_eq!(v["request"]["subtype"], "interrupt");
}
