use std::fmt::Write as _;

use super::*;
use crate::editor::file::DiskStamp;
use crate::editor::model::{Command, EditorModel, Opened, Taken};
use crate::editor::text::{LineEnding, decode};
use crate::settings::TrailingNewline;

fn file(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn load(path: &Path, chunk: usize) -> (EditorModel, Vec<Progress>) {
    let Opened::Text { model, mut rest } = EditorModel::open_with(path, "a.txt", chunk).unwrap()
    else {
        panic!("binary");
    };
    let mut m = *model;
    let mut seen = Vec::new();
    while let Some(l) = rest.take() {
        let (piece, more) = l.next();
        rest = more;
        match m.take_piece(piece) {
            Taken::Loading(p) => seen.push(p),
            Taken::Done => {}
            other => panic!("{other:?}"),
        }
    }
    (m, seen)
}

#[test]
fn the_first_chunk_is_the_first_screen_and_the_rest_streams() {
    let text = (0..200).fold(String::new(), |mut s, i| {
        let _ = writeln!(s, "acme line {i}");
        s
    });
    let (_d, path) = file(text.as_bytes());
    let Opened::Text { model, rest } = EditorModel::open_with(&path, "a.txt", 64).unwrap() else {
        panic!("binary");
    };
    let mut m = *model;
    let mut rest = rest.expect("more than one chunk");
    assert_eq!(m.doc().text().line(0).to_string(), "acme line 0\n");
    assert!(m.doc().text().len_bytes() <= 64, "one chunk, no more");
    assert_eq!(m.loading(), Some(rest.progress()));
    assert_eq!(rest.progress().size, text.len() as u64);
    assert!(m.read_only());
    assert!(!m.command(Command::Type("x".into())));
    assert_eq!(
        m.save_job(TrailingNewline::Keep).err().as_deref(),
        Some("the file is still loading")
    );
    assert!(m.parse_job(0..10).is_none());
    assert!(m.minimap_job().is_none());
    m.set_base(1, Some(String::new()));
    assert!(m.hunk_job().is_none());
    let check = m.check_job(1, false).run(&path);
    assert_eq!(m.checked(check), crate::editor::CheckEnd::Done);
    let reload = m.check_job(1, true).run(&path);
    assert_eq!(
        m.checked(reload),
        crate::editor::CheckEnd::Refused("the file is still loading".into())
    );
    assert!(format!("{rest:?}").contains("Loader"));
    let mut last = 0.0;
    loop {
        let (piece, more) = rest.next();
        let is_last = piece.is_last();
        match m.take_piece(piece) {
            Taken::Loading(p) => {
                assert!(p.fraction() >= last);
                last = p.fraction();
            }
            Taken::Done => break,
            other => panic!("{other:?}"),
        }
        assert!(!is_last);
        rest = more.unwrap();
    }
    assert_eq!(m.doc().text().to_string(), text);
    assert_eq!(m.loading(), None);
    assert!(!m.read_only() && !m.is_dirty());
    assert_eq!(m.format_and_disk().1, Some(DiskStamp::of(text.as_bytes())));
    assert!(m.parse_job(0..10).is_some(), "folds after the load");
    m.go_to_line(usize::MAX);
    assert!(m.command(Command::Type("end".into())));
    assert!(m.doc().text().to_string().ends_with("acme line 199\nend"));
}

#[test]
fn a_file_past_the_old_eight_mebibyte_cap_opens() {
    let line = "acme widget line of text\n";
    let text = line.repeat(9 * 1024 * 1024 / line.len() + 1);
    let (_d, path) = file(text.as_bytes());
    let m = EditorModel::load(&path, "big.txt").unwrap();
    assert_eq!(m.doc().text().len_bytes(), text.len());
    assert!(!m.read_only());
}

#[test]
fn chunks_split_anywhere_decode_like_the_whole_file() {
    let mut le = vec![0xFF, 0xFE];
    le.extend(
        "hi\r\nðřýŵíť 😀\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    let be: Vec<u8> = "plain ascii text\nand more\n"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let (cp1251, _, _) = encoding_rs::WINDOWS_1251.encode("// «±» №§ ©®\r\nlet x = 1;\r\n");
    let cases: Vec<Vec<u8>> = vec![
        "řäďóķ 😀\r\nďŵá\r\nťřý".as_bytes().to_vec(),
        "\u{feff}a\nþ\n".as_bytes().to_vec(),
        le,
        be,
        cp1251.into_owned(),
        b"a\r\nb\nc\r\n".to_vec(),
        b"lone\r\rcr\r".to_vec(),
        b"\xEF\xBB\xBFa\xFFb".to_vec(),
        Vec::new(),
    ];
    for bytes in cases {
        let bytes = if bytes.starts_with(b"\xEF\xBB\xBF") || bytes.starts_with(&[0xFF, 0xFE]) {
            let (bom, body) = bytes.split_at(if bytes[0] == 0xFF { 2 } else { 3 });
            [bom, &body.repeat(8)].concat()
        } else {
            bytes.repeat(8)
        };
        let whole = decode(&bytes).unwrap();
        let (_d, path) = file(&bytes);
        for chunk in [16, 17, 18, 19, 23, 64] {
            let (m, _) = load(&path, chunk);
            let label = format!("{bytes:?} in chunks of {chunk}");
            assert_eq!(m.doc().text().to_string(), whole.text, "{label}");
            let (f, disk) = m.format_and_disk();
            assert_eq!(f.encoding, whole.encoding, "{label}");
            assert_eq!(f.eol, whole.eol, "{label}");
            assert_eq!(f.lossless, whole.lossless, "{label}");
            assert_eq!(disk, Some(DiskStamp::of(&bytes)), "{label}");
        }
    }
}

#[test]
fn a_later_chunk_that_is_not_utf8_restarts_as_legacy() {
    let (tail, _, _) = encoding_rs::WINDOWS_1251.encode("«±» №§ ©®\n");
    let mut bytes = b"ascii only at the start of the file\n".to_vec();
    bytes.extend_from_slice(&tail);
    let (_d, path) = file(&bytes);
    let Opened::Text { model, rest } = EditorModel::open_with(&path, "a.txt", 16).unwrap() else {
        panic!("binary");
    };
    let mut m = *model;
    assert_eq!(m.encoding_name(), "UTF-8", "the first chunk's guess");
    let mut rest = rest;
    let mut restarted = false;
    while let Some(l) = rest.take() {
        let (piece, more) = l.next();
        restarted |= matches!(
            piece.body,
            Body::Text {
                restart: Some(_),
                ..
            }
        );
        rest = more;
        m.take_piece(piece);
    }
    assert!(restarted);
    assert_eq!(m.encoding_name(), "windows-1251");
    assert_eq!(
        m.doc().text().to_string(),
        "ascii only at the start of the file\n«±» №§ ©®\n"
    );
    assert!(!m.read_only() && !m.is_dirty());
    assert_eq!(m.doc().selection().head, 0);
}

#[test]
fn a_nul_in_a_later_chunk_turns_the_file_into_a_binary() {
    let mut bytes = b"text at first, then\n".repeat(4);
    bytes.extend_from_slice(b"\0\x01\x02");
    let (_d, path) = file(&bytes);
    let Opened::Text { model, rest } = EditorModel::open_with(&path, "a.bin", 16).unwrap() else {
        panic!("the first chunk is text");
    };
    let mut m = *model;
    let mut rest = rest;
    let mut end = None;
    while let Some(l) = rest.take() {
        let (piece, more) = l.next();
        rest = more;
        match m.take_piece(piece) {
            Taken::Loading(_) => {}
            other => end = Some(other),
        }
    }
    assert_eq!(
        end,
        Some(Taken::Binary(Binary {
            size: bytes.len() as u64,
            kind: BinaryKind::Other
        }))
    );
    assert!(m.read_only() && m.loading().is_none());
}

#[test]
fn a_binary_is_a_notice_named_by_its_signature() {
    let cases: [(&[u8], BinaryKind); 5] = [
        (b"\x7fELF\x02\x01\x01", BinaryKind::Elf),
        (b"\x89PNG\r\n\x1a\n....", BinaryKind::Png),
        (b"\x1f\x8b\x08", BinaryKind::Gzip),
        (b"%PDF-1.7\n\0\x01", BinaryKind::Pdf),
        (b"plain\0nul", BinaryKind::Other),
    ];
    for (bytes, kind) in cases {
        let (_d, path) = file(bytes);
        let opened = EditorModel::open(&path, "a").unwrap();
        let Opened::Binary(b) = opened else {
            panic!("{bytes:?}: {opened:?}");
        };
        assert_eq!(
            b,
            Binary {
                size: bytes.len() as u64,
                kind
            }
        );
        assert!(matches!(
            EditorModel::load(&path, "a"),
            Err(LoadError::Binary)
        ));
    }
    let (_d, path) = file(b"%PDF- notes about the format\n");
    assert!(matches!(
        EditorModel::open(&path, "a.txt").unwrap(),
        Opened::Text { rest: None, .. }
    ));
    assert!(matches!(
        EditorModel::open(Path::new("/dev/null"), "x"),
        Err(LoadError::NotRegular)
    ));
}

#[test]
fn a_piece_for_another_model_or_after_the_end_changes_nothing() {
    let (_d, path) = file(&b"one\ntwo\nthree\nfour\n".repeat(4));
    let open = |p: &Path| match EditorModel::open_with(p, "a.txt", 4).unwrap() {
        Opened::Text { model, rest } => (*model, rest.unwrap()),
        Opened::Binary(_) => panic!("binary"),
    };
    let (mut a, rest_a) = open(&path);
    let (mut b, _rest_b) = open(&path);
    let (piece, _) = rest_a.next();
    let before = b.version();
    assert_eq!(b.take_piece(piece.clone()), Taken::Stale);
    assert_eq!(b.version(), before);
    assert!(matches!(a.take_piece(piece.clone()), Taken::Loading(_)));
    let failed = Piece {
        id: piece.id,
        body: Body::Failed(LoadError::Io("disk gone".into())),
    };
    assert!(failed.is_last());
    assert_eq!(
        a.take_piece(failed),
        Taken::Failed(LoadError::Io("disk gone".into()))
    );
    assert!(a.read_only(), "a partial text is never saved");
    assert_eq!(a.take_piece(piece), Taken::Stale, "the load ended");
}

#[test]
fn read_text_gives_the_whole_file_as_a_rope() {
    let text = (0..300_000).fold(String::new(), |mut s, i| {
        let _ = write!(s, "{i}\r\n");
        s
    });
    let (_d, path) = file(text.as_bytes());
    let (rope, format, stamp) = read_text(&path).unwrap();
    assert_eq!(rope.to_string(), text.replace("\r\n", "\n"));
    assert_eq!(
        format.eol,
        LineEnding {
            crlf: true,
            mixed: false
        }
    );
    assert_eq!(stamp, DiskStamp::of(text.as_bytes()));
    let (_d, small) = file(b"x\n");
    assert_eq!(read_text(&small).unwrap().0.to_string(), "x\n");
    let (_d, bin) = file(b"\x7fELF\0");
    assert_eq!(read_text(&bin).err(), Some(LoadError::Binary));
}

#[test]
fn progress_is_a_share_of_the_length_opened() {
    let p = |read, size| Progress { read, size }.fraction();
    assert!(
        (p(0, 0) - 1.0).abs() < f32::EPSILON,
        "an empty file is read"
    );
    assert!((p(5, 10) - 0.5).abs() < f32::EPSILON);
    assert!((p(30, 10) - 1.0).abs() < f32::EPSILON, "grown meanwhile");
}

#[test]
fn what_the_sniff_takes_as_utf8_the_decoder_never_refuses() {
    use crate::editor::text::{Snag, Sniffed, sniff};
    const ALPHABET: [u8; 16] = [
        0x41, 0x0A, 0x80, 0xBF, 0xC0, 0xC2, 0xE0, 0xA0, 0xE2, 0x82, 0xED, 0xF0, 0x90, 0xF4, 0xF5,
        0xFF,
    ];
    let base = ALPHABET.len();
    let mut passed = 0_usize;
    for len in 0..=4_u32 {
        for code in 0..base.pow(len) {
            let bytes: Vec<u8> = (0..len)
                .map(|i| ALPHABET[code / base.pow(i) % base])
                .collect();
            for last in [false, true] {
                if let Sniffed::Text(mut stream) = sniff(&bytes, last) {
                    passed += 1;
                    let fed = stream.feed(&bytes, last);
                    assert_ne!(fed, Err(Snag::NotUtf8), "{bytes:02X?} last={last}");
                }
            }
        }
    }
    assert!(passed > 1000, "the sweep reached text: {passed}");
}
