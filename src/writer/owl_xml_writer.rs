//! The streaming OWL/XML writer and its document stage.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_structural_model::{Comment, EventComments};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use super::comments::Space;
use super::encoder::Encoder;
use super::layout::{Layout, Room};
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
    /// What was written last.
    space: Space,
    /// Opens axioms that are too long, if asked for.
    layout: Option<Layout>,
    /// The members of the ontology are indented, with their comments.
    is_indented: bool,
    has_plain_strings: bool,
    plain_strings: u64,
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
            space: Space::Empty,
            layout: None,
            is_indented: false,
            has_plain_strings: false,
            plain_strings: 0,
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

    /// Indent everything in the ontology by four spaces, and open an axiom or
    /// annotation that is longer than `characters`: each element in it gets a
    /// line of its own. Without this, each axiom is one line at the left edge.
    ///
    /// The indentation counts, and a comment beside the axiom does not. Some
    /// things are never divided, such as a literal, so a line can still be
    /// longer. The README has the rules. The spaces count for
    /// [`WriteLimits::event_bytes`], and the opened text is held beside the
    /// one that it is made of, so an event can take that twice.
    #[must_use]
    pub fn with_line_width(mut self, characters: NonZeroUsize) -> Self {
        self.layout = Some(Layout::new(characters.get()));
        self.is_indented = true;
        self
    }

    /// Write an `xsd:string` as `<Literal>teapot</Literal>`, without
    /// `datatypeIRI`, as the OWL API, Protégé and ROBOT do.
    ///
    /// This is a choice because OWL 2 calls such a literal an
    /// `rdf:PlainLiteral` without a language. That is the same text, but not
    /// structurally the same literal. [`OwlXmlReader`](crate::OwlXmlReader)
    /// and version 5 of the OWL API read it as an `xsd:string`, as RDF 1.1
    /// has it. [`Self::plain_strings`] tells how many there were.
    #[must_use]
    pub const fn with_plain_strings(mut self) -> Self {
        self.has_plain_strings = true;
        self
    }

    /// The literals that were written without their datatype `xsd:string`.
    /// None without [`Self::with_plain_strings`].
    #[must_use]
    pub const fn plain_strings(&self) -> u64 {
        self.plain_strings
    }

    /// Validate and write one event, awaiting the sink before returning.
    pub async fn write_event(&mut self, event: &OntologyEvent) -> Result<(), WriteError> {
        self.write_commented(event, EventComments::default()).await
    }

    /// Write one event with the comments above and beside it. The event
    /// limit is for all of them together, and if the event or a comment is
    /// refused, nothing is written. An empty line follows a comment that is
    /// [detached](Comment::is_detached).
    pub async fn write_commented(
        &mut self,
        event: &OntologyEvent,
        comments: EventComments<'_>,
    ) -> Result<(), WriteError> {
        self.check_stopped()?;
        let plain_strings = self.plain_strings;
        let (bytes, encoded) = self.encode_event(event, comments);
        let delivered = match encoded {
            Ok(next) => self.deliver(&bytes, false).await.map(|()| next),
            Err(error) => Err(error),
        };
        let space = Space::after(&bytes);
        self.buffer = bytes;
        let next = match delivered {
            Ok(next) => next,
            Err(error) => {
                self.plain_strings = plain_strings;
                return Err(error);
            }
        };
        if let OntologyEvent::Prefix { name, iri } = event {
            self.prefixes.declare(name.clone(), iri.clone())?;
        }
        self.stage = Stage::Members(next);
        self.space = space;
        Ok(())
    }

    /// Write comments that belong to no event, each on lines of its own:
    /// those of the document before its header or after [`Self::finish`],
    /// and those between the last member and the end tag of the ontology. An
    /// empty line follows one that is [detached](Comment::is_detached).
    ///
    /// Together they are limited as one event is.
    pub async fn write_comments(&mut self, comments: &[Comment]) -> Result<(), WriteError> {
        self.check_stopped()?;
        let Some(last) = comments.last() else {
            return Ok(());
        };
        let (bytes, encoded) = self.encode_with(|output, _| output.own_lines(comments));
        let delivered = match encoded {
            Ok(()) => {
                let is_closed = matches!(self.stage, Stage::Closed);
                self.deliver(&bytes, is_closed).await
            }
            Err(error) => Err(error),
        };
        self.buffer = bytes;
        delivered?;
        self.space = Space::after_comments(last);
        Ok(())
    }

    /// Write an empty line, to set apart groups of axioms for example. Nothing
    /// is written if there is one already, or at the start of the document.
    ///
    /// A comment that comes last before it reads back as
    /// [detached](Comment::is_detached).
    pub async fn write_empty_line(&mut self) -> Result<(), WriteError> {
        self.check_stopped()?;
        if self.space == Space::Empty {
            return Ok(());
        }
        let is_closed = matches!(self.stage, Stage::Closed);
        self.deliver(b"\n", is_closed).await?;
        self.space = Space::Empty;
        Ok(())
    }

    fn encode_event(
        &mut self,
        event: &OntologyEvent,
        comments: EventComments<'_>,
    ) -> (Vec<u8>, Result<Phase, WriteError>) {
        let needs_space =
            self.space == Space::Missing && matches!(event, OntologyEvent::Ontology(_));
        let mut layout = self.layout.take();
        let encoded = self.encode_with(|output, stage| {
            output.comments_above(comments, needs_space)?;
            output.append(output.margin)?;
            let start = output.bytes.len();
            let next = Self::encode(stage, event, output)?;
            if let Some(layout) = &mut layout
                && matches!(next, Phase::Annotation | Phase::Axiom)
            {
                let limit = output.limit;
                let bytes = limit - start;
                layout.apply(&mut output.bytes, start, &Room { bytes, limit })?;
            }
            output.comments_beside(comments)?;
            Ok(next)
        });
        self.layout = layout;
        encoded
    }

    /// Encode into the reused buffer. The prefix table is borrowed only
    /// here, never across an await, so that writing stays `Send`.
    fn encode_with<T>(
        &mut self,
        encode: impl FnOnce(&mut Encoder<'_>, &Stage) -> Result<T, WriteError>,
    ) -> (Vec<u8>, Result<T, WriteError>) {
        let had_scope = self.blank_scope.is_some();
        let mut output = Encoder {
            bytes: std::mem::take(&mut self.buffer),
            limit: self.limits.event_bytes.get(),
            max_depth: self.max_depth,
            reserved: 0,
            margin: match self.stage {
                Stage::Members(_) if self.is_indented => Layout::INDENT,
                _ => "",
            },
            blank_scope: self.blank_scope.take(),
            prefixes: &mut self.prefixes,
            characters: &mut self.characters,
            has_plain_strings: self.has_plain_strings,
            plain_strings: 0,
        };
        output.bytes.clear();
        let encoded = encode(&mut output, &self.stage);
        let Encoder {
            bytes,
            blank_scope,
            plain_strings,
            ..
        } = output;
        self.plain_strings += plain_strings;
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
        self.space = Space::Any;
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
