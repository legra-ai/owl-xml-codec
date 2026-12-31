//! The pull reader: one XML event read per pull until an ontology event completes.

mod doctype_notes;
mod encoding;
mod position;
mod relative_iris;

use owl_structural_model::{CommentTrack, EventRole};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{DEFAULT_MAX_NAMESPACE_BINDINGS, NamespaceResolver};
use rdf_structural_model::DocumentPosition;
use relative_iris::OnIriReadings;
use tokio::io::AsyncRead;
use xml_input::{Doctype, InvalidDoctype, Utf8Source};

use crate::buffers::ReaderBuffers;
use crate::document::{Machine, check_text};
use crate::event_input::EventInput;
use crate::indent::Indent;
use crate::{Config, Error, Excerpt, Occurrences, OntologyEvent};

pub use relative_iris::{IriReadings, RelativeIris, TwoBases};

type Source<R> = Reader<EventInput<R>>;

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Fresh,
    Reading,
    Complete,
    Failed,
}

/// Decodes XML 1.0 OWL/XML and yields one ontology event per pull.
///
/// The document is in the encoding of its byte order mark, of
/// [`Config::with_encoding`] or of its XML declaration, or else in UTF-8.
/// Positions count the bytes of the source; the README has the few encodings
/// in which a byte offset is not always exact.
///
/// A DOCTYPE may declare entities, and attributes with a default. Nothing
/// external is ever fetched: a reference to an external entity, or to one that
/// an external DTD may declare, is refused.
///
/// An import event reports its resolved IRI. Callers decide how to load it.
/// The source can read ahead by one input buffer, 8 KiB by default (see
/// [`Config::with_memory_budget`]), and the reader reads further XML
/// events only while the caller pulls. After an error the reader yields
/// [`Error::Failed`], and [`OwlXmlReader::error_position`] tells where the
/// document could not be read.
///
/// Cancellation: dropping a pending [`OwlXmlReader::next_event`] future can
/// discard bytes the XML tokenizer already consumed, and the tokenizer cannot
/// resume a partially read event. The reader therefore records every pull in
/// flight; the next call after a dropped pull returns [`Error::Interrupted`]
/// instead of silently continuing from a damaged position, and later calls
/// return [`Error::Failed`].
pub struct OwlXmlReader<R> {
    source: Source<R>,
    // bounded: the bytes of one XML event, capped by the per-event input budget.
    buffer: Vec<u8>,
    machine: Machine,
    // bounded: in-scope declarations of the open elements, capped by the
    // nesting depth limit and the per-event input budget.
    namespaces: NamespaceResolver,
    entities: Option<Doctype>,
    /// Whether the XML declaration says `standalone="yes"`.
    standalone: bool,
    /// The encoding that the XML declaration names.
    // bounded: a part of one XML event.
    declared_encoding: Option<Box<str>>,
    root_started: bool,
    pub(crate) comments: CommentTrack,
    indent: Indent,
    pub(crate) instructions: Occurrences,
    pub(crate) doctype_comments: Occurrences,
    /// Receives the IRIs that the OWL API reads in its own way.
    on_readings: Option<OnIriReadings>,
    state: State,
    /// Whether an ontology event was returned.
    has_event: bool,
    /// Where reading failed on the document itself.
    failed_at: Option<DocumentPosition>,
    /// Set while a pull is awaiting input; still set on entry only when the
    /// previous pull's future was dropped before it completed.
    pulling: bool,
}

impl<R: AsyncRead + Unpin> OwlXmlReader<R> {
    /// Read `source` in the buffers of an earlier reader. As for
    /// [`Self::new`], these are the bytes as they were stored or sent.
    #[must_use]
    pub fn with_buffers(source: R, config: Config, buffers: ReaderBuffers) -> Self {
        // One byte more than allowed shows that a document is too long.
        let mut source = Utf8Source::new(source, (config.max_bytes as u64).saturating_add(1));
        if let Some(encoding) = config.encoding {
            source = source.with_encoding(encoding);
        }
        let mut source = Reader::from_reader(EventInput::new(source, config.memory, buffers.block));
        source.config_mut().check_comments = true;
        let mut namespaces = NamespaceResolver::default();
        namespaces
            .set_max_namespace_bindings(config.max_prefixes.max(DEFAULT_MAX_NAMESPACE_BINDINGS));
        Self {
            source,
            buffer: buffers.event,
            machine: Machine::new(config, buffers.machine),
            namespaces,
            entities: None,
            standalone: false,
            declared_encoding: None,
            root_started: false,
            comments: CommentTrack::default(),
            indent: Indent::default(),
            instructions: Occurrences::default(),
            doctype_comments: Occurrences::default(),
            on_readings: None,
            state: State::Fresh,
            has_event: false,
            failed_at: None,
            pulling: false,
        }
    }

