//! The OWL/XML prefix table shared by the reader and the writer.
//!
//! Prefix-name grammar, expansion of `abbreviatedIRI` values, and IRI
//! abbreviation are all delegated to [`iri_namespace::PrefixMap`] with
//! [`NameSyntax::OwlXml`] (SPARQL 1.0 `PN_PREFIX` / `PN_LOCAL`). This module
//! only adds the OWL/XML document rules: a bounded table and no
//! redeclaration of a prefix name, not even to the same IRI.

use iri_namespace::{
    Abbreviation, Declaration, ExpansionError, LocalGrammar, NameSyntax, PrefixLabel, PrefixMap,
    PrefixMapError, RedeclarationPolicy,
};
use iri_rfc3987::Iri;

/// The name syntax of every OWL/XML prefixed name.
const SYNTAX: NameSyntax = NameSyntax::OwlXml;

/// A rejected OWL/XML `Prefix` declaration.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PrefixDeclarationError {
    /// The name is not an OWL/XML prefix name (SPARQL `PN_PREFIX` or empty).
    #[error("invalid OWL/XML prefix name {0:?}")]
    InvalidName(String),
    /// The name was already declared in this document.
    #[error("duplicate OWL/XML prefix declaration for {:?}", .label.as_str())]
    Duplicate {
        /// The redeclared prefix name.
        label: PrefixLabel<String>,
        /// The rejected redeclaration to a different IRI, when it was one.
        #[source]
        rebinding: Option<PrefixMapError>,
    },
    /// The table already holds its configured maximum of declarations.
    #[error("OWL/XML prefix table exceeds {limit} declarations")]
    Limit {
        /// The configured maximum.
        limit: usize,
    },
}

/// The bounded, document-scoped OWL/XML prefix table.
pub(crate) struct PrefixTable {
    // bounded: capped by `limit` declarations.
    map: PrefixMap,
    limit: usize,
}

impl PrefixTable {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            map: PrefixMap::new(RedeclarationPolicy::Reject),
            limit,
        }
    }

    /// Validate a `Prefix/@name` value as an OWL/XML prefix name.
    pub(crate) fn label(name: String) -> Result<PrefixLabel<String>, PrefixDeclarationError> {
        match PrefixLabel::try_new(name) {
            Ok(label) if SYNTAX.accepts_prefix(&label) => Ok(label),
            Ok(label) => Err(PrefixDeclarationError::InvalidName(
                label.as_str().to_owned(),
            )),
            Err(error) => Err(PrefixDeclarationError::InvalidName(error.label)),
        }
    }

    /// Check that `label` could be declared, without declaring it.
    pub(crate) fn check(&self, label: &PrefixLabel<String>) -> Result<(), PrefixDeclarationError> {
        if !SYNTAX.accepts_prefix(label) {
            return Err(PrefixDeclarationError::InvalidName(
                label.as_str().to_owned(),
            ));
        }
        if self.map.get(label.as_str()).is_some() {
            return Err(PrefixDeclarationError::Duplicate {
                label: label.clone(),
                rebinding: None,
            });
        }
        if self.map.len() >= self.limit {
            return Err(PrefixDeclarationError::Limit { limit: self.limit });
        }
        Ok(())
    }

    /// Declare `label` for `iri`, refusing any redeclaration.
    pub(crate) fn declare(
        &mut self,
        label: PrefixLabel<String>,
        iri: Iri<String>,
    ) -> Result<(), PrefixDeclarationError> {
        self.check(&label)?;
        match self.map.declare(label.clone(), iri) {
            Ok(Declaration::Added) => Ok(()),
            Ok(Declaration::Unchanged | Declaration::Replaced { .. }) => {
                Err(PrefixDeclarationError::Duplicate {
                    label,
                    rebinding: None,
                })
            }
            Err(error) => Err(PrefixDeclarationError::Duplicate {
                label,
                rebinding: Some(error),
            }),
        }
    }

    /// Expand an `abbreviatedIRI` value (`prefix:local`).
    pub(crate) fn expand(&self, abbreviated: &str) -> Result<Iri<String>, ExpansionError> {
        self.map.expand_prefixed_name(abbreviated, SYNTAX)
    }

    /// Abbreviate `iri` against the declared prefixes.
    pub(crate) fn abbreviate<'a>(&'a self, iri: &'a Iri<String>) -> Abbreviation<'a> {
        self.map.abbreviate(iri, SYNTAX)
    }

    /// Render an [`Abbreviation::Prefixed`] in OWL/XML form.
    pub(crate) fn render(abbreviation: &Abbreviation<'_>) -> String {
        abbreviation.render(SYNTAX)
    }
}

/// XML Namespaces `NCName` checks (node IDs, namespace prefixes, names).
pub(crate) struct NcName;

impl NcName {
    pub(crate) fn is_valid(value: &str) -> bool {
        LocalGrammar::NcName.validate(value).is_ok()
    }
}
