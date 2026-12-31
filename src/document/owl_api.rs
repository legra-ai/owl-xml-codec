//! The IRIs that the OWL API reads in its own way.
//!
//! OWL 2 resolves a relative IRI against `xml:base` as XML Base and RFC 3986
//! say. The OWL API, and so Protégé and ROBOT, joins the two texts instead, and
//! writes IRIs so that this gives them back.

use std::collections::BTreeMap;

use iri_rfc3987::Iri;
use rdf_structural_model::DocumentPosition;

use super::attributes::xml_space;
use super::bases::Base;
use crate::{Error, IriReadings, RelativeIris, TwoBases};

/// Decides what each IRI is: for the events, and for a caller who asks which
/// ones have two readings. Its methods return the IRI for the event if it is not
/// the one of the recommendation.
pub(crate) struct OwlApi {
    /// The reading that the events have.
    reading: RelativeIris,
    /// Whether to keep the IRIs with two readings in `found`.
    reports: bool,
    /// The relative namespaces, as they are written, by their prefix.
    // bounded: by the limit on prefix declarations.
    namespaces: BTreeMap<String, String>,
    /// The base of the first relative IRI, if the events have the reading of
    /// the OWL API.
    // bounded: one text, by the limit on an XML event.
    first: Option<FirstBase>,
    /// Those of the current XML event, without their position.
    // bounded: one XML event has at most two IRIs, those of the root.
    pub(crate) found: Vec<IriReadings>,
}

struct FirstBase {
    written: Box<str>,
    /// Known when the XML event with the IRI was read.
    position: Option<DocumentPosition>,
}

