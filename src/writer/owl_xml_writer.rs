//! The streaming OWL/XML writer and its document stage.

use iri_rfc3987::Iri;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use super::encoder::Encoder;
use super::limits::{WriteError, WriteLimits};
use crate::{
    OntologyEvent,
    document::{OWL, Phase},
    prefix_table::PrefixTable,
};

enum Stage {
    Header,
    Members(Phase),
    Closed,
}

/// Write one bounded UTF-8 OWL/XML document to an asynchronous sink.
///
/// Reject an invalid event before writing it. An I/O error or a cancelled
/// write stops the writer because part of the event may have reached the sink.
pub struct OwlXmlWriter<W> {
    sink: W,
    limits: WriteLimits,
    stage: Stage,
    prefixes: PrefixTable,
    stopped: bool,
    blank_scope: Option<Iri<String>>,
}

impl<W: AsyncWrite + Unpin> OwlXmlWriter<W> {
    pub fn new(sink: W, limits: WriteLimits) -> Self {
        Self {
            sink,
            limits,
            stage: Stage::Header,
            prefixes: PrefixTable::new(limits.prefixes),
            stopped: false,
            blank_scope: None,
        }
    }

    /// Validate and write one event, awaiting the sink before returning.
    pub async fn write_event(&mut self, event: &OntologyEvent) -> Result<(), WriteError> {
        self.check_stopped()?;
        let mut output = Encoder {
            bytes: Vec::new(),
            limit: self.limits.event_bytes.get(),
            reserved: 0,
            blank_scope: self.blank_scope.clone(),
            prefixes: &self.prefixes,
        };
        let next = match (&self.stage, event) {
            (Stage::Header, OntologyEvent::Ontology(id)) => {
                output.append("<Ontology")?;
                output.attribute("xmlns", OWL)?;
                if let Some(ontology) = id.ontology_iri() {
                    output.iri_attribute("ontologyIRI", ontology)?;
                }
                if let Some(version) = id.version_iri() {
                    output.iri_attribute("versionIRI", version)?;
                }
                output.append(">\n")?;
                Phase::Prefix
            }
            (Stage::Members(Phase::Prefix), OntologyEvent::Prefix { name, iri }) => {
                output.check_size(name.as_str().len())?;
                self.prefixes.check(name)?;
                output.append("<Prefix")?;
                output.attribute("name", name.as_str())?;
                output.iri_attribute("IRI", iri)?;
                output.append("/>\n")?;
                Phase::Prefix
            }
            (Stage::Members(Phase::Prefix | Phase::Import), OntologyEvent::Import(iri)) => {
                output.append("<Import>")?;
                output.iri(iri)?;
                output.append("</Import>\n")?;
                Phase::Import
            }
            (
                Stage::Members(Phase::Prefix | Phase::Import | Phase::Annotation),
                OntologyEvent::OntologyAnnotation(annotation),
            ) => {
                output.annotation(annotation, 1)?;
                output.append("\n")?;
                Phase::Annotation
            }
            (Stage::Members(_), OntologyEvent::Axiom(axiom)) => {
                output.axiom(axiom)?;
                Phase::Axiom
            }
            _ => return Err(WriteError::Order),
        };
        let Encoder {
            bytes, blank_scope, ..
        } = output;
        self.deliver(&bytes, false).await?;
        self.blank_scope = blank_scope;
        if let OntologyEvent::Prefix { name, iri } = event {
            self.prefixes.declare(name.clone(), iri.clone())?;
        }
        self.stage = Stage::Members(next);
        Ok(())
    }

    /// Close the ontology element and flush the sink.
    pub async fn finish(&mut self) -> Result<(), WriteError> {
        self.check_stopped()?;
        if !matches!(self.stage, Stage::Members(_)) {
            return Err(WriteError::Order);
        }
        const CLOSE: &[u8] = b"</Ontology>\n";
        let limit = self.limits.event_bytes.get();
        if CLOSE.len() > limit {
            return Err(WriteError::EventLimit { limit });
        }
        self.deliver(CLOSE, true).await?;
        self.prefixes = PrefixTable::new(self.limits.prefixes);
        self.stage = Stage::Closed;
        Ok(())
    }

    /// Recover the sink without completing or flushing the document.
    pub fn into_inner(self) -> W {
        self.sink
    }

    fn check_stopped(&self) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        Ok(())
    }

    async fn deliver(&mut self, bytes: &[u8], flush: bool) -> Result<(), WriteError> {
        self.stopped = true;
        self.sink.write_all(bytes).await.map_err(WriteError::Io)?;
        if flush {
            self.sink.flush().await.map_err(WriteError::Io)?;
        }
        self.stopped = false;
        Ok(())
    }
}
