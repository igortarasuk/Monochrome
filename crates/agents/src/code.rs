use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use mono_core::embed::{Embedder, Role, cosine};
use mono_core::store::code_index::{CodeIndex, NewNote, RANKED, embed_text, same_symbol, short};
use mono_core::store::vectors::from_bytes;
use mono_core::syntax::chunk::chunks;
use mono_git::run::Git;
use serde::Serialize;
use sha2::{Digest as _, Sha256};

const NEIGHBOURS: usize = 5;
const HIT_CALLS: usize = 15;
const CALLERS_MAX: usize = 30;
const CALLEE_PLACES: usize = 3;
const FILE_MAX: u64 = 1 << 20;
const RRF: f64 = 60.0;
const LIMIT_DEFAULT: usize = 8;
const LIMIT_MAX: usize = 30;
const SHOWN_LINES: usize = 40;
const NOTE_MAX: usize = 2000;
const NOTES_SHOWN: usize = 3;
const NOTE_WEIGHT: f64 = 3.0;

const EXTRA: &[&str] = &[
    "md", "txt", "j2", "tf", "tfvars", "hcl", "cfg", "ini", "conf", "sql", "proto", "js", "jsx",
    "mjs", "cjs", "java", "kt", "c", "h", "cc", "cpp", "hpp", "cs", "rb", "php", "lua", "swift",
    "scala", "ex", "exs", "html", "css", "scss", "vue", "svelte", "nix", "zig", "dart", "service",
];
const SKIP_NAMES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "go.sum",
    "poetry.lock",
];

static BUSY: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

