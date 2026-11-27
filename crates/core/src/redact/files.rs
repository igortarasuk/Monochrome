use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

pub const SENSITIVE_FILES: [&str; 10] = [
    ".env*",
    "*.pem",
    "*.key",
    "id_*",
    "credentials*",
    "*secret*",
    "*vault*",
    ".netrc",
    ".pgpass",
    "*.tfvars",
];

const SOURCE: [&str; 24] = [
    "rs", "go", "py", "ts", "tsx", "js", "jsx", "mjs", "java", "kt", "rb", "c", "h", "cc", "cpp",
    "hpp", "cs", "swift", "php", "scala", "md", "html", "css", "sql",
];

const READERS: [&str; 24] = [
    "cat", "bat", "batcat", "grep", "egrep", "fgrep", "rg", "head", "tail", "less", "more", "sed",
    "awk", "gawk", "source", ".", "strings", "tac", "nl", "cut", "sort", "jq", "yq", "xxd",
];

#[derive(Clone, Debug)]
pub struct Sensitive {
    set: GlobSet,
}

impl Default for Sensitive {
    fn default() -> Self {
        let globs: Vec<String> = SENSITIVE_FILES.iter().map(|g| (*g).to_owned()).collect();
        Self::new(&globs).unwrap_or_else(|_| Self {
            set: GlobSet::empty(),
        })
    }
}

impl Sensitive {
    pub fn new(globs: &[String]) -> Result<Self, String> {
        let mut b = GlobSetBuilder::new();
        for g in globs {
            let glob = GlobBuilder::new(g.trim())
                .case_insensitive(true)
                .literal_separator(true)
                .build()
                .map_err(|_| format!("bad glob `{g}`"))?;
            b.add(glob);
        }
        Ok(Self {
            set: b.build().map_err(|_| "bad globs".to_owned())?,
        })
    }

    pub fn matches(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        if name.is_empty() {
            return false;
        }
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let code = ext.is_some_and(|e| SOURCE.contains(&e.as_str()));
        !code && self.set.is_match(name)
    }

    pub fn read_by(&self, path: Option<&str>, command: Option<&str>) -> Option<String> {
        if let Some(p) = path.filter(|p| self.matches(p)) {
            return Some(p.to_owned());
        }
        read_paths(command?).into_iter().find(|p| self.matches(p))
    }
}

fn words(segment: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    let mut chars = segment.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            (None, '<') => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                out.push("<".into());
                any = false;
            }
            (_, c) => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn read_paths(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let segments = command
        .split(['|', ';', '&', '\n', '(', ')', '`'])
        .flat_map(|s| s.split("$("));
    for seg in segments {
        let w = words(seg);
        let mut it = w.iter().peekable();
        while let Some(first) = it.peek() {
            let assign = first.contains('=') && !first.starts_with('-');
            if assign
                || ["sudo", "env", "command", "exec", "time", "nice"].contains(&first.as_str())
            {
                it.next();
            } else {
                break;
            }
        }
        let cmd = it
            .next()
            .map(|c| c.rsplit('/').next().unwrap_or(c).to_owned());
        let reader = cmd.as_deref().is_some_and(|c| READERS.contains(&c));
        let mut redirect = false;
        for word in &w {
            if redirect && word != "<" {
                out.push(word.clone());
            }
            redirect = word == "<";
        }
        if reader {
            out.extend(
                it.filter(|a| !a.starts_with('-') && a.as_str() != "<")
                    .cloned(),
            );
        }
    }
    out.dedup();
    out
}

pub(crate) fn values(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let body = line.trim_end_matches(['\n', '\r']);
        if let Some((s, e)) = value_of(body) {
            out.push((start + s, start + e));
        }
    }
    out
}

fn value_of(line: &str) -> Option<(usize, usize)> {
    let b = line.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && matches!(b[*i], b' ' | b'\t') {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    let digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &line[i + digits..];
        if rest.starts_with('\t') {
            i += digits + 1;
        } else if rest.starts_with('→') {
            i += digits + '→'.len_utf8();
        }
        skip_ws(&mut i);
    }
    if b[i..].starts_with(b"- ") {
        i += 2;
        skip_ws(&mut i);
    }
    if line[i..].starts_with("export ") {
        i += 7;
        skip_ws(&mut i);
    }
    if i >= b.len() || matches!(b[i], b'#' | b';' | b'[' | b'/') {
        return None;
    }
    let key_end = if matches!(b[i], b'"' | b'\'') {
        let q = b[i];
        let close = b[i + 1..].iter().position(|c| *c == q)? + i + 1;
        close + 1
    } else {
        let n = b[i..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
            .count();
        if n == 0 {
            return None;
        }
        i + n
    };
    let mut j = key_end;
    skip_ws(&mut j);
    match b.get(j) {
        Some(b'=') => j += 1,
        Some(b':') if b.get(j + 1) == Some(&b'=') => j += 2,
        Some(b':') if b.get(j + 1).is_none_or(|c| matches!(c, b' ' | b'\t')) => j += 1,
        _ => return None,
    }
    skip_ws(&mut j);
    let mut e = b.len();
    while e > j && matches!(b[e - 1], b' ' | b'\t' | b',') {
        e -= 1;
    }
    if e > j + 1 && matches!(b[j], b'"' | b'\'') && b[e - 1] == b[j] {
        j += 1;
        e -= 1;
    }
    if e <= j || matches!(&line[j..e], "{" | "[" | "|" | ">") {
        return None;
    }
    Some((j, e))
}

#[cfg(test)]
mod tests;
