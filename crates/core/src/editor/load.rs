use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::Path;

use ropey::Rope;

use super::file::{CHUNK, DiskStamp, Stamper, io_error, open_regular, read_full};
use super::text::{
    BinaryKind, Encoding, Format, LoadError, Snag, Sniffed, Stream, guess_legacy, sniff,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub read: u64,
    pub size: u64,
}

impl Progress {
    pub fn fraction(self) -> f32 {
        if self.size == 0 {
            return 1.0;
        }
        #[allow(clippy::cast_precision_loss, reason = "a share for a bar")]
        let f = self.read as f32 / self.size as f32;
        f.min(1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binary {
    pub size: u64,
    pub kind: BinaryKind,
}

#[allow(clippy::large_enum_variant, reason = "one per open, moved once")]
pub(crate) enum First {
    Binary(Binary),
    Text {
        text: String,
        format: Format,
        stamp: Option<DiskStamp>,
        rest: Option<Loader>,
    },
}

pub struct Loader {
    file: File,
    size: u64,
    read: u64,
    buf: Vec<u8>,
    stream: Stream,
    stamp: Stamper,
    pub(crate) id: u64,
}

impl std::fmt::Debug for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loader")
            .field("progress", &self.progress())
            .field("encoding", &self.stream.encoding())
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct Piece {
    pub(crate) id: u64,
    pub(crate) body: Body,
}

#[derive(Clone, Debug)]
pub(crate) enum Body {
    Text {
        text: Rope,
        restart: Option<Encoding>,
        progress: Progress,
        end: Option<(DiskStamp, Format)>,
    },
    Binary(Binary),
    Failed(LoadError),
}

impl Piece {
    pub fn is_last(&self) -> bool {
        !matches!(&self.body, Body::Text { end: None, .. })
    }
}

impl Loader {
    pub(crate) fn begin(path: &Path, chunk: usize) -> Result<First, LoadError> {
        let (file, size) = open_regular(path)?;
        let mut l = Loader {
            file,
            size,
            read: 0,
            buf: vec![0; chunk.max(16)],
            stream: Stream::legacy(encoding_rs::WINDOWS_1252),
            stamp: Stamper::default(),
            id: 0,
        };
        let n = l.fill()?;
        let last = n < l.buf.len();
        let stream = match sniff(&l.buf[..n], last) {
            Sniffed::Binary(kind) => return Ok(First::Binary(l.binary(kind))),
            Sniffed::Text(s) => s,
        };
        l.stream = stream;
        let text = match l.stream.feed(&l.buf[..n], last) {
            Ok(t) => t,
            Err(Snag::Binary | Snag::NotUtf8) => {
                return Ok(First::Binary(l.binary(BinaryKind::Other)));
            }
        };
        Ok(l.first(text, last))
    }

    fn first(self, text: String, last: bool) -> First {
        let format = self.stream.format();
        if last {
            First::Text {
                text,
                format,
                stamp: Some(self.stamp.finish()),
                rest: None,
            }
        } else {
            First::Text {
                text,
                format,
                stamp: None,
                rest: Some(self),
            }
        }
    }

    fn binary(&self, kind: BinaryKind) -> Binary {
        Binary {
            size: self.size.max(self.read),
            kind,
        }
    }

    fn fill(&mut self) -> Result<usize, LoadError> {
        let n = read_full(&mut self.file, &mut self.buf).map_err(io_error)?;
        self.stamp.update(&self.buf[..n]);
        self.read += n as u64;
        Ok(n)
    }

    pub fn progress(&self) -> Progress {
        Progress {
            read: self.read,
            size: self.size,
        }
    }

    pub fn next(mut self) -> (Piece, Option<Loader>) {
        let id = self.id;
        let piece = |body| Piece { id, body };
        let n = match self.fill() {
            Ok(n) => n,
            Err(e) => return (piece(Body::Failed(e)), None),
        };
        let last = n < self.buf.len();
        match self.stream.feed(&self.buf[..n], last) {
            Ok(text) => self.text_piece(&text, None, last),
            Err(Snag::Binary) => (piece(Body::Binary(self.binary(BinaryKind::Other))), None),
            Err(Snag::NotUtf8) => match self.restart(n) {
                Ok((text, last)) => {
                    let encoding = self.stream.encoding();
                    self.text_piece(&text, Some(encoding), last)
                }
                Err(body) => (piece(body), None),
            },
        }
    }

    fn text_piece(
        self,
        text: &str,
        restart: Option<Encoding>,
        last: bool,
    ) -> (Piece, Option<Loader>) {
        let end = last.then(|| (self.stamp.finish(), self.stream.format()));
        let piece = Piece {
            id: self.id,
            body: Body::Text {
                text: Rope::from_str(text),
                restart,
                progress: self.progress(),
                end,
            },
        };
        (piece, (!last).then_some(self))
    }

    fn restart(&mut self, n: usize) -> Result<(String, bool), Body> {
        self.stream = Stream::legacy(guess_legacy(&self.buf[..n]));
        self.file
            .seek(SeekFrom::Start(0))
            .map_err(|e| Body::Failed(io_error(e)))?;
        self.read = 0;
        self.stamp = Stamper::default();
        let n = self.fill().map_err(Body::Failed)?;
        let last = n < self.buf.len();
        match self.stream.feed(&self.buf[..n], last) {
            Ok(t) => Ok((t, last)),
            Err(_) => Err(Body::Binary(self.binary(BinaryKind::Other))),
        }
    }
}

pub(crate) fn read_text(path: &Path) -> Result<(Rope, Format, DiskStamp), LoadError> {
    let (mut rope, mut loader) = match Loader::begin(path, CHUNK)? {
        First::Binary(_) => return Err(LoadError::Binary),
        First::Text {
            text,
            format,
            stamp: Some(stamp),
            ..
        } => return Ok((Rope::from_str(&text), format, stamp)),
        First::Text { text, rest, .. } => (Rope::from_str(&text), rest),
    };
    while let Some(l) = loader.take() {
        let (piece, rest) = l.next();
        loader = rest;
        match piece.body {
            Body::Text {
                text, restart, end, ..
            } => {
                if restart.is_some() {
                    rope = text;
                } else {
                    rope.append(text);
                }
                if let Some((stamp, format)) = end {
                    return Ok((rope, format, stamp));
                }
            }
            Body::Binary(_) => return Err(LoadError::Binary),
            Body::Failed(e) => return Err(e),
        }
    }
    Err(LoadError::Io("the read stopped".into()))
}

#[cfg(test)]
mod tests;
