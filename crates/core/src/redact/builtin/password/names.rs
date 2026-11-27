pub(super) fn named(w: &str) -> bool {
    version(w)
        || package_spec(w)
        || scoped(w)
        || address(w)
        || hashed(w)
        || sha_marked(w)
        || reference(w)
        || revision_path(w)
        || mangled(w)
        || query(w)
}

fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_./".contains(&c))
}

fn version(s: &str) -> bool {
    let s = s.trim_start_matches(['=', '^', '~', '<', '>']);
    let s = s.strip_prefix('v').unwrap_or(s);
    let Some((major, rest)) = s.split_once('.') else {
        return false;
    };
    !major.is_empty()
        && major.bytes().all(|c| c.is_ascii_digit())
        && rest.bytes().next().is_some_and(|c| c.is_ascii_digit())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
}

fn package_spec(w: &str) -> bool {
    w.rsplit_once('@').is_some_and(|(name, v)| {
        !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_./@:".contains(&c))
            && version(v)
    })
}

fn scoped(w: &str) -> bool {
    w.split_once('@')
        .is_some_and(|(l, r)| l.contains('/') && slug(l) && slug(r) && !r.contains('@'))
        && !w.bytes().any(|c| c.is_ascii_uppercase())
}

fn address(w: &str) -> bool {
    w.split_once('@').is_some_and(|(l, r)| {
        slug(l) && !r.contains('@') && !r.bytes().any(|c| c.is_ascii_uppercase()) && hashed(r)
    })
}

fn hashed(w: &str) -> bool {
    w.bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        && w.rsplit_once('-').is_some_and(|(n, h)| {
            !n.is_empty()
                && h.len() >= 8
                && h.bytes().all(|c| c.is_ascii_hexdigit())
                && n.split(['-', '_']).all(dictionary)
        })
}

fn dictionary(p: &str) -> bool {
    let digit_runs = p
        .as_bytes()
        .windows(2)
        .filter(|x| x[1].is_ascii_digit() && !x[0].is_ascii_digit())
        .count()
        + usize::from(p.starts_with(|c: char| c.is_ascii_digit()));
    let letters: Vec<u8> = p.bytes().filter(u8::is_ascii_alphabetic).collect();
    let upper = letters.iter().filter(|c| c.is_ascii_uppercase()).count();
    p.len() <= 4
        || (digit_runs <= 1 && (upper == 0 || (upper == 1 && letters[0].is_ascii_uppercase())))
}

fn sha_marked(w: &str) -> bool {
    w.strip_prefix('+')
        .is_some_and(|h| h.len() >= 7 && h.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn reference(w: &str) -> bool {
    w.rsplit_once(['!', '#']).is_some_and(|(path, n)| {
        !n.is_empty()
            && n.bytes().all(|c| c.is_ascii_digit())
            && path.matches('/').count() == 1
            && slug(path)
    })
}

fn revision_path(w: &str) -> bool {
    w.split_once(':').is_some_and(|(rev, file)| {
        !rev.is_empty()
            && rev
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"~-_.".contains(&c))
            && slug(file)
            && (file.contains('/')
                || file.rsplit_once('.').is_some_and(|(_, e)| {
                    (1..=5).contains(&e.len()) && e.bytes().all(|c| c.is_ascii_lowercase())
                }))
    })
}

fn query(w: &str) -> bool {
    const SECRET: [&str; 13] = [
        "token", "key", "pass", "secret", "auth", "sig", "pwd", "code", "sid", "session", "otp",
        "ticket", "cred",
    ];
    w.split_once('?').is_some_and(|(path, q)| {
        slug(path)
            && q.split('&').all(|kv| {
                kv.split_once('=').is_some_and(|(k, v)| {
                    !k.is_empty()
                        && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                        && !SECRET.iter().any(|s| k.to_ascii_lowercase().contains(s))
                        && !v.is_empty()
                        && (v.bytes().all(|c| c.is_ascii_digit())
                            || v.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'))
                })
            })
    })
}

fn mangled(w: &str) -> bool {
    let names = prefixed(w);
    let (mut run, mut best) = (0, 0);
    for (k, (start, _, name)) in names.iter().enumerate() {
        let joined = k > 0 && names[k - 1].1 == *start;
        run = if wordlike(name) && joined {
            run + 1
        } else {
            usize::from(wordlike(name))
        };
        best = best.max(run);
    }
    best >= 3 || (names.len() >= 2 && (w.starts_with("_R") || w.starts_with("_ZN")))
}

fn prefixed(w: &str) -> Vec<(usize, usize, &str)> {
    let b = w.as_bytes();
    let (mut i, mut out) = (0, Vec::new());
    while i < b.len() {
        let digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        let n = if (1..=2).contains(&digits) && (i == 0 || !b[i - 1].is_ascii_digit()) {
            w[i..i + digits].parse::<usize>().unwrap_or(0)
        } else {
            0
        };
        let end = i + digits + n;
        let name = w.get(i + digits..end).unwrap_or_default();
        if n >= 3 && name.len() == n && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            out.push((i, end, name));
            i = if wordlike(name) { end } else { i + digits };
        } else {
            i += digits.max(1);
        }
    }
    out
}

fn wordlike(n: &str) -> bool {
    let upper = n.bytes().filter(u8::is_ascii_uppercase).count();
    let plain = n.bytes().all(|c| c.is_ascii_alphabetic() || c == b'_');
    plain
        && (upper == 0
            || (n.len() >= 6
                && n.starts_with(|c: char| c.is_ascii_uppercase())
                && upper * 3 <= n.len()))
}

#[cfg(test)]
mod tests;
