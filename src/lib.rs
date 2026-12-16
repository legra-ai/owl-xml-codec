//! Bounded, asynchronous input and output for an OWL/XML document subset.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_structural_model::{Annotation, Axiom, OntologyId};
use quick_xml::events::Event;
use quick_xml::{Reader, name::NamespaceResolver};
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};

mod document;
mod event_input;
mod local_entities;
mod writer;

use document::{Machine, check_text};
use event_input::EventInput;
use local_entities::LocalEntities;
pub use writer::{OwlXmlWriter, WriteError, WriteLimits};

const READ_AHEAD: usize = 8192;

/// Initial document base and independent input and state budgets.
pub struct Config {
    base: Iri<String>,
    max_bytes: usize,
    max_event_bytes: usize,
    max_prefixes: usize,
    max_class_operands: usize,
    max_property_chain: usize,
    max_depth: usize,
    max_axiom_nodes: usize,
    blank_node_scope: Option<Iri<String>>,
}

impl Config {
    /// The default state budgets allow 64 KiB per XML event and 64 prefixes.
    pub const fn new(base: Iri<String>, max_bytes: NonZeroUsize) -> Self {
        Self {
            base,
            max_bytes: max_bytes.get(),
            max_event_bytes: 64 * 1024,
            max_prefixes: 64,
            max_class_operands: 1024,
            max_property_chain: 1024,
            max_depth: 64,
            max_axiom_nodes: 4096,
            blank_node_scope: None,
        }
    }

    /// Set the event byte budget and maximum number of active prefix declarations.
    pub const fn with_state_limits(
        mut self,
        max_event_bytes: NonZeroUsize,
        max_prefixes: NonZeroUsize,
    ) -> Self {
        self.max_event_bytes = max_event_bytes.get();
        self.max_prefixes = max_prefixes.get();
        self
    }

    /// Bound nesting and total structural nodes in one axiom (defaults: 64 and 4096).
    pub const fn with_structure_limits(mut self, depth: NonZeroUsize, nodes: NonZeroUsize) -> Self {
        self.max_depth = depth.get();
        self.max_axiom_nodes = nodes.get();
        self
    }

    /// Supply the caller-owned identity scope for document-local anonymous individuals.
    /// Without this explicit scope, anonymous annotation values are rejected.
    pub fn with_blank_node_scope(mut self, scope: Iri<String>) -> Self {
        self.blank_node_scope = Some(scope);
        self
    }

    /// Set the maximum operands per n-ary class axiom list. The default
    /// is 1024, and the distinguished DisjointUnion class is separate.
    pub const fn with_class_operand_limit(mut self, limit: NonZeroUsize) -> Self {
        self.max_class_operands = limit.get();
        self
    }

    /// Set the maximum number of members in one object property chain.
    /// The default is 1024.
    pub const fn with_property_chain_limit(mut self, limit: NonZeroUsize) -> Self {
        self.max_property_chain = limit.get();
        self
    }
}

/// Ontology information delivered in document order.
#[derive(Debug, PartialEq, Eq)]
pub enum OntologyEvent {
    Ontology(OntologyId),
    Prefix { name: String, iri: Iri<String> },
    Import(Iri<String>),
    OntologyAnnotation(Box<Annotation>),
    Axiom(Box<Axiom>),
}

