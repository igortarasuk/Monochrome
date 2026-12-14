use mono_core::memory::Kind;

use super::md::{Pill, Seg};
use super::prose::Fit;
use super::{Row, Tone};
use crate::theme::{self, Look};
use crate::views::memory::pass;
use crate::views::memory::view::kind_tone;

fn wrapped(segs: &[Seg], cols: usize, fit: Option<&Fit>, tone: Tone) -> Vec<Row> {
    let lines = match fit {
        Some(f) => super::md::wrap_fit(segs, f, f.px(cols)),
        None => super::md::wrap_segs(segs, cols),
    };
    lines
        .into_iter()
        .map(|(segs, cont)| Row::Md {
            segs,
            tone,
            code: false,
            cont: cont.then_some(0),
        })
        .collect()
}

pub(super) fn pass_line(line: &pass::Line, cols: usize, fit: Option<&Fit>) -> Vec<Row> {
    let sign = match line.sign {
        '+' => theme::ADDED,
        '−' => theme::REMOVED,
        _ => theme::MODIFIED,
    };
    let mut segs = vec![
        Seg {
            text: format!("  {} ", line.sign),
            color: Some(sign),
            ..Seg::default()
        },
        Seg {
            text: line.kind.as_str().to_owned(),
            color: Some(kind_tone(Look::DEFAULT, line.kind)),
            pill: Some(Pill::Kind(kind_tone(Look::DEFAULT, line.kind))),
            ..Seg::default()
        },
        Seg {
            text: " ".into(),
            ..Seg::default()
        },
    ];
    for w in &line.words {
        segs.push(match w {
            pass::Word::Same(t) => Seg {
                text: format!("{t} "),
                ..Seg::default()
            },
            pass::Word::Del(t) => Seg {
                text: format!("{t} "),
                color: Some(theme::REMOVED),
                strike: true,
                ..Seg::default()
            },
            pass::Word::Ins(t) => Seg {
                text: format!("{t} "),
                color: Some(theme::ADDED),
                ..Seg::default()
            },
        });
    }
    wrapped(&segs, cols, fit, Tone::Plain)
}

pub(super) const SOURCE: &str = "agent · note_write";
pub(super) const WRITING: &str = "writing…";

pub(crate) struct NoteCard {
    pub(super) rows: Vec<Row>,
    pub(super) tone: u32,
}

pub(super) fn card(
    input: &str,
    result: Option<&(String, bool)>,
    cols: usize,
    fit: Option<&Fit>,
) -> NoteCard {
    let v: serde_json::Value = serde_json::from_str(input).unwrap_or_default();
    let word = v["kind"].as_str().unwrap_or("note");
    let tone = Kind::parse(word).map_or(theme::TEXT_MUTED, |k| kind_tone(Look::DEFAULT, k));
    let state = match result {
        None => Seg {
            text: format!("  {WRITING}"),
            color: Some(theme::TEXT_FAINT),
            ..Seg::default()
        },
        Some((_, false)) => Seg::default(),
        Some((why, true)) => Seg {
            text: format!("  ✗ {}", super::cut(&super::one_line(why), cols / 2)),
            color: Some(theme::ERROR),
            ..Seg::default()
        },
    };
    let head = vec![
        Seg {
            text: word.to_owned(),
            color: Some(tone),
            pill: Some(Pill::Kind(tone)),
            ..Seg::default()
        },
        Seg {
            text: format!("  {SOURCE}"),
            color: Some(theme::TEXT_FAINT),
            mono: true,
            ..Seg::default()
        },
        state,
    ];
    let mut rows = vec![Row::Md {
        segs: head.into_iter().filter(|s| !s.text.is_empty()).collect(),
        tone: Tone::Plain,
        code: false,
        cont: None,
    }];
    let text = Seg {
        text: v["text"].as_str().unwrap_or_default().trim().to_owned(),
        color: Some(theme::TEXT_STRONG),
        ..Seg::default()
    };
    rows.extend(wrapped(&[text], cols, fit, Tone::Plain));
    let files: Vec<&str> = v["paths"]
        .as_array()
        .map(|a| a.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    if !files.is_empty() {
        let mut segs = Vec::new();
        for (ix, path) in files.iter().enumerate() {
            if ix > 0 {
                segs.push(Seg {
                    text: " ".into(),
                    mono: true,
                    ..Seg::default()
                });
            }
            let name = path.rsplit('/').next().unwrap_or(path);
            segs.push(Seg {
                text: name.to_owned(),
                color: Some(theme::TEXT_MUTED),
                pill: Some(Pill::File),
                ..Seg::default()
            });
        }
        rows.extend(wrapped(&segs, cols, fit, Tone::Muted));
    }
    NoteCard { rows, tone }
}
