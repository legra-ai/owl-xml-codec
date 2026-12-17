//! Bounded, asynchronous input and output for an OWL/XML document subset.

use std::num::NonZeroUsize;

use iri_namespace::{ExpansionError, PrefixLabel};
use iri_rfc3987::Iri;
use owl_structural_model::{Annotation, Axiom, OntologyId};

mod document;
mod event_input;
mod local_entities;
mod next_event;
mod prefix_table;
mod reader;
mod writer;

pub use prefix_table::PrefixDeclarationError;
pub use reader::OwlXmlReader;
pub use writer::{OwlXmlWriter, WriteError, WriteLimits};

/// Initial document base and independent input and state budgets.
#[derive(Clone, Debug)]
pub struct Config {
    pub(crate) base: Iri<String>,
    pub(crate) max_bytes: usize,
    pub(crate) max_event_bytes: usize,
    pub(crate) max_prefixes: usize,
    pub(crate) max_class_operands: usize,
    pub(crate) max_property_chain: usize,
    pub(crate) max_depth: usize,
    pub(crate) max_axiom_nodes: usize,
    pub(crate) blank_node_scope: Option<Iri<String>>,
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
    Prefix {
        name: PrefixLabel<String>,
        iri: Iri<String>,
    },
    Import(Iri<String>),
    OntologyAnnotation(Box<Annotation>),
    Axiom(Box<Axiom>),
}

/// Terminal failure. Events already pulled remain with the caller.
#[derive(Debug, thiserror::Error)]
pub enum Error {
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
    #[error(transparent)]
    Prefix(#[from] PrefixDeclarationError),
    #[error("invalid OWL/XML abbreviated IRI: {0}")]
    AbbreviatedIri(#[source] ExpansionError),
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
    #[error("a pending read was cancelled after consuming input; the reader cannot resume")]
    Interrupted,
    #[error("the reader already failed and yields no further events")]
    Failed,
}