/// Terminal failure. Events already accepted by the sink remain accepted.
#[derive(Debug, thiserror::Error)]
pub enum Error<E> {
    #[error("OWL/XML input I/O failed: {0}")]
    Io(std::sync::Arc<std::io::Error>),
    #[error("XML parsing failed: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("OWL/XML document exceeds the {limit}-byte input budget")]
    InputLimit { limit: usize },
    #[error("OWL/XML XML event exceeds the {limit}-byte budget")]
    EventLimit { limit: usize },
    #[error("OWL/XML import text exceeds the {limit}-byte budget")]
    ImportLimit { limit: usize },
    #[error("OWL/XML prefix table exceeds {limit} declarations")]
    PrefixLimit { limit: usize },
    #[error("OWL/XML class axiom exceeds {limit} list operands")]
    ClassOperandLimit { limit: usize },
    #[error("OWL/XML individual list exceeds {limit} operands")]
    IndividualOperandLimit { limit: usize },
    #[error("OWL/XML object property chain exceeds {limit} members")]
    PropertyChainLimit { limit: usize },
    #[error("OWL/XML structural limit exceeded: {0}")]
    StructureLimit(&'static str),
    #[error("invalid OWL/XML: {0}")]
    Syntax(&'static str),
    #[error("unsupported OWL/XML construct: {0}")]
    Unsupported(&'static str),
    #[error("ontology event consumer rejected an event")]
    Sink(E),
}

/// Decode UTF-8 XML 1.0 and await the sink for every ontology event.
///
/// A DOCTYPE may declare document-local, text-only general entities within the
/// event budget. External subsets, nested entity references, and markup in
/// entity replacements are unsupported.
///
/// An import event reports its resolved IRI. Callers decide how to load it.
/// The source can read ahead up to 8 KiB. A failed or cancelled read can have
/// emitted earlier events. A transactional sink can provide atomic ingestion.
pub async fn read<R, F, E>(source: R, config: &Config, mut sink: F) -> Result<(), Error<E>>
where
    R: AsyncRead + Unpin,
    F: AsyncFnMut(OntologyEvent) -> Result<(), E>,
{
    if config
        .blank_node_scope
        .as_ref()
        .is_some_and(|scope| scope.as_str().len() > config.max_event_bytes)
    {
        return Err(Error::StructureLimit("blank-node scope bytes"));
    }
    let mut reader = Reader::from_reader(EventInput::new(BufReader::with_capacity(
        READ_AHEAD,
        source.take((config.max_bytes as u64).saturating_add(1)),
    )));
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_comments = true;
    let mut machine = Machine::new(config);
    let mut namespaces = NamespaceResolver::default();
    let mut buffer = Vec::new();
    let mut first_event = true;
    let mut root_started = false;
    let mut entities: Option<LocalEntities> = None;
    loop {
        reader.get_mut().begin(config.max_event_bytes);
        let result = reader.read_event_into_async(&mut buffer).await;
        if reader.buffer_position() > config.max_bytes as u64
            || reader.get_ref().inner().get_ref().limit() == 0
        {
            return Err(Error::InputLimit {
                limit: config.max_bytes,
            });
        }
        if reader.get_ref().exceeded() {
            return Err(Error::EventLimit {
                limit: config.max_event_bytes,
            });
        }
        let event = result.map_err(|error| match error {
            quick_xml::Error::Io(error) => Error::Io(error),
            error => Error::Xml(error),
        })?;
        let declaration_allowed = std::mem::replace(&mut first_event, false);
        let output = match event {
            Event::Start(element) => {
                if !std::mem::replace(&mut root_started, true)
                    && let Some(dtd) = &entities
                    && element.name().as_ref() != dtd.root.as_str()
                {
                    return Err(Error::Syntax("DOCTYPE does not name the root element"));
                }
                machine.start(&mut namespaces, &element, entities.as_ref())?
            }
            Event::End(_) => {
                let output = machine.end()?;
                namespaces.pop();
                output
            }
            Event::Text(value) => {
                check_text(value.as_ref())?;
                machine.append(&value.xml10_content())?;
                None
            }
            Event::CData(value) => {
                check_text(value.as_ref())?;
                if !machine.in_text() {
                    return Err(Error::Syntax("CDATA outside text value"));
                }
                machine.append(&value.xml10_content())?;
                None
            }
            Event::GeneralRef(value) => {
                if !machine.in_text() {
                    return Err(Error::Syntax("entity reference outside text value"));
                }
                if let Some(c) = value.resolve_char_ref()? {
                    machine.append(c.encode_utf8(&mut [0; 4]))?;
                } else {
                    let name = value.as_ref();
                    let replacement = quick_xml::escape::resolve_predefined_entity(name)
                        .or_else(|| entities.as_ref().and_then(|table| table.get(name)))
                        .ok_or(Error::Unsupported("undeclared XML entity"))?;
                    machine.append(replacement)?;
                }
                None
            }
            Event::Comment(value) => {
                check_text(value.as_ref())?;
                None
            }
            Event::PI(value) => {
                check_text(value.as_ref())?;
                None
            }
            Event::Decl(value) if declaration_allowed => {
                let encoding = value
                    .encoding()
                    .transpose()
                    .map_err(|_| Error::Syntax("invalid XML encoding declaration"))?;
                if value.version()?.as_ref() != "1.0"
                    || encoding.is_some_and(|name| !name.eq_ignore_ascii_case("UTF-8"))
                {
                    return Err(Error::Unsupported("only UTF-8 XML 1.0"));
                }
                None
            }
            Event::Decl(_) | Event::Empty(_) => return Err(Error::Syntax("unexpected XML event")),
            Event::DocType(value) => {
                if root_started || entities.is_some() {
                    return Err(Error::Syntax("DOCTYPE must occur once before the root"));
                }
                let dtd = LocalEntities::parse(value.as_ref())?;
                if !buffer.starts_with(b"<!DOCTYPE")
                    || !buffer
                        .get(9)
                        .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
                {
                    return Err(Error::Syntax("invalid DOCTYPE opener"));
                }
                entities = Some(dtd);
                None
            }
            Event::Eof if machine.closed() => return Ok(()),
            Event::Eof => return Err(Error::Syntax("missing or incomplete Ontology root")),
        };
        if let Some(event) = output {
            sink(event).await.map_err(Error::Sink)?;
        }
        buffer.clear();
    }
}
