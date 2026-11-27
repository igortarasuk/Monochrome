use std::collections::HashMap;

use mono_core::redact::{Action, Ctx, Hit, Rules, Surface, class};

const DEPTH_MAX: usize = 256;

pub(crate) struct Node {
    start: usize,
    end: usize,
    v: V,
}

enum V {
    Obj(Vec<(String, Node)>),
    Arr(Vec<Node>),
    Str,
    Atom,
}

impl Node {
    fn get(&self, key: &str) -> Option<&Node> {
        match &self.v {
            V::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, n)| n),
            _ => None,
        }
    }

    fn items(&self) -> &[Node] {
        match &self.v {
            V::Arr(items) => items,
            _ => &[],
        }
    }

    fn text(&self, body: &[u8]) -> Option<String> {
        matches!(self.v, V::Str)
            .then(|| decode(&body[self.start + 1..self.end - 1]).map(|d| d.text))
            .flatten()
    }
}

struct Parser<'a> {
    b: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.at < self.b.len() && self.b[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.b.get(self.at) == Some(&c)).then(|| self.at += 1)
    }

    fn string(&mut self) -> Option<Node> {
        let start = self.at;
        let mut i = start + 1;
        while i < self.b.len() {
            match self.b[i] {
                b'\\' => i += 2,
                b'"' => {
                    self.at = i + 1;
                    return Some(Node {
                        start,
                        end: i + 1,
                        v: V::Str,
                    });
                }
                c if c < 0x20 => return None,
                _ => i += 1,
            }
        }
        None
    }

    fn value(&mut self, depth: usize) -> Option<Node> {
        if depth > DEPTH_MAX {
            return None;
        }
        self.ws();
        let start = self.at;
        match *self.b.get(self.at)? {
            b'{' => {
                self.at += 1;
                let mut fields = Vec::new();
                if self.eat(b'}').is_none() {
                    loop {
                        self.ws();
                        let key = self.string()?;
                        let name = decode(&self.b[key.start + 1..key.end - 1])?.text;
                        self.eat(b':')?;
                        fields.push((name, self.value(depth + 1)?));
                        if self.eat(b',').is_none() {
                            self.eat(b'}')?;
                            break;
                        }
                    }
                }
                Some(Node {
                    start,
                    end: self.at,
                    v: V::Obj(fields),
                })
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                if self.eat(b']').is_none() {
                    loop {
                        items.push(self.value(depth + 1)?);
                        if self.eat(b',').is_none() {
                            self.eat(b']')?;
                            break;
                        }
                    }
                }
                Some(Node {
                    start,
                    end: self.at,
                    v: V::Arr(items),
                })
            }
            b'"' => self.string(),
            _ => {
                while self.at < self.b.len() && !b",]} \t\r\n".contains(&self.b[self.at]) {
                    self.at += 1;
                }
                let atom = std::str::from_utf8(&self.b[start..self.at]).ok()?;
                let ok = matches!(atom, "true" | "false" | "null")
                    || (!atom.is_empty() && atom.parse::<f64>().is_ok());
                ok.then_some(Node {
                    start,
                    end: self.at,
                    v: V::Atom,
                })
            }
        }
    }
}

