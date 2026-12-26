//! The OWL/XML prefix table shared by the reader and the writer.
//!
//! Prefix-name grammar, expansion of `abbreviatedIRI` values, and IRI
//! abbreviation are all delegated to [`iri_namespace::PrefixMap`] with
//! [`NameSyntax::OwlXml`] (SPARQL 1.0 `PN_PREFIX` / `PN_LOCAL`). This module
//! only adds the OWL/XML document rules: a bounded table and no
//! redeclaration of a prefix name, not even to the same IRI.

use std::cell::Cell;

use iri_namespace::{
    Abbreviation, Declaration, ExpansionError, LocalGrammar, NameSyntax, PrefixLabel, PrefixMap,
    PrefixMapError, RedeclarationPolicy,
};
use iri_rfc3987::Iri;

/// The name syntax of every OWL/XML prefixed name.
const SYNTAX: NameSyntax = NameSyntax::OwlXml;
/// The local-name grammar of [`SYNTAX`]: SPARQL 1.0 `PN_LOCAL`, which has
/// no escapes, so a valid lexical local name is its own IRI suffix.
const LOCAL: LocalGrammar = LocalGrammar::PnLocalSparql10;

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
///
/// Besides the [`PrefixMap`] that owns the prefixed-name rules, the table
/// keeps each declared namespace as a parsed [`Iri`], so that expansion
/// appends a local name with [`Iri::with_suffix`] instead of parsing the
/// whole IRI again, and it remembers the binding of the last expansion and
/// of the last abbreviation: consecutive names usually share a namespace.
pub(crate) struct PrefixTable {
    // bounded: capped by `limit` declarations.
    map: PrefixMap,
    limit: usize,
    // bounded: one entry per declaration, capped by `limit`.
    namespaces: Vec<Namespace>,
    /// Indices into `namespaces`, sorted by label: a search compares a few
    /// labels, whatever labels a document chooses.
    // bounded: one entry per declaration, capped by `limit`.
    by_label: Vec<usize>,
    last_expansion: Cell<Option<usize>>,
    last_abbreviation: Cell<Option<usize>>,
}

/// One declared namespace, as a parsed absolute IRI.
struct Namespace {
    label: PrefixLabel<String>,
    iri: Iri<String>,
    /// Whether no other declared namespace extends this one. Only then is
    /// this namespace the longest match of every IRI it is a prefix of.
    maximal: bool,
}

impl PrefixTable {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            map: PrefixMap::new(RedeclarationPolicy::Reject),
            limit,
            namespaces: Vec::new(),
            by_label: Vec::new(),
            last_expansion: Cell::new(None),
            last_abbreviation: Cell::new(None),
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
        match self.map.declare(label.clone(), iri.clone()) {
            Ok(Declaration::Added) => {
                self.remember(label, iri);
                Ok(())
            }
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

    /// Record a declaration the map accepted.
    fn remember(&mut self, label: PrefixLabel<String>, iri: Iri<String>) {
        let text = iri.as_str();
        let maximal = !self.namespaces.iter().any(|other| {
            other.iri.as_str().len() > text.len() && other.iri.as_str().starts_with(text)
        });
        for other in &mut self.namespaces {
            if text.len() > other.iri.as_str().len() && text.starts_with(other.iri.as_str()) {
                other.maximal = false;
            }
        }
        let at = self
            .by_label
            .partition_point(|&index| self.namespaces[index].label.as_str() < label.as_str());
        self.by_label.insert(at, self.namespaces.len());
        self.namespaces.push(Namespace {
            label,
            iri,
            maximal,
        });
        self.last_abbreviation.set(None);
    }

    /// Expand an `abbreviatedIRI` value (`prefix:local`).
    ///
    /// A declared prefix and a valid local name append the local name to the
    /// parsed namespace. The local name can be empty: the OWL/XML schema
    /// allows `PNAME_NS` besides `PNAME_LN`. Anything else takes the [`PrefixMap`] path, which
    /// reports the precise [`ExpansionError`].
    pub(crate) fn expand(&self, abbreviated: &str) -> Result<Iri<String>, ExpansionError> {
        if let Some((prefix, local)) = abbreviated.split_once(':')
            && let Some(namespace) = self.expansion_namespace(prefix)
            && (local.is_empty() || LOCAL.validate(local).is_ok())
            && let Ok(iri) = namespace.iri.with_suffix(local)
        {
            return Ok(iri);
        }
        self.map.expand_prefixed_name(abbreviated, SYNTAX)
    }

    /// Whether this table and `other` bind `prefix` to the same namespace.
    pub(crate) fn binds_as(&self, other: &Self, prefix: &str) -> bool {
        match (self.index_of(prefix), other.index_of(prefix)) {
            (Some(here), Some(there)) => {
                self.namespaces[here].iri.as_str() == other.namespaces[there].iri.as_str()
            }
            _ => false,
        }
    }

    /// The index of the namespace declared for `prefix`.
    fn index_of(&self, prefix: &str) -> Option<usize> {
        self.by_label
            .binary_search_by(|&index| self.namespaces[index].label.as_str().cmp(prefix))
            .ok()
            .map(|at| self.by_label[at])
    }

    /// The namespace declared for `prefix`, trying the last one used first.
    fn expansion_namespace(&self, prefix: &str) -> Option<&Namespace> {
        if let Some(index) = self.last_expansion.get()
            && self.namespaces[index].label.as_str() == prefix
        {
            return Some(&self.namespaces[index]);
        }
        let index = self.index_of(prefix)?;
        self.last_expansion.set(Some(index));
        Some(&self.namespaces[index])
    }

    /// The `(prefix, local)` form of `iri`, or `None` when it has none.
    ///
    /// When `iri` extends the namespace of the last abbreviation and no
    /// declared namespace extends that one, it is the longest match and its
    /// binding is reused without searching the table.
    pub(crate) fn abbreviate<'a>(&'a self, iri: &'a Iri<String>) -> Option<(&'a str, &'a str)> {
        let text = iri.as_str();
        if let Some(index) = self.last_abbreviation.get() {
            let namespace = &self.namespaces[index];
            if let Some(local) = text.strip_prefix(namespace.iri.as_str())
                && LOCAL.validate(local).is_ok()
            {
                return Some((namespace.label.as_str(), local));
            }
        }
        let Abbreviation::Prefixed { prefix, local } = self.map.abbreviate(iri, SYNTAX) else {
            return None;
        };
        let index = self.index_of(prefix.as_str());
        // Reuse a binding only when it is the one the map chooses for every
        // IRI it prefixes: the first declaration of a maximal namespace.
        let reusable = index.is_some_and(|index| {
            let namespace = &self.namespaces[index];
            namespace.maximal && self.first_binding_of(namespace.iri.as_str()) == Some(index)
        });
        self.last_abbreviation.set(index.filter(|_| reusable));
        // `PN_LOCAL` (SPARQL 1.0) has no escapes: the local name is the
        // IRI's suffix.
        let local = &text[text.len() - local.as_str().len()..];
        Some((prefix.as_str(), local))
    }

    /// The first declared binding of the namespace `text`.
    fn first_binding_of(&self, text: &str) -> Option<usize> {
        self.namespaces
            .iter()
            .position(|namespace| namespace.iri.as_str() == text)
    }
}

/// XML Namespaces `NCName` checks (node IDs, namespace prefixes, names).
pub(crate) struct NcName;

impl NcName {
    pub(crate) fn is_valid(value: &str) -> bool {
        LocalGrammar::NcName.validate(value).is_ok()
    }
}

#[cfg(test)]
mod tests;
