//! Write limits and typed write failures.
use std::{io, num::NonZeroUsize};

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
    /// The writer no longer returns this: the reader keeps an absolute IRI as
    /// it is written, so every IRI can be written.
    #[error("OWL/XML base resolution would change the absolute IRI")]
    IriResolution,
    #[error("writer stopped after an unsuccessful or interrupted sink operation")]
    Stopped,
}
