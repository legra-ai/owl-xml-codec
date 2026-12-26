use std::io::{self, BufRead, Read};
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use rdf_structural_model::DocumentPosition;
use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

use crate::budget::MemoryPlan;
use crate::next_event::NextEvent;

/// The UTF-8 byte order mark, which may open a document.
const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

/// The buffered, bounded input of the XML tokenizer, in one layer.
///
/// Reads the source ahead by at most one block, never takes more than the
/// document limit from it, and gives the tokenizer at most one configured
/// event's bytes per event. Excess data produces an error before the
/// tokenizer can accumulate it.
pub(crate) struct EventInput<R> {
    source: R,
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
    /// The size of the block from the next read on.
    next_block: usize,
    /// The size up to which reads that fill the block double it.
    max_block: usize,
    /// Bytes the source may still deliver.
    unread: u64,
    /// Bytes the current event may still consume.
    remaining: usize,
    exceeded: bool,
    /// Whether the source reported its end.
    ended: bool,
}

impl<R> EventInput<R> {
    /// The current event started in a block that has been replaced since.
    const EARLIER: usize = usize::MAX;

    /// Read `source` ahead by blocks as `memory` plans them, in the
    /// allocation of `block`, taking at most `limit` bytes from it.
    pub(crate) fn new(source: R, memory: MemoryPlan, limit: u64, mut block: Vec<u8>) -> Self {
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
            unread: limit,
            remaining: 0,
            exceeded: false,
            ended: false,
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

    /// The number of bytes the tokenizer has consumed.
    pub(crate) const fn consumed(&self) -> u64 {
        self.front.byte_offset() + self.start as u64
    }

    /// Where the current event starts. Only blocks that were read to their
    /// end are counted on the way, so events carry no position.
    pub(crate) fn event_position(&self) -> DocumentPosition {
        if self.event == Self::EARLIER {
            self.earlier
        } else {
            self.front.after(&self.block[..self.event])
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
        let position = position.after(&self.block[from..self.event]);
        self.counted = (self.event, position);
        position
    }

    /// Empty the block, whose bytes are all consumed.
    fn leave_block(&mut self) {
        let mut position = self.front;
        let mut counted = 0;
        if self.event != Self::EARLIER {
            position = position.after(&self.block[..self.event]);
            counted = self.event;
            self.earlier = position;
            self.event = Self::EARLIER;
        }
        self.front = position.after(&self.block[counted..self.end]);
        self.counted = (0, self.front);
        self.start = 0;
        self.end = 0;
    }

    /// Whether the document has begun with a part of a byte order mark. The
    /// tokenizer recognises the mark only as a whole.
    fn may_open_with_mark(&self) -> bool {
        self.start == 0
            && (1..BYTE_ORDER_MARK.len()).contains(&self.end)
            && self.unread > 0
            && !self.ended
            && self.front == DocumentPosition::START
            && BYTE_ORDER_MARK.starts_with(&self.block[..self.end])
    }

    /// Let the first event start after a byte order mark, which the
    /// tokenizer skips.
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
        if self.start == self.end && !self.ended && self.unread > 0 {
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
    /// Read until there are bytes to give or the source has ended. The
    /// start of the document is read on past a divided byte order mark.
    #[cold]
    fn poll_refill(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self;
        if this.start == this.end && this.end > 0 && this.unread > 0 {
            this.leave_block();
        }
        while this.start == this.end && this.unread > 0 && !this.ended || this.may_open_with_mark()
        {
            if this.end == 0 && this.block.len() < this.next_block {
                // Nothing needs copying, so the old block goes first.
                this.block = Vec::new();
                this.block = vec![0; this.next_block];
            }
            let free = this.block.len() - this.end;
            let free = usize::try_from(this.unread).map_or(free, |unread| unread.min(free));
            let mut block = ReadBuf::new(&mut this.block[this.end..this.end + free]);
            ready!(Pin::new(&mut this.source).poll_read(cx, &mut block))?;
            let filled = block.filled().len();
            if filled == this.block.len() {
                // The source may have had more to give.
                this.next_block = (2 * filled).min(this.max_block);
            }
            this.ended = filled == 0;
            this.end += filled;
            this.unread -= filled as u64;
            this.skip_mark();
        }
        Poll::Ready(Ok(()))
    }
}

impl<R: AsyncRead + Unpin> AsyncBufRead for EventInput<R> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        // A byte order mark can only be incomplete before any byte is taken.
        if this.start == this.end || this.start == 0 {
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
