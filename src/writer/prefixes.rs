//! The writer's prefixes and the names it writes with them.

use iri_namespace::{
    Abbreviator, IriPlace, PrefixBinding, PrefixLabel, PrefixMap, RedeclarationPolicy,
};
use iri_rfc3987::Iri;

use crate::{
    PrefixDeclarationError,
    prefix_table::{PrefixTable, SYNTAX},
};

/// The prefixes of the document being written: at most `limit`, each declared
/// once.
pub(super) struct WriterPrefixes {
    names: Abbreviator,
    limit: usize,
}

impl WriterPrefixes {
    pub(super) fn new(limit: usize) -> Self {
        let map = PrefixMap::new(RedeclarationPolicy::Reject);
        Self {
            names: Abbreviator::new(map, SYNTAX),
            limit,
        }
    }

    /// Check that `label` could be declared, without declaring it.
    pub(super) fn check(&self, label: &PrefixLabel<String>) -> Result<(), PrefixDeclarationError> {
        PrefixTable::check_in(self.names.prefixes(), label, self.limit)
    }

    /// Declare `label` for `iri`, refusing any redeclaration.
    pub(super) fn declare(
        &mut self,
        label: PrefixLabel<String>,
        iri: Iri<String>,
    ) -> Result<(), PrefixDeclarationError> {
        self.check(&label)?;
        let binding = PrefixBinding::new(label.clone(), iri);
        PrefixTable::added(self.names.declare_binding(binding), &label)
    }

    /// Append the prefixed name of `iri`, or say that it has none.
    ///
    /// SPARQL 1.0 `PN_PREFIX` and `PN_LOCAL` have no XML markup characters:
    /// the name needs no references.
    #[inline]
    pub(super) fn append_name(
        &mut self,
        iri: &Iri<String>,
        place: IriPlace,
        text: &mut Vec<u8>,
    ) -> bool {
        !self.names.prefixes().is_empty() && self.names.append_name(iri.as_str(), place, text)
    }
}

#[cfg(test)]
mod tests;
