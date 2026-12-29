//! The base IRIs of the open elements, and resolution against them.

use iri_rfc3987::{Iri, IriRef};

use super::attributes::xml_space;
use crate::Error;

/// What relative IRIs resolve against, or nothing.
pub(crate) struct Base(Option<Iri<String>>);

impl Base {
    /// A fragment of the base plays no part (RFC 3986, section 5.1). Many files
    /// have one: the base of an ontology `http://example.com/shop#`.
    fn without_fragment(iri: Iri<String>) -> Iri<String> {
        let Some(end) = iri.as_str().find('#') else {
            return iri;
        };
        Iri::parse_owned(iri.as_str()[..end].to_owned())
            .expect("an IRI is one without its fragment too")
    }

    /// The IRI that `reference` means here, without the XML white space around
    /// it. An absolute IRI is kept as it is written, dot segments included:
    /// OWL compares IRIs by their characters, so another spelling would be
    /// another entity.
    ///
    /// # Errors
    ///
    /// [`Error::RelativeIri`] for a relative reference when there is no base.
    pub(super) fn resolve(&self, reference: &str) -> Result<Iri<String>, Error> {
        let reference = reference.trim_matches(xml_space);
        if let Ok(absolute) = Iri::parse(reference) {
            return Ok(absolute.to_owned());
        }
        let parsed =
            IriRef::parse(reference).map_err(|_| Error::Syntax("invalid IRI reference"))?;
        let Some(base) = &self.0 else {
            return Err(Error::RelativeIri {
                reference: reference.into(),
            });
        };
        parsed
            .resolve_against(base)
            .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
    }

    /// The base that an `xml:base` here gives.
    pub(super) fn nested(&self, reference: &str) -> Result<Self, Error> {
        let iri = self.resolve(reference)?;
        Ok(Self(Some(Self::without_fragment(iri))))
    }

    pub(super) fn iri(&self) -> Option<&Iri<String>> {
        self.0.as_ref()
    }

    /// The bytes of the IRI.
    pub(super) fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |iri| iri.as_str().len())
    }
}

/// The document base and the `xml:base` overrides of open elements.
///
/// Most elements inherit their base, so only an element that declares
/// `xml:base` stores one; nothing is copied per element.
pub(super) struct Bases {
    document: Base,
    // bounded: at most one entry per open element, capped by the nesting
    // depth limit; each entry records the depth of the element declaring it.
    overrides: Vec<(usize, Base)>,
}

impl Bases {
    pub(super) fn new(document: Option<Iri<String>>) -> Self {
        Self {
            document: Base(document.map(Base::without_fragment)),
            overrides: Vec::new(),
        }
    }

    /// The base in effect for the innermost open element.
    pub(super) fn current(&self) -> &Base {
        self.overrides
            .last()
            .map_or(&self.document, |(_, base)| base)
    }

    /// Record the `xml:base` of the element opened at `depth`.
    pub(super) fn enter(&mut self, depth: usize, base: Base) {
        self.overrides.push((depth, base));
    }

    /// Forget the `xml:base` of the element at `depth`, once it is closed.
    pub(super) fn leave(&mut self, depth: usize) {
        if self.overrides.last().is_some_and(|(at, _)| *at == depth) {
            self.overrides.pop();
        }
    }
}
