#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlock {
    pub language: String,
    pub code: String,
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runnable {
    pub command: String,
}

const SHELL_LANGUAGES: [&str; 7] = [
    "bash",
    "sh",
    "shell",
    "zsh",
    "console",
    "shellsession",
    "terminal",
];

const PLAIN_LANGUAGES: [&str; 4] = ["", "text", "plaintext", "txt"];

pub(crate) const COMMON_COMMANDS: [&str; 76] = [
    "git",
    "gh",
    "glab",
    "npm",
    "npx",
    "pnpm",
    "yarn",
    "bun",
    "deno",
    "node",
    "python",
    "python3",
    "pip",
    "pip3",
    "uv",
    "cargo",
    "rustup",
    "go",
    "make",
    "cmake",
    "docker",
    "podman",
    "kubectl",
    "helm",
    "terraform",
    "ansible",
    "ansible-playbook",
    "tsh",
    "ssh",
    "scp",
    "rsync",
    "curl",
    "wget",
    "cd",
    "ls",
    "cat",
    "cp",
    "mv",
    "rm",
    "mkdir",
    "touch",
    "chmod",
    "chown",
    "ln",
    "echo",
    "export",
    "source",
    "grep",
    "rg",
    "find",
    "sed",
    "awk",
    "tar",
    "unzip",
    "systemctl",
    "journalctl",
    "apt",
    "apt-get",
    "dnf",
    "pacman",
    "yay",
    "brew",
    "flatpak",
    "snap",
    "gcloud",
    "aws",
    "az",
    "claude",
    "codex",
    "code",
    "psql",
    "mysql",
    "redis-cli",
    "openssl",
    "kill",
    "pkill",
];

pub fn runnable(block: &CodeBlock) -> Option<Runnable> {
    if !block.complete {
        return None;
    }
    let lang = block.language.split_whitespace().next().unwrap_or("");
    let plain = PLAIN_LANGUAGES.contains(&lang.to_lowercase().as_str());
    let looks_runnable = is_shell_language(lang) || (plain && is_command_like(&block.code));
    if !looks_runnable {
        return None;
    }
    let command = shell_command_from_code(&block.code);
    (!command.trim().is_empty()).then_some(Runnable { command })
}

pub fn bang_command(input: &str) -> Option<&str> {
    let rest = input.trim().strip_prefix('!')?;
    if rest.starts_with('!') {
        return None;
    }
    let cmd = rest.trim();
    (!cmd.is_empty()).then_some(cmd)
}

pub(crate) fn is_shell_language(language: &str) -> bool {
    SHELL_LANGUAGES.contains(&language.trim().to_lowercase().as_str())
}

fn is_command_like(code: &str) -> bool {
    is_bang_block(code) || is_command_block(code)
}

pub(crate) fn is_bang_block(code: &str) -> bool {
    let mut lines = code.lines().filter(|l| !l.trim().is_empty()).peekable();
    lines.peek().is_some() && lines.all(|l| bang_command(l).is_some())
}

fn continues(line: &str) -> bool {
    line.ends_with('\\') || line.ends_with('|') || line.ends_with("&&")
}

pub(crate) fn is_command_block(code: &str) -> bool {
    let mut previous_continues = false;
    let mut found = false;
    for raw in code.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let skip = previous_continues;
        previous_continues = continues(line);
        if skip {
            continue;
        }
        if line.starts_with('#') {
            previous_continues = false;
            continue;
        }
        if !is_known_command(first_word(line)) {
            return false;
        }
        found = true;
    }
    found
}

fn first_word(line: &str) -> &str {
    let mut rest = line.trim();
    for marker in ["$ ", "! "] {
        if let Some(r) = rest.strip_prefix(marker) {
            rest = r.trim_start();
            break;
        }
    }
    loop {
        let word = rest.split_whitespace().next().unwrap_or("");
        if word == "sudo" || is_env_assignment(word) {
            rest = rest[word.len()..].trim_start();
        } else {
            return word;
        }
    }
}

fn is_env_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_known_command(word: &str) -> bool {
    let relative = word
        .strip_prefix("./")
        .or_else(|| word.strip_prefix("../"))
        .is_some_and(|rest| !rest.is_empty());
    relative || COMMON_COMMANDS.contains(&word)
}

pub(crate) fn shell_command_from_code(code: &str) -> String {
    let prompted: Vec<&str> = code
        .lines()
        .filter_map(|l| {
            let t = l.trim_start();
            t.strip_prefix("$ ").or_else(|| t.strip_prefix("! "))
        })
        .map(str::trim)
        .collect();
    if !prompted.is_empty() {
        return prompted.join("\n");
    }
    let lines: Vec<&str> = code
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::trim_end)
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests;