pub(crate) fn parse(body: &[u8]) -> Option<Node> {
    let mut p = Parser { b: body, at: 0 };
    let root = p.value(0)?;
    p.ws();
    (p.at == body.len()).then_some(root)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Unit {
    dec: usize,
    dec_len: usize,
    raw: usize,
    raw_len: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub text: String,
    units: Vec<Unit>,
}

fn hex4(raw: &[u8], at: usize) -> Option<u32> {
    let h = std::str::from_utf8(raw.get(at..at + 4)?).ok()?;
    u32::from_str_radix(h, 16).ok()
}

pub(crate) fn decode(raw: &[u8]) -> Option<Decoded> {
    let mut text = String::with_capacity(raw.len());
    let mut units = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] != b'\\' {
            let end = raw[i..]
                .iter()
                .position(|b| *b == b'\\')
                .map_or(raw.len(), |p| i + p);
            text.push_str(std::str::from_utf8(&raw[i..end]).ok()?);
            i = end;
            continue;
        }
        let dec = text.len();
        let raw_len = match raw.get(i + 1) {
            Some(b'u') => {
                let hi = hex4(raw, i + 2);
                let lo = (raw.get(i + 6..i + 8) == Some(b"\\u"))
                    .then(|| hex4(raw, i + 8))
                    .flatten();
                match (hi, lo) {
                    (Some(h @ 0xD800..=0xDBFF), Some(l @ 0xDC00..=0xDFFF)) => {
                        let c = 0x10000 + ((h - 0xD800) << 10) + (l - 0xDC00);
                        text.push(char::from_u32(c)?);
                        12
                    }
                    (Some(h), _) if char::from_u32(h).is_some() => {
                        text.push(char::from_u32(h)?);
                        6
                    }
                    _ => {
                        let n = raw.len().min(i + 6) - i;
                        text.push_str(std::str::from_utf8(&raw[i..i + n]).ok()?);
                        n
                    }
                }
            }
            Some(&c) => {
                text.push(match c {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'b' => '\u{8}',
                    b'f' => '\u{c}',
                    other => char::from(other),
                });
                2
            }
            None => {
                text.push('\\');
                1
            }
        };
        units.push(Unit {
            dec,
            dec_len: text.len() - dec,
            raw: i,
            raw_len,
        });
        i += raw_len;
    }
    Some(Decoded { text, units })
}

