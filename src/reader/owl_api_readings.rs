//! Reporting the IRIs that the OWL API reads in its own way.

use std::ops::ControlFlow;

use iri_rfc3987::Iri;
use rdf_structural_model::DocumentPosition;
use tokio::io::AsyncRead;

use super::OwlXmlReader;
use crate::{Error, excerpt::Shortened};

/// One relative IRI that the OWL API, and so Protégé and ROBOT, reads as
/// another one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IriReadings {
    /// The IRI as the document has it, with its entities expanded: `/Teapot`,
    /// or `ex:Teapot` for a name whose prefix has a relative namespace.
    pub written: String,
    /// What it means by the W3C recommendation, which is in the event.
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
    /// The events do not change: they have the IRIs of the recommendation.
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
        self.machine.terms.owl_api = Some(Default::default());
        self
    }

    /// Report what the current XML event has.
    pub(super) fn report_readings(&mut self) -> Result<(), Error> {
        let (Some(on_readings), Some(owl_api)) =
            (&mut self.on_readings, &mut self.machine.terms.owl_api)
        else {
            return Ok(());
        };
        if owl_api.found.is_empty() {
            return Ok(());
        }
        let position = self.source.get_mut().skipped_position();
        for found in owl_api.found.drain(..) {
            let readings = IriReadings {
                written: found.written,
                resolved: found.resolved,
                owl_api: found.owl_api,
                position,
            };
            if on_readings.report(readings.clone()).is_break() {
                return Err(Error::IriReadings(Box::new(readings)));
            }
        }
        Ok(())
    }
}