#[derive(Debug, Serialize)]
pub struct Hit {
    pub path: String,
    pub lines: String,
    pub symbol: Option<String>,
    pub score: f64,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub called_by: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

pub struct NoteAsk {
    pub repo: String,
    pub session: Option<String>,
    pub path: String,
    pub symbol: Option<String>,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct Noted {
    pub saved: i64,
    pub path: String,
    pub symbol: Option<String>,
    pub lines: Option<String>,
    pub embedded: bool,
}

#[derive(Debug, Serialize)]
pub struct Place {
    pub path: String,
    pub lines: String,
    pub symbol: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Callee {
    pub name: String,
    pub defined: Vec<Place>,
}

#[derive(Debug, Serialize)]
pub struct CallsAnswer {
    pub name: String,
    pub defined: Vec<Place>,
    pub callers: Vec<Place>,
    pub callers_total: usize,
    pub calls: Vec<Callee>,
    pub external: Vec<String>,
    pub note: String,
}

pub struct CallsAsk {
    pub name: String,
    pub path: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Answer {
    pub results: Vec<Hit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub struct Ask {
    pub query: String,
    pub path: Option<String>,
    pub limit: Option<i64>,
    pub repo: Option<String>,
}

fn digest(text: &str) -> String {
    use std::fmt::Write as _;
    Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn note_text(path: &str, symbol: Option<&str>, note: &str, code: &str) -> String {
    embed_text(path, symbol, &format!("{note}\n{code}"))
}

fn indexable(path: &str) -> bool {
    let p = Path::new(path);
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if SKIP_NAMES.contains(&name)
        || path
            .split('/')
            .any(|c| c == "vendor" || c == "node_modules")
    {
        return false;
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext == "json" {
        return false;
    }
    mono_core::syntax::detect(path, None).is_some() || EXTRA.contains(&ext)
}

fn chunk_missing(
    ix: &mut CodeIndex,
    dir: &Path,
    files: &BTreeMap<String, String>,
) -> Result<(), String> {
    for (path, blob) in files {
        if ix.known(blob)? {
            continue;
        }
        let full = dir.join(path);
        let small = std::fs::metadata(&full).is_ok_and(|m| m.len() <= FILE_MAX);
        let text = if small {
            std::fs::read(&full)
                .ok()
                .filter(|b| !b.contains(&0))
                .and_then(|b| String::from_utf8(b).ok())
        } else {
            None
        };
        let found = text.map(|t| chunks(path, &t)).unwrap_or_default();
        ix.add(blob, path, &found)?;
    }
    Ok(())
}

fn place(ix: &CodeIndex, id: i64, paths: &HashMap<&str, &str>) -> Result<Option<Place>, String> {
    let Some((blob, start, end, symbol, _)) = ix.row(id)? else {
        return Ok(None);
    };
    Ok(paths.get(blob.as_str()).map(|p| Place {
        path: (*p).to_owned(),
        lines: format!("{start}-{end}"),
        symbol,
    }))
}

fn places(ix: &CodeIndex, ids: &[i64], paths: &HashMap<&str, &str>) -> Result<Vec<Place>, String> {
    let mut out = Vec::new();
    for id in ids {
        if let Some(p) = place(ix, *id, paths)? {
            out.push(p);
        }
    }
    Ok(out)
}

fn fuse(lists: &[(&[i64], f64)]) -> Vec<(i64, f64)> {
    let mut score: HashMap<i64, f64> = HashMap::new();
    for (list, weight) in lists {
        for (rank, id) in list.iter().enumerate() {
            let r = f64::from(u32::try_from(rank).unwrap_or(u32::MAX));
            *score.entry(*id).or_default() += weight / (RRF + r + 1.0);
        }
    }
    let mut out: Vec<(i64, f64)> = score.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

fn shown(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= SHOWN_LINES {
        return text.to_owned();
    }
    format!(
        "{}\n… {} more lines",
        lines[..SHOWN_LINES].join("\n"),
        lines.len() - SHOWN_LINES
    )
}

fn claim(dir: &Path) -> bool {
    let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    busy.get_or_insert_with(HashSet::new).insert(dir.to_owned())
}

fn release(dir: &Path) {
    let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(set) = busy.as_mut() {
        set.remove(dir);
    }
}

fn finish_later(db: PathBuf, dir: &Path, blobs: Vec<String>, e: Arc<dyn Embedder>) {
    if !claim(dir) {
        return;
    }
    let held = dir.to_owned();
    let spawned = std::thread::Builder::new()
        .name("mono-code-index".into())
        .spawn(move || {
            let run = || -> Result<(), String> {
                let mut ix = CodeIndex::open(&db)?;
                ix.set_current(blobs.iter())?;
                ix.embed_missing(e.as_ref())
            };
            if let Err(err) = run() {
                tracing::debug!("code index stopped: {err}");
            }
            release(&held);
        });
    if spawned.is_err() {
        release(dir);
    }
}

fn prepare(
    db: &Path,
    git: &Git,
    dir: &Path,
) -> Result<(CodeIndex, BTreeMap<String, String>), String> {
    let files: BTreeMap<String, String> = mono_git::blobs::working(git, dir)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|(p, _)| indexable(p))
        .collect();
    let mut ix = CodeIndex::open(db)?;
    chunk_missing(&mut ix, dir, &files)?;
    Ok((ix, files))
}

fn scope<'a>(files: &'a BTreeMap<String, String>, path: Option<&str>) -> HashMap<&'a str, &'a str> {
    let under = path
        .map(|p| p.trim().trim_start_matches("./").trim_end_matches('/'))
        .filter(|p| !p.is_empty() && *p != ".");
    let mut paths: HashMap<&str, &str> = HashMap::new();
    for (path, blob) in files {
        let inside = under.is_none_or(|u| path == u || path.starts_with(&format!("{u}/")));
        if inside {
            paths.entry(blob.as_str()).or_insert(path.as_str());
        }
    }
    paths
}

const TEST_WEIGHT: f64 = 0.4;

fn is_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.split('/')
        .any(|c| matches!(c, "tests" | "test" | "testdata" | "__tests__" | "spec"))
        || name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with("_test.go")
        || name.ends_with("_test.py")
        || name.starts_with("test_")
        || name.contains(".test.")
        || name.contains(".spec.")
}

fn label(p: &Place) -> String {
    let at = p.lines.split('-').next().unwrap_or("");
    match &p.symbol {
        Some(s) => format!("{s} ({}:{at})", p.path),
        None => format!("{}:{at}", p.path),
    }
}

struct Ranked {
    chunks: Vec<i64>,
    note: Option<String>,
}

fn by_notes(
    ix: &CodeIndex,
    files: &BTreeMap<String, String>,
    paths: &HashMap<&str, &str>,
    repo: &str,
    (e, q, bar): (&dyn Embedder, &[f32], f32),
) -> Result<Ranked, String> {
    let model = e.tag();
    let mut scored = Vec::new();
    let mut failed = None;
    for n in ix.notes(repo, None)? {
        let Some(blob) = files.get(&n.path) else {
            continue;
        };
        if !paths.contains_key(blob.as_str()) {
            continue;
        }
        let Some((chunk, code)) = ix.target(blob, n.symbol.as_deref())? else {
            continue;
        };
        let hash = digest(&code);
        let kept = ix
            .note_vec(n.id, model)?
            .filter(|(h, _)| *h == hash)
            .and_then(|(_, b)| from_bytes(&b));
        let fresh = || {
            let text = note_text(&n.path, n.symbol.as_deref(), &n.text, &code);
            e.embed(Role::Document, &[text.as_str()])
                .map(|mut got| got.pop())
        };
        let v = if let Some(v) = kept {
            v
        } else {
            match fresh() {
                Ok(Some(v)) => {
                    ix.put_note_vec(n.id, model, &hash, &v)?;
                    v
                }
                Ok(None) => continue,
                Err(err) => {
                    failed = Some(format!("a note was not embedded: {err}"));
                    continue;
                }
            }
        };
        let near = cosine(q, &v);
        if near >= bar {
            scored.push((chunk, near));
        }
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut seen = HashSet::new();
    let chunks = scored
        .into_iter()
        .map(|(c, _)| c)
        .filter(|c| seen.insert(*c))
        .take(RANKED)
        .collect();
    Ok(Ranked {
        chunks,
        note: failed,
    })
}

fn notes_for(
    ix: &CodeIndex,
    repo: Option<&str>,
    path: &str,
    symbol: Option<&str>,
) -> Result<Vec<String>, String> {
    let Some(repo) = repo else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for n in ix.notes(repo, Some(path))? {
        let fits = match (n.symbol.as_deref(), symbol) {
            (None, _) => true,
            (Some(a), Some(b)) => same_symbol(a, b),
            (Some(_), None) => false,
        };
        if fits {
            let day = n.at.get(..10).unwrap_or(&n.at);
            out.push(format!("{day}: {}", n.text));
            if out.len() == NOTES_SHOWN {
                break;
            }
        }
    }
    Ok(out)
}

fn relative(dir: &Path, path: &str) -> String {
    let p = path.trim();
    let p = Path::new(p)
        .strip_prefix(dir)
        .map_or_else(|_| p.to_owned(), |r| r.to_string_lossy().into_owned());
    p.trim_start_matches("./").to_owned()
}

pub fn note(
    db: &Path,
    git: &Git,
    dir: &Path,
    embedder: Option<&Arc<dyn Embedder>>,
    ask: &NoteAsk,
) -> Result<Noted, String> {
    let text = ask.text.trim();
    if text.is_empty() {
        return Err("the note is empty".into());
    }
    if text.chars().count() > NOTE_MAX {
        return Err(format!("the note is longer than {NOTE_MAX} characters"));
    }
    let (ix, files) = prepare(db, git, dir)?;
    let path = relative(dir, &ask.path);
    let Some(blob) = files.get(&path) else {
        return Err(format!(
            "{path} is not a code file of this project (tracked or new, not ignored)"
        ));
    };
    let symbol = ask
        .symbol
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target = ix.target(blob, symbol)?;
    if symbol.is_some() && target.is_none() {
        let known = ix.symbols_of(blob)?;
        return Err(format!(
            "{path} has no block named {}; its blocks: {}",
            symbol.unwrap_or_default(),
            known.join(", ")
        ));
    }
    let at = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| e.to_string())?;
    let id = ix.add_note(&NewNote {
        repo: &ask.repo,
        path: &path,
        symbol,
        text,
        at: &at,
        session: ask.session.as_deref(),
    })?;
    let mut vectored = false;
    let mut lines = None;
    if let Some(chunk) = target.as_ref().map(|t| t.0)
        && let Some((_, start, end, _, _)) = ix.row(chunk)?
    {
        lines = Some(format!("{start}-{end}"));
    }
    if let (Some(e), Some((_, code))) = (embedder, target.as_ref()) {
        let full = note_text(&path, symbol, text, code);
        if let Ok(Some(v)) = e
            .embed(Role::Document, &[full.as_str()])
            .map(|mut v| v.pop())
        {
            ix.put_note_vec(id, e.tag(), &digest(code), &v)?;
            vectored = true;
        }
    }
    Ok(Noted {
        saved: id,
        path,
        symbol: symbol.map(str::to_owned),
        lines,
        embedded: vectored,
    })
}

pub fn calls(db: &Path, git: &Git, dir: &Path, ask: &CallsAsk) -> Result<CallsAnswer, String> {
    let (ix, files) = prepare(db, git, dir)?;
    let all = scope(&files, None);
    let narrowed = scope(&files, ask.path.as_deref());
    ix.set_current(files.values())?;
    let name = short(ask.name.trim()).unwrap_or(ask.name.trim()).to_owned();
    let mut def_ids = Vec::new();
    for id in ix.defined(&name, CALLERS_MAX)? {
        if ix
            .row(id)?
            .is_some_and(|r| narrowed.contains_key(r.0.as_str()))
        {
            def_ids.push(id);
        }
    }
    let defined = places(&ix, &def_ids, &narrowed)?;
    let (caller_ids, callers_total) = ix.callers(&name, CALLERS_MAX)?;
    let callers = places(&ix, &caller_ids, &all)?;
    let mut seen = HashSet::new();
    let mut calls = Vec::new();
    let mut external = Vec::new();
    for id in &def_ids {
        let home = place(&ix, *id, &all)?.map(|p| p.path).unwrap_or_default();
        for callee in ix.calls_of(*id)? {
            if !seen.insert(callee.clone()) {
                continue;
            }
            let mut places = places(&ix, &ix.defined(&callee, CALLERS_MAX)?, &all)?;
            places.sort_by_key(|p| (p.path != home, is_test(&p.path)));
            places.truncate(CALLEE_PLACES);
            if places.is_empty() {
                external.push(callee);
            } else {
                calls.push(Callee {
                    name: callee,
                    defined: places,
                });
            }
        }
    }
    let mut note = String::from(
        "matched by name: methods with the same name on different types are merged; calls through traits, closures or reflection are not seen",
    );
    if defined.is_empty() {
        note = format!(
            "no definition named {name} in this project's files; it may come from a dependency or be named differently. {note}"
        );
    }
    Ok(CallsAnswer {
        name,
        defined,
        callers,
        callers_total,
        calls,
        external,
        note,
    })
}

pub fn search(
    db: &Path,
    git: &Git,
    dir: &Path,
    embedder: Option<&Arc<dyn Embedder>>,
    ask: &Ask,
) -> Result<Answer, String> {
    let (ix, files) = prepare(db, git, dir)?;
    let paths = scope(&files, ask.path.as_deref());
    let all = scope(&files, None);
    let mut note = None;
    let mut by_vector = Vec::new();
    let mut by_note = Vec::new();
    if let Some(e) = embedder {
        ix.set_current(files.values())?;
        let (done, total) = ix.counts(e.tag())?;
        if done < total {
            note = Some(format!(
                "vectors cover {done} of {total} fragments; indexing continues in the background, words cover all"
            ));
            finish_later(
                db.to_owned(),
                dir,
                files.values().cloned().collect(),
                e.clone(),
            );
        }
        let scoped: Vec<String> = paths.keys().map(|b| (*b).to_owned()).collect();
        ix.set_current(scoped.iter())?;
        if done > 0 || ask.repo.is_some() {
            match e.embed(Role::Query, &[ask.query.as_str()]) {
                Ok(mut v) => {
                    if let Some(q) = v.pop() {
                        let (ids, bar) = ix.by_vector(e.tag(), &q)?;
                        by_vector = ids;
                        if let Some(repo) = ask.repo.as_deref() {
                            let ranked =
                                by_notes(&ix, &files, &paths, repo, (e.as_ref(), &q, bar))?;
                            by_note = ranked.chunks;
                            if ranked.note.is_some() {
                                note = ranked.note;
                            }
                        }
                    }
                }
                Err(err) => note = Some(format!("the query was not embedded ({err}); words only")),
            }
        }
    } else {
        let scoped: Vec<String> = paths.keys().map(|b| (*b).to_owned()).collect();
        ix.set_current(scoped.iter())?;
        note = Some("no embedding model is set in Settings, so this matched words only".into());
    }
    let by_symbol = ix.by_symbol(&ask.query)?;
    let by_words = ix.by_words(&ask.query)?;
    let ranked = fuse(&[
        (&by_note, NOTE_WEIGHT),
        (&by_symbol, 3.0),
        (&by_words, 1.0),
        (&by_vector, 1.0),
    ]);
    let limit = ask
        .limit
        .and_then(|l| usize::try_from(l).ok())
        .unwrap_or(LIMIT_DEFAULT)
        .clamp(1, LIMIT_MAX);
    let about_tests = ask.query.to_lowercase().contains("test");
    let mut picked = Vec::new();
    for (id, score) in ranked.into_iter().take(RANKED) {
        let Some((blob, start, end, symbol, text)) = ix.row(id)? else {
            continue;
        };
        let Some(path) = paths.get(blob.as_str()) else {
            continue;
        };
        let score = if !about_tests && is_test(path) {
            score * TEST_WEIGHT
        } else {
            score
        };
        picked.push((id, score, (*path).to_owned(), start, end, symbol, text));
    }
    picked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    picked.truncate(limit);
    ix.set_current(files.values())?;
    let mut results = Vec::new();
    for (id, score, path, start, end, symbol, text) in picked {
        let mut calls = ix.calls_of(id)?;
        calls.truncate(HIT_CALLS);
        let called_by = match symbol.as_deref().and_then(short) {
            Some(name) => {
                let (ids, _) = ix.callers(name, NEIGHBOURS)?;
                places(&ix, &ids, &all)?.iter().map(label).collect()
            }
            None => Vec::new(),
        };
        let notes = notes_for(&ix, ask.repo.as_deref(), &path, symbol.as_deref())?;
        results.push(Hit {
            path,
            lines: format!("{start}-{end}"),
            symbol,
            score: (score * 1000.0).round() / 1000.0,
            text: shown(&text),
            calls,
            called_by,
            notes,
        });
    }
    if results.is_empty() && note.is_none() {
        note = Some(
            "nothing matched; an empty answer is not proof of absence, try other words or grep"
                .into(),
        );
    }
    Ok(Answer { results, note })
}

#[cfg(test)]
mod tests;
