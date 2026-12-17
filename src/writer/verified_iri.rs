//! The check that a full IRI is written with its identity unchanged.

use iri_rfc3987::{Iri, IriRef};

use super::limits::WriteError;
use crate::document::check_text;

/// Checks full IRIs before they are written, remembering the last one that
/// passed: a document repeats the same full IRI, such as a literal's
/// datatype, many times in a row.
#[derive(Default)]
pub(super) struct VerifiedIri {
    // bounded: one IRI, already checked against the per-event byte budget.
    last: String,
}

impl VerifiedIri {
    /// Refuse `value` when it holds a character XML 1.0 cannot carry, or
    /// when a reader would resolve it to a different IRI.
    pub(super) fn verify(&mut self, value: &str) -> Result<(), WriteError> {
        if !self.last.is_empty() && self.last == value {
            return Ok(());
        }
        check_text(value).map_err(|_| WriteError::Unsupported("XML character"))?;
        // Relative resolution cannot use the caller's document base here.
        // An absolute reference may still have dot segments removed by the
        // resolver. Refuse that transformation instead of changing identity.
        let base = Iri::parse("urn:owl-xml:base").expect("valid static absolute IRI");
        let resolved = IriRef::parse(value)
            .map_err(|_| WriteError::IriResolution)?
            .resolve_against(&base)
            .map_err(|_| WriteError::IriResolution)?;
        if resolved.as_str() != value {
            return Err(WriteError::IriResolution);
        }
        value.clone_into(&mut self.last);
        Ok(())
    }
}
