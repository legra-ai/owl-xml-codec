//! Finds the comments and processing instructions of a DOCTYPE, which is one
//! XML event with all that is in it.

use memchr::memmem;
use tokio::io::AsyncRead;

use super::OwlXmlReader;

/// What a DOCTYPE has beside its declarations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Note {
    Comment,
    Instruction,
}

/// The notes of a valid DOCTYPE, in order, each with the offset at which it
/// starts. Quoted text has none, whatever it looks like.
struct DoctypeNotes<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> DoctypeNotes<'a> {
    const fn new(text: &'a [u8]) -> Self {
        Self { text, at: 0 }
    }

    /// Pass everything up to the end of the next `delimiter`.
    fn pass(&mut self, delimiter: &[u8]) {
        let rest = &self.text[self.at..];
        let found = memmem::find(rest, delimiter);
        self.at += found.map_or(rest.len(), |start| start + delimiter.len());
    }
}

impl Iterator for DoctypeNotes<'_> {
    type Item = (usize, Note);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let rest = &self.text[self.at..];
            let start = self.at + memchr::memchr3(b'<', b'"', b'\'', rest)?;
            self.at = start + 1;
            let (note, end): (_, &[u8]) = match &self.text[start..] {
                [b'<', b'!', b'-', b'-', ..] => {
                    self.at = start + b"<!--".len();
                    (Some(Note::Comment), b"-->")
                }
                [b'<', b'?', ..] => (Some(Note::Instruction), b"?>"),
                [b'"', ..] => (None, b"\""),
                [b'\'', ..] => (None, b"'"),
                _ => continue,
            };
            self.pass(end);
            if let Some(note) = note {
                return Some((start, note));
            }
        }
    }
}

impl<R: AsyncRead + Unpin> OwlXmlReader<R> {
    /// Count the notes of the DOCTYPE that was just read.
    #[cold]
    pub(super) fn count_doctype_notes(&mut self) {
        let input = self.source.get_ref();
        let mut position = input.event_position();
        let mut counted = 0;
        for (start, note) in DoctypeNotes::new(&self.buffer) {
            position = input.after(position, &self.buffer[counted..start]);
            counted = start;
            match note {
                Note::Comment => self.doctype_comments.add(position),
                Note::Instruction => self.instructions.add(position),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DoctypeNotes, Note};

    #[test]
    fn quoted_text_has_no_notes() {
        let text = "<!DOCTYPE a SYSTEM \"it's\" [<!--\"--><!ENTITY b '<!--\"-->'>\
                    <?p 'x\" <!-- ?><!ENTITY c \"<?q?>'\"><!--'-->]>";
        let notes: Vec<_> = DoctypeNotes::new(text.as_bytes()).collect();
        let at = |found: &str| text.find(found).unwrap();
        assert_eq!(
            notes,
            [
                (at("<!--\"--><!"), Note::Comment),
                (at("<?p"), Note::Instruction),
                (at("<!--'"), Note::Comment),
            ]
        );
    }
}
