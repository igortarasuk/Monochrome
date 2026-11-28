pub(super) const ABOUT_MAX: usize = 60;

pub(crate) const WORDS_MAX: usize = 48;

const CONTEXT_HEADS: [&str; 14] = [
    "## Mono: ",
    "## Project memory",
    "## Memory",
    "## Projects (git trees)",
    "## Infra",
    "## Tools (",
    "## Recent memory",
    "## Task",
    "## Skills",
    "## Checkout",
    "## Git state",
    "## Review comments",
    "## House rules",
    "## Resolve",
];

fn is_context(line: &str) -> bool {
    CONTEXT_HEADS.iter().any(|h| line.starts_with(h))
}

pub(crate) fn about_line(text: &str) -> Option<String> {
    let mut in_block = false;
    let line = text.lines().map(str::trim).find(|l| {
        if l.is_empty() {
            in_block = false;
            return false;
        }
        if is_mark(l) {
            return false;
        }
        if is_context(l) {
            in_block = true;
            return false;
        }
        !in_block
    })?;
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= ABOUT_MAX {
        return Some(line);
    }
    let cut: String = line.chars().take(ABOUT_MAX - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

fn is_mark(line: &str) -> bool {
    line.starts_with('[') && line.ends_with(']')
}

pub(crate) fn describe(task: Option<&str>, sent: &[String]) -> Option<String> {
    task.and_then(about_line)
        .or_else(|| sent.iter().find_map(|t| about_line(t)))
}