    /// Drop the source and all state of its document, and keep the buffers
    /// for another one. The document need not have ended.
    #[must_use]
    pub fn into_buffers(self) -> ReaderBuffers {
        ReaderBuffers::kept(
            self.source.into_inner().into_block(),
            self.buffer,
            self.machine.into_buffers(),
        )
    }

    /// Pull the next ontology event, or `None` once the document is complete.
    pub async fn next_event(&mut self) -> Result<Option<OntologyEvent>, Error> {
        if self.state == State::Failed {
            return Err(Error::Failed);
        }
        if std::mem::replace(&mut self.pulling, true) {
            self.state = State::Failed;
            return Err(Error::Interrupted);
        }
        let mut result = match self.state {
            State::Failed => Err(Error::Failed),
            State::Complete => Ok(None),
            State::Fresh => match self.check_config() {
                Ok(()) => self.pull().await,
                Err(error) => Err(error),
            },
            State::Reading => self.pull().await,
        };
        self.pulling = false;
        if let Err(error) = &mut result {
            self.state = State::Failed;
            if error.is_in_document() {
                let position = if error.is_at_start() {
                    DocumentPosition::START
                } else {
                    self.source.get_ref().event_position()
                };
                error.set_position(position);
                self.failed_at = Some(position);
            }
        }
        result
    }

    fn check_config(&self) -> Result<(), Error> {
        let config = &self.machine.config;
        if config
            .blank_node_scope
            .as_ref()
            .is_some_and(|scope| scope.as_str().len() > config.max_event_bytes)
        {
            return Err(Error::BlankNodeScopeLimit {
                limit: config.max_event_bytes,
            });
        }
        Ok(())
    }

    async fn pull(&mut self) -> Result<Option<OntologyEvent>, Error> {
        loop {
            self.read_event().await?;
            if let Some(event) = self.machine.output.take() {
                self.has_event = true;
                if self.comments.is_capturing() {
                    self.end_event(&event);
                }
                return Ok(Some(event));
            }
            if self.state == State::Complete {
                return Ok(None);
            }
        }
    }

    /// Check that the first element is the root a DOCTYPE names.
    fn check_root(
        root_started: &mut bool,
        entities: Option<&Doctype>,
        element: &BytesStart<'_>,
    ) -> Result<(), Error> {
        if !std::mem::replace(root_started, true)
            && let Some(dtd) = entities
            && element.name().as_ref() != dtd.root()
        {
            return Err(Error::Syntax("DOCTYPE does not name the root element"));
        }
        Ok(())
    }

    /// Give the comments of `event`, which was just read, their place.
    fn end_event(&mut self, event: &OntologyEvent) {
        let role = match event {
            OntologyEvent::Prefix { .. } => EventRole::Prefix,
            _ => EventRole::Content,
        };
        self.comments.event(role, false);
        if self.machine.closed() {
            // The tag of an empty root is also its end.
            self.comments.token();
        }
    }

    /// Tell `comments` what stands around them: the tags and texts of the
    /// ontology, and the white space between them.
    fn track(comments: &mut CommentTrack, indent: &mut Indent, event: &Event<'_>) {
        match event {
            Event::Text(text) => {
                let text: &str = text.as_ref();
                let is_space = |byte: u8| matches!(byte, b' ' | b'\t' | b'\r' | b'\n');
                let content = text.bytes().rposition(|byte| !is_space(byte));
                let space = &text.as_bytes()[content.map_or(0, |last| last + 1)..];
                if content.is_some() {
                    comments.token();
                }
                comments.space(space);
                indent.pass(space);
            }
            Event::Start(_)
            | Event::Empty(_)
            | Event::End(_)
            | Event::CData(_)
            | Event::GeneralRef(_) => comments.token(),
            Event::Comment(_) | Event::PI(_) | Event::Decl(_) | Event::DocType(_) | Event::Eof => {}
        }
    }

