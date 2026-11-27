use super::*;

fn rgba(w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            out.extend(if x == y {
                [255, 255, 255, 255]
            } else {
                [220, 20, 20, 255]
            });
        }
    }
    out
}

#[test]
fn a_pasted_picture_comes_back_as_a_png_with_a_thumbnail() {
    let p = take(16, 16, &rgba(16, 16)).unwrap();
    assert_eq!(p.png[..8], [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    assert_eq!((p.w, p.h), (16, 16));
    assert_eq!(p.label(), "PNG 16×16 · 0 KiB");
    let back = images::thumbnail(16, 16, &rgba(16, 16), 64).unwrap();
    assert_eq!(*p.thumb, back, "the thumbnail is the picture itself");
}

#[test]
fn a_big_picture_is_shrunk_into_the_thumbnail_box() {
    let p = take(200, 100, &rgba(200, 100)).unwrap();
    assert_eq!(p.label(), "PNG 200×100 · 0 KiB");
    let want = images::thumbnail(200, 100, &rgba(200, 100), THUMB).unwrap();
    assert_eq!(*p.thumb, want);
}

#[test]
fn an_empty_damaged_or_oversized_picture_is_refused_by_name() {
    assert!(take(0, 4, &[]).unwrap_err().contains("at most"));
    assert!(take(MAX_SIDE + 1, 4, &[]).unwrap_err().contains("at most"));
    let short = take(4, 4, &[0; 8]).unwrap_err();
    assert_eq!(short, "the clipboard's image is damaged");
}

#[test]
fn a_picture_over_the_message_bound_is_refused_naming_it() {
    let (w, h) = (2048, 2048);
    let mut noise = Vec::with_capacity(w * h * 4);
    let mut seed = 305_419_896_u32;
    for _ in 0..w * h * 4 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        noise.push(u8::try_from(seed >> 24).unwrap_or_default());
    }
    let err = take(w, h, &noise).unwrap_err();
    assert!(err.contains("over the 4 MiB"), "{err}");
}

#[test]
fn an_answer_from_the_clipboard_is_a_picture_nothing_or_a_reason() {
    let bytes = rgba(8, 8);
    let data = arboard::ImageData {
        width: 8,
        height: 8,
        bytes: bytes.into(),
    };
    let got = read(Ok(data)).unwrap().expect("a picture");
    assert_eq!((got.w, got.h), (8, 8));
    for empty in [
        arboard::Error::ContentNotAvailable,
        arboard::Error::ClipboardNotSupported,
    ] {
        assert_eq!(read(Err(empty)), Ok(None), "no picture is no error");
    }
    let why = read(Err(arboard::Error::ClipboardOccupied)).unwrap_err();
    assert!(why.starts_with("the clipboard: "), "{why}");
    let damaged = arboard::ImageData {
        width: 4,
        height: 4,
        bytes: vec![0; 8].into(),
    };
    assert!(read(Ok(damaged)).is_err(), "a damaged picture says so");
}

#[test]
fn a_picture_the_encoder_refuses_says_so_in_one_line() {
    let why = encode(4, 4, &[0; 8]).unwrap_err();
    assert!(why.starts_with("the image cannot be written: "), "{why}");
}

#[test]
fn the_clipboard_is_read_or_says_why_not() {
    match image() {
        Ok(None) | Err(_) => {}
        Ok(Some(p)) => assert!(!p.png.is_empty()),
    }
}

#[test]
fn a_pasted_picture_is_cloned_compared_and_named_in_debug() {
    let one = take(4, 4, &rgba(4, 4)).unwrap();
    let copy = one.clone();
    assert_eq!(one, copy);
    let other = take(5, 5, &rgba(5, 5)).unwrap();
    assert_ne!(one, other);
    let said = format!("{one:?}");
    assert!(said.contains("Pasted"), "{said}");
}

const FAKE: &str = "hunter2-fake-2026";

struct Fake {
    held: Result<Option<String>, String>,
    sticky: bool,
    wipes: usize,
}

impl Fake {
    fn holding(t: &str) -> Self {
        Self {
            held: Ok(Some(t.into())),
            sticky: false,
            wipes: 0,
        }
    }
}

impl Board for Fake {
    fn text(&mut self) -> Result<Option<String>, String> {
        self.held.clone()
    }

    fn wipe(&mut self) -> Result<(), String> {
        self.wipes += 1;
        if !self.sticky {
            self.held = Ok(Some(String::new()));
        }
        Ok(())
    }
}

#[test]
fn the_value_is_wiped_when_the_clipboard_still_holds_it() {
    let mut b = Fake::holding(FAKE);
    assert_eq!(clear_on(&mut b, FAKE), Cleared::Wiped);
    assert_eq!((b.wipes, b.held), (1, Ok(Some(String::new()))));
}

#[test]
fn something_else_copied_meanwhile_is_left_alone() {
    for other in [Some("other"), Some(""), None] {
        let mut b = Fake::holding("x");
        b.held = Ok(other.map(str::to_owned));
        assert_eq!(clear_on(&mut b, FAKE), Cleared::Replaced);
        assert_eq!(b.wipes, 0);
    }
}

#[test]
fn an_unreadable_clipboard_is_a_failure_never_a_silent_keep() {
    let mut b = Fake::holding(FAKE);
    b.held = Err("client doesn't have focus".into());
    assert_eq!(
        clear_on(&mut b, FAKE),
        Cleared::Failed("client doesn't have focus".into())
    );
}

#[test]
fn a_wipe_that_leaves_the_value_is_a_failure() {
    let mut b = Fake::holding(FAKE);
    b.sticky = true;
    assert!(matches!(clear_on(&mut b, FAKE), Cleared::Failed(_)));
}

#[test]
fn clearing_a_value_nobody_copied_leaves_the_system_clipboard_alone() {
    let got = clear_if_ours("acme-unlikely-clipboard-value-7f3a9c");
    assert!(
        matches!(got, Cleared::Replaced | Cleared::Failed(_)),
        "{got:?}"
    );
}
