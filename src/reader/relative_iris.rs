//! The two readings of a relative IRI, and which one the events have.

use std::ops::ControlFlow;

use iri_rfc3987::Iri;
use rdf_structural_model::DocumentPosition;
use tokio::io::AsyncRead;

use super::OwlXmlReader;
use crate::document::OwlApi;
use crate::{Error, excerpt::Shortened};

/// What a relative IRI means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelativeIris {
    /// What OWL 2 says: it is resolved against `xml:base` (RFC 3986).
    #[default]
    W3c,
    /// What the OWL API makes of it, and so Protégé and ROBOT: the text of the
    /// base with the text of the IRI after it.
    OwlApi,
}

/// One relative IRI that the OWL API, and so Protégé and ROBOT, reads as
/// another one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IriReadings {
    /// The IRI as the document has it, with its entities expanded: `/Teapot`,
    /// or `ex:Teapot` for a name whose prefix has a relative namespace.
    pub written: String,
    /// What it means by the W3C recommendation. That is in the event with
    /// [`RelativeIris::W3c`].
    pub resolved: Iri<String>,
    /// What the OWL API makes of it. That can be relative, or no IRI at all.
    pub owl_api: String,
    /// Where the tag starts that has the IRI, or that ends it if it is the
    /// text of an element.
    pub position: DocumentPosition,
}

impl std::fmt::Display for IriReadings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "relative IRI \"{}\" means <{}>, but the OWL API reads it as <{}>",
            Shortened(&self.written),
            Shortened(self.resolved.as_str()),
            Shortened(&self.owl_api)
        )
    }
}

/// Relative IRIs under two bases, where the reading of the OWL API is not clear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwoBases {
    /// The base of the first relative IRI, as the document has it.
    pub first: Box<str>,
    /// Where the tag of that IRI starts, as in [`IriReadings::position`].
    pub first_position: DocumentPosition,
    /// The base of the other one, as the document has it.
    pub second: Box<str>,
    /// Where the tag of that IRI starts.
    pub second_position: DocumentPosition,
}

impl std::fmt::Display for TwoBases {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "relative IRIs have two bases, <{}> on line {} and <{}> on line {}; the OWL API reads \
             an IRI that it has seen before with the base that it had there",
            Shortened(&self.first),
            self.first_position.line(),
            Shortened(&self.second),
            self.second_position.line()
        )
    }
}

type Report = Box<dyn FnMut(IriReadings) -> ControlFlow<()> + Send>;

/// Receives every [`IriReadings`].
pub(super) struct OnIriReadings(Report);

impl OnIriReadings {
    fn report(&mut self, readings: IriReadings) -> ControlFlow<()> {
        (self.0)(readings)
    }
}

impl<R: AsyncRead + Unpin> OwlXmlReader<R> {
    /// Report each relative IRI that the OWL API, and so Protégé and ROBOT,
    /// reads as another one than the W3C recommendation gives it. Set this
    /// before reading.
    ///
    /// The events do not change: they have the IRIs of the recommendation, or
    /// those that [`Self::with_relative_iris`] chooses.
    /// `on_readings` is called before the event with the IRI is returned, once
    /// for each place. If it breaks, reading fails with
    /// [`Error::IriReadings`], so a caller that does not know which program
    /// wrote a document can refuse it.
    ///
    /// Without `xml:base`, the OWL API uses the address of the file, so the
    /// base in [`Config::new`](crate::Config::new) has to be that one. The
    /// README tells which IRIs differ.
    #[must_use]
    pub fn with_owl_api_readings(
        mut self,
        on_readings: impl FnMut(IriReadings) -> ControlFlow<()> + Send + 'static,
    ) -> Self {
        self.on_readings = Some(OnIriReadings(Box::new(on_readings)));
        self.owl_api().report();
        self
    }

    /// Choose what the relative IRIs in the events mean. The default is
    /// [`RelativeIris::W3c`]. Set this before reading.
    ///
    /// With [`RelativeIris::OwlApi`], a document gives what the OWL API reads in
    /// it. That is for documents that it wrote. A document without relative IRIs
    /// gives the same events either way. Reading fails with
    ///
    /// - [`Error::InvalidOwlApiIri`] if its reading is not an absolute IRI: the
    ///   result never has the other reading instead;
    /// - [`Error::TwoBases`] if there are relative IRIs under two bases. The OWL
    ///   API remembers what it made of an IRI and not under which base, so there
    ///   its reading of one place depends on those before it. The `xml:base` of a
    ///   `Prefix` counts too, because the OWL API keeps it for what follows;
    /// - [`Error::EntityBase`] if the element of an entity has a relative IRI and
    ///   an `xml:base` of its own, which the OWL API cannot read.
    ///
    /// The event of a `Prefix` with a relative namespace has what its names start
    /// with. If that is not an IRI, the event has the namespace of the
    /// recommendation, and a name with the prefix is an error.
    #[must_use]
    pub fn with_relative_iris(mut self, reading: RelativeIris) -> Self {
        if reading != RelativeIris::W3c || self.machine.terms.owl_api.is_some() {
            self.owl_api().read_as(reading);
        }
        self
    }

    fn owl_api(&mut self) -> &mut OwlApi {
        self.machine.terms.owl_api.get_or_insert_with(OwlApi::new)
    }

    /// Report what the current XML event has.
    pub(super) fn report_readings(&mut self) -> Result<(), Error> {
        let Some(owl_api) = &mut self.machine.terms.owl_api else {
            return Ok(());
        };
        if owl_api.needs_position() {
            owl_api.set_first_position(self.source.get_mut().skipped_position());
        }
        let Some(on_readings) = &mut self.on_readings else {
            return Ok(());
        };
        if owl_api.found.is_empty() {
            return Ok(());
        }
        let position = self.source.get_mut().skipped_position();
        for mut readings in owl_api.found.drain(..) {
            readings.position = position;
            if on_readings.report(readings.clone()).is_break() {
                return Err(Error::IriReadings(Box::new(readings)));
            }
        }
        Ok(())
    }
}
