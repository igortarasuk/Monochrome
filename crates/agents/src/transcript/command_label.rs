use std::path::Path;

pub fn display_command(command: &str, project_dir: &Path) -> String {
    let project = project_dir.to_string_lossy();
    if project.trim().is_empty() {
        return command.to_string();
    }
    if let Some((dir, rest)) = split_cd(command)
        && same_dir(dir, &project)
    {
        return rest.to_string();
    }
    command.to_string()
}

fn split_cd(command: &str) -> Option<(&str, &str)> {
    let after = command.trim_start().strip_prefix("cd")?;
    if !after.starts_with(char::is_whitespace) {
        return None;
    }
    let after = after.trim_start();
    let first = after.chars().next()?;
    let (dir, rest) = if matches!(first, '"' | '\'') {
        let inner = &after[1..];
        let end = inner.find(first)?;
        (&inner[..end], &inner[end + 1..])
    } else {
        let end = after
            .find(|c: char| c.is_whitespace() || c == ';' || c == '&')
            .unwrap_or(after.len());
        (&after[..end], &after[end..])
    };
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("&&").or_else(|| rest.strip_prefix(';'))?;
    let rest = rest.trim_start();
    if rest.is_empty() {
        None
    } else {
        Some((dir, rest))
    }
}

fn trim_dir(dir: &str) -> &str {
    let t = dir.trim_end_matches('/');
    if t.is_empty() && !dir.is_empty() {
        "/"
    } else {
        t
    }
}

fn tilde_matches(tilde: &str, other: &str) -> bool {
    match tilde.strip_prefix('~') {
        Some(rest) if rest.len() > 1 && rest.starts_with('/') => other.ends_with(rest),
        _ => false,
    }
}

fn same_dir(a: &str, b: &str) -> bool {
    let (a, b) = (trim_dir(a), trim_dir(b));
    a == b || tilde_matches(a, b) || tilde_matches(b, a)
}

#[cfg(test)]
mod tests;
