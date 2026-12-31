//! The base IRIs of the open elements, and resolution against them.

use iri_rfc3987::{Iri, IriRef};

use super::attributes::xml_space;
use crate::{ElementProblem, Error};

/// What relative IRIs resolve against, or nothing.
pub(crate) struct Base {
    iri: Option<Iri<String>>,
    /// The IRI as the document has it, which can be relative itself.
    written: Box<str>,
    /// The same with the white space around it, if there is any.
    with_space: Option<Box<str>>,
    /// Whether it is of the element whose attributes are read.
    is_own: bool,
}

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
            IriRef::parse(reference).map_err(|error| ElementProblem::iri(reference, &error))?;
        let Some(base) = &self.iri else {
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
        let written = reference.trim_matches(xml_space);
        Ok(Self {
            iri: Some(Self::without_fragment(iri)),
            written: written.into(),
            with_space: (written != reference).then(|| reference.into()),
            is_own: true,
        })
    }

    pub(super) fn iri(&self) -> Option<&Iri<String>> {
        self.iri.as_ref()
    }

    pub(super) fn written(&self) -> &str {
        &self.written
    }

    /// The text of the attribute, with the white space around it.
    pub(super) fn with_space(&self) -> &str {
        self.with_space.as_deref().unwrap_or(&self.written)
    }

    pub(super) const fn is_own(&self) -> bool {
        self.is_own
    }

    /// The bytes of the IRI. The text in the document cannot be longer than
    /// an event, but nested relative ones can make an IRI that is.
    pub(super) fn iri_bytes(&self) -> usize {
        self.iri.as_ref().map_or(0, |iri| iri.as_str().len())
    }

    /// All bytes that this keeps, also those of a fragment.
    pub(super) fn bytes(&self) -> usize {
        self.iri_bytes() + self.written.len()
    }
}

/// The document base and the `xml:base` overrides of open elements.
///
/// Most elements inherit their base, so only an element that declares
/// `xml:base` stores one; nothing is copied per element.
pub(super) struct Bases {
    /// From the caller, who chooses its size, so no limit counts it.
    document: Base,
    // bounded: at most one entry per open element, capped by the nesting
    // depth limit; each entry records the depth of the element declaring it.
    overrides: Vec<(usize, Base)>,
}

impl Bases {
    pub(super) fn new(document: Option<Iri<String>>) -> Self {
        Self {
            document: Base {
                written: document.as_ref().map_or("", |iri| iri.as_str()).into(),
                iri: document.map(Base::without_fragment),
                with_space: None,
                is_own: false,
            },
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
    pub(super) fn enter(&mut self, depth: usize, mut base: Base) {
        base.is_own = false;
        self.overrides.push((depth, base));
    }

    /// Forget the `xml:base` of the element at `depth`, once it is closed.
    pub(super) fn leave(&mut self, depth: usize) {
        if self.overrides.last().is_some_and(|(at, _)| *at == depth) {
            self.overrides.pop();
        }
    }
}
