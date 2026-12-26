//! The streaming OWL/XML writer and its document stage.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use super::encoder::Encoder;
use super::limits::{WriteError, WriteLimits};
use super::prefixes::WriterPrefixes;
use super::xml_character_check::XmlCharacterCheck;
use crate::{
    Config, OntologyEvent,
    document::{OWL, Phase},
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
    max_depth: usize,
    stage: Stage,
    prefixes: WriterPrefixes,
    stopped: bool,
    blank_scope: Option<Iri<String>>,
    // bounded: one encoded event, capped by `WriteLimits::event_bytes`;
    // kept between events so that encoding reuses its allocation.
    buffer: Vec<u8>,
    characters: XmlCharacterCheck,
}

impl<W: AsyncWrite + Unpin> OwlXmlWriter<W> {
    pub fn new(sink: W, limits: WriteLimits) -> Self {
        Self {
            sink,
            limits,
            max_depth: Config::DEFAULT_DEPTH,
            stage: Stage::Header,
            prefixes: WriterPrefixes::new(limits.prefixes),
            stopped: false,
            blank_scope: None,
            buffer: Vec::new(),
            characters: XmlCharacterCheck::default(),
        }
    }

    /// Set how deep the class expressions, data ranges and annotations of an
    /// event may nest, each counted by itself (default: 64). A depth above
    /// [`Config::MAX_DEPTH`] is lowered to it.
    ///
    /// The reader counts all open elements, with those of the axiom and the
    /// ontology: give it a few levels more with
    /// [`Config::with_structure_limits`].
    #[must_use]
    pub const fn with_depth_limit(mut self, depth: NonZeroUsize) -> Self {
        self.max_depth = Config::depth(depth);
        self
    }

    /// Validate and write one event, awaiting the sink before returning.
    pub async fn write_event(&mut self, event: &OntologyEvent) -> Result<(), WriteError> {
        self.check_stopped()?;
        let (bytes, encoded) = self.encode_event(event);
        let delivered = match encoded {
            Ok(next) => self.deliver(&bytes, false).await.map(|()| next),
            Err(error) => Err(error),
        };
        self.buffer = bytes;
        let next = delivered?;
        if let OntologyEvent::Prefix { name, iri } = event {
            self.prefixes.declare(name.clone(), iri.clone())?;
        }
        self.stage = Stage::Members(next);
        Ok(())
    }

    /// Encode one event into the reused buffer. The prefix table is borrowed
    /// only here, never across an await, so that writing stays `Send`.
    fn encode_event(&mut self, event: &OntologyEvent) -> (Vec<u8>, Result<Phase, WriteError>) {
        let had_scope = self.blank_scope.is_some();
        let mut output = Encoder {
            bytes: std::mem::take(&mut self.buffer),
            limit: self.limits.event_bytes.get(),
            max_depth: self.max_depth,
            reserved: 0,
            blank_scope: self.blank_scope.take(),
            prefixes: &mut self.prefixes,
            characters: &mut self.characters,
        };
        output.bytes.clear();
        let encoded = Self::encode(&self.stage, event, &mut output);
        let Encoder {
            bytes, blank_scope, ..
        } = output;
        // Only an event that is written may fix the blank-node scope.
        self.blank_scope = blank_scope.filter(|_| had_scope || encoded.is_ok());
        (bytes, encoded)
    }

    /// Encode one event in document order, returning the phase it enters.
    fn encode(
        stage: &Stage,
        event: &OntologyEvent,
        output: &mut Encoder<'_>,
    ) -> Result<Phase, WriteError> {
        Ok(match (stage, event) {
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
                output.prefixes.check(name)?;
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
        })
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
        self.prefixes = WriterPrefixes::new(self.limits.prefixes);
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
