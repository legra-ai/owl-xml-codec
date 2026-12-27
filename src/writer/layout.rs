//! [`Layout`]: opens an axiom that is too long for one line.
//!
//! It works on the line that the encoder made, in which an element has either
//! elements or text. One pass measures the elements, and a second one writes
//! them, so the time is proportional to the length of the text before and
//! after. Neither pass recurses.

use memchr::{memchr, memchr2};

use super::limits::WriteError;

/// How wide a line may be, and what was measured of the current one.
pub(super) struct Layout {
    /// The characters of a line, with its indentation.
    width: usize,
    /// The characters of every element that can be opened, in the order in
    /// which they start; [`TOO_WIDE`] if there is a line break in it.
    // bounded: 4 bytes for each, which takes far more in the event.
    widths: Vec<u32>,
    /// The opened text, kept to use its allocation again.
    // bounded: by the event limit.
    text: Vec<u8>,
}

const TOO_WIDE: u32 = u32::MAX;

/// How long the opened text may become.
pub(super) struct Room {
    /// The bytes that are left of the limit.
    pub(super) bytes: usize,
    /// The limit to name in an error.
    pub(super) limit: usize,
}

/// Reads the elements of a line in order.
struct Parts<'a> {
    line: &'a [u8],
    at: usize,
    /// The number of [`Mark::Open`] so far.
    groups: usize,
}

/// What starts or ends at a place in the line.
enum Mark<'a> {
    /// An element that is never opened: it is empty, or has a text, in which
    /// white space counts, or has only one element that is one of these.
    Leaf(&'a [u8]),
    /// The start tag of an element that can be opened.
    Open(&'a [u8]),
    /// An end tag.
    Close(&'a [u8]),
}

impl<'a> Parts<'a> {
    const fn new(line: &'a [u8]) -> Self {
        Self {
            line,
            at: 0,
            groups: 0,
        }
    }

    /// The next mark. This counts tags, so it needs two things of the encoder:
    /// `<` and `>` are escaped everywhere but in tags, and a literal always has an
    /// end tag, also when it is empty.
    fn next(&mut self) -> Option<Mark<'a>> {
        let start = self.at;
        let rest = self.line.get(start + 1..)?;
        self.pass_tag();
        let tag = &self.line[start..self.at];
        if rest.first() == Some(&b'/') {
            return Some(Mark::Close(tag));
        }
        if tag.ends_with(b"/>") {
            return Some(Mark::Leaf(tag));
        }
        let length = rest.iter().position(|byte| matches!(byte, b' ' | b'>'));
        let name = &rest[..length.unwrap_or(rest.len())];
        let other_tags = match name {
            b"Literal" | b"IRI" | b"AbbreviatedIRI" => 1,
            b"ObjectInverseOf" => 2,
            // With a literal, which has two.
            b"FacetRestriction" => 3,
            _ => 0,
        };
        if other_tags > 0 {
            for _ in 0..other_tags {
                self.pass_tag();
            }
            return Some(Mark::Leaf(&self.line[start..self.at]));
        }
        self.groups += 1;
        Some(Mark::Open(tag))
    }

    /// Pass everything up to the end of the next tag.
    fn pass_tag(&mut self) {
        let rest = &self.line[self.at..];
        self.at += memchr(b'>', rest).map_or(rest.len(), |length| length + 1);
    }

    /// Pass the rest of an element of which the start tag was read, and
    /// return its text from `start`.
    fn whole(&mut self, start: usize) -> &'a [u8] {
        let mut depth = 1usize;
        while depth > 0 {
            match self.next() {
                Some(Mark::Open(_)) => depth += 1,
                Some(Mark::Close(_)) => depth -= 1,
                Some(Mark::Leaf(_)) => {}
                None => break,
            }
        }
        &self.line[start..self.at]
    }
}

impl Layout {
    /// The step of the indentation. Every member of the ontology has one.
    pub(super) const INDENT: &'static str = "    ";

    pub(super) const fn new(width: usize) -> Self {
        Self {
            width,
            widths: Vec::new(),
            text: Vec::new(),
        }
    }

