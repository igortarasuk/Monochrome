use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use mono_core::process::Program;
use serde::Deserialize;
use serde_json::{Value, json};

const USER_HZ: u64 = 100;
const ARGS_MAX: usize = 300;
const CHECK_TIMEOUT: Duration = Duration::from_secs(180);
const OUTPUT_MAX: usize = 256 * 1024;
pub const SAMPLE_GAP: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub pgid: u32,
    pub state: char,
    pub ticks: u64,
    pub start: u64,
    pub name: String,
    pub args: String,
}

pub fn parse_stat(line: &str) -> Option<Proc> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    let pid = line.get(..open)?.trim().parse().ok()?;
    let name = line.get(open + 1..close)?.to_owned();
    let f: Vec<&str> = line.get(close + 1..)?.split_whitespace().collect();
    let num = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok());
    Some(Proc {
        pid,
        state: f.first()?.chars().next()?,
        ppid: u32::try_from(num(1)?).ok()?,
        pgid: u32::try_from(num(2)?).ok()?,
        ticks: num(11)? + num(12)?,
        start: num(19)?,
        name,
        args: String::new(),
    })
}

#[cfg(target_os = "linux")]
pub fn all() -> Vec<Proc> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let mut p = parse_stat(&stat)?;
            let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            String::from_utf8_lossy(&raw)
                .replace('\0', " ")
                .trim()
                .clone_into(&mut p.args);
            Some(p)
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
pub fn all() -> Vec<Proc> {
    Vec::new()
}

fn under(agent: u32, mut pid: u32, procs: &[Proc]) -> bool {
    for _ in 0..procs.len() {
        if pid == agent {
            return true;
        }
        match procs.iter().find(|p| p.pid == pid) {
            Some(p) if p.ppid != pid => pid = p.ppid,
            _ => return false,
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub pgid: u32,
    pub procs: Vec<Proc>,
}

pub fn groups(agent: u32, procs: &[Proc]) -> Vec<Group> {
    let Some(own) = procs.iter().find(|p| p.pid == agent).map(|p| p.pgid) else {
        return Vec::new();
    };
    procs
        .iter()
        .filter(|p| p.pgid == p.pid && p.pgid != own && p.pid != agent)
        .filter(|p| under(agent, p.ppid, procs))
        .map(|leader| Group {
            pgid: leader.pgid,
            procs: procs
                .iter()
                .filter(|p| p.pid == leader.pid || under(leader.pid, p.ppid, procs))
                .cloned()
                .collect(),
        })
        .collect()
}

pub fn find(agent: u32, command: &str, procs: &[Proc]) -> Option<Group> {
    let line = command.lines().next().unwrap_or_default().trim();
    if line.is_empty() {
        return None;
    }
    let quoted = line.replace('\'', "'\\''");
    let named: Vec<Group> = groups(agent, procs)
        .into_iter()
        .filter(|g| {
            g.procs
                .iter()
                .any(|p| p.args.contains(line) || p.args.contains(&quoted))
        })
        .collect();
    match <[Group; 1]>::try_from(named) {
        Ok([g]) => Some(g),
        Err(_) => None,
    }
}

pub fn stop(agent: u32, pgid: u32) -> Result<(), String> {
    let procs = all();
    if !groups(agent, &procs).iter().any(|g| g.pgid == pgid) {
        return Err("the command has ended already".into());
    }
    if super::pty::kill_group(pgid) {
        Ok(())
    } else {
        Err("the command could not be stopped".into())
    }
}

pub fn describe(before: &Group, after: &Group, gap: Duration, uptime_ticks: u64) -> String {
    let mut out = String::new();
    for p in &after.procs {
        let was = before
            .procs
            .iter()
            .find(|b| b.pid == p.pid && b.start == p.start)
            .map_or(p.ticks, |b| b.ticks);
        let delta = p.ticks.saturating_sub(was);
        let age = uptime_ticks.saturating_sub(p.start) / USER_HZ;
        let args: String = p.args.chars().take(ARGS_MAX).collect();
        let _ = writeln!(
            out,
            "pid {} parent {} state {} cpu {}s (+{}s in the last {}s) running {}s: {}",
            p.pid,
            p.ppid,
            p.state,
            secs(p.ticks),
            secs(delta),
            gap.as_secs(),
            age,
            if args.is_empty() { &p.name } else { &args },
        );
    }
    out
}

fn secs(ticks: u64) -> String {
    format!("{}.{}", ticks / USER_HZ, ticks % USER_HZ / 10)
}

#[cfg(target_os = "linux")]
pub fn uptime_ticks() -> u64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| {
            let up = s.split_whitespace().next()?.to_owned();
            let (whole, frac) = up.split_once('.').unwrap_or((up.as_str(), "0"));
            let cents: String = frac.chars().chain(std::iter::repeat('0')).take(2).collect();
            Some(whole.parse::<u64>().ok()? * USER_HZ + cents.parse::<u64>().ok()?)
        })
        .unwrap_or(0)
}

