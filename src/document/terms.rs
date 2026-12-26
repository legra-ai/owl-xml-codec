//! IRI terms of one document: prefix expansion, reference resolution and
//! the bounded intern tables that spare repeated IRIs a second parse.

use iri_rfc3987::{Iri, IriRef};

use super::attributes::{AttributeName, Attributes, xml_space};
use super::frame::{Kind, TextKind};
use super::intern_table::InternTable;
use crate::{Config, Error, prefix_table::PrefixTable, text_budget::TextBudget};

/// What [`Terms`] hands to the next document.
#[derive(Default)]
pub(super) struct TermBuffers {
    abbreviated: InternTable,
    /// The prefixes `abbreviated` was expanded with.
    expanded_with: Option<Box<PrefixTable>>,
    references: InternTable,
    reference_base: Option<Iri<String>>,
}

/// Turns the IRI text of attributes and elements into IRIs.
pub(crate) struct Terms {
    pub(super) prefixes: PrefixTable,
    /// Expanded `abbreviatedIRI` values. Expansion is independent of the
    /// base, and prefixes are never redeclared, so entries stay valid.
    abbreviated: InternTable,
    /// The prefixes of an earlier document, as long as `abbreviated` still
    /// holds its expansions.
    earlier: Option<Box<PrefixTable>>,
    /// Resolved IRI references, valid for `reference_base` only.
    references: InternTable,
    reference_base: Option<Iri<String>>,
    /// The most bytes both tables may take.
    limit: usize,
    /// The text made so far.
    pub(crate) text: TextBudget,
}

impl Terms {
    /// The most bytes both tables can take.
    pub(super) const MAX_BYTES: usize = 2 * InternTable::MAX_BYTES;

    pub(super) fn new(config: &Config, buffers: TermBuffers) -> Self {
        let limit = config.memory.terms;
        let TermBuffers {
            mut abbreviated,
            expanded_with,
            mut references,
            reference_base,
        } = buffers;
        abbreviated.fit(limit);
        references.fit(limit - abbreviated.bytes());
        Self {
            prefixes: PrefixTable::new(config.max_prefixes),
            earlier: expanded_with.filter(|_| !abbreviated.is_empty()),
            abbreviated,
            references,
            reference_base,
            limit,
            text: TextBudget::new(config.max_axiom_text),
        }
    }

    pub(super) fn into_buffers(self) -> TermBuffers {
        let expanded_with = if self.abbreviated.is_empty() {
            None
        } else {
            Some(self.earlier.unwrap_or_else(|| Box::new(self.prefixes)))
        };
        TermBuffers {
            abbreviated: self.abbreviated,
            expanded_with,
            references: self.references,
            reference_base: self.reference_base,
        }
    }

    /// Expand an `abbreviatedIRI` value.
    pub(super) fn expand(&mut self, abbreviated: &str) -> Result<Iri<String>, Error> {
        if self.earlier.is_some() {
            self.keep_shared_prefixes();
        }
        let prefixes = &self.prefixes;
        self.abbreviated.get_or_try_insert(
            abbreviated,
            &self.references,
            self.limit,
            &mut self.text,
            || prefixes.expand(abbreviated).map_err(Error::AbbreviatedIri),
        )
    }

    /// Forget the earlier document's expansions, except under prefixes that
    /// this document binds to the same namespace. Prefixes come before the
    /// first name that uses one.
    #[cold]
    fn keep_shared_prefixes(&mut self) {
        if let Some(earlier) = self.earlier.take() {
            self.abbreviated.retain(|name| {
                name.split_once(':')
                    .is_some_and(|(prefix, _)| earlier.binds_as(&self.prefixes, prefix))
            });
        }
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
        self.references.get_or_try_insert(
            reference,
            &self.abbreviated,
            self.limit,
            &mut self.text,
            || resolve(reference, base),
        )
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
        self.text.charge(language.as_ref().map_or(0, String::len))?;
        if datatype.is_some() && language.is_some() {
            return Err(Error::Syntax("literal datatype and language conflict"));
        }
        Ok(Kind::TextValue(
            TextKind::Literal { datatype, language },
            String::new(),
        ))
    }
}

/// Resolve an IRI reference against `base`, without interning. An absolute
/// IRI is kept as it is written, dot segments included: OWL compares IRIs by
/// their characters, so another spelling would be another entity.
pub(super) fn resolve(value: &str, base: &Iri<String>) -> Result<Iri<String>, Error> {
    let reference = value.trim_matches(xml_space);
    if let Ok(absolute) = Iri::parse(reference) {
        return Ok(absolute.to_owned());
    }
    IriRef::parse(reference)
        .map_err(|_| Error::Syntax("invalid IRI reference"))?
        .resolve_against(base)
        .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
}
