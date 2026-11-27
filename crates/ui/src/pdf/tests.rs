use super::*;

const SHAPES: &[u8] = include_bytes!("../../../../tests/fixtures/pdf/shapes.pdf");
const TEXT: &[u8] = include_bytes!("../../../../tests/fixtures/pdf/text.pdf");
const POSTER: &[u8] = include_bytes!("../../../../tests/fixtures/pdf/poster.pdf");

fn doc(bytes: &[u8]) -> Doc {
    Doc::open(bytes.to_vec()).unwrap()
}

fn at(page: &Page, x: u32, y: u32) -> (u8, u8, u8, u8) {
    let i = ((y * page.w + x) * 4) as usize;
    let p = &page.rgba[i..i + 4];
    (p[0], p[1], p[2], p[3])
}

#[test]
fn a_captured_pdf_opens_with_its_pages_and_their_sizes() {
    let d = doc(SHAPES);
    assert_eq!(d.sizes().len(), 2);
    let sizes = d.sizes();
    assert_eq!(sizes.len(), 2);
    assert!((sizes[0].w - 595.0).abs() < 1.0, "{:?}", sizes[0]);
    assert!((sizes[0].h - 842.0).abs() < 1.0, "{:?}", sizes[0]);
    assert_eq!(sizes[0], sizes[1], "both pages the same size");
    assert_eq!(doc(TEXT).sizes().len(), 1);
}

#[test]
fn a_page_draws_its_ink_at_the_scale_asked_for() {
    let d = doc(SHAPES);
    let one = d.render(0, 1.0).unwrap();
    assert_eq!((one.w, one.h), (595, 842));
    assert_eq!(one.rgba.len(), (one.w * one.h * 4) as usize);
    let (r, g, b, a) = at(&one, 150, 842 - 630);
    assert!(
        r > 180 && g < 90 && b < 90 && a > 200,
        "red: {r},{g},{b},{a}"
    );
    assert_eq!(at(&one, 5, 5), (255, 255, 255, 255), "white paper");
    assert!(one.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    let half = d.render(0, 0.5).unwrap();
    assert_eq!((half.w, half.h), (297, 421), "half the side");
    let second = d.render(1, 1.0).unwrap();
    assert_ne!(second.rgba, one.rgba, "the second page is its own");
}

#[test]
fn a_damaged_file_a_missing_page_and_a_wild_scale_are_refused_by_name() {
    let err = Doc::open(b"not a pdf at all".to_vec()).unwrap_err();
    assert!(err.starts_with("not a readable PDF"), "{err}");
    let d = doc(TEXT);
    assert_eq!(d.render(7, 1.0).map(|_| ()).unwrap_err(), "no such page");
    for scale in [0.0, MAX_SCALE + 1.0] {
        let why = d.render(0, scale).map(|_| ()).unwrap_err();
        assert!(why.starts_with("scale "), "{why}");
    }
    let poster = doc(POSTER);
    assert!(poster.sizes()[0].w > 2000.0, "{:?}", poster.sizes()[0]);
    let huge = poster.render(0, 4.0).map(|_| ()).unwrap_err();
    assert!(huge.contains("pixels on a side"), "{huge}");
    assert!(poster.render(0, 1.0).is_ok(), "it draws at its own size");
}

#[test]
fn a_document_and_a_page_say_their_size_in_debug() {
    assert_eq!(format!("{:?}", doc(TEXT)), "Doc(1 pages)");
    let page = doc(TEXT).render(0, 0.2).unwrap();
    assert_eq!(format!("{page:?}"), format!("Page({}x{})", page.w, page.h));
}

#[test]
fn the_fit_scale_fills_the_width_within_the_bounds() {
    assert!((fit(500.0, 1000.0) - 2.0).abs() < f32::EPSILON);
    assert!((fit(595.0, 595.0) - 1.0).abs() < f32::EPSILON);
    assert!(
        (fit(10.0, 1_000_000.0) - MAX_SCALE).abs() < f32::EPSILON,
        "capped"
    );
    assert!(
        (fit(10_000.0, 1.0) - MIN_SCALE).abs() < f32::EPSILON,
        "floored"
    );
    assert!(
        (fit(0.0, 100.0) - 1.0).abs() < f32::EPSILON,
        "no width, no scale"
    );
    assert!((fit(100.0, f32::NAN) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn a_file_is_read_with_a_bound_and_a_missing_one_names_itself() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shapes.pdf");
    crate::testing::put(&path, SHAPES);
    assert_eq!(Doc::open_file(&path).unwrap().sizes().len(), 2);
    let missing = dir.path().join("none.pdf");
    let why = Doc::open_file(&missing).map(|_| ()).unwrap_err();
    assert!(why.contains("none.pdf"), "{why}");
    let plain = dir.path().join("plain.pdf");
    crate::testing::put(&plain, b"not a pdf");
    let bad = Doc::open_file(&plain).map(|_| ()).unwrap_err();
    assert!(bad.contains("not a readable PDF"), "{bad}");
}

#[test]
fn the_cache_parses_a_file_once_and_again_after_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.pdf");
    crate::testing::put(path.clone(), SHAPES);
    let mut cache = Cache::default();
    let one = cache.doc(&path).unwrap();
    assert_eq!(one.sizes().len(), 2);
    assert_eq!(cache.len(), 1);
    let two = cache.doc(&path).unwrap();
    assert!(Arc::ptr_eq(&one, &two));
    crate::testing::put(path.clone(), TEXT);
    let three = cache.doc(&path).unwrap();
    assert!(!Arc::ptr_eq(&one, &three));
    assert_eq!(three.sizes().len(), 1);
    assert_eq!(cache.len(), 1);
    let bad = dir.path().join("bad.pdf");
    crate::testing::put(bad.clone(), b"not a pdf");
    assert!(cache.doc(&bad).is_err());
    assert_eq!(cache.len(), 1);
    cache.retain(&std::collections::HashSet::new());
    assert_eq!(cache.len(), 0);
    assert_eq!(stamp_of(&dir.path().join("none.pdf")), (0, None));
}

#[test]
fn a_document_is_shared_with_the_pool_and_a_huge_file_is_refused() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Doc>();
    send_sync::<Cache>();
    let too_big = vec![0_u8; usize::try_from(MAX_FILE + 1).unwrap()];
    let why = Doc::open(too_big).unwrap_err();
    assert_eq!(why, "larger than 64 MiB");
}

#[test]
fn a_half_covered_pixel_is_mixed_into_the_paper() {
    let mut rgba = vec![0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 128, 20, 40, 60, 64];
    on_paper(&mut rgba);
    assert_eq!(&rgba[0..4], [0, 0, 0, 255]);
    assert_eq!(&rgba[4..8], [255, 255, 255, 255]);
    assert_eq!(&rgba[8..12], [127, 127, 127, 255]);
    assert_eq!(&rgba[12..16], [196, 201, 206, 255]);
}
