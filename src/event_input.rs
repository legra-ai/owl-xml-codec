use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

/// Gives the XML tokenizer at most one configured event's bytes per call.
/// Excess data produces an error before the tokenizer can accumulate it.
pub(crate) struct EventInput<R> {
    inner: R,
    remaining: usize,
    exceeded: bool,
}

impl<R> EventInput<R> {
    pub(crate) const fn new(inner: R) -> Self {
        Self {
            inner,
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

    pub(crate) const fn inner(&self) -> &R {
        &self.inner
    }
}

impl<R: AsyncBufRead + Unpin> AsyncBufRead for EventInput<R> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        let bytes = ready!(Pin::new(&mut this.inner).poll_fill_buf(cx))?;
        if this.remaining == 0 && !bytes.is_empty() {
            this.exceeded = true;
            return Poll::Ready(Err(io::Error::other("XML event input budget exhausted")));
        }
        Poll::Ready(Ok(&bytes[..bytes.len().min(this.remaining)]))
    }

    fn consume(self: Pin<&mut Self>, amount: usize) {
        let this = self.get_mut();
        this.remaining -= amount;
        Pin::new(&mut this.inner).consume(amount);
    }
}

impl<R: AsyncBufRead + Unpin> AsyncRead for EventInput<R> {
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
