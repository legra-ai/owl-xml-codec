//! IRI terms of one document: prefix expansion, reference resolution and
//! the bounded intern tables that spare repeated IRIs a second parse.

use iri_rfc3987::Iri;

use super::attributes::{AttributeName, Attributes, xml_space};
use super::bases::Base;
use super::frame::{Kind, TextKind};
use super::intern_table::InternTable;
use super::literal_form::LiteralForm;
use super::owl_api::OwlApi;
use crate::{Config, ElementProblem, Error, prefix_table::PrefixTable, text_budget::TextBudget};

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
    /// Resolved IRI references, valid for `reference_base` only. Without one
    /// they are all absolute.
    references: InternTable,
    reference_base: Option<Iri<String>>,
    /// The most bytes both tables may take.
    limit: usize,
    /// The text made so far.
    pub(crate) text: TextBudget,
    /// Compares IRIs with the reading of the OWL API, if the caller asks.
    pub(crate) owl_api: Option<OwlApi>,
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
            owl_api: None,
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

    /// Expand an `abbreviatedIRI` value. The base is only for the OWL API.
    pub(super) fn expand(&mut self, abbreviated: &str, base: &Base) -> Result<Iri<String>, Error> {
        if self.earlier.is_some() {
            self.keep_shared_prefixes();
        }
        let prefixes = &self.prefixes;
        let iri = self.abbreviated.get_or_try_insert(
            abbreviated,
            &self.references,
            self.limit,
            &mut self.text,
            || {
                prefixes
                    .expand(abbreviated)
                    .map_err(|error| ElementProblem::abbreviated(abbreviated, &error).into())
            },
        )?;
        if let Some(owl_api) = &mut self.owl_api {
            owl_api.name(abbreviated, base, &iri);
        }
        Ok(iri)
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
    pub(super) fn resolve(&mut self, value: &str, base: &Base) -> Result<Iri<String>, Error> {
        let reference = value.trim_matches(xml_space);
        if self.reference_base.as_ref() != base.iri() {
            self.references.clear();
            self.reference_base = base.iri().cloned();
        }
        let iri = self.references.get_or_try_insert(
            reference,
            &self.abbreviated,
            self.limit,
            &mut self.text,
            || base.resolve(reference),
        )?;
        if let Some(owl_api) = &mut self.owl_api {
            owl_api.joined(reference, base, &iri);
        }
        Ok(iri)
    }

    /// Resolve an IRI that the OWL API does not join to the base.
    pub(super) fn resolve_kept(&mut self, value: &str, base: &Base) -> Result<Iri<String>, Error> {
        let iri = base.resolve(value)?;
        if let Some(owl_api) = &mut self.owl_api {
            owl_api.kept(value.trim_matches(xml_space), &iri);
        }
        Ok(iri)
    }

    /// The IRI of an entity element: its `IRI` or `abbreviatedIRI`.
    pub(super) fn entity_iri(
        &mut self,
        attrs: &mut Attributes<'_>,
        base: &Base,
    ) -> Result<Iri<String>, Error> {
        match (
            attrs.remove(AttributeName::Iri),
            attrs.remove(AttributeName::AbbreviatedIri),
        ) {
            (Some(reference), None) => self.resolve(&reference, base),
            (None, Some(abbreviated)) => self.expand(&abbreviated, base),
            (None, None) => Err(ElementProblem::NoIri.into()),
            (Some(_), Some(_)) => Err(ElementProblem::TwoIris.into()),
        }
    }

    /// The frame of a `Literal` element, from its datatype and language.
    pub(super) fn literal_frame(
        &mut self,
        attrs: &mut Attributes<'_>,
        base: &Base,
    ) -> Result<Kind, Error> {
        let datatype = attrs
            .remove(AttributeName::DatatypeIri)
            .map(|value| self.resolve(&value, base))
            .transpose()?;
        let language = attrs
            .remove(AttributeName::XmlLang)
            .map(|value| value.into_owned());
        self.text.charge(language.as_ref().map_or(0, String::len))?;
        let form = LiteralForm::new(datatype, language)?;
        Ok(Kind::TextValue(TextKind::Literal(form), String::new()))
    }
}
