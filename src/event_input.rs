use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

/// The buffered, bounded input of the XML tokenizer, in one layer.
///
/// Reads the source ahead by at most one block, never takes more than the
/// document limit from it, and gives the tokenizer at most one configured
/// event's bytes per event. Excess data produces an error before the
/// tokenizer can accumulate it.
pub(crate) struct EventInput<R> {
    source: R,
    // bounded: one read-ahead block, fixed at construction.
    block: Box<[u8]>,
    start: usize,
    end: usize,
    /// Bytes the source may still deliver.
    unread: u64,
    /// Bytes the current event may still consume.
    remaining: usize,
    exceeded: bool,
}

impl<R> EventInput<R> {
    /// Read `source` ahead by blocks of `read_ahead` bytes, taking at most
    /// `limit` bytes from it.
    pub(crate) fn new(source: R, read_ahead: usize, limit: u64) -> Self {
        Self {
            source,
            block: vec![0; read_ahead].into_boxed_slice(),
            start: 0,
            end: 0,
            unread: limit,
            remaining: 0,
            exceeded: false,
        }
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
}

impl<R: AsyncRead + Unpin> AsyncBufRead for EventInput<R> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        if this.start == this.end && this.unread > 0 {
            let capacity = usize::try_from(this.unread).map_or(this.block.len(), |unread| {
                unread.min(this.block.len())
            });
            let mut block = ReadBuf::new(&mut this.block[..capacity]);
            ready!(Pin::new(&mut this.source).poll_read(cx, &mut block))?;
            let filled = block.filled().len();
            this.start = 0;
            this.end = filled;
            this.unread -= filled as u64;
        }
        let bytes = &this.block[this.start..this.end];
        if this.remaining == 0 && !bytes.is_empty() {
            this.exceeded = true;
            return Poll::Ready(Err(io::Error::other("XML event input budget exhausted")));
        }
        Poll::Ready(Ok(&bytes[..bytes.len().min(this.remaining)]))
    }

    fn consume(self: Pin<&mut Self>, amount: usize) {
        let this = self.get_mut();
        this.remaining -= amount;
        this.start += amount;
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
