use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use crate::widgets::pixmap::Pixmap;

pub(crate) const MAX_FILE: u64 = 8 << 20;
const MAX_SIDE: u32 = 4096;
pub(crate) const LOGO_BIG: usize = 32;
pub(crate) const LOGO_SMALL: usize = 16;
const BACKGROUND_W: usize = 80;
const BACKGROUND_H: usize = 50;

#[derive(Debug, PartialEq, Eq)]
struct Raster {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Logo {
    pub(crate) big: Arc<Pixmap>,
    pub(crate) small: Arc<Pixmap>,
}

pub(crate) fn thumbnail(w: usize, h: usize, rgba: &[u8], side: usize) -> Result<Pixmap, String> {
    Raster {
        w,
        h,
        rgba: rgba.to_vec(),
    }
    .fit(side, side)
    .pixmap()
}

fn read(path: &Path) -> Result<Raster, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(format!(
            "{}: larger than {} MiB",
            path.display(),
            MAX_FILE >> 20
        ));
    }
    decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn decode(bytes: &[u8]) -> Result<Raster, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|_| "not a PNG image (only PNG is supported)".to_owned())?;
    let info = reader.info();
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("{w}x{h}: at most {MAX_SIDE} pixels on a side"));
    }
    let size = reader
        .output_buffer_size()
        .ok_or("the image is too large")?;
    let mut buf = vec![0; size];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("damaged PNG: {e}"))?;
    let raw = &buf[..frame.buffer_size()];
    let (w, h) = (frame.width as usize, frame.height as usize);
    let rgba: Vec<u8> = match frame.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => raw
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => raw.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => raw
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    };
    Ok(Raster { w, h, rgba })
}

impl Raster {
    fn fit(&self, max_w: usize, max_h: usize) -> Raster {
        let scaled = |len: usize, num: usize, den: usize| ((len * num + den / 2) / den).max(1);
        let (w, h) = if self.w <= max_w && self.h <= max_h {
            (self.w, self.h)
        } else if self.w * max_h >= self.h * max_w {
            (max_w, scaled(self.h, max_w, self.w))
        } else {
            (scaled(self.w, max_h, self.h), max_h)
        };
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let (y0, y1) = (
                y * self.h / h,
                ((y + 1) * self.h / h).max(y * self.h / h + 1),
            );
            for x in 0..w {
                let (x0, x1) = (
                    x * self.w / w,
                    ((x + 1) * self.w / w).max(x * self.w / w + 1),
                );
                let (mut sum, mut a_sum, mut n) = ([0u64; 3], 0u64, 0u64);
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = &self.rgba[(sy * self.w + sx) * 4..][..4];
                        let a = u64::from(p[3]);
                        for (s, c) in sum.iter_mut().zip(p) {
                            *s += u64::from(*c) * a;
                        }
                        a_sum += a;
                        n += 1;
                    }
                }
                let c = |v: Option<u64>| v.map_or(0, |v| u8::try_from(v).unwrap_or(u8::MAX));
                rgba.extend([
                    c(sum[0].checked_div(a_sum)),
                    c(sum[1].checked_div(a_sum)),
                    c(sum[2].checked_div(a_sum)),
                    c(a_sum.checked_div(n)),
                ]);
            }
        }
        Raster { w, h, rgba }
    }

    fn pixmap(&self) -> Result<Pixmap, String> {
        match Pixmap::from_rgba(self.w, self.h, &self.rgba) {
            Some(p) => Ok(p),
            None => Err("empty picture".to_owned()),
        }
    }
}

pub(crate) fn load_logo(path: &Path) -> Result<Logo, String> {
    let raster = read(path)?;
    Ok(Logo {
        big: Arc::new(raster.fit(LOGO_BIG, LOGO_BIG).pixmap()?),
        small: Arc::new(raster.fit(LOGO_SMALL, LOGO_SMALL).pixmap()?),
    })
}

