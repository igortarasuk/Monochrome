use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Parts {
    pub system: usize,
    pub tools: usize,
    pub messages: usize,
    pub cache_end: Option<usize>,
    pub cached: Option<usize>,
}

pub(crate) fn of(body: &[u8]) -> Option<Parts> {
    let first = body.iter().find(|c| !c.is_ascii_whitespace())?;
    (*first == b'{').then_some(())?;
    let mut parts = Parts::default();
    let mut cache = None;
    let mut markers: Vec<(usize, usize)> = Vec::new();
    let mut spans = (None, None);
    let top = walk(body, 0, &mut |depth, key, start, end, container_end| {
        if depth == 1 {
            let size = end - start;
            match key {
                b"system" => {
                    parts.system = size;
                    spans.1 = Some((start, end));
                }
                b"tools" => {
                    parts.tools = size;
                    spans.0 = Some((start, end));
                }
                b"messages" => parts.messages = size,
                _ => {}
            }
        }
        if key == b"cache_control" {
            cache = Some((start, container_end));
            markers.push((start, container_end));
        }
    })?;
    (top.1 == body.len() || body[top.1..].iter().all(u8::is_ascii_whitespace)).then_some(())?;
    parts.cache_end = cache.map(|(_, end)| end);
    let upto = |(from, to): (usize, usize)| {
        let last = markers
            .iter()
            .filter(|(at, _)| (from..to).contains(at))
            .map(|(_, close)| *close)
            .max()?;
        let closes = body[last..].iter().find(|c| !c.is_ascii_whitespace()) == Some(&b']');
        Some(if closes { to - from } else { last - from })
    };
    parts.cached = match (spans.0, spans.1) {
        (tools, Some(system)) if upto(system).is_some() => {
            let before = tools.map_or(0, |(from, to)| to - from);
            upto(system).map(|n| before + n)
        }
        (Some(tools), _) => upto(tools),
        _ => None,
    };
    Some(parts)
}

#[cfg(test)]
pub(crate) fn spans(body: &[u8]) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    walk(body, 0, &mut |depth, key, start, end, _| {
        if depth == 1 {
            out.push((String::from_utf8_lossy(key).into_owned(), start, end));
        }
    });
    out
}

type Member<'a> = dyn FnMut(usize, &[u8], usize, usize, usize) + 'a;

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

fn string(b: &[u8], i: usize) -> Option<(usize, &[u8])> {
    let mut j = i + 1;
    while let Some(&c) = b.get(j) {
        match c {
            b'\\' => j += 2,
            b'"' => return Some((j + 1, &b[i + 1..j])),
            _ => j += 1,
        }
    }
    None
}

fn walk(b: &[u8], i: usize, on: &mut Member<'_>) -> Option<(usize, usize)> {
    value(b, skip_ws(b, i), 0, on)
}

fn value(b: &[u8], i: usize, depth: usize, on: &mut Member<'_>) -> Option<(usize, usize)> {
    match *b.get(i)? {
        b'"' => Some((i, string(b, i)?.0)),
        b'{' => {
            let mut members = Vec::new();
            let mut j = skip_ws(b, i + 1);
            if b.get(j) == Some(&b'}') {
                return Some((i, j + 1));
            }
            loop {
                let (after_key, key) = string(b, j)?;
                let colon = skip_ws(b, after_key);
                (b.get(colon) == Some(&b':')).then_some(())?;
                let (start, end) = value(b, skip_ws(b, colon + 1), depth + 1, on)?;
                members.push((key, start, end));
                j = skip_ws(b, end);
                match b.get(j)? {
                    b',' => j = skip_ws(b, j + 1),
                    b'}' => break,
                    _ => return None,
                }
            }
            let close = j + 1;
            for (key, start, end) in members {
                on(depth + 1, key, start, end, close);
            }
            Some((i, close))
        }
        b'[' => {
            let mut j = skip_ws(b, i + 1);
            if b.get(j) == Some(&b']') {
                return Some((i, j + 1));
            }
            loop {
                let (_, end) = value(b, j, depth + 1, on)?;
                j = skip_ws(b, end);
                match b.get(j)? {
                    b',' => j = skip_ws(b, j + 1),
                    b']' => return Some((i, j + 1)),
                    _ => return None,
                }
            }
        }
        _ => {
            let mut j = i;
            while b.get(j).is_some_and(|c| !b",}] \n\r\t".contains(c)) {
                j += 1;
            }
            (j > i).then_some((i, j))
        }
    }
}

#[cfg(test)]
mod tests;
