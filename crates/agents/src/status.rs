use std::ffi::OsStr;

use mono_core::diagnostics::Tool;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Ok(String),
    Partial(String),
    Missing(String),
    Off(String),
}

impl State {
    pub fn ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }

    pub fn detail(&self) -> &str {
        match self {
            Self::Ok(d) | Self::Partial(d) | Self::Missing(d) | Self::Off(d) => d,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub group: &'static str,
    pub name: String,
    pub what: &'static str,
    pub state: State,
}

pub const AGENTS: &str = "Agents";
pub const FORGES: &str = "Git and forges";
pub const LINTERS: &str = "Linters";
pub const VECTORS: &str = "Vector search";

const BINARIES: [(&str, &str, &str); 4] = [
    (AGENTS, "claude", "runs agent sessions"),
    (FORGES, "git", "every repository view"),
    (FORGES, "gh", "GitHub pull requests and CI"),
    (FORGES, "glab", "GitLab merge requests and CI"),
];

fn linter_use(tool: Tool) -> &'static str {
    match tool {
        Tool::Tflint => "Terraform findings",
        Tool::AnsibleLint => "Ansible findings",
        Tool::GolangciLint => "Go findings",
        Tool::Govulncheck => "Go vulnerability scan",
    }
}

fn binary(path_env: &OsStr, group: &'static str, name: &str, what: &'static str) -> Check {
    let state = match mono_core::process::find_on_path(path_env, name) {
        Some(at) => State::Ok(at.display().to_string()),
        None => State::Missing("not on PATH".to_owned()),
    };
    Check {
        group,
        name: name.to_owned(),
        what,
        state,
    }
}

pub fn binaries(path_env: &OsStr) -> Vec<Check> {
    let mut out: Vec<Check> = BINARIES
        .iter()
        .map(|(g, n, w)| binary(path_env, g, n, w))
        .collect();
    out.extend(Tool::ALL.iter().map(|t| linter(path_env, *t)));
    out
}

fn linter(path_env: &OsStr, tool: Tool) -> Check {
    let mut c = binary(path_env, LINTERS, tool.program(), linter_use(tool));
    if tool.program() != tool.binary() {
        tool.binary().clone_into(&mut c.name);
        if !c.state.ok() {
            c.state = State::Missing(format!("{} not on PATH", tool.program()));
        }
    }
    c
}

pub fn ollama(host: &str, chosen: Option<&str>) -> Vec<Check> {
    let server = match crate::embed::version(host) {
        Ok(v) => State::Ok(format!("{v} at {host}")),
        Err(e) => State::Missing(format!("{host}: {e}")),
    };
    let up = server.ok();
    let mut out = vec![Check {
        group: VECTORS,
        name: "ollama".to_owned(),
        what: "makes the vectors for memory search",
        state: server,
    }];
    let model = match (up, chosen) {
        (false, _) => State::Off("needs the ollama server".to_owned()),
        (true, None) => match crate::embed::models(host) {
            Ok(m) if m.is_empty() => {
                State::Missing("none installed; download one in General, Embeddings".to_owned())
            }
            Ok(m) => State::Off(format!("not chosen yet; installed: {}", m.join(", "))),
            Err(e) => State::Missing(e.to_string()),
        },
        (true, Some(name)) => match crate::embed::models(host) {
            Ok(m)
                if m.iter()
                    .any(|i| i == name || *i == format!("{name}:latest")) =>
            {
                State::Ok(name.to_owned())
            }
            Ok(_) => State::Missing(format!("{name} is chosen but not installed")),
            Err(e) => State::Missing(e.to_string()),
        },
    };
    out.push(Check {
        group: VECTORS,
        name: "embedding model".to_owned(),
        what: "without one, memory search matches words only",
        state: model,
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_on_path_is_found_by_absolute_path_and_the_rest_are_missing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let gh = dir.path().join("gh");
        std::fs::write(&gh, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let all = binaries(dir.path().as_os_str());
        let of = |n: &str| all.iter().find(|c| c.name == n).unwrap();
        assert_eq!(of("gh").state, State::Ok(gh.display().to_string()));
        assert!(!of("glab").state.ok());
        assert!(!of("tflint").state.ok());
        assert_eq!(
            all.iter().filter(|c| c.group == LINTERS).count(),
            Tool::ALL.len()
        );
    }

    #[test]
    fn govulncheck_is_found_through_go_not_its_own_binary() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("govulncheck");
        std::fs::write(&own, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).unwrap();
        let vuln = |all: &[Check]| {
            all.iter()
                .find(|c| c.name == "govulncheck")
                .unwrap()
                .clone()
        };
        let alone = vuln(&binaries(dir.path().as_os_str()));
        assert_eq!(alone.state, State::Missing("go not on PATH".to_owned()));
        let go = dir.path().join("go");
        std::fs::copy(&own, &go).unwrap();
        let found = vuln(&binaries(dir.path().as_os_str()));
        assert_eq!(found.state, State::Ok(go.display().to_string()));
    }

    #[test]
    fn no_ollama_turns_the_model_check_off_instead_of_failing_it_twice() {
        let checks = ollama("http://127.0.0.1:9", None);
        assert!(matches!(checks[0].state, State::Missing(_)));
        assert!(matches!(checks[1].state, State::Off(_)));
    }
}