pub(crate) fn load_background(path: &Path) -> Result<Arc<Pixmap>, String> {
    Ok(Arc::new(
        read(path)?.fit(BACKGROUND_W, BACKGROUND_H).pixmap()?,
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn png_bytes(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        out
    }

    pub(crate) fn solid(
        dir: &Path,
        name: &str,
        w: u32,
        h: u32,
        rgba: [u8; 4],
    ) -> std::path::PathBuf {
        let data: Vec<u8> = (0..w * h).flat_map(|_| rgba).collect();
        let path = dir.join(name);
        std::fs::File::create(&path)
            .and_then(|mut f| {
                std::io::Write::write_all(&mut f, &png_bytes(w, h, png::ColorType::Rgba, &data))
            })
            .unwrap();
        path
    }

    #[test]
    fn every_png_colour_type_decodes_to_rgba() {
        let rgb = decode(&png_bytes(1, 1, png::ColorType::Rgb, &[1, 2, 3])).unwrap();
        assert_eq!(rgb.rgba, [1, 2, 3, 255]);
        let rgba = decode(&png_bytes(1, 1, png::ColorType::Rgba, &[1, 2, 3, 4])).unwrap();
        assert_eq!(rgba.rgba, [1, 2, 3, 4]);
        let gray = decode(&png_bytes(1, 2, png::ColorType::Grayscale, &[9, 8])).unwrap();
        assert_eq!(
            (gray.w, gray.h, gray.rgba),
            (1, 2, vec![9, 9, 9, 255, 8, 8, 8, 255])
        );
        let ga = decode(&png_bytes(1, 1, png::ColorType::GrayscaleAlpha, &[7, 6])).unwrap();
        assert_eq!(ga.rgba, [7, 7, 7, 6]);
    }

    #[test]
    fn an_indexed_png_is_expanded_by_the_decoder() {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, 2, 1);
        enc.set_color(png::ColorType::Indexed);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_palette(vec![10, 20, 30, 40, 50, 60]);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[1, 0]).unwrap();
        w.finish().unwrap();
        assert_eq!(
            decode(&out).unwrap().rgba,
            [40, 50, 60, 255, 10, 20, 30, 255]
        );
    }

    #[test]
    fn what_is_not_a_png_or_too_big_is_refused_with_a_reason() {
        assert!(decode(b"GIF89a").unwrap_err().contains("only PNG"));
        assert!(decode(&[]).is_err());
        let big = png_bytes(
            MAX_SIDE + 1,
            1,
            png::ColorType::Grayscale,
            &vec![0; MAX_SIDE as usize + 1],
        );
        assert!(decode(&big).unwrap_err().contains("at most"));
        let mut cut = png_bytes(4, 4, png::ColorType::Rgba, &[0; 64]);
        cut.truncate(cut.len() - 20);
        assert!(decode(&cut).unwrap_err().contains("damaged"));
    }

    #[test]
    fn shrinking_averages_keeps_proportions_and_never_enlarges() {
        let two = Raster {
            w: 2,
            h: 1,
            rgba: vec![0, 0, 0, 255, 100, 100, 100, 255],
        };
        let one = two.fit(1, 1);
        assert_eq!(
            (one.w, one.h, &one.rgba[..]),
            (1, 1, &[50, 50, 50, 255][..])
        );
        let small = two.fit(32, 32);
        assert_eq!((small.w, small.h), (2, 1), "never enlarged");
        let wide = Raster {
            w: 8,
            h: 4,
            rgba: vec![255; 8 * 4 * 4],
        };
        let f = wide.fit(4, 4);
        assert_eq!((f.w, f.h), (4, 2), "proportions kept");
        let mixed = Raster {
            w: 2,
            h: 1,
            rgba: vec![200, 0, 0, 255, 0, 0, 0, 0],
        };
        assert_eq!(&mixed.fit(1, 1).rgba[..3], [200, 0, 0]);
        let none = Raster {
            w: 2,
            h: 1,
            rgba: vec![0; 8],
        };
        assert_eq!(none.fit(1, 1).rgba, [0, 0, 0, 0]);
    }

    #[test]
    fn a_logo_comes_at_both_sizes_and_a_background_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let p = solid(dir.path(), "logo.png", 100, 50, [10, 200, 30, 255]);
        let logo = load_logo(&p).unwrap();
        assert_eq!(logo.big.size(), (32, 16));
        assert_eq!(logo.small.size(), (16, 8));
        let bg = load_background(&p).unwrap();
        assert_eq!(bg.size(), (80, 40));
        let tiny = solid(dir.path(), "tiny.png", 4, 4, [1, 2, 3, 255]);
        assert_eq!(load_logo(&tiny).unwrap().big.size(), (4, 4));
    }

    #[test]
    fn a_missing_oversized_or_unreadable_file_is_an_error_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("none.png");
        assert!(load_logo(&missing).unwrap_err().contains("none.png"));
        let text = dir.path().join("a.png");
        std::fs::File::create(&text)
            .and_then(|mut f| std::io::Write::write_all(&mut f, b"not an image"))
            .unwrap();
        assert!(load_background(&text).unwrap_err().contains("a.png"));
        let huge = dir.path().join("huge.png");
        let f = std::fs::File::create(&huge).unwrap();
        f.set_len(MAX_FILE + 10).unwrap();
        assert!(load_logo(&huge).unwrap_err().contains("larger than 8 MiB"));
        assert!(load_logo(dir.path()).is_err());
    }
}
