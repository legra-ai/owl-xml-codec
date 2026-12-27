use std::io::{self, BufRead, Read};
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use rdf_structural_model::DocumentPosition;
use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};
use xml_input::{CharacterEncoding, EncodingError, ReadError, Utf8Source};

use crate::Error;
use crate::budget::MemoryPlan;
use crate::next_event::NextEvent;

/// The UTF-8 byte order mark, which may open a document.
const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

/// The buffered, bounded input of the XML tokenizer, in one layer.
///
/// Reads the source ahead by at most one block of text in UTF-8, and gives the tokenizer at most one configured
/// event's bytes per event. Excess data produces an error before the
/// tokenizer can accumulate it.
pub(crate) struct EventInput<R> {
    source: Utf8Source<R>,
    // bounded: one read-ahead block of at most `max_block` bytes.
    block: Vec<u8>,
    start: usize,
    end: usize,
    /// The document position of the block's first byte.
    front: DocumentPosition,
    /// The place of the last comment or processing instruction in the block,
    /// or `front`, from which the next one is counted.
    counted: (usize, DocumentPosition),
    /// The index of the block at which the current event starts, or
    /// [`Self::EARLIER`].
    event: usize,
    /// Where the current event starts, when that was in an earlier block.
    earlier: DocumentPosition,
    /// The start of the ontology event that was marked last, as `event`, and
    /// where it is when that was in an earlier block.
    member: usize,
    earlier_member: DocumentPosition,
    /// The place of the last member in the block whose place was asked for,
    /// or `front`, from which the next one is counted.
    counted_member: (usize, DocumentPosition),
    /// The size of the block from the next read on.
    next_block: usize,
    /// The size up to which reads that fill the block double it.
    max_block: usize,
    /// The index of the block up to which `passed` counts, and how many bytes
    /// of the document end there.
    passed: (usize, u64),
    /// Bytes the current event may still consume.
    remaining: usize,
    exceeded: bool,
    /// Whether the block may be in another encoding than the document.
    is_decoded: bool,
    /// Whether the source reported its end.
    ended: bool,
    /// Why the source has no more text.
    failure: Option<EncodingError>,
}

impl<R> EventInput<R> {
    /// The current event started in a block that has been replaced since.
    const EARLIER: usize = usize::MAX;

    /// Read `source` ahead by blocks as `memory` plans them, in the
    /// allocation of `block`.
    pub(crate) fn new(source: Utf8Source<R>, memory: MemoryPlan, mut block: Vec<u8>) -> Self {
        block.truncate(memory.max_input);
        block.shrink_to_fit();
        Self {
            source,
            // A larger block left by an earlier document is used in full.
            next_block: memory.first_input.max(block.len()),
            max_block: memory.max_input,
            block,
            start: 0,
            end: 0,
            front: DocumentPosition::START,
            counted: (0, DocumentPosition::START),
            event: 0,
            earlier: DocumentPosition::START,
            member: 0,
            earlier_member: DocumentPosition::START,
            counted_member: (0, DocumentPosition::START),
            passed: (0, 0),
            remaining: 0,
            exceeded: false,
            is_decoded: true,
            ended: false,
            failure: None,
        }
    }

    /// The block, for another document. Its bytes are never read again.
    pub(crate) fn into_block(self) -> Vec<u8> {
        self.block
    }

    pub(crate) fn begin(&mut self, limit: usize) {
        self.remaining = limit;
        self.exceeded = false;
        self.event = self.start;
    }

    pub(crate) const fn exceeded(&self) -> bool {
        self.exceeded
    }

    /// Why the tokenizer could not read an event, of which it has the bytes
    /// `event`, from a document of at most `limit` bytes.
    #[cold]
    pub(crate) fn read_error(&self, error: quick_xml::Error, event: &[u8], limit: usize) -> Error {
        let wrong = match (&self.failure, error) {
            (Some(failure), _) => failure.clone(),
            // The source failed, perhaps within a character.
            (None, quick_xml::Error::Io(error)) => return Error::Io(error),
            (None, error) => match self.malformed(event) {
                Some(wrong) => wrong,
                None => return Error::Xml(error),
            },
        };
        // The limit may have cut the last character.
        if self.delivered() > limit as u64 {
            return Error::InputLimit { limit };
        }
        Error::Encoding(wrong)
    }