/// The IRI of an entity, as an attribute has it.
#[derive(Clone, Copy)]
pub(super) enum EntityIri<'v> {
    /// `IRI`.
    Reference(&'v str),
    /// `abbreviatedIRI`.
    Name(&'v str),
}

impl OwlApi {
    pub(crate) const fn new() -> Self {
        Self {
            reading: RelativeIris::W3c,
            reports: false,
            namespaces: BTreeMap::new(),
            first: None,
            found: Vec::new(),
        }
    }

    pub(crate) const fn read_as(&mut self, reading: RelativeIris) {
        self.reading = reading;
    }

    pub(crate) const fn report(&mut self) {
        self.reports = true;
    }

    /// Whether [`Self::set_first_position`] has something to do.
    pub(crate) fn needs_position(&self) -> bool {
        self.first.as_ref().is_some_and(|it| it.position.is_none())
    }

    /// The first relative IRI is in the XML event at `position`.
    pub(crate) const fn set_first_position(&mut self, position: DocumentPosition) {
        if let Some(first) = &mut self.first {
            first.position = Some(position);
        }
    }

    const fn is_in_events(&self) -> bool {
        matches!(self.reading, RelativeIris::OwlApi)
    }

    /// An IRI that the OWL API joins to the base. `value` is an attribute as it
    /// is, or the text of an element without the white space around it.
    pub(super) fn joined(
        &mut self,
        value: &str,
        base: &Base,
        resolved: &Iri<String>,
    ) -> Result<Option<Iri<String>>, Error> {
        if Self::is_absolute(value, resolved) {
            return Ok(None);
        }
        self.use_base(base)?;
        let written = self.text(value);
        self.join(written, base, written, resolved)
    }

    /// An IRI that the OWL API keeps as it is written, also if it is relative.
    pub(super) fn kept(
        &mut self,
        value: &str,
        resolved: &Iri<String>,
    ) -> Result<Option<Iri<String>>, Error> {
        if Self::is_absolute(value, resolved) {
            return Ok(None);
        }
        let written = self.text(value);
        self.differs(written, resolved, written.to_owned())
    }

    /// The declaration of a prefix. The OWL API keeps a relative namespace, and
    /// joins each name that has the prefix to the base. So the event has what
    /// the names start with, and nothing is reported.
    pub(super) fn namespace(
        &mut self,
        prefix: &str,
        value: &str,
        base: &Base,
        resolved: &Iri<String>,
    ) -> Result<Option<Iri<String>>, Error> {
        if self.is_in_events() && base.is_own() {
            // The OWL API keeps the `xml:base` of a `Prefix` for all that comes
            // after it.
            self.use_base(base)?;
        }
        if Self::is_absolute(value, resolved) {
            return Ok(None);
        }
        let written = self.text(value);
        self.namespaces
            .insert(prefix.to_owned(), written.to_owned());
        if !self.is_in_events() {
            return Ok(None);
        }
        self.use_base(base)?;
        let owl_api = format!("{}{written}", self.base_text(base));
        // If this is no IRI, the names are none either, and are refused. Without
        // such a name, the OWL API reads the document.
        Ok(Iri::parse_owned(owl_api).ok())
    }

    /// Whether [`Self::name`] can give another IRI at all.
    #[inline]
    pub(super) fn has_relative_prefix(&self) -> bool {
        !self.namespaces.is_empty()
    }

    /// A name with a prefix.
    pub(super) fn name(
        &mut self,
        written: &str,
        base: &Base,
        resolved: &Iri<String>,
    ) -> Result<Option<Iri<String>>, Error> {
        let Some((prefix, local)) = written.split_once(':') else {
            return Ok(None);
        };
        let Some(namespace) = self.namespaces.get(prefix) else {
            return Ok(None);
        };
        let reference = format!("{namespace}{local}");
        self.use_base(base)?;
        self.join(written, base, &reference, resolved)
    }

    /// Whether the namespace of this name is relative.
    fn is_relative_name(&self, name: &str) -> bool {
        name.split_once(':')
            .is_some_and(|(prefix, _)| self.namespaces.contains_key(prefix))
    }

    /// Refuse an entity with a relative IRI and an `xml:base` of its own. The OWL
    /// API then finds no IRI. `Import`, `IRI` and `Literal` may have both.
    pub(super) fn check_own_base(&self, iri: EntityIri<'_>) -> Result<(), Error> {
        if !self.is_in_events() {
            return Ok(());
        }
        let (written, is_relative) = match iri {
            EntityIri::Reference(value) => {
                (value, Iri::parse(value.trim_matches(xml_space)).is_err())
            }
            EntityIri::Name(name) => (name, self.is_relative_name(name)),
        };
        if is_relative {
            return Err(Error::EntityBase {
                written: written.into(),
            });
        }
        Ok(())
    }

    /// `value` as it counts here. XML Schema removes the white space around it,
    /// and the OWL API does not: a relative IRI is then not valid.
    fn text<'v>(&self, value: &'v str) -> &'v str {
        if self.is_in_events() {
            value
        } else {
            value.trim_matches(xml_space)
        }
    }

    /// The text of the base, in the same way.
    fn base_text<'b>(&self, base: &'b Base) -> &'b str {
        if self.is_in_events() {
            base.with_space()
        } else {
            base.written()
        }
    }

    /// Whether this is an absolute IRI. Such an IRI is kept as it is written, and
    /// white space around it does not count.
    fn is_absolute(value: &str, resolved: &Iri<String>) -> bool {
        resolved.as_str() == value.trim_matches(xml_space)
    }

    /// The OWL API remembers what it made of a relative IRI, and not under
    /// which base. So with two bases, its reading of one place depends on all
    /// places before it.
    fn use_base(&mut self, base: &Base) -> Result<(), Error> {
        if !self.is_in_events() {
            return Ok(());
        }
        let written = self.base_text(base);
        match &self.first {
            Some(first) if *first.written == *written => Ok(()),
            Some(first) => Err(Error::TwoBases(Box::new(TwoBases {
                first: first.written.clone(),
                first_position: first.position.unwrap_or(DocumentPosition::START),
                second: written.into(),
                second_position: DocumentPosition::START,
            }))),
            None => {
                self.first = Some(FirstBase {
                    written: written.into(),
                    position: None,
                });
                Ok(())
            }
        }
    }

    /// The IRI `written`, for which the OWL API joins `reference` to the base.
    fn join(
        &mut self,
        written: &str,
        base: &Base,
        reference: &str,
        resolved: &Iri<String>,
    ) -> Result<Option<Iri<String>>, Error> {
        let base = self.base_text(base);
        if resolved.as_str().strip_suffix(reference) == Some(base) {
            return Ok(None);
        }
        self.differs(written, resolved, format!("{base}{reference}"))
    }

    fn differs(
        &mut self,
        written: &str,
        resolved: &Iri<String>,
        owl_api: String,
    ) -> Result<Option<Iri<String>>, Error> {
        let readings = IriReadings {
            written: written.to_owned(),
            resolved: resolved.clone(),
            owl_api,
            // The reader sets it when it returns or reports them.
            position: DocumentPosition::START,
        };
        let iri = if self.is_in_events() {
            let Ok(iri) = Iri::parse_owned(readings.owl_api.clone()) else {
                return Err(Error::InvalidOwlApiIri(Box::new(readings)));
            };
            Some(iri)
        } else {
            None
        };
        if self.reports {
            self.found.push(readings);
        }
        Ok(iri)
    }
}
