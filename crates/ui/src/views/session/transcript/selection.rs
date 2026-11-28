use super::rows::{Laid, Row};

use crate::views::repo::diff;

pub(crate) type Caret = (usize, usize);

pub(crate) fn row_text(laid: &Laid, ix: usize) -> String {
    match laid.rows.get(ix) {
        Some(Row::Line { text, .. }) => text.clone(),
        Some(Row::Md { segs, .. }) => segs.iter().map(|s| s.text.as_str()).collect(),
        Some(
            Row::Fold { label, open, .. }
            | Row::Run { label, open, .. }
            | Row::Pass { label, open, .. },
        ) => {
            format!("{} {label}", if *open { "▾" } else { "▸" })
        }
        Some(Row::Diff(diff::Row::FileHeader { file, .. })) => {
            laid.diff_paths.get(*file).cloned().unwrap_or_default()
        }
        Some(Row::Diff(diff::Row::Line { line, .. })) => {
            laid.diff_lines.get(*line).cloned().unwrap_or_default()
        }
        Some(Row::Tool {
            name,
            summary,
            mark,
            open,
            ..
        }) => {
            let fold = if *open { "▾" } else { "▸" };
            if summary.is_empty() {
                format!("{fold} {name}  {mark}")
            } else {
                format!("{fold} {name}  {summary}  {mark}")
            }
        }
        Some(Row::Card(c)) => c.parts().join(" "),
        Some(Row::Diff(_) | Row::Gap) | None => String::new(),
    }
}

fn cont_lead(laid: &Laid, ix: usize) -> Option<usize> {
    match laid.rows.get(ix) {
        Some(Row::Line { cont: true, .. }) => Some(0),
        Some(Row::Md { cont, .. }) => *cont,
        _ => None,
    }
}

pub(crate) fn selected_text(laid: &Laid, a: Caret, b: Caret) -> String {
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    let mut out = String::new();
    for r in start.0..=end.0.min(laid.rows.len().saturating_sub(1)) {
        let chars: Vec<char> = row_text(laid, r).chars().collect();
        let mut from = if r == start.0 { start.1 } else { 0 };
        if r > start.0 {
            if let Some(lead) = cont_lead(laid, r) {
                from = lead;
            } else {
                let kept = out.trim_end_matches(' ').len();
                out.truncate(kept);
                out.push('\n');
            }
        }
        let whole = matches!(laid.rows.get(r), Some(Row::Diff(_)));
        if whole {
            from = 0;
        }
        let to = if r == end.0 && !whole {
            end.1
        } else {
            chars.len()
        };
        let to = to.min(chars.len());
        out.extend(chars.get(from.min(to)..to).unwrap_or_default());
    }
    out
}
