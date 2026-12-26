//! Write limits and typed write failures.
use std::{io, num::NonZeroUsize};

use rdf_structural_model::DocumentPosition;

use crate::PrefixDeclarationError;

/// Limits on one encoded event and stored prefix declarations.
#[derive(Clone, Copy, Debug)]
pub struct WriteLimits {
    /// Maximum bytes per event, including XML escaping and markup.
    pub event_bytes: NonZeroUsize,
    /// Maximum number of distinct prefix declarations.
    pub prefixes: usize,
}

/// A sink, event-order, capability, or resource failure.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("OWL/XML output I/O failed: {0}")]
    Io(#[source] io::Error),
    #[error("event is out of OWL/XML document order")]
    Order,
    #[error("unsupported OWL/XML output construct: {0}")]
    Unsupported(&'static str),
    #[error("encoded OWL/XML event exceeds the {limit}-byte budget")]
    EventLimit { limit: usize },
    #[error(transparent)]
    Prefix(#[from] PrefixDeclarationError),
    /// XML does not allow this comment. Nothing of the event was written,
    /// so it can be written again without the comment.
    #[error("the comment at line {} of its document cannot be written in XML: {reason}", position.line())]
    Comment {
        position: DocumentPosition,
        reason: &'static str,
    },
    #[error("writer stopped after an unsuccessful or interrupted sink operation")]
    Stopped,
}
