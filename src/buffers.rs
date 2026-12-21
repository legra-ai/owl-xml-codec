//! The allocations one reader hands to the next.

use crate::document::MachineBuffers;

/// The buffers of a finished, failed or abandoned reader, for reading
/// another document with [`OwlXmlReader::with_buffers`].
///
/// Reading many small documents this way allocates the input buffer once
/// and parses the IRIs the documents share once. No state of the previous
/// document remains: its base, prefixes, entities, blank node scope and
/// unread bytes are dropped when the buffers are taken. A remembered IRI is
/// reused only where the next document has the same base, or binds the
/// prefix to the same namespace.
///
/// The buffers hold no source, so a pool of them keeps no file open. They
/// retain at most the memory budget of the reader they came from, the
/// prefix declarations of one document, and about 8 KiB more. A reader with
/// a smaller budget releases what exceeds it.
///
/// [`OwlXmlReader::with_buffers`]: crate::OwlXmlReader::with_buffers
#[derive(Default)]
pub struct ReaderBuffers {
    pub(crate) block: Vec<u8>,
    /// Scratch space for one XML event.
    pub(crate) event: Vec<u8>,
    pub(crate) machine: MachineBuffers,
}

impl ReaderBuffers {
    /// The most scratch space for an XML event that is kept.
    const MAX_EVENT: usize = 4096;

    /// Buffers that no reader has used yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The buffers of a reader.
    pub(crate) fn kept(block: Vec<u8>, mut event: Vec<u8>, machine: MachineBuffers) -> Self {
        event.clear();
        event.shrink_to(Self::MAX_EVENT);
        Self {
            block,
            event,
            machine,
        }
    }
}

impl std::fmt::Debug for ReaderBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReaderBuffers").finish_non_exhaustive()
    }
}