    /// What is wrong in the current `event`. The source does not check a
    /// document in UTF-8. The tokenizer does, but does not tell the place.
    fn malformed(&self, event: &[u8]) -> Option<EncodingError> {
        let valid = std::str::from_utf8(event).err()?.valid_up_to();
        let place = self.after(self.event_position(), &event[..valid]);
        Some(EncodingError::Malformed {
            encoding: CharacterEncoding::UTF_8,
            byte_offset: place.byte_offset(),
            line: place.line(),
        })
    }

    /// The document as the source gives it.
    pub(crate) const fn source(&self) -> &Utf8Source<R> {
        &self.source
    }

    /// How many bytes the source has delivered.
    pub(crate) const fn delivered(&self) -> u64 {
        self.source.bytes_read()
    }

    /// The number of bytes of the document the tokenizer has consumed.
    #[inline]
    pub(crate) fn consumed(&mut self) -> u64 {
        if self.is_decoded {
            self.consumed_undecoded()
        } else {
            self.front.byte_offset() + self.start as u64
        }
    }

    /// The same for a block that was decoded, of which only the new part is
    /// counted.
    #[cold]
    fn consumed_undecoded(&mut self) -> u64 {
        let (from, before) = self.passed;
        let passed = before + self.source.source_len(&self.block[from..self.start]);
        self.passed = (self.start, passed);
        // A place can be inexact, but the end is not.
        if self.ended && self.start == self.end {
            self.delivered()
        } else {
            passed.min(self.delivered())
        }
    }

    /// The place after `text` of the block, which follows `position`.
    pub(crate) fn after(&self, position: DocumentPosition, text: &[u8]) -> DocumentPosition {
        let bytes = self.source.source_len(text);
        DocumentPosition::new(
            position.byte_offset().saturating_add(bytes),
            position.after(text).line(),
        )
    }

    /// Where the current event starts. Only blocks that were read to their
    /// end are counted on the way, so events carry no position.
    pub(crate) fn event_position(&self) -> DocumentPosition {
        if self.event == Self::EARLIER {
            self.earlier
        } else {
            self.after(self.front, &self.block[..self.event])
        }
    }

    /// Where the current event starts, for comments and processing
    /// instructions in the order of the document: the bytes before them are
    /// counted once for all of them.
    pub(crate) fn skipped_position(&mut self) -> DocumentPosition {
        if self.event == Self::EARLIER {
            return self.earlier;
        }
        let (from, position) = self.counted;
        let position = self.after(position, &self.block[from..self.event]);
        self.counted = (self.event, position);
        position
    }

    /// Let an ontology event start where the current XML event does.
    #[inline]
    pub(crate) fn mark_member(&mut self) {
        self.member = self.event;
        if self.event == Self::EARLIER {
            self.earlier_member = self.earlier;
        }
    }

    /// Where the ontology event starts that was marked last. The marks follow
    /// the order of the document, so its bytes are counted once for all calls.
    pub(crate) fn member_position(&mut self) -> DocumentPosition {
        if self.member == Self::EARLIER {
            return self.earlier_member;
        }
        let (from, position) = self.counted_member;
        let position = self.after(position, &self.block[from..self.member]);
        self.counted_member = (self.member, position);
        position
    }

    /// Empty the block, whose bytes are all consumed.
    fn leave_block(&mut self) {
        let mut position = self.front;
        let mut counted = 0;
        // The current XML event does not start before the marked one.
        if self.member != Self::EARLIER {
            position = self.after(position, &self.block[..self.member]);
            counted = self.member;
            self.earlier_member = position;
            self.member = Self::EARLIER;
        }
        if self.event != Self::EARLIER {
            position = self.after(position, &self.block[counted..self.event]);
            counted = self.event;
            self.earlier = position;
            self.event = Self::EARLIER;
        }
        self.front = self.after(position, &self.block[counted..self.end]);
        self.counted = (0, self.front);
        self.counted_member = (0, self.front);
        self.passed = (0, self.front.byte_offset());
        self.start = 0;
        self.end = 0;
    }

