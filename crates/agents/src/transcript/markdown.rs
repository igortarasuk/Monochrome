#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Piece<'a> {
    Prose(&'a str),
    Inline {
        start: usize,
        text: &'a str,
    },
    Fence {
        info: &'a str,
        code: &'a str,
        closed: bool,
    },
}

pub(crate) fn pieces(text: &str) -> Vec<Piece<'_>> {
    let lines: Vec<(usize, &str)> = {
        let mut at = 0;
        text.split_inclusive('\n')
            .map(|l| {
                let start = at;
                at += l.len();
                (start, l)
            })
            .collect()
    };
    let mut out = Vec::new();
    let mut prose_from = 0;
    let mut i = 0;
    while i < lines.len() {
        let (start, line) = lines[i];
        let Some((marker, width, info)) = fence_open(line) else {
            i += 1;
            continue;
        };
        scan_inline(&text[prose_from..start], prose_from, &mut out);
        let code_from = start + line.len();
        let mut j = i + 1;
        while j < lines.len() && !fence_close(lines[j].1, marker, width) {
            j += 1;
        }
        let closed = j < lines.len();
        let code_to = if closed { lines[j].0 } else { text.len() };
        out.push(Piece::Fence {
            info,
            code: &text[code_from..code_to],
            closed,
        });
        prose_from = if closed {
            lines[j].0 + lines[j].1.len()
        } else {
            text.len()
        };
        i = j + 1;
    }
    scan_inline(&text[prose_from..], prose_from, &mut out);
    out
}

fn fence_open(line: &str) -> Option<(char, usize, &str)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let marker = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let width = t.chars().take_while(|&c| c == marker).count();
    if width < 3 {
        return None;
    }
    let info = t[width..].trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    Some((marker, width, info))
}

fn fence_close(line: &str, marker: char, width: usize) -> bool {
    let t = line.trim();
    t.len() >= width && t.chars().all(|c| c == marker)
}

fn scan_inline<'a>(seg: &'a str, base: usize, out: &mut Vec<Piece<'a>>) {
    let bytes = seg.as_bytes();
    let mut prose_from = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let open = run_len(bytes, i);
        let mut j = i + open;
        let mut close = None;
        while j < bytes.len() {
            if bytes[j] == b'\n' && blank_line_follows(&bytes[j + 1..]) {
                break;
            }
            if bytes[j] == b'`' {
                let n = run_len(bytes, j);
                if n == open {
                    close = Some(j);
                    break;
                }
                j += n;
            } else {
                j += 1;
            }
        }
        let Some(close) = close else {
            i += open;
            continue;
        };
        if prose_from < i {
            out.push(Piece::Prose(&seg[prose_from..i]));
        }
        out.push(Piece::Inline {
            start: base + i + open,
            text: &seg[i + open..close],
        });
        prose_from = close + open;
        i = prose_from;
    }
    if prose_from < seg.len() {
        out.push(Piece::Prose(&seg[prose_from..]));
    }
}

fn blank_line_follows(rest: &[u8]) -> bool {
    let after = rest
        .iter()
        .skip_while(|&&b| matches!(b, b' ' | b'\t' | b'\r'));
    after.clone().next() == Some(&b'\n')
}

fn run_len(bytes: &[u8], at: usize) -> usize {
    bytes[at..].iter().take_while(|&&b| b == b'`').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_only_is_one_piece() {
        assert_eq!(pieces("plain text"), vec![Piece::Prose("plain text")]);
        assert!(pieces("").is_empty());
    }

    #[test]
    fn inline_span_reports_offset_and_text() {
        let got = pieces("a `b c` d");
        assert_eq!(
            got,
            vec![
                Piece::Prose("a "),
                Piece::Inline {
                    start: 3,
                    text: "b c"
                },
                Piece::Prose(" d"),
            ]
        );
    }

    #[test]
    fn double_backtick_span_may_hold_a_single_tick() {
        let got = pieces("x ``a`b`` y");
        assert!(got.contains(&Piece::Inline {
            start: 4,
            text: "a`b"
        }));
    }

    #[test]
    fn unmatched_backtick_stays_prose() {
        assert_eq!(pieces("a ` b"), vec![Piece::Prose("a ` b")]);
    }

    #[test]
    fn fence_closed_and_open() {
        let got = pieces("x\n```sh\nls\n```\ny");
        assert_eq!(
            got,
            vec![
                Piece::Prose("x\n"),
                Piece::Fence {
                    info: "sh",
                    code: "ls\n",
                    closed: true
                },
                Piece::Prose("y"),
            ]
        );
        let open = pieces("```\nls\nmore");
        assert_eq!(
            open,
            vec![Piece::Fence {
                info: "",
                code: "ls\nmore",
                closed: false
            }]
        );
    }

    #[test]
    fn tilde_fence_needs_a_matching_closer() {
        let got = pieces("~~~\n```\n~~~\n");
        assert_eq!(
            got,
            vec![Piece::Fence {
                info: "",
                code: "```\n",
                closed: true
            }]
        );
    }

    #[test]
    fn one_line_triple_tick_is_inline_not_a_fence() {
        let got = pieces("```a```\n");
        assert!(matches!(got[0], Piece::Inline { text: "a", .. }));
    }

    #[test]
    fn stray_backtick_cannot_span_a_blank_line() {
        let got = pieces("a ` b\n\nReady?`");
        assert!(got.iter().all(|p| matches!(p, Piece::Prose(_))));
        let same_paragraph = pieces("a ` b\nc ` d");
        assert!(
            same_paragraph
                .iter()
                .any(|p| matches!(p, Piece::Inline { .. }))
        );
        assert!(!blank_line_follows(b"x\n"));
        assert!(blank_line_follows(b" \t\r\nx"));
        assert!(!blank_line_follows(b""));
    }

    #[test]
    fn four_space_indent_is_not_a_fence() {
        assert_eq!(fence_open("   ```sh"), Some(('`', 3, "sh")));
        assert_eq!(fence_open("    ```sh"), None);
        assert_eq!(fence_open("\t```"), None);
    }

    #[test]
    fn fence_helpers() {
        assert_eq!(fence_open("```rust"), Some(('`', 3, "rust")));
        assert_eq!(fence_open("``x"), None);
        assert_eq!(fence_open("plain"), None);
        assert!(fence_close("````\n", '`', 3));
        assert!(!fence_close("```x", '`', 3));
        assert!(!fence_close("``", '`', 3));
        assert_eq!(run_len(b"a``b", 1), 2);
    }
}
