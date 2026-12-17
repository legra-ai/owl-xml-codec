//! IRI terms of one document: prefix expansion, reference resolution and
//! the bounded intern tables that spare repeated IRIs a second parse.

use iri_rfc3987::{Iri, IriRef};
use rustc_hash::FxHashMap;

use super::attributes::{AttributeName, Attributes, xml_space};
use super::frame::{Kind, TextKind};
use crate::{Error, prefix_table::PrefixTable};

/// The IRIs a document has already produced, keyed by their source text.
///
/// A hit clones the stored IRI instead of validating and resolving the text
/// again. The table empties itself when it reaches its entry or byte cap,
/// so a document with many distinct IRIs keeps a constant footprint.
#[derive(Default)]
struct InternTable {
    // bounded: at most `MAX_ENTRIES` entries and `MAX_BYTES` bytes of key
    // and IRI text; the table is emptied when either cap would be exceeded.
    entries: FxHashMap<Box<str>, Iri<String>>,
    bytes: usize,
}

impl InternTable {
    const MAX_ENTRIES: usize = 4096;
    const MAX_BYTES: usize = 256 * 1024;

    fn get_or_try_insert(
        &mut self,
        key: &str,
        make: impl FnOnce() -> Result<Iri<String>, Error>,
    ) -> Result<Iri<String>, Error> {
        if let Some(iri) = self.entries.get(key) {
            return Ok(iri.clone());
        }
        let iri = make()?;
        let bytes = key.len() + iri.as_str().len();
        if bytes <= Self::MAX_BYTES {
            if self.entries.len() == Self::MAX_ENTRIES || self.bytes + bytes > Self::MAX_BYTES {
                self.clear();
            }
            self.entries.insert(key.into(), iri.clone());
            self.bytes += bytes;
        }
        Ok(iri)
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

/// Turns the IRI text of attributes and elements into IRIs.
pub(super) struct Terms {
    pub(super) prefixes: PrefixTable,
    /// Expanded `abbreviatedIRI` values. Expansion is independent of the
    /// base, and prefixes are never redeclared, so entries stay valid.
    abbreviated: InternTable,
    /// Resolved IRI references, valid for `reference_base` only.
    references: InternTable,
    reference_base: Option<Iri<String>>,
}

impl Terms {
    pub(super) fn new(max_prefixes: usize) -> Self {
        Self {
            prefixes: PrefixTable::new(max_prefixes),
            abbreviated: InternTable::default(),
            references: InternTable::default(),
            reference_base: None,
        }
    }

    /// Expand an `abbreviatedIRI` value.
    pub(super) fn expand(&mut self, abbreviated: &str) -> Result<Iri<String>, Error> {
        let prefixes = &self.prefixes;
        self.abbreviated.get_or_try_insert(abbreviated, || {
            prefixes.expand(abbreviated).map_err(Error::AbbreviatedIri)
        })
    }

    /// Resolve an IRI reference, ignoring surrounding XML whitespace.
    pub(super) fn resolve(
        &mut self,
        value: &str,
        base: &Iri<String>,
    ) -> Result<Iri<String>, Error> {
        let reference = value.trim_matches(xml_space);
        if self
            .reference_base
            .as_ref()
            .is_none_or(|current| current.as_str() != base.as_str())
        {
            self.references.clear();
            self.reference_base = Some(base.clone());
        }
        self.references
            .get_or_try_insert(reference, || resolve(reference, base))
    }

    /// The IRI of an entity element: its `IRI` or `abbreviatedIRI`.
    pub(super) fn entity_iri(
        &mut self,
        attrs: &mut Attributes<'_>,
        base: &Iri<String>,
    ) -> Result<Iri<String>, Error> {
        match (
            attrs.remove(AttributeName::Iri),
            attrs.remove(AttributeName::AbbreviatedIri),
        ) {
            (Some(reference), None) => self.resolve(&reference, base),
            (None, Some(abbreviated)) => self.expand(&abbreviated),
            _ => Err(Error::Syntax(
                "exactly one of IRI or abbreviatedIRI is required",
            )),
        }
    }

    /// The frame of a `Literal` element, from its datatype and language.
    pub(super) fn literal_frame(
        &mut self,
        attrs: &mut Attributes<'_>,
        base: &Iri<String>,
    ) -> Result<Kind, Error> {
        let datatype = attrs
            .remove(AttributeName::DatatypeIri)
            .map(|value| self.resolve(&value, base))
            .transpose()?;
        let language = attrs
            .remove(AttributeName::XmlLang)
            .map(|value| value.into_owned());
        if datatype.is_some() && language.is_some() {
            return Err(Error::Syntax("literal datatype and language conflict"));
        }
        Ok(Kind::TextValue(
            TextKind::Literal { datatype, language },
            String::new(),
        ))
    }
}

/// Resolve an IRI reference against `base`, without interning.
pub(super) fn resolve(value: &str, base: &Iri<String>) -> Result<Iri<String>, Error> {
    IriRef::parse(value.trim_matches(xml_space))
        .map_err(|_| Error::Syntax("invalid IRI reference"))?
        .resolve_against(base)
        .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
}