    /// Let the first event start after a byte order mark, which the
    /// tokenizer skips. The source never divides it.
    fn skip_mark(&mut self) {
        if self.front == DocumentPosition::START
            && self.block[..self.end].starts_with(BYTE_ORDER_MARK)
        {
            self.event = BYTE_ORDER_MARK.len();
        }
    }

    /// Whether the buffered bytes certainly hold the whole next XML event,
    /// so that the tokenizer can read it through [`BufRead`] without
    /// waiting for input.
    pub(crate) fn holds_next_event(&self) -> bool {
        NextEvent::new(&self.block[self.start..self.end]).is_complete()
    }

    /// The buffered bytes the current event may consume, or the budget error.
    fn available(&mut self) -> io::Result<&[u8]> {
        let bytes = &self.block[self.start..self.end];
        if self.remaining == 0 && !bytes.is_empty() {
            self.exceeded = true;
            return Err(io::Error::other("XML event input budget exhausted"));
        }
        Ok(&bytes[..bytes.len().min(self.remaining)])
    }

    fn advance(&mut self, amount: usize) {
        self.remaining -= amount;
        self.start += amount;
    }
}

/// Buffered bytes only, for an event [`EventInput::holds_next_event`]
/// vouched for: running out of them before the source ended is an error,
/// never a premature end of input.
impl<R> BufRead for EventInput<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.start == self.end && !self.ended {
            return Err(io::Error::other("buffered XML event ended early"));
        }
        self.available()
    }

    fn consume(&mut self, amount: usize) {
        self.advance(amount);
    }
}

impl<R> Read for EventInput<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let bytes = self.fill_buf()?;
        let count = bytes.len().min(buffer.len());
        buffer[..count].copy_from_slice(&bytes[..count]);
        self.advance(count);
        Ok(count)
    }
}

impl<R: AsyncRead + Unpin> EventInput<R> {
    /// Read until there is text to give or the source has ended.
    #[cold]
    fn poll_refill(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.end > 0 && !self.ended {
            self.leave_block();
        }
        if self.ended {
            return Poll::Ready(Ok(()));
        }
        if self.block.len() < self.next_block {
            // Nothing needs copying, so the old block goes first.
            self.block = Vec::new();
            self.block = vec![0; self.next_block];
        }
        let mut block = ReadBuf::new(&mut self.block);
        match ready!(self.source.poll_read(cx, &mut block)) {
            Ok(()) => {}
            Err(ReadError::Io(error)) => return Poll::Ready(Err(error)),
            Err(ReadError::Encoding(error)) => {
                self.failure = Some(error);
                return Poll::Ready(Err(io::Error::other("undecodable XML input")));
            }
        }
        let filled = block.filled().len();
        // A document that is decoded fills at least this much with ASCII.
        self.is_decoded = self.source.needed_room() > 1;
        if filled == self.block.len() || self.is_decoded && filled >= self.block.len() / 4 {
            // The source may have had more to give.
            self.next_block = (2 * self.block.len()).min(self.max_block);
        }
        self.ended = filled == 0;
        self.end = filled;
        self.skip_mark();
        Poll::Ready(Ok(()))
    }
}

impl<R: AsyncRead + Unpin> AsyncBufRead for EventInput<R> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        if this.start == this.end {
            ready!(this.poll_refill(cx))?;
        }
        Poll::Ready(this.available())
    }

    fn consume(self: Pin<&mut Self>, amount: usize) {
        self.get_mut().advance(amount);
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for EventInput<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buffer.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let bytes = ready!(self.as_mut().poll_fill_buf(cx))?;
        let count = bytes.len().min(buffer.remaining());
        buffer.put_slice(&bytes[..count]);
        self.consume(count);
        Poll::Ready(Ok(()))
    }
}
