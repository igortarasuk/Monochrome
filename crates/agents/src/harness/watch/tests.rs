use std::path::Path;

use super::*;

#[test]
#[cfg(target_os = "linux")]
fn the_kernels_stat_line_reads_into_the_process_fields() {
    let line = std::fs::read_to_string("/proc/self/stat").unwrap();
    let p = parse_stat(&line).unwrap();
    assert_eq!(p.pid, std::process::id());
    let parent = u32::try_from(nix::unistd::getppid().as_raw()).unwrap();
    assert_eq!(p.ppid, parent);
    let group = u32::try_from(nix::unistd::getpgrp().as_raw()).unwrap();
    assert_eq!(p.pgid, group);
    assert!(p.start > 0, "start time must be read, got {}", p.start);
}

#[cfg(target_os = "linux")]
struct Reap {
    child: std::process::Child,
    group: bool,
}

#[cfg(target_os = "linux")]
impl Drop for Reap {
    fn drop(&mut self) {
        if self.group && matches!(self.child.try_wait(), Ok(None)) {
            crate::harness::pty::kill_group(self.child.id());
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
#[cfg(target_os = "linux")]
fn a_command_group_under_the_agent_is_found_by_its_command_and_stopped_alone() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::{Command, Stdio};
    use std::time::Duration;
    let agent = std::process::id();
    let mut command = Reap {
        child: Command::new("/bin/sh")
            .args(["-c", "sleep 371; :"])
            .stdin(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap(),
        group: true,
    };
    let mut sibling = Reap {
        child: Command::new("sleep")
            .arg("372")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
        group: false,
    };
    let pgid = command.child.id();
    let mut found = None;
    for _ in 0..50 {
        found = find(agent, "sleep 371; :", &all());
        if found.as_ref().is_some_and(|g| g.procs.len() >= 2) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let g = found.expect("the command's group under the agent");
    assert_eq!(g.pgid, pgid);
    assert!(
        g.procs.iter().any(|p| p.name == "sleep"),
        "its child is part of the group: {:?}",
        g.procs
    );
    assert!(
        find(agent, "sleep 372", &all()).is_none(),
        "a process in the agent's own group is not a command"
    );
    let tree = describe(&g, &g, SAMPLE_GAP, uptime_ticks());
    assert!(tree.contains("sleep 371"), "{tree}");
    assert!(
        stop(agent, 1).is_err(),
        "a group outside the agent is refused"
    );
    stop(agent, pgid).unwrap();
    let ended = command.child.wait().unwrap();
    assert_eq!(ended.signal(), Some(9));
    assert!(
        sibling.child.try_wait().unwrap().is_none(),
        "the sibling keeps running"
    );
    sibling.child.kill().unwrap();
    sibling.child.wait().unwrap();
    assert!(
        stop(agent, pgid).is_err(),
        "an ended command is not stopped twice"
    );
}

#[test]
fn a_check_asks_a_forked_throwaway_copy_of_the_conversation() {
    use std::os::unix::fs::PermissionsExt;
    let bin = tempfile::tempdir().unwrap();
    let fake = bin.path().join("claude");
    std::fs::write(
        &fake,
        "#!/bin/sh\ncat >/dev/null\nprintf '{\"structured_output\":{\"verdict\":\"stuck\",\"reason\":\"%s\"}}' \"$(echo \"$*\" | tr -d '\"\\\\')\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let runner = mono_core::process::Program::new(fake);
    let cwd = tempfile::tempdir().unwrap();
    let got = ask(&Check {
        runner: &runner,
        cwd: cwd.path(),
        conversation: "0b6c8f3e-1d2a-4c5b-9e7f-112233445566",
        model: Some("opus"),
        command: "ssh acme-01 uptime",
        tree: "pid 2 parent 1 state S cpu 0.0s: ssh acme-01 uptime",
    })
    .unwrap();
    assert!(got.stuck);
    let args = got.reason;
    for want in [
        "--resume=0b6c8f3e-1d2a-4c5b-9e7f-112233445566",
        "--fork-session",
        "--no-session-persistence",
        "--tools",
        "--model=opus",
    ] {
        assert!(args.contains(want), "{want} missing from: {args}");
    }
    assert!(Path::new(cwd.path()).is_dir());
}

#[test]
fn a_verdict_is_read_from_the_message_list_a_verbose_profile_returns() {
    let verbose = br#"[{"type":"system","subtype":"init","session_id":"62429432-1de3-4850-8f57-a670a2cae7ef"},{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_018T","type":"tool_result","content":"Structured output provided successfully"}]}},{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"verdict":"working","reason":"bash ./deploy.sh waits for the approval in Slack."}}]"#;
    assert_eq!(
        parse(verbose),
        Some(Verdict {
            stuck: false,
            reason: "bash ./deploy.sh waits for the approval in Slack.".into()
        })
    );
    let plain = br#"{"type":"result","subtype":"success","structured_output":{"verdict":"stuck","reason":"ssh waits for a password."}}"#;
    assert!(parse(plain).is_some_and(|v| v.stuck));
}
