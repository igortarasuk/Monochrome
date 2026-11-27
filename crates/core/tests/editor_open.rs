use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use mono_core::editor::load::{Binary, Loader};
use mono_core::editor::text::BinaryKind;
use mono_core::editor::{Command, EditorModel, Opened, Taken};
use mono_core::settings::TrailingNewline;

const MIB: u64 = 1024 * 1024;

fn line(i: usize) -> String {
    format!("{i:09} acme widget /srv/acme/widget example.com text line\n")
}

#[cfg(target_os = "macos")]
fn memory() -> (u64, u64) {
    use nix::sys::resource::{UsageWho, getrusage};
    let peak = getrusage(UsageWho::RUSAGE_SELF).map_or(0, |u| u.max_rss());
    let out = std::process::Command::new("/bin/ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output();
    let kib = out.ok().and_then(|o| {
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse::<u64>()
            .ok()
    });
    (
        u64::try_from(peak).unwrap_or(0),
        kib.map_or(0, |k| k * 1024),
    )
}

#[cfg(target_os = "linux")]
fn memory() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kib = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .map_or(0, |k| k * 1024)
    };
    (kib("VmHWM:"), kib("VmRSS:"))
}

fn generate(path: &Path, lines: usize) -> std::io::Result<u64> {
    let mut w = BufWriter::new(std::fs::File::create(path)?);
    let mut size = 0;
    for i in 0..lines {
        let l = line(i);
        size += l.len() as u64;
        w.write_all(l.as_bytes())?;
    }
    w.flush()?;
    Ok(size)
}

fn drain(m: &mut EditorModel, mut rest: Option<Loader>) -> usize {
    let mut pieces = 0;
    let mut last = 0.0;
    while let Some(l) = rest.take() {
        let (piece, more) = l.next();
        rest = more;
        pieces += 1;
        match m.take_piece(piece) {
            Taken::Loading(p) => {
                assert!(p.fraction() >= last, "progress only grows");
                last = p.fraction();
                assert!(m.read_only(), "no edit before the whole file is in");
            }
            Taken::Done => assert!(rest.is_none()),
            other => panic!("{other:?}"),
        }
    }
    pieces
}

#[test]
fn slow_a_hundred_megabyte_file_opens_edits_at_its_end_and_saves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.log");
    let lines = usize::try_from(100 * MIB).unwrap() / line(0).len();
    let size = generate(&path, lines).unwrap();
    let (_, base) = memory();
    assert!(base > 0, "resident memory is readable");

    let Opened::Text { model, rest } = EditorModel::open(&path, "big.log").unwrap() else {
        panic!("text");
    };
    let mut m = *model;
    let (_, first) = memory();
    assert_eq!(m.doc().text().line(0).to_string(), line(0));
    assert!(m.doc().text().len_bytes() as u64 <= MIB);
    assert_eq!(m.loading().map(|p| p.size), Some(size));
    let first_growth = first.saturating_sub(base);
    assert!(
        first_growth < 16 * MIB,
        "first screen took {first_growth} bytes"
    );

    let pieces = drain(&mut m, rest);
    assert!(pieces >= 99, "{pieces} pieces");
    let text = m.doc().text();
    assert_eq!(text.len_bytes() as u64, size);
    assert_eq!(text.len_lines(), lines + 1);
    let (peak_loaded, _) = memory();

    m.go_to_line(lines - 1);
    assert_eq!(m.doc().line_col(m.doc().selection().head), (lines - 1, 0));
    assert_eq!(m.doc().text().line(lines - 1).to_string(), line(lines - 1));
    assert!(m.command(Command::Type("EDIT ".into())));
    assert!(m.is_dirty());
    let job = m.save_job(TrailingNewline::Keep).unwrap().unwrap();
    assert!(matches!(m.saved(job.run(&path)), Ok(None)));
    assert!(!m.is_dirty());
    let (peak, _) = memory();

    let mut read = BufReader::new(std::fs::File::open(&path).unwrap());
    let mut got = String::new();
    for i in 0..lines {
        got.clear();
        read.read_line(&mut got).unwrap();
        let want = if i == lines - 1 {
            format!("EDIT {}", line(i))
        } else {
            line(i)
        };
        assert_eq!(got, want, "line {i}");
    }
    got.clear();
    assert_eq!(read.read_line(&mut got).unwrap(), 0, "nothing after");
    let loaded = peak_loaded.saturating_sub(base);
    let total = peak.saturating_sub(base);
    eprintln!(
        "size {size}, first screen +{first_growth}, loaded peak +{loaded}, \
         save peak +{total}, pieces {pieces}"
    );
    assert!(
        total < size * 3 / 2,
        "peak grew by {total} for {size} bytes"
    );
}

#[test]
fn slow_a_fifty_megabyte_binary_is_a_typed_notice() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("monocode");
    let size = 50 * MIB;
    let mut w = BufWriter::new(std::fs::File::create(&path).unwrap());
    w.write_all(b"\x7fELF\x02\x01\x01\0").unwrap();
    let block: Vec<u8> = (0..4096u32).map(|i| (i % 7) as u8).collect();
    let mut left = size - 8;
    while left > 0 {
        let n = usize::try_from(left.min(block.len() as u64)).unwrap();
        w.write_all(&block[..n]).unwrap();
        left -= n as u64;
    }
    w.flush().unwrap();
    drop(w);
    let (_, base) = memory();
    let opened = EditorModel::open(&path, "monocode").unwrap();
    let (_, after) = memory();
    let Opened::Binary(b) = opened else {
        panic!("{opened:?}");
    };
    assert_eq!(
        b,
        Binary {
            size,
            kind: BinaryKind::Elf
        }
    );
    assert_eq!(b.kind.name(), "ELF executable");
    let growth = after.saturating_sub(base);
    assert!(growth < 8 * MIB, "a notice read {growth} bytes");
}
