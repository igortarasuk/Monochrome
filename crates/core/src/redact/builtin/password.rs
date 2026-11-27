mod names;

pub(crate) const MIN: usize = 12;
const MAX: usize = 128;

fn boundary(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\0' | '"' | '\'' | '`' | '<' | '>' | '|' | '\\')
}

pub(crate) fn find(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (boundary(c), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                if let Some((a, b)) = trimmed(text, s, i)
                    && password_like(&text[a..b])
                {
                    out.push((a, b));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

fn trimmed(text: &str, mut s: usize, mut e: usize) -> Option<(usize, usize)> {
    let partner = |c: char| match c {
        '(' => Some(')'),
        ')' => Some('('),
        '[' => Some(']'),
        ']' => Some('['),
        '{' => Some('}'),
        '}' => Some('{'),
        _ => None,
    };
    let loose = |w: &str, c: char| partner(c).is_none_or(|p| !w.contains(p));
    loop {
        let w = &text[s..e];
        match w.chars().next() {
            Some(c) if matches!(c, '(' | '[' | '{' | ',' | ':') && loose(w, c) => s += 1,
            _ => break,
        }
    }
    loop {
        let w = &text[s..e];
        match w.chars().last() {
            Some(c)
                if matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}')
                    && loose(w, c) =>
            {
                e -= 1;
            }
            _ => break,
        }
    }
    while e > s + 1 {
        let w = &text[s..e];
        let first = w.chars().next().unwrap_or(' ');
        if matches!(first, '(' | '[' | '{') && partner(first).is_some_and(|p| w.ends_with(p)) {
            s += 1;
            e -= 1;
        } else {
            break;
        }
    }
    (e > s).then_some((s, e))
}

pub(crate) fn password_like(w: &str) -> bool {
    let n = w.chars().count();
    if !(MIN..=MAX).contains(&n) || !w.is_ascii() {
        return false;
    }
    if classes(w) < 3 {
        return false;
    }
    let core = w
        .trim_start_matches(['&', '!', '*', '^', '@', '#'])
        .trim_end_matches(['*', '?', '!', '.', ':', ';']);
    if core.len() < w.len() && (classes(core) < 3 || code(core)) {
        return false;
    }
    !(structural(w)
        || path_or_url(w)
        || code(w)
        || template(w)
        || digest(w)
        || masked(w)
        || location(w)
        || format(w)
        || names::named(w))
}

fn classes(w: &str) -> usize {
    let upper = w.bytes().any(|c| c.is_ascii_uppercase());
    let lower = w.bytes().any(|c| c.is_ascii_lowercase());
    let digit = w.bytes().any(|c| c.is_ascii_digit());
    let symbol = w
        .bytes()
        .any(|c| !c.is_ascii_alphanumeric() && !matches!(c, b'-' | b'_' | b'.'));
    [upper, lower, digit, symbol].iter().filter(|c| **c).count()
}

fn structural(w: &str) -> bool {
    w.contains([
        '(', ')', '[', ']', '{', '}', '<', '>', ',', '"', '\\', '\x1b',
    ]) || [
        "**", "__", ".*", "*.", "/*", "_*", "==", "!=", "&&", "||", "+=", ":~", "~=", "..", "^",
    ]
    .iter()
    .any(|t| w.contains(t))
        || entity(w)
}

fn entity(w: &str) -> bool {
    w.match_indices('&').any(|(i, _)| {
        let rest = &w[i + 1..];
        let n = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
        n >= 2 && rest.as_bytes().get(n) == Some(&b';')
    })
}

fn location(w: &str) -> bool {
    let mut parts = w.split(':');
    let file = parts.next().unwrap_or_default();
    let line = parts.next().unwrap_or_default();
    file.contains('.') && !line.is_empty() && line.bytes().all(|c| c.is_ascii_digit())
}

fn format(w: &str) -> bool {
    w.as_bytes()
        .windows(2)
        .filter(|p| p[0] == b'%' && (p[1].is_ascii_alphabetic() || p[1] == b'-'))
        .count()
        >= 2
}

fn path_or_url(w: &str) -> bool {
    w.contains("://")
        || w.starts_with("www.")
        || ["/", "./", "../", "~/"].iter().any(|p| w.starts_with(p))
        || w.matches('/').count() >= 2
        || email(w)
}

fn email(w: &str) -> bool {
    w.split_once('@').is_some_and(|(user, host)| {
        !user.is_empty()
            && host.contains('.')
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
    })
}

fn code(w: &str) -> bool {
    let ident = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
    };
    if w.starts_with('-') || w.starts_with('@') || w.starts_with('#') {
        return true;
    }
    if let Some(rest) = w.strip_prefix('$') {
        let n = rest
            .bytes()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
            .count();
        if n >= 2 {
            return true;
        }
    }
    if w.split(';')
        .skip(1)
        .any(|p| p.split_once('=').is_some_and(|(k, _)| ident(k)))
    {
        return true;
    }
    let parts: Vec<&str> = w.split(['.', ':', '-', '/', '_', '+', '?']).collect();
    let plain = w
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"._:-/+$?".contains(&c));
    if plain && !scrambled(w) && parts.iter().all(|p| p.is_empty() || ident(p)) {
        return true;
    }
    if let Some((k, _)) = w.split_once('=') {
        let k = k.trim_start_matches(['-', '^', '+']);
        let parts: Vec<&str> = k.split(['.', '_', '-', ':', '/']).collect();
        if parts.iter().any(|p| ident(p)) && parts.iter().all(|p| p.is_empty() || ident(p)) {
            return true;
        }
    }
    let call =
        w.find(['(', '[']).is_some_and(|i| i > 0 && ident(&w[..i])) && w.ends_with([')', ']']);
    call || w.contains("::") || w.contains("->") || w.contains("=>")
}

fn scrambled(w: &str) -> bool {
    let tagged = w.split_once('_').is_some_and(|(tag, _)| {
        (1..=8).contains(&tag.len()) && tag.bytes().all(|c| c.is_ascii_lowercase())
    });
    !tagged
        && w.split(['.', ':', '-', '/', '_', '+', '?']).any(|p| {
            let b = p.as_bytes();
            b.len() >= MIN
                && b.iter().all(u8::is_ascii_alphanumeric)
                && b.windows(2)
                    .filter(|x| x[0].is_ascii_digit() != x[1].is_ascii_digit())
                    .count()
                    >= 5
        })
}

fn template(w: &str) -> bool {
    ["{{", "${", "$(", "%(", "%{", "#{", "<%"]
        .iter()
        .any(|t| w.contains(t))
}

fn digest(w: &str) -> bool {
    let hex = |p: &str| !p.is_empty() && p.bytes().all(|c| c.is_ascii_hexdigit());
    w.split('-').all(hex) || w.split('@').any(|p| p.len() >= 7 && hex(p))
}

fn masked(w: &str) -> bool {
    w.contains("****")
}

#[cfg(test)]
mod tests;
