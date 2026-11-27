use encoding_rs::Encoding as Legacy;
use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding {
    Utf8 { bom: bool },
    Utf16 { little: bool, bom: bool },
    Legacy(&'static Legacy),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineEnding {
    pub(crate) crlf: bool,
    pub(crate) mixed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indent {
    Spaces(u8),
    Tabs,
}

impl Indent {
    pub(crate) fn unit(self) -> String {
        match self {
            Indent::Spaces(n) => " ".repeat(usize::from(n)),
            Indent::Tabs => "\t".into(),
        }
    }

    pub fn columns(self) -> usize {
        match self {
            Indent::Spaces(n) => usize::from(n.max(1)),
            Indent::Tabs => super::layout::TAB_WIDTH,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Format {
    pub encoding: Encoding,
    pub eol: LineEnding,
    pub lossless: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub text: String,
    pub encoding: Encoding,
    pub eol: LineEnding,
    pub lossless: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LoadError {
    #[error("binary file: not shown")]
    Binary,
    #[error("not a regular file")]
    NotRegular,
    #[error("{0}")]
    Io(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryKind {
    Elf,
    MachO,
    Pe,
    Wasm,
    Png,
    Jpeg,
    Gif,
    Pdf,
    Zip,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
    SevenZip,
    Sqlite,
    Other,
}

impl BinaryKind {
    pub fn name(self) -> &'static str {
        match self {
            BinaryKind::Elf => "ELF executable",
            BinaryKind::MachO => "Mach-O executable",
            BinaryKind::Pe => "Windows executable",
            BinaryKind::Wasm => "WebAssembly module",
            BinaryKind::Png => "PNG image",
            BinaryKind::Jpeg => "JPEG image",
            BinaryKind::Gif => "GIF image",
            BinaryKind::Pdf => "PDF document",
            BinaryKind::Zip => "ZIP archive",
            BinaryKind::Gzip => "gzip archive",
            BinaryKind::Xz => "xz archive",
            BinaryKind::Zstd => "zstd archive",
            BinaryKind::Bzip2 => "bzip2 archive",
            BinaryKind::SevenZip => "7-Zip archive",
            BinaryKind::Sqlite => "SQLite database",
            BinaryKind::Other => "binary data",
        }
    }
}

const MAGIC: &[(&[u8], BinaryKind, bool)] = &[
    (b"\x7fELF", BinaryKind::Elf, true),
    (b"\xfe\xed\xfa\xce", BinaryKind::MachO, true),
    (b"\xfe\xed\xfa\xcf", BinaryKind::MachO, true),
    (b"\xce\xfa\xed\xfe", BinaryKind::MachO, true),
    (b"\xcf\xfa\xed\xfe", BinaryKind::MachO, true),
    (b"\0asm", BinaryKind::Wasm, true),
    (b"\x89PNG\r\n\x1a\n", BinaryKind::Png, true),
    (b"\xff\xd8\xff", BinaryKind::Jpeg, true),
    (b"PK\x03\x04", BinaryKind::Zip, true),
    (b"PK\x05\x06", BinaryKind::Zip, true),
    (b"\x1f\x8b", BinaryKind::Gzip, true),
    (b"\xfd7zXZ\0", BinaryKind::Xz, true),
    (b"\x28\xb5\x2f\xfd", BinaryKind::Zstd, true),
    (b"7z\xbc\xaf\x27\x1c", BinaryKind::SevenZip, true),
    (b"SQLite format 3\0", BinaryKind::Sqlite, true),
    (b"GIF87a", BinaryKind::Gif, false),
    (b"GIF89a", BinaryKind::Gif, false),
    (b"%PDF-", BinaryKind::Pdf, false),
    (b"BZh", BinaryKind::Bzip2, false),
    (b"MZ", BinaryKind::Pe, false),
];

fn magic(bytes: &[u8]) -> Option<(BinaryKind, bool)> {
    MAGIC
        .iter()
        .find(|(m, _, _)| bytes.starts_with(m))
        .map(|(_, k, strong)| (*k, *strong))
}

fn sniff_utf16(bytes: &[u8], last: bool) -> Option<bool> {
    if bytes.len() < 2 || (last && !bytes.len().is_multiple_of(2)) {
        return None;
    }
    let sample = &bytes[..bytes.len().min(4096)];
    let pairs = sample.len() / 2;
    let even = sample.iter().step_by(2).filter(|b| **b == 0).count();
    let odd = sample
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|b| **b == 0)
        .count();
    let little = if odd * 10 >= pairs * 3 && even * 20 < pairs {
        true
    } else if even * 10 >= pairs * 3 && odd * 20 < pairs {
        false
    } else {
        return None;
    };
    let text = decode_utf16(bytes, little, last)?;
    let plain = text
        .chars()
        .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r' | '\u{c}'));
    plain.then_some(little)
}

fn decode_utf16(bytes: &[u8], little: bool, last: bool) -> Option<String> {
    let mut units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            if little {
                u16::from_le_bytes(*p)
            } else {
                u16::from_be_bytes(*p)
            }
        })
        .collect();
    if !last && units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
        units.pop();
    }
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

fn utf8_prefix(bytes: &[u8], last: bool) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(e) => !last && e.error_len().is_none(),
    }
}

pub(crate) fn guess_legacy(bytes: &[u8]) -> &'static Legacy {
    let high = |b: &u8| *b >= 0x80;
    let total = bytes.iter().filter(|b| high(b)).count();
    let paired = bytes
        .windows(2)
        .filter(|w| high(&w[0]) && high(&w[1]))
        .count();
    if total > 0 && paired * 2 >= total {
        encoding_rs::WINDOWS_1251
    } else {
        encoding_rs::WINDOWS_1252
    }
}

pub(crate) enum Sniffed {
    Binary(BinaryKind),
    Text(Stream),
}

pub(crate) fn sniff(first: &[u8], last: bool) -> Sniffed {
    let named = magic(first);
    if let Some((kind, true)) = named {
        return Sniffed::Binary(kind);
    }
    let text = |encoding, skip, strict| Sniffed::Text(Stream::new(encoding, skip, strict));
    if first.starts_with(b"\xEF\xBB\xBF") {
        text(Encoding::Utf8 { bom: true }, 3, false)
    } else if let Some(little) = match first {
        [0xFF, 0xFE, ..] => Some(true),
        [0xFE, 0xFF, ..] => Some(false),
        _ => None,
    } {
        text(Encoding::Utf16 { little, bom: true }, 2, false)
    } else if utf8_prefix(first, last) && !first.contains(&0) {
        text(Encoding::Utf8 { bom: false }, 0, true)
    } else if let Some(little) = sniff_utf16(first, last) {
        text(Encoding::Utf16 { little, bom: false }, 0, true)
    } else if first.contains(&0) {
        Sniffed::Binary(named.map_or(BinaryKind::Other, |(k, _)| k))
    } else {
        Sniffed::Text(Stream::legacy(guess_legacy(first)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Snag {
    Binary,
    NotUtf8,
}

pub(crate) struct Stream {
    encoding: Encoding,
    decoder: encoding_rs::Decoder,
    strict: bool,
    skip: usize,
    cr: bool,
    crlf: u64,
    lf: u64,
    lossless: bool,
}

impl Stream {
    fn new(encoding: Encoding, skip: usize, strict: bool) -> Self {
        let codec = match encoding {
            Encoding::Utf8 { .. } => encoding_rs::UTF_8,
            Encoding::Utf16 { little: true, .. } => encoding_rs::UTF_16LE,
            Encoding::Utf16 { little: false, .. } => encoding_rs::UTF_16BE,
            Encoding::Legacy(l) => l,
        };
        Self {
            encoding,
            decoder: codec.new_decoder_without_bom_handling(),
            strict,
            skip,
            cr: false,
            crlf: 0,
            lf: 0,
            lossless: true,
        }
    }

    pub(crate) fn legacy(legacy: &'static Legacy) -> Self {
        Self::new(Encoding::Legacy(legacy), 0, false)
    }

    pub(crate) fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub(crate) fn feed(&mut self, bytes: &[u8], last: bool) -> Result<String, Snag> {
        let skip = self.skip.min(bytes.len());
        self.skip -= skip;
        let src = &bytes[skip..];
        let mut raw = String::new();
        let mut at = 0;
        loop {
            let rest = &src[at..];
            let (done, read) = if self.strict {
                let need = self
                    .decoder
                    .max_utf8_buffer_length_without_replacement(rest.len());
                raw.reserve(need.unwrap_or(rest.len() * 3 + 16));
                let (r, read) = self
                    .decoder
                    .decode_to_string_without_replacement(rest, &mut raw, last);
                match r {
                    encoding_rs::DecoderResult::InputEmpty => (true, read),
                    encoding_rs::DecoderResult::OutputFull => (false, read),
                    encoding_rs::DecoderResult::Malformed(..) => {
                        return Err(match self.encoding {
                            Encoding::Utf8 { .. } => Snag::NotUtf8,
                            _ => Snag::Binary,
                        });
                    }
                }
            } else {
                let need = self.decoder.max_utf8_buffer_length(rest.len());
                raw.reserve(need.unwrap_or(rest.len() * 3 + 16));
                let (r, read, replaced) = self.decoder.decode_to_string(rest, &mut raw, last);
                self.lossless &= !replaced;
                (r == encoding_rs::CoderResult::InputEmpty, read)
            };
            at += read;
            if done {
                break;
            }
        }
        if let Encoding::Legacy(l) = self.encoding {
            let (back, _, failed) = l.encode(&raw);
            self.lossless &= !failed && *back == *src;
        }
        let nul_is_binary = matches!(
            self.encoding,
            Encoding::Utf8 { bom: false } | Encoding::Legacy(_)
        );
        if nul_is_binary && raw.contains('\0') {
            return Err(Snag::Binary);
        }
        Ok(self.lines(raw, last))
    }

    fn lines(&mut self, raw: String, last: bool) -> String {
        let mut text = if std::mem::take(&mut self.cr) {
            let mut t = String::with_capacity(raw.len() + 1);
            t.push('\r');
            t.push_str(&raw);
            t
        } else {
            raw
        };
        if !last && text.ends_with('\r') {
            text.pop();
            self.cr = true;
        }
        let crlf = text.matches("\r\n").count();
        let lf = text.matches('\n').count() - crlf;
        self.crlf += crlf as u64;
        self.lf += lf as u64;
        if crlf > 0 {
            text = text.replace("\r\n", "\n");
        }
        text
    }

    pub(crate) fn format(&self) -> Format {
        Format {
            encoding: self.encoding,
            eol: LineEnding {
                crlf: self.crlf > self.lf,
                mixed: self.crlf > 0 && self.lf > 0,
            },
            lossless: self.lossless,
        }
    }
}

pub(crate) fn decode(bytes: &[u8]) -> Result<Decoded, LoadError> {
    let Sniffed::Text(mut s) = sniff(bytes, true) else {
        return Err(LoadError::Binary);
    };
    let text = s.feed(bytes, true).map_err(|_| LoadError::Binary)?;
    let f = s.format();
    Ok(Decoded {
        text,
        encoding: f.encoding,
        eol: f.eol,
        lossless: f.lossless,
    })
}

pub fn base_text(bytes: &[u8]) -> Option<String> {
    decode(bytes).ok().map(|d| d.text)
}

pub(crate) fn unencodable(text: &Rope, encoding: Encoding) -> Option<String> {
    let Encoding::Legacy(legacy) = encoding else {
        return None;
    };
    let bad = text
        .chunks()
        .find(|c| legacy.encode(c).2)?
        .chars()
        .find(|c| legacy.encode(&c.to_string()).2)?;
    Some(format!("{bad:?} cannot be written in {}", legacy.name()))
}

pub(crate) fn encode_to(
    text: &Rope,
    encoding: Encoding,
    eol: LineEnding,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    match encoding {
        Encoding::Utf8 { bom: true } => out.write_all(b"\xEF\xBB\xBF")?,
        Encoding::Utf16 { little, bom: true } => out.write_all(&if little {
            0xFEFF_u16.to_le_bytes()
        } else {
            0xFEFF_u16.to_be_bytes()
        })?,
        _ => {}
    }
    let mut units = Vec::new();
    for chunk in text.chunks() {
        let s = if eol.crlf {
            std::borrow::Cow::Owned(chunk.replace('\n', "\r\n"))
        } else {
            std::borrow::Cow::Borrowed(chunk)
        };
        match encoding {
            Encoding::Utf8 { .. } => out.write_all(s.as_bytes())?,
            Encoding::Utf16 { little, .. } => {
                units.clear();
                for u in s.encode_utf16() {
                    units.extend_from_slice(&if little {
                        u.to_le_bytes()
                    } else {
                        u.to_be_bytes()
                    });
                }
                out.write_all(&units)?;
            }
            Encoding::Legacy(legacy) => {
                let (bytes, _, failed) = legacy.encode(&s);
                if failed {
                    return Err(std::io::Error::other(format!(
                        "cannot be written in {}",
                        legacy.name()
                    )));
                }
                out.write_all(&bytes)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn encode(text: &Rope, encoding: Encoding, eol: LineEnding) -> Result<Vec<u8>, String> {
    if let Some(why) = unencodable(text, encoding) {
        return Err(why);
    }
    let mut out = Vec::new();
    encode_to(text, encoding, eol, &mut out).map_err(crate::err::text)?;
    Ok(out)
}

pub(crate) fn detect_indent(text: &Rope) -> Indent {
    let (mut tabs, mut spaces) = (0usize, 0usize);
    let mut steps = [0usize; 9];
    let mut prev = 0usize;
    for line in text.lines().take(10_000) {
        let mut chars = line.chars().peekable();
        match chars.peek() {
            Some('\t') => {
                tabs += 1;
                continue;
            }
            Some(' ') => spaces += 1,
            _ => {}
        }
        let width = line.chars().take_while(|c| *c == ' ').count();
        let blank = line.chars().all(char::is_whitespace);
        if blank {
            continue;
        }
        let step = width.abs_diff(prev);
        if step > 0 && step < steps.len() {
            steps[step] += 1;
        }
        prev = width;
    }
    if tabs > spaces {
        return Indent::Tabs;
    }
    let best = [2usize, 4, 8]
        .into_iter()
        .filter(|s| steps[*s] > 0)
        .max_by_key(|s| (steps[*s], *s == 4));
    #[allow(clippy::cast_possible_truncation, reason = "the step is 2, 4 or 8")]
    best.map_or(Indent::Spaces(4), |s| Indent::Spaces(s as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(bytes: &[u8]) -> Decoded {
        let d = decode(bytes).unwrap();
        let again = encode(&Rope::from_str(&d.text), d.encoding, d.eol).unwrap();
        assert_eq!(again, bytes, "{:?}", d.encoding);
        d
    }

    #[test]
    fn encodings_round_trip_byte_for_byte() {
        let utf8 = round_trip("fn main() {}\nřäďóķ\n".as_bytes());
        assert_eq!(utf8.encoding, Encoding::Utf8 { bom: false });
        assert!(utf8.lossless);

        let bom = round_trip("\u{feff}a\n§\n".as_bytes());
        assert_eq!(bom.encoding, Encoding::Utf8 { bom: true });
        assert_eq!(bom.text, "a\n§\n");

        let mut le = vec![0xFF, 0xFE];
        le.extend("hi\nðřýŵíť\n".encode_utf16().flat_map(u16::to_le_bytes));
        let le = round_trip(&le);
        assert_eq!(
            le.encoding,
            Encoding::Utf16 {
                little: true,
                bom: true
            }
        );
        assert_eq!(le.text, "hi\nðřýŵíť\n");

        let mut be = vec![0xFE, 0xFF];
        be.extend("x\n".encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(
            round_trip(&be).encoding,
            Encoding::Utf16 {
                little: false,
                bom: true
            }
        );

        let (cp1251, _, _) = encoding_rs::WINDOWS_1251.encode("// «±» №§ ©®\nlet x = 1;\n");
        let legacy = round_trip(&cp1251);
        assert_eq!(legacy.encoding, Encoding::Legacy(encoding_rs::WINDOWS_1251));
        assert_eq!(legacy.text, "// «±» №§ ©®\nlet x = 1;\n");
        assert!(legacy.lossless);

        let (cp1252, _, _) = encoding_rs::WINDOWS_1252.encode("café au lait\n");
        let western = round_trip(&cp1252);
        assert_eq!(
            western.encoding,
            Encoding::Legacy(encoding_rs::WINDOWS_1252)
        );
        assert_eq!(western.text, "café au lait\n");

        let crlf = round_trip(b"a\r\nb\r\n");
        assert_eq!(crlf.text, "a\nb\n");
        assert_eq!(
            crlf.eol,
            LineEnding {
                crlf: true,
                mixed: false
            }
        );
        assert!(crlf.lossless);
        let none = round_trip(b"no newline");
        assert_eq!(none.text, "no newline");
        round_trip(b"");
    }

    #[test]
    fn utf16_without_a_bom_is_recognised_by_its_zero_bytes() {
        let le: Vec<u8> = "plain ascii text\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let d = round_trip(&le);
        assert_eq!(
            d.encoding,
            Encoding::Utf16 {
                little: true,
                bom: false
            }
        );
        let be: Vec<u8> = "plain ascii text\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(
            round_trip(&be).encoding,
            Encoding::Utf16 {
                little: false,
                bom: false
            }
        );
        assert_eq!(sniff_utf16(b"abc", true), None);
        assert_eq!(sniff_utf16(b"ab\0\0\0\0cd", true), None);
        assert_eq!(sniff_utf16(b"", true), None);
        assert_eq!(sniff_utf16(&[b'a', 0, 0x00, 0xD8], true), None);
        assert_eq!(sniff_utf16(&[0, 1, 0, 2], true), None);
    }

    #[test]
    fn the_head_side_decodes_like_the_buffer() {
        assert_eq!(base_text(b"a\r\nb\r\n").as_deref(), Some("a\nb\n"));
        let (cp, _, _) = encoding_rs::WINDOWS_1251.encode("«»\n");
        assert_eq!(base_text(&cp).as_deref(), Some("«»\n"));
        assert_eq!(base_text(b"\0\x01\x02"), None);
    }

    #[test]
    fn mixed_line_endings_take_the_majority_and_remember() {
        let d = decode(b"a\r\nb\r\nc\n").unwrap();
        assert_eq!(d.text, "a\nb\nc\n");
        assert_eq!(
            d.eol,
            LineEnding {
                crlf: true,
                mixed: true
            }
        );
        let d = decode(b"a\nb\r\n").unwrap();
        assert_eq!(
            d.eol,
            LineEnding {
                crlf: false,
                mixed: true
            }
        );
        assert_eq!(decode(b"a\rb\n").unwrap().text, "a\rb\n");
    }

    #[test]
    fn binary_and_broken_bytes_are_never_silently_lossy() {
        assert_eq!(decode(b"ELF\0\x01\x02\xff"), Err(LoadError::Binary));
        assert_eq!(decode(b"a\0b"), Err(LoadError::Binary));
        let broken = decode(b"\xEF\xBB\xBFa\xFFb").unwrap();
        assert!(!broken.lossless);
        assert_eq!(broken.encoding, Encoding::Utf8 { bom: true });
        let odd = decode(&[0xFF, 0xFE, b'a', 0, b'b']).unwrap();
        assert!(!odd.lossless);
        let all: Vec<u8> = (0x80..=0xFF).collect();
        let kept = round_trip(&all);
        assert_eq!(kept.encoding, Encoding::Legacy(encoding_rs::WINDOWS_1251));
        assert!(kept.lossless);
    }

    #[test]
    fn an_encode_that_cannot_hold_a_character_is_an_error() {
        let err = encode(
            &Rope::from_str("a 日本"),
            Encoding::Legacy(encoding_rs::WINDOWS_1251),
            LineEnding {
                crlf: false,
                mixed: false,
            },
        )
        .unwrap_err();
        assert!(
            err.contains("'日'") && err.contains("windows-1251"),
            "{err}"
        );
    }

    #[test]
    fn signatures_name_binaries_and_only_strong_ones_decide() {
        assert_eq!(magic(b"\x7fELF\x02"), Some((BinaryKind::Elf, true)));
        assert_eq!(magic(b"MZ\x90"), Some((BinaryKind::Pe, false)));
        assert_eq!(magic(b"fn main"), None);
        assert!(matches!(
            sniff(b"SQLite format 3\0", true),
            Sniffed::Binary(BinaryKind::Sqlite)
        ));
        assert!(matches!(sniff(b"MZ text", true), Sniffed::Text(_)));
        assert!(matches!(
            sniff(b"MZ\0\x01", true),
            Sniffed::Binary(BinaryKind::Pe)
        ));
        let names: std::collections::HashSet<_> = MAGIC
            .iter()
            .map(|(_, k, _)| k.name())
            .chain([BinaryKind::Other.name()])
            .collect();
        assert_eq!(names.len(), 16, "every kind has its own name");
    }

    #[test]
    fn a_first_chunk_may_end_inside_a_character() {
        let cut = &"ab\u{017e}".as_bytes()[..3];
        assert!(utf8_prefix(cut, false), "the rest is in the next chunk");
        assert!(!utf8_prefix(cut, true), "the file ends there: broken");
        assert!(!utf8_prefix(b"a\xFFb", false));
        let pair: Vec<u8> = "a😀".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let cut = &pair[..4];
        assert_eq!(decode_utf16(cut, true, false).as_deref(), Some("a"));
        assert_eq!(decode_utf16(cut, true, true), None);
        assert_eq!(decode_utf16(&pair, true, true).as_deref(), Some("a😀"));
    }

    #[test]
    fn a_stream_reports_its_encoding_and_final_format() {
        let Sniffed::Text(mut s) = sniff(b"a\r\n", false) else {
            panic!("text");
        };
        assert_eq!(s.encoding(), Encoding::Utf8 { bom: false });
        assert_eq!(s.feed(b"a\r", false).unwrap(), "a", "the CR waits");
        assert_eq!(s.feed(b"\nb\n", true).unwrap(), "\nb\n");
        let f = s.format();
        assert_eq!(
            f.eol,
            LineEnding {
                crlf: false,
                mixed: true
            }
        );
        assert!(f.lossless);
        let Sniffed::Text(mut s) = sniff(b"abc", false) else {
            panic!("text");
        };
        assert_eq!(s.feed(b"\xFF\xFE", true), Err(Snag::NotUtf8));
        let mut s = Stream::legacy(encoding_rs::WINDOWS_1252);
        assert_eq!(s.feed(b"a\0", true), Err(Snag::Binary));
    }

    #[test]
    fn writing_streams_and_names_what_cannot_be_written() {
        let text = Rope::from_str("a\n§\n");
        let crlf = LineEnding {
            crlf: true,
            mixed: false,
        };
        let utf16 = Encoding::Utf16 {
            little: false,
            bom: true,
        };
        let mut out = Vec::new();
        encode_to(&text, utf16, crlf, &mut out).unwrap();
        let want: Vec<u8> = "\u{feff}a\r\n§\r\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(out, want);
        let cp = Encoding::Legacy(encoding_rs::WINDOWS_1251);
        assert_eq!(unencodable(&text, cp), None);
        assert_eq!(unencodable(&text, Encoding::Utf8 { bom: false }), None);
        let wide = Rope::from_str("ok 日");
        assert_eq!(
            unencodable(&wide, cp).as_deref(),
            Some("'日' cannot be written in windows-1251")
        );
        assert!(encode_to(&wide, cp, crlf, &mut Vec::new()).is_err());
    }

    #[test]
    fn indent_is_detected_from_content() {
        let cases: &[(&str, Indent)] = &[
            (
                "fn a() {\n    x;\n    if y {\n        z;\n    }\n}\n",
                Indent::Spaces(4),
            ),
            ("a:\n  b:\n    c: 1\n  d: 2\n", Indent::Spaces(2)),
            (
                "func a() {\n\tx()\n\tif y {\n\t\tz()\n\t}\n}\n",
                Indent::Tabs,
            ),
            ("x\n        deep\n", Indent::Spaces(8)),
            ("no indent at all\n", Indent::Spaces(4)),
            ("", Indent::Spaces(4)),
            ("a\n  b\n\n  c\n    d\n", Indent::Spaces(2)),
        ];
        for (text, want) in cases {
            assert_eq!(detect_indent(&Rope::from_str(text)), *want, "{text:?}");
        }
        assert_eq!(Indent::Spaces(2).unit(), "  ");
        assert_eq!(Indent::Tabs.unit(), "\t");
        assert_eq!(Indent::Spaces(4).columns(), 4);
        assert_eq!(Indent::Tabs.columns(), crate::editor::layout::TAB_WIDTH);
    }
}