    /// Lay out the event that starts at `start` in `bytes`, after its
    /// indentation. It is one line but for the line breaks in its literals.
    pub(super) fn apply(
        &mut self,
        bytes: &mut Vec<u8>,
        start: usize,
        room: &Room,
    ) -> Result<(), WriteError> {
        let Some(line) = bytes[start..].strip_suffix(b"\n") else {
            return Ok(());
        };
        if line.len() + Self::INDENT.len() <= self.width && !Self::has_break(line) {
            return Ok(());
        }
        self.measure(line);
        if self.widths.first().is_none_or(|&width| self.fits(width, 1)) {
            return Ok(());
        }
        self.write(line, room)?;
        bytes.truncate(start);
        bytes.extend_from_slice(&self.text);
        Ok(())
    }

    fn has_break(text: &[u8]) -> bool {
        memchr2(b'\n', b'\r', text).is_some()
    }

    /// Whether an element of `width` characters fits at this depth.
    const fn fits(&self, width: u32, depth: usize) -> bool {
        width != TOO_WIDE && width as usize + depth * Self::INDENT.len() <= self.width
    }

    /// Find the width of every element that can be opened.
    fn measure(&mut self, line: &[u8]) {
        self.widths.clear();
        // Then every byte is a character of the same line.
        let is_plain = line.is_ascii() && !Self::has_break(line);
        // bounded: by the depth limits of the encoder.
        let mut open: Vec<(usize, usize, usize)> = Vec::new();
        let mut parts = Parts::new(line);
        let (mut counted, mut characters, mut breaks) = (0, 0, 0);
        while let Some(mark) = parts.next() {
            let (before, breaks_before) = (characters, breaks);
            let text = &line[counted..parts.at];
            counted = parts.at;
            if is_plain {
                characters += text.len();
            } else {
                for &byte in text {
                    // The other bytes of a character start with the bits 10.
                    characters += usize::from(byte & 0xC0 != 0x80);
                    breaks += usize::from(matches!(byte, b'\n' | b'\r'));
                }
            }
            match mark {
                Mark::Open(_) => {
                    open.push((self.widths.len(), before, breaks_before));
                    self.widths.push(TOO_WIDE);
                }
                Mark::Close(_) => {
                    if let Some((index, start, breaks_before)) = open.pop()
                        && breaks == breaks_before
                    {
                        self.widths[index] = u32::try_from(characters - start).unwrap_or(TOO_WIDE);
                    }
                }
                Mark::Leaf(_) => {}
            }
        }
    }

    /// Write `line` with every element opened that does not fit.
    fn write(&mut self, line: &[u8], room: &Room) -> Result<(), WriteError> {
        self.text.clear();
        // The first element has its indentation already.
        let mut depth = 1;
        let mut parts = Parts::new(line);
        while let Some(mark) = parts.next() {
            if matches!(mark, Mark::Close(_)) {
                depth -= 1;
            }
            if !self.text.is_empty() {
                self.start_line(depth, room)?;
            }
            match mark {
                Mark::Open(tag) if !self.fits(self.widths[parts.groups - 1], depth) => {
                    self.append(tag, room)?;
                    depth += 1;
                }
                Mark::Open(tag) => {
                    let start = parts.at - tag.len();
                    self.append(parts.whole(start), room)?;
                }
                Mark::Leaf(element) | Mark::Close(element) => self.append(element, room)?,
            }
        }
        self.append(b"\n", room)
    }

    /// Start a line at `depth`.
    fn start_line(&mut self, depth: usize, room: &Room) -> Result<(), WriteError> {
        self.append(b"\n", room)?;
        for _ in 0..depth {
            self.append(Self::INDENT.as_bytes(), room)?;
        }
        Ok(())
    }

    fn append(&mut self, text: &[u8], room: &Room) -> Result<(), WriteError> {
        if text.len() > room.bytes - self.text.len() {
            return Err(WriteError::EventLimit { limit: room.limit });
        }
        self.text.extend_from_slice(text);
        Ok(())
    }
}
