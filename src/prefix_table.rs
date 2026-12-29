//! The OWL/XML prefix table of the reader, and the rules for declarations that
//! the writer shares.
//!
//! Prefix-name grammar and expansion of `abbreviatedIRI` values are delegated
//! to [`iri_namespace::PrefixMap`] with [`NameSyntax::OwlXml`] (SPARQL 1.0
//! `PN_PREFIX` / `PN_LOCAL`). This module only adds the OWL/XML document
//! rules: a bounded table and no redeclaration of a prefix name, not even to
//! the same IRI.

use std::{cell::Cell, fmt};

use iri_namespace::{
    Declaration, ExpansionError, LocalGrammar, NameSyntax, PrefixLabel, PrefixMap, PrefixMapError,
    RedeclarationPolicy,
};
use iri_rfc3987::Iri;

use crate::Excerpt;

/// The name syntax of every OWL/XML prefixed name.
pub(crate) const SYNTAX: NameSyntax = NameSyntax::OwlXml;
/// The local-name grammar of [`SYNTAX`]: SPARQL 1.0 `PN_LOCAL`, which has
/// no escapes, so a valid lexical local name is its own IRI suffix.
const LOCAL: LocalGrammar = LocalGrammar::PnLocalSparql10;

/// A rejected OWL/XML `Prefix` declaration.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PrefixDeclarationError {
    /// The name is not an OWL/XML prefix name (SPARQL `PN_PREFIX` or empty).
    #[error("{}", InvalidPrefixName(.0))]
    InvalidName(Excerpt),
    /// The name was already declared in this document.
    #[error("the prefix {label} is declared twice")]
    Duplicate {
        /// The redeclared prefix name.
        label: Excerpt,
    },
    /// The table already holds its configured maximum of declarations.
    #[error("OWL/XML prefix table exceeds {limit} declarations")]
    Limit {
        /// The configured maximum.
        limit: usize,
    },
}

/// Says what is wrong with a prefix name, and how to repair it if only a colon
/// is too many.
struct InvalidPrefixName<'a>(&'a Excerpt);

impl fmt::Display for InvalidPrefixName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.0;
        let repaired = name.as_str().strip_suffix(':').filter(|repaired| {
            let label = PrefixLabel::try_new((*repaired).to_owned());
            !name.is_cut() && label.is_ok_and(|label| SYNTAX.accepts_prefix(&label))
        });
        if let Some(repaired) = repaired {
            return write!(
                f,
                "the prefix name {name} has a colon at its end; write name=\"{repaired}\""
            );
        }
        write!(
            f,
            "{name} is not a prefix name: it has to start with a letter, and can have letters, \
             digits, '.', '-' and '_', but no '.' at its end"
        )
    }
}

/// The bounded, document-scoped OWL/XML prefix table.
///
/// Besides the [`PrefixMap`] that owns the prefixed-name rules, the table
/// keeps each declared namespace as a parsed [`Iri`], so that expansion
/// appends a local name with [`Iri::with_suffix`] instead of parsing the
/// whole IRI again, and it remembers the binding of the last expansion:
/// consecutive names usually share a namespace.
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
}

/// One declared namespace, as a parsed absolute IRI.
struct Namespace {
    label: PrefixLabel<String>,
    iri: Iri<String>,
}

impl PrefixTable {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            map: PrefixMap::new(RedeclarationPolicy::Reject),
            limit,
            namespaces: Vec::new(),
            by_label: Vec::new(),
            last_expansion: Cell::new(None),
        }
    }

    /// Validate a `Prefix/@name` value as an OWL/XML prefix name.
    pub(crate) fn label(name: String) -> Result<PrefixLabel<String>, PrefixDeclarationError> {
        match PrefixLabel::try_new(name) {
            Ok(label) if SYNTAX.accepts_prefix(&label) => Ok(label),
            Ok(label) => Err(PrefixDeclarationError::InvalidName(Excerpt::new(
                label.as_str(),
            ))),
            Err(error) => Err(PrefixDeclarationError::InvalidName(Excerpt::new(
                &error.label,
            ))),
        }
    }

    /// Check that `label` could be declared, without declaring it.
    pub(crate) fn check(&self, label: &PrefixLabel<String>) -> Result<(), PrefixDeclarationError> {
        Self::check_in(&self.map, label, self.limit)
    }

    /// Check that `label` could be declared in `map`, which takes at most
    /// `limit` declarations.
    pub(crate) fn check_in(
        map: &PrefixMap,
        label: &PrefixLabel<String>,
        limit: usize,
    ) -> Result<(), PrefixDeclarationError> {
        if !SYNTAX.accepts_prefix(label) {
            return Err(PrefixDeclarationError::InvalidName(Excerpt::new(
                label.as_str(),
            )));
        }
        if map.get(label.as_str()).is_some() {
            return Err(PrefixDeclarationError::Duplicate {
                label: Excerpt::new(label.as_str()),
            });
        }
        if map.len() >= limit {
            return Err(PrefixDeclarationError::Limit { limit });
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
        let declared = self.map.declare(label.clone(), iri.clone());
        Self::added(declared, &label)?;
        self.remember(label, iri);
        Ok(())
    }

    /// Refuse what is not a first declaration of `label`.
    pub(crate) fn added(
        declared: Result<Declaration, PrefixMapError>,
        label: &PrefixLabel<String>,
    ) -> Result<(), PrefixDeclarationError> {
        match declared {
            Ok(Declaration::Added) => Ok(()),
            Ok(Declaration::Unchanged | Declaration::Replaced { .. }) | Err(_) => {
                Err(PrefixDeclarationError::Duplicate {
                    label: Excerpt::new(label.as_str()),
                })
            }
        }
    }

    /// Record a declaration the map accepted.
    fn remember(&mut self, label: PrefixLabel<String>, iri: Iri<String>) {
        let at = self
            .by_label
            .partition_point(|&index| self.namespaces[index].label.as_str() < label.as_str());
        self.by_label.insert(at, self.namespaces.len());
        self.namespaces.push(Namespace { label, iri });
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
