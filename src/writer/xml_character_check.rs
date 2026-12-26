//! The check that XML can hold the characters of a full IRI.

use super::limits::WriteError;
use crate::document::check_text;

/// Checks full IRIs before they are written, remembering the last one that
/// passed: a document repeats the same full IRI, such as a literal's
/// datatype, many times in a row.
#[derive(Default)]
pub(super) struct XmlCharacterCheck {
    // bounded: one IRI, already checked against the per-event byte budget.
    last: String,
}

impl XmlCharacterCheck {
    /// Refuse `value` when it holds a character XML 1.0 cannot carry.
    pub(super) fn check(&mut self, value: &str) -> Result<(), WriteError> {
        if !self.last.is_empty() && self.last == value {
            return Ok(());
        }
        check_text(value).map_err(|_| WriteError::Unsupported("XML character"))?;
        value.clone_into(&mut self.last);
        Ok(())
    }
}
