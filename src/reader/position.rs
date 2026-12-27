//! Where the reader is in the document.

use rdf_structural_model::DocumentPosition;
use tokio::io::AsyncRead;

use super::{OwlXmlReader, State};

impl<R: AsyncRead + Unpin> OwlXmlReader<R> {
    /// Where the document could not be read further: the byte offset and
    /// line of the start of the XML event (tag, text, comment and so on) at
    /// which reading failed. It does not depend on how the source divides
    /// its bytes into reads.
    ///
    /// `None` until reading fails, and also when that says nothing about the
    /// document: the source failed or a read was cancelled.
    pub const fn error_position(&self) -> Option<DocumentPosition> {
        self.failed_at
    }

    /// Where the last event starts that [`Self::next_event`] returned: the
    /// byte offset and line of the start tag of its element, which is the root
    /// element for [`OntologyEvent::Ontology`](crate::OntologyEvent::Ontology). Comments above it come before
    /// that.
    ///
    /// `None` before the first event, and after reading failed or was
    /// cancelled. When the reader has returned `None`, it is still that of the
    /// last event. The bytes and lines are counted once for all calls.
    pub fn event_position(&mut self) -> Option<DocumentPosition> {
        let is_known = self.has_event && !self.pulling && self.state != State::Failed;
        is_known.then(|| self.source.get_mut().member_position())
    }
}