#[cfg(not(target_os = "linux"))]
pub fn uptime_ticks() -> u64 {
    0
}

pub fn look(agent: u32, command: &str) -> Result<(u32, String), String> {
    let ended = || "the command has ended already".to_owned();
    let before = find(agent, command, &all()).ok_or_else(ended)?;
    std::thread::sleep(SAMPLE_GAP);
    let after = find(agent, command, &all()).ok_or_else(ended)?;
    let tree = describe(&before, &after, SAMPLE_GAP, uptime_ticks());
    Ok((after.pgid, tree))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub stuck: bool,
    pub reason: String,
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "verdict": { "type": "string", "enum": ["working", "stuck"] },
            "reason": { "type": "string" }
        },
        "required": ["verdict", "reason"]
    })
}

pub fn prompt(command: &str, tree: &str) -> String {
    format!(
        "The engineer asks a side question while your Bash command is still running; \
you cannot act now, only judge.\n\nCommand:\n{command}\n\nIts processes right now:\n{tree}\n\
From the conversation you know why it was run and what it should do. Is it working as intended, \
or stuck (waiting on input, a password or a lock, looping, or a network call that will not return)?\n\
Answer stuck only when it will not finish by itself and stopping it now is safe: a migration, \
a deploy or a write that is still making progress is working, even when slow. \
Give the reason in one short sentence naming the process that shows it."
    )
}

#[derive(Deserialize)]
struct Choice {
    verdict: String,
    reason: String,
}

pub fn parse(stdout: &[u8]) -> Option<Verdict> {
    let v: Value = serde_json::from_slice(stdout).ok()?;
    let result = match &v {
        Value::Array(all) => all.iter().rev().find(|m| m["type"] == "result")?,
        other => other,
    };
    let c: Choice = serde_json::from_value(result.get("structured_output")?.clone()).ok()?;
    Some(Verdict {
        stuck: c.verdict == "stuck",
        reason: c.reason.trim().to_owned(),
    })
}

pub struct Check<'a> {
    pub runner: &'a Program,
    pub cwd: &'a Path,
    pub conversation: &'a str,
    pub model: Option<&'a str>,
    pub command: &'a str,
    pub tree: &'a str,
}

pub fn ask(c: &Check<'_>) -> Result<Verdict, String> {
    let schema = schema().to_string();
    let model = c.model.map(|m| format!("--model={m}"));
    let resume = format!("--resume={}", c.conversation);
    let mut argv = vec![
        "-p",
        resume.as_str(),
        "--fork-session",
        "--no-session-persistence",
        "--tools",
        "",
        "--output-format",
        "json",
        "--json-schema",
        schema.as_str(),
    ];
    argv.extend(model.as_deref());
    let text = prompt(c.command, c.tree);
    let out = c
        .runner
        .run_stdin(
            c.cwd,
            &argv,
            text.as_bytes(),
            CHECK_TIMEOUT,
            Some(OUTPUT_MAX),
        )
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let line = why.lines().next().unwrap_or("no reason given");
        return Err(format!("claude failed: {line}"));
    }
    parse(&out.stdout).ok_or_else(|| "claude gave no verdict".to_owned())
}

#[cfg(test)]
mod tests;
