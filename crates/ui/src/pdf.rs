use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

pub(crate) const MAX_FILE: u64 = 64 << 20;
pub(crate) const MAX_SIDE: f32 = 8192.0;
pub(crate) const MIN_SCALE: f32 = 0.1;
pub(crate) const MAX_SCALE: f32 = 8.0;

pub(crate) fn fit(w: f32, want: f32) -> f32 {
    if w <= 0.0 || !want.is_finite() {
        return 1.0;
    }
    (want / w).clamp(MIN_SCALE, MAX_SCALE)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Size {
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Page {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Page({}x{})", self.w, self.h)
    }
}

pub(crate) struct Doc {
    pdf: Pdf,
    sizes: Vec<Size>,
}

impl std::fmt::Debug for Doc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Doc({} pages)", self.sizes.len())
    }
}

impl Doc {
    pub(crate) fn open_file(path: &std::path::Path) -> Result<Self, String> {
        use std::io::Read;
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Self::open(bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub(crate) fn open(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_FILE {
            return Err(format!("larger than {} MiB", MAX_FILE >> 20));
        }
        let pdf = Pdf::new(Arc::new(bytes)).map_err(|e| format!("not a readable PDF: {e:?}"))?;
        let sizes = pdf
            .pages()
            .iter()
            .map(|p| {
                let (w, h) = p.render_dimensions();
                Size { w, h }
            })
            .collect();
        Ok(Self { pdf, sizes })
    }

    pub(crate) fn sizes(&self) -> &[Size] {
        &self.sizes
    }

    pub(crate) fn render(&self, ix: usize, scale: f32) -> Result<Page, String> {
        let size = *self.sizes.get(ix).ok_or("no such page")?;
        if !(MIN_SCALE..=MAX_SCALE).contains(&scale) {
            return Err(format!("scale {scale} outside {MIN_SCALE}..{MAX_SCALE}"));
        }
        if size.w * scale > MAX_SIDE || size.h * scale > MAX_SIDE {
            return Err(format!("page over {MAX_SIDE} pixels on a side"));
        }
        let page = &self.pdf.pages()[ix];
        let settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            ..PixmapSettings::default()
        };
        let pixmap = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &settings,
        );
        let (w, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        let mut rgba = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::Alpha);
        on_paper(&mut rgba);
        Ok(Page { w, h, rgba })
    }
}

fn on_paper(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        for c in &mut px[..3] {
            let over = u32::from(*c) * a + 255 * (255 - a);
            *c = u8::try_from((over + 127) / 255).unwrap_or(u8::MAX);
        }
        px[3] = u8::MAX;
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    open: std::collections::HashMap<std::path::PathBuf, (Stamp, Arc<Doc>)>,
}

type Stamp = (u64, Option<std::time::SystemTime>);

fn stamp_of(path: &std::path::Path) -> Stamp {
    let meta = std::fs::metadata(path).ok();
    let len = meta.as_ref().map_or(0, std::fs::Metadata::len);
    (len, meta.and_then(|m| m.modified().ok()))
}

impl Cache {
    pub(crate) fn doc(&mut self, path: &std::path::Path) -> Result<Arc<Doc>, String> {
        let stamp = stamp_of(path);
        if let Some((seen, doc)) = self.open.get(path)
            && *seen == stamp
        {
            return Ok(Arc::clone(doc));
        }
        let doc = Arc::new(Doc::open_file(path)?);
        self.open.insert(path.to_owned(), (stamp, Arc::clone(&doc)));
        Ok(doc)
    }

    pub(crate) fn len(&self) -> usize {
        self.open.len()
    }

    pub(crate) fn retain(&mut self, keep: &std::collections::HashSet<std::path::PathBuf>) {
        self.open.retain(|p, _| keep.contains(p));
    }
}

#[cfg(test)]
mod tests;