impl Decoded {
    fn raw_at(&self, d: usize, end: bool) -> usize {
        let mut shift: isize = 0;
        for u in &self.units {
            if d < u.dec {
                break;
            }
            if d < u.dec + u.dec_len {
                return if d == u.dec || !end {
                    u.raw
                } else {
                    u.raw + u.raw_len
                };
            }
            shift = isize::try_from(u.raw + u.raw_len).unwrap_or(0)
                - isize::try_from(u.dec + u.dec_len).unwrap_or(0);
        }
        usize::try_from(isize::try_from(d).unwrap_or(0) + shift).unwrap_or(d)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Part {
    System,
    Text,
    Thinking,
    ToolResult,
    ToolUse,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct BodyHit {
    #[serde(flatten)]
    pub hit: Hit,
    pub part: Part,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    pub excerpt: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rewritten {
    pub body: Option<Vec<u8>>,
    pub denied: Option<(String, String)>,
    pub stored: Vec<u8>,
    pub hits: Vec<BodyHit>,
    pub messages: Vec<(usize, usize)>,
    pub unparsed: bool,
    pub thinking_unmasked: usize,
}

const EXCERPT: usize = 40;

pub(crate) fn excerpt(text: &str, start: usize, len: usize) -> String {
    let mid = start + len / 2;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let at = chars.partition_point(|(i, _)| *i < mid);
    let from = at.saturating_sub(EXCERPT / 2);
    let to = (from + EXCERPT).min(chars.len());
    let from = to.saturating_sub(EXCERPT);
    chars[from..to]
        .iter()
        .map(|(_, c)| if c.is_control() { ' ' } else { *c })
        .collect()
}

pub(crate) const UNREADABLE: &str = "unreadable";

const KEEP_UPSTREAM: [&str; 8] = [
    "type",
    "id",
    "tool_use_id",
    "signature",
    "name",
    "media_type",
    "data",
    "role",
];

const KEEP_STORED: [&str; 4] = ["id", "tool_use_id", "signature", "data"];

struct Target {
    start: usize,
    end: usize,
    part: Part,
    call: Option<String>,
}

type Tools = HashMap<String, (String, Option<String>)>;

fn tool_map(root: &Node, body: &[u8], rules: &Rules) -> Tools {
    let mut out = HashMap::new();
    let messages = root.get("messages").map_or(&[][..], Node::items);
    for m in messages {
        for b in m.get("content").map_or(&[][..], Node::items) {
            let text = |n: Option<&Node>| n.and_then(|n| n.text(body));
            if text(b.get("type")).as_deref() != Some("tool_use") {
                continue;
            }
            if let Some(id) = text(b.get("id")) {
                let input = b.get("input");
                let path = ["file_path", "notebook_path", "path"]
                    .iter()
                    .find_map(|k| text(input.and_then(|i| i.get(k))));
                let command = text(input.and_then(|i| i.get("command")));
                let read = rules.sensitive_read(path.as_deref(), command.as_deref());
                out.insert(id, (text(b.get("name")).unwrap_or_default(), read.or(path)));
            }
        }
    }
    out
}

fn strings(
    n: &Node,
    keep: &[&str],
    part: Part,
    call: Option<&str>,
    input: bool,
    out: &mut Vec<Target>,
) {
    match &n.v {
        V::Str => out.push(Target {
            start: n.start,
            end: n.end,
            part,
            call: call.map(str::to_owned),
        }),
        V::Arr(items) => {
            for i in items {
                strings(i, keep, part, call, input, out);
            }
        }
        V::Obj(fields) => {
            for (k, v) in fields {
                if !input && keep.contains(&k.as_str()) {
                    continue;
                }
                strings(v, keep, part, call, input || k == "input", out);
            }
        }
        V::Atom => {}
    }
}

fn targets(root: &Node, body: &[u8], stored: bool) -> Vec<Target> {
    let keep: &[&str] = if stored { &KEEP_STORED } else { &KEEP_UPSTREAM };
    let mut out = Vec::new();
    let V::Obj(fields) = &root.v else {
        return out;
    };
    for (k, v) in fields {
        match k.as_str() {
            "system" => strings(v, keep, Part::System, None, false, &mut out),
            "messages" => {
                for m in v.items() {
                    let Some(content) = m.get("content") else {
                        continue;
                    };
                    if matches!(content.v, V::Str) {
                        strings(content, keep, Part::Text, None, false, &mut out);
                    }
                    for b in content.items() {
                        let text = |key: &str| b.get(key).and_then(|n| n.text(body));
                        let (part, call) = match text("type").as_deref() {
                            Some("tool_result") => (Part::ToolResult, text("tool_use_id")),
                            Some("tool_use") => (Part::ToolUse, text("id")),
                            Some("thinking" | "redacted_thinking") if !stored => continue,
                            Some("thinking" | "redacted_thinking") => (Part::Thinking, None),
                            Some("text") => (Part::Text, None),
                            _ => (if stored { Part::Other } else { Part::Text }, None),
                        };
                        strings(b, keep, part, call.as_deref(), false, &mut out);
                    }
                }
            }
            _ if stored => strings(v, keep, Part::Other, None, false, &mut out),
            _ => {}
        }
    }
    out.sort_by_key(|t| t.start);
    out
}

struct Pass {
    out: Vec<u8>,
    hits: Vec<BodyHit>,
    denied: Option<(String, String)>,
    shifts: Vec<(usize, isize)>,
}

fn pass(
    body: &[u8],
    root: &Node,
    rules: &Rules,
    project: Option<&str>,
    stored: bool,
    skip: &std::collections::HashSet<usize>,
) -> Pass {
    let tools = tool_map(root, body, rules);
    let mut p = Pass {
        out: Vec::with_capacity(body.len()),
        hits: Vec::new(),
        denied: None,
        shifts: Vec::new(),
    };
    let mut copied = 0;
    for t in targets(root, body, stored) {
        if skip.contains(&t.start) {
            continue;
        }
        let raw = &body[t.start + 1..t.end - 1];
        let tool = t.call.as_ref().and_then(|c| tools.get(c));
        let ctx = Ctx {
            surface: Surface::Wire,
            tool: tool.map(|t| t.0.as_str()),
            path: tool.and_then(|t| t.1.as_deref()),
            project,
        };
        let (content, hits) = if let Some(d) = decode(raw) {
            mask(&d, raw, rules, &ctx, &mut p.denied)
        } else {
            let n = class(raw.len());
            let hit = Hit {
                rule: UNREADABLE.into(),
                action: Action::Mask,
                start: 0,
                len: n,
                class: n,
            };
            (vec![b'*'; n], vec![(hit, "*".repeat(n))])
        };
        if hits.is_empty() {
            continue;
        }
        p.out.extend_from_slice(&body[copied..=t.start]);
        let base = p.out.len();
        for (h, ex) in hits {
            p.hits.push(BodyHit {
                hit: Hit {
                    start: base + h.start,
                    ..h
                },
                part: t.part,
                tool_use_id: t.call.clone(),
                excerpt: ex,
            });
        }
        let delta =
            isize::try_from(content.len()).unwrap_or(0) - isize::try_from(raw.len()).unwrap_or(0);
        p.out.extend_from_slice(&content);
        copied = t.end - 1;
        if delta != 0 {
            p.shifts.push((t.end, delta));
        }
    }
    p.out.extend_from_slice(&body[copied..]);
    p
}

fn mask(
    d: &Decoded,
    raw: &[u8],
    rules: &Rules,
    ctx: &Ctx<'_>,
    denied: &mut Option<(String, String)>,
) -> (Vec<u8>, Vec<(Hit, String)>) {
    let found = rules.find(&d.text, ctx);
    if found.spans.is_empty() {
        return (raw.to_vec(), Vec::new());
    }
    let shown = {
        let mut t = String::with_capacity(d.text.len());
        let mut at = 0;
        let mut marks = Vec::new();
        for s in &found.spans {
            t.push_str(&d.text[at..s.start]);
            let from = t.len();
            t.push_str(&s.output(&d.text[s.start..s.end]));
            marks.push((from, t.len() - from));
            at = s.end;
        }
        t.push_str(&d.text[at..]);
        (t, marks)
    };
    let mut out = Vec::with_capacity(raw.len());
    let mut hits = Vec::new();
    let mut cursor = 0;
    for (s, (from, len)) in found.spans.iter().zip(&shown.1) {
        let rs = d.raw_at(s.start, false).max(cursor);
        let re = d.raw_at(s.end, true).max(rs);
        out.extend_from_slice(&raw[cursor..rs]);
        let start = out.len();
        match s.with {
            Some(w) => out.extend_from_slice(w.as_bytes()),
            None if s.class == 0 => out.extend_from_slice(&raw[rs..re]),
            None => out.extend(std::iter::repeat_n(b'*', s.class)),
        }
        let ex = excerpt(&shown.0, *from, *len);
        if denied.is_none() && found.denied.as_deref() == Some(s.rule.as_str()) {
            *denied = Some((s.rule.clone(), ex.clone()));
        }
        hits.push((
            Hit {
                rule: s.rule.clone(),
                action: s.action,
                start,
                len: out.len() - start,
                class: s.class,
            },
            ex,
        ));
        cursor = re;
    }
    out.extend_from_slice(&raw[cursor..]);
    (out, hits)
}

fn moved(shifts: &[(usize, isize)], p: usize) -> usize {
    let d: isize = shifts.iter().filter(|(at, _)| *at <= p).map(|s| s.1).sum();
    usize::try_from(isize::try_from(p).unwrap_or(0) + d).unwrap_or(p)
}

pub(crate) fn apply(body: &[u8], rules: &Rules, project: Option<&str>) -> Rewritten {
    let Some(root) = parse(body) else {
        return Rewritten {
            unparsed: true,
            ..Rewritten::default()
        };
    };
    let none = std::collections::HashSet::new();
    let learned = rules.memory_generation();
    let mut up = pass(body, &root, rules, project, false, &none);
    if rules.memory_generation() != learned {
        up = pass(body, &root, rules, project, false, &none);
    }
    let changed = up.out != body;
    let Some(sent_root) = parse(&up.out) else {
        return Rewritten {
            unparsed: true,
            ..Rewritten::default()
        };
    };
    let done: std::collections::HashSet<usize> = targets(&sent_root, &up.out, false)
        .iter()
        .map(|t| t.start)
        .collect();
    let st = pass(&up.out, &sent_root, rules, project, true, &done);
    let mut hits: Vec<BodyHit> = up
        .hits
        .into_iter()
        .map(|mut h| {
            h.hit.start = moved(&st.shifts, h.hit.start);
            h
        })
        .chain(st.hits)
        .collect();
    hits.sort_by_key(|h| h.hit.start);
    let thinking_unmasked = hits.iter().filter(|h| h.part == Part::Thinking).count();
    let messages = sent_root
        .get("messages")
        .map(|m| {
            m.items()
                .iter()
                .map(|e| (moved(&st.shifts, e.start), moved(&st.shifts, e.end)))
                .collect()
        })
        .unwrap_or_default();
    Rewritten {
        body: changed.then_some(up.out),
        denied: up.denied,
        stored: st.out,
        hits,
        messages,
        unparsed: false,
        thinking_unmasked,
    }
}

#[cfg(test)]
pub(crate) mod tests;
