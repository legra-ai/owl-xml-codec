//! Reading comments with what they belong to.

use std::num::NonZeroUsize;

use tokio::io::AsyncRead;

use crate::{Comment, CommentPlace, Occurrences, OwlXmlReader};

impl<R: AsyncRead + Unpin> OwlXmlReader<R> {
    /// Keep the comments, for [`Self::take_comments`]. Set this before
    /// reading. At most `limit` bytes of comments are held, those that were
    /// not taken yet included; more is
    /// [`Error::CommentLimit`](crate::Error::CommentLimit).
    #[must_use]
    pub fn with_comments(mut self, limit: NonZeroUsize) -> Self {
        self.comments.capture(limit);
        self
    }

    /// The comments that were not taken yet, in the order of the document.
    /// Call it after every event, and once more when
    /// [`next_event`](Self::next_event) has returned `None`; then none is
    /// missing.
    ///
    /// A comment with a line of its own belongs to the event that comes
    /// next. A comment at the end of a line belongs to the event that ends
    /// there, the last one if there are several. It comes with the event
    /// after that, because an event is returned before the rest of its line
    /// is read. The header is the event of the root's start tag. A comment in
    /// a member of the ontology is within its event. Comments after the last
    /// member have the place above an event that never comes. Comments before
    /// the root element belong to the document if an empty line follows them,
    /// and otherwise to the header.
    #[must_use]
    pub fn take_comments(&mut self) -> Vec<(CommentPlace, Comment)> {
        self.comments.take()
    }

    /// The number of comments so far, kept or not. All of them are counted
    /// once the reader has returned `None`, but for the
    /// [`doctype_comments`](Self::doctype_comments).
    pub const fn comments(&self) -> Occurrences {
        self.comments.seen()
    }

    /// The number of comments in the document type declaration. The reader
    /// never keeps them, also not [`with_comments`](Self::with_comments), so a
    /// program that writes the document again loses them.
    pub const fn doctype_comments(&self) -> Occurrences {
        self.doctype_comments
    }

    /// The number of processing instructions so far, those in the document
    /// type declaration included. The reader keeps none, so a program that writes the document
    /// again loses them. The XML declaration is no processing instruction.
    pub const fn instructions(&self) -> Occurrences {
        self.instructions
    }
}
