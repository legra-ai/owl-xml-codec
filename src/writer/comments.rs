//! Writing comments around the events.

use owl_structural_model::{Comment, EventComments};

use super::{encoder::Encoder, limits::WriteError};
use crate::document::check_text;

impl Encoder<'_> {
    /// The comments above an event. Without an empty line before the header,
    /// the comments of the document would be above it too.
    pub(super) fn comments_above(
        &mut self,
        comments: EventComments<'_>,
        needs_space: bool,
    ) -> Result<(), WriteError> {
        if needs_space {
            self.append("\n")?;
        }
        self.own_lines(comments.above)
    }

    /// The comments beside the event that was just encoded.
    pub(super) fn comments_beside(
        &mut self,
        comments: EventComments<'_>,
    ) -> Result<(), WriteError> {
        let Some(last) = comments.beside.last() else {
            return Ok(());
        };
        // Every event ends with a line break, which now comes later.
        self.bytes.pop();
        for comment in comments.beside {
            self.append(" ")?;
            self.comment(comment)?;
        }
        self.append(if last.is_detached() { "\n\n" } else { "\n" })
    }

    /// Comments that each have lines of their own.
    pub(super) fn own_lines(&mut self, comments: &[Comment]) -> Result<(), WriteError> {
        for comment in comments {
            self.comment(comment)?;
            self.append(if comment.is_detached() { "\n\n" } else { "\n" })?;
        }
        Ok(())
    }

    fn comment(&mut self, comment: &Comment) -> Result<(), WriteError> {
        let refused = |reason| WriteError::Comment {
            position: comment.position(),
            reason,
        };
        let text = comment.text();
        if text.contains("--") {
            return Err(refused("it has two hyphens in a row"));
        }
        if text.ends_with('-') {
            return Err(refused("it ends with a hyphen"));
        }
        check_text(text).map_err(|_| refused("it has a character that XML does not allow"))?;
        self.append("<!--")?;
        for (index, line) in comment.lines().enumerate() {
            if index > 0 {
                self.append("\n")?;
            }
            self.append(line)?;
        }
        self.append("-->")
    }
}
