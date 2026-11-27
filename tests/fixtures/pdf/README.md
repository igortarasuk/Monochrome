PDF fixtures, written by real producers on 2026-10-26.

- `shapes.pdf`: two A4 pages from Ghostscript 10.07.1 (`ps2pdf
  -dPDFSETTINGS=/prepress`) out of a small PostScript file: a heading in
  Helvetica, a red rectangle at 72,600 (200 by 60 points), a blue
  triangle on page two. Vector ink only, no embedded font subset, so a
  render can be checked pixel by pixel.
- `text.pdf`: one page exported by LibreOffice 26.2.6.3 Writer from a
  plain-text document with Latin and Cyrillic lines and a short list.
  It carries embedded font subsets, which is what a real document
  looks like.

Both are written by the tool, not by hand; neither names anything of
the machine they were made on (the producer string is the tool's own).
