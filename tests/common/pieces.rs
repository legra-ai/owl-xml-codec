//! A source that divides its document into reads.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};

/// Delivers at most `size` bytes per read, then ends or fails.
pub struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    fail: bool,
    /// Whether every read is pending once before it delivers.
    waits: bool,
    waited: bool,
}

impl<'a> Pieces<'a> {
    pub const fn new(document: &'a [u8], size: usize) -> Self {
        Self {
            rest: document,
            size,
            fail: false,
            waits: false,
            waited: false,
        }
    }

    /// Fail with an I/O error where the document would end.
    pub const fn failing(mut self) -> Self {
        self.fail = true;
        self
    }

    /// Let every read wait once.
    pub const fn waiting(mut self) -> Self {
        self.waits = true;
        self
    }
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.waits && !std::mem::replace(&mut self.waited, true) {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        self.waited = false;
        if self.rest.is_empty() && self.fail {
            return Poll::Ready(Err(io::Error::other("lost")));
        }
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}
