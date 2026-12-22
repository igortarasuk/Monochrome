use super::{Encoding, Indent, LineEnding};

#[derive(Clone, Debug)]
pub(super) struct TextFormat {
    pub(super) encoding: Encoding,
    pub(super) eol: LineEnding,
    pub(super) indent: Indent,
    pub(super) opened: Encoding,
    pub(super) disk_format: (Encoding, LineEnding),
    pub(super) lossless: bool,
}
