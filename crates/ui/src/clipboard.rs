use std::sync::Arc;

use crate::views::projects::images;
use crate::widgets::pixmap::Pixmap;

pub(crate) const MAX_SIDE: usize = 8000;
pub(crate) const MAX_BYTES: usize = 4 << 20;
const THUMB: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pasted {
    pub(crate) png: Vec<u8>,
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) thumb: Arc<Pixmap>,
}

impl Pasted {
    pub(crate) fn label(&self) -> String {
        format!("PNG {}×{} · {} KiB", self.w, self.h, self.png.len() >> 10)
    }
}

pub(crate) fn take(w: usize, h: usize, rgba: &[u8]) -> Result<Pasted, String> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("{w}×{h}: at most {MAX_SIDE} pixels on a side"));
    }
    if rgba.len() != w * h * 4 {
        return Err("the clipboard's image is damaged".to_owned());
    }
    let png = encode(w, h, rgba)?;
    if png.len() > MAX_BYTES {
        return Err(format!(
            "the image is {} MiB, over the {} MiB a message takes",
            png.len() >> 20,
            MAX_BYTES >> 20
        ));
    }
    let thumb = images::thumbnail(w, h, rgba, THUMB)?;
    Ok(Pasted {
        png,
        w,
        h,
        thumb: Arc::new(thumb),
    })
}

fn encode(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>, String> {
    write_png(w, h, rgba).map_err(|e| format!("the image cannot be written: {e}"))
}

fn write_png(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    let side = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, side(w), side(h));
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(out)
}

pub(crate) fn image() -> Result<Option<Pasted>, String> {
    read(arboard::Clipboard::new().and_then(|mut c| c.get_image()))
}

fn read(answer: Result<arboard::ImageData<'_>, arboard::Error>) -> Result<Option<Pasted>, String> {
    match answer {
        Ok(data) => take(data.width, data.height, &data.bytes).map(Some),
        Err(arboard::Error::ContentNotAvailable | arboard::Error::ClipboardNotSupported) => {
            Ok(None)
        }
        Err(e) => Err(format!("the clipboard: {e}")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cleared {
    Wiped,
    Replaced,
    Failed(String),
}

pub(crate) trait Board {
    fn text(&mut self) -> Result<Option<String>, String>;
    fn wipe(&mut self) -> Result<(), String>;
}

struct System(arboard::Clipboard);

impl Board for System {
    fn text(&mut self) -> Result<Option<String>, String> {
        match self.0.get_text() {
            Ok(t) => Ok(Some(t)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn wipe(&mut self) -> Result<(), String> {
        self.0.clear().map_err(|e| e.to_string())
    }
}

pub(crate) fn clear_if_ours(value: &str) -> Cleared {
    match arboard::Clipboard::new() {
        Ok(c) => clear_on(&mut System(c), value),
        Err(e) => Cleared::Failed(e.to_string()),
    }
}

pub(crate) fn clear_on(board: &mut impl Board, value: &str) -> Cleared {
    match board.text() {
        Ok(Some(t)) if t == value => match board.wipe() {
            Ok(()) => match board.text() {
                Ok(Some(t)) if t == value => Cleared::Failed("the value is still there".into()),
                _ => Cleared::Wiped,
            },
            Err(e) => Cleared::Failed(e),
        },
        Ok(_) => Cleared::Replaced,
        Err(e) => Cleared::Failed(e),
    }
}

#[cfg(test)]
mod tests;
