use std::io::{self, BufRead, Read};
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

use crate::budget::MemoryPlan;
use crate::next_event::NextEvent;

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
    }

    pub(crate) const fn exceeded(&self) -> bool {
        self.exceeded
    }

    /// Whether the source has delivered all the bytes it may.
    pub(crate) const fn limit_reached(&self) -> bool {
        self.unread == 0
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

impl<R: AsyncRead + Unpin> AsyncBufRead for EventInput<R> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        if this.start == this.end && this.unread > 0 {
            if this.block.len() < this.next_block {
                // Nothing needs copying, so the old block goes first.
                this.block = Vec::new();
                this.block = vec![0; this.next_block];
            }
            let capacity = usize::try_from(this.unread)
                .map_or(this.block.len(), |unread| unread.min(this.block.len()));
            let mut block = ReadBuf::new(&mut this.block[..capacity]);
            ready!(Pin::new(&mut this.source).poll_read(cx, &mut block))?;
            let filled = block.filled().len();
            if filled == this.block.len() {
                // The source may have had more to give.
                this.next_block = (2 * filled).min(this.max_block);
            }
            this.ended = filled == 0;
            this.start = 0;
            this.end = filled;
            this.unread -= filled as u64;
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