    /// Read and apply one XML event; the machine holds the ontology event it
    /// completes.
    async fn read_event(&mut self) -> Result<(), Error> {
        let max_bytes = self.machine.config.max_bytes;
        let max_event_bytes = self.machine.config.max_event_bytes;
        let declaration_allowed = self.state == State::Fresh;
        self.state = State::Reading;
        self.buffer.clear();
        self.source.get_mut().begin(max_event_bytes);
        // An event the buffer already holds is read without the overhead of
        // the awaiting tokenizer; the first event, which may begin with a
        // byte order mark, and any event that needs input take that path.
        let result = if !declaration_allowed && self.source.get_ref().holds_next_event() {
            self.source.read_event_into(&mut self.buffer)
        } else {
            self.source.read_event_into_async(&mut self.buffer).await
        };
        let consumed = self.source.get_mut().consumed();
        if consumed > max_bytes as u64 {
            return Err(Error::InputLimit { limit: max_bytes });
        }
        if self.source.get_ref().exceeded() {
            return Err(Error::EventLimit {
                limit: max_event_bytes,
            });
        }
        let event = match result {
            Ok(event) => event,
            Err(error) => {
                let input = self.source.get_ref();
                return Err(input.read_error(error, &self.buffer, max_bytes));
            }
        };
        let machine = &mut self.machine;
        machine.terms.text.read_to(consumed);
        if self.comments.is_capturing() {
            Self::track(&mut self.comments, &mut self.indent, &event);
        }
        match event {
            Event::Start(element) => {
                if machine.starts_event() {
                    self.source.get_mut().mark_member();
                }
                Self::check_root(&mut self.root_started, self.entities.as_ref(), &element)?;
                let element = match &mut self.entities {
                    Some(entities) => machine.complete(entities, element)?,
                    None => element,
                };
                machine
                    .start(&mut self.namespaces, &element, self.entities.as_ref())
                    .map_err(|error| error.about(element.name().0))?;
            }
            Event::Empty(element) => {
                if machine.starts_event() {
                    self.source.get_mut().mark_member();
                }
                Self::check_root(&mut self.root_started, self.entities.as_ref(), &element)?;
                let element = match &mut self.entities {
                    Some(entities) => machine.complete(entities, element)?,
                    None => element,
                };
                machine
                    .empty(&mut self.namespaces, &element, self.entities.as_ref())
                    .map_err(|error| error.about(element.name().0))?;
            }
            Event::End(element) => {
                machine
                    .end(&mut self.namespaces)
                    .map_err(|error| error.about(element.name().0))?;
            }
            Event::Text(value) => {
                check_text(value.as_ref())?;
                machine.append(&value.xml10_content())?;
            }
            Event::CData(value) => {
                check_text(value.as_ref())?;
                if !machine.in_text() {
                    return Err(machine.stray_text(&value));
                }
                machine.append(&value.xml10_content())?;
            }
            Event::GeneralRef(value) => {
                let character = value.resolve_char_ref()?;
                if !machine.in_text() {
                    return Err(match character {
                        Some(it) => machine.stray_text(it.encode_utf8(&mut [0; 4])),
                        None => Error::EntityBetweenElements {
                            name: Excerpt::new(value.as_ref()),
                        },
                    });
                }
                if let Some(c) = character {
                    machine.append(c.encode_utf8(&mut [0; 4]))?;
                } else {
                    let name = value.as_ref();
                    let replacement = match &mut self.entities {
                        Some(entities) => entities.expand(name)?,
                        None => quick_xml::escape::resolve_predefined_entity(name)
                            .ok_or(Error::Syntax("undeclared XML entity"))?,
                    };
                    machine.append(replacement)?;
                }
            }
            Event::Comment(value) => {
                check_text(value.as_ref())?;
                if self.comments.is_capturing() {
                    let position = self.source.get_mut().skipped_position();
                    let text = self.indent.outdent(value.as_ref());
                    self.comments.comment(&text, position);
                } else {
                    // Only the first position counts, and it takes time to find.
                    let first = self.comments.seen().first();
                    let position =
                        first.unwrap_or_else(|| self.source.get_mut().skipped_position());
                    self.comments.comment("", position);
                }
                if let Some(limit) = self.comments.exceeded() {
                    let limit = limit.get();
                    return Err(Error::CommentLimit { limit });
                }
            }
            Event::PI(value) => {
                check_text(value.as_ref())?;
                let position = self.source.get_mut().skipped_position();
                self.instructions.add(position);
            }
            Event::Decl(value) if declaration_allowed => {
                // The source has read the document in the encoding.
                self.declared_encoding = value
                    .encoding()
                    .transpose()
                    .map_err(|_| Error::Syntax("invalid XML encoding declaration"))?
                    .map(|name| name.as_ref().into());
                if value.version()?.as_ref() != "1.0" {
                    return Err(Error::Unsupported("only XML 1.0"));
                }
                self.standalone =
                    matches!(value.standalone(), Some(Ok(value)) if value.as_ref() == "yes");
            }
            Event::Decl(_) => {
                return Err(Error::Syntax(
                    "<?xml ...?> can only stand once, at the start of the document",
                ));
            }
            Event::DocType(value) => {
                if self.root_started || self.entities.is_some() {
                    return Err(Error::Syntax("DOCTYPE must occur once before the root"));
                }
                let dtd = Doctype::parse(value.as_ref(), self.standalone)
                    .map_err(|InvalidDoctype { error, .. }| error)?;
                if !self.buffer.starts_with(b"<!DOCTYPE")
                    || !self
                        .buffer
                        .get(9)
                        .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
                {
                    return Err(Error::Syntax("invalid DOCTYPE opener"));
                }
                self.entities = Some(dtd);
                self.count_doctype_notes();
            }
            Event::Eof if machine.closed() => {
                self.comments.event(EventRole::End, false);
                self.state = State::Complete;
            }
            Event::Eof if machine.root_found => {
                return Err(Error::Syntax("the document ends before its </Ontology>"));
            }
            Event::Eof => return Err(Error::Syntax("the document has no <Ontology>")),
        }
        self.report_readings()
    }
}
