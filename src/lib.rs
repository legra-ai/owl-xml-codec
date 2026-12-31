//! Bounded, asynchronous input and output for an OWL/XML document subset.

use std::num::NonZeroUsize;
use xml_input::DoctypeError;

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use owl_structural_model::{Annotation, Axiom, OntologyId};

mod budget;
mod buffers;
mod commented;
mod document;
mod element_error;
mod element_name;
mod event_input;
mod excerpt;
mod indent;
mod next_event;
mod open;
mod prefix_table;
mod reader;
mod text_budget;
mod writer;

pub use buffers::ReaderBuffers;
pub use element_error::{AbbreviationProblem, ElementError, ElementProblem};
pub use element_name::ElementName;
pub use excerpt::Excerpt;
pub use memory_budget::reader::{MemoryBudget, MemoryBudgetError};
pub use owl_structural_model::{Comment, CommentPlace, EventComments, EventNumber, Occurrences};
pub use prefix_table::PrefixDeclarationError;
pub use rdf_structural_model::DocumentPosition;
pub use reader::{IriReadings, OwlXmlReader, RelativeIris, TwoBases};
pub use writer::{OwlXmlWriter, WriteError, WriteLimits};
pub use xml_input::{CharacterEncoding, EncodingError};

use excerpt::Shortened;

/// Initial document base and independent input and state budgets.
#[derive(Clone, Debug)]
pub struct Config {
    pub(crate) base: Option<Iri<String>>,
    pub(crate) max_bytes: usize,
    pub(crate) max_event_bytes: usize,
    pub(crate) max_prefixes: usize,
    pub(crate) max_class_operands: usize,
    pub(crate) max_property_chain: usize,
    pub(crate) max_individuals: usize,
    pub(crate) max_depth: usize,
    pub(crate) max_axiom_nodes: usize,
    pub(crate) max_axiom_text: usize,
    pub(crate) blank_node_scope: Option<Iri<String>>,
    pub(crate) memory: budget::MemoryPlan,
    pub(crate) encoding: Option<CharacterEncoding>,
}

impl Config {
    /// The deepest nesting that [`Config::with_structure_limits`] accepts.
    /// The structural values nest as deep as the document does, and
    /// comparing, copying and dropping them recurses.
    pub const MAX_DEPTH: usize = 256;

    /// The smallest memory budget: a 512-byte input buffer and no tables of
    /// repeated IRIs.
    pub const MINIMUM_MEMORY_BUDGET: MemoryBudget = budget::MemoryPlan::MINIMUM;

    /// The default memory budget: an input buffer of 8 KiB, and full tables
    /// of repeated IRIs, which grow only as a document uses distinct IRIs.
    pub const DEFAULT_MEMORY_BUDGET: MemoryBudget = budget::MemoryPlan::DEFAULT;

    /// The operands, members and nodes that are allowed by default. Each
    /// takes about 256 bytes at most besides its text, so that the structure
    /// of an axiom takes no more than its text may.
    const DEFAULT_COUNT: usize = 1 << 18;

    /// Default nesting of open elements, and of what the writer accepts.
    pub(crate) const DEFAULT_DEPTH: usize = 64;

    /// Read a document whose relative IRIs resolve against `base` until the
    /// document sets another with `xml:base`.
    ///
    /// The default state budgets allow 1 MiB per XML event and 1024 prefixes.
    pub const fn new(base: Iri<String>, max_bytes: NonZeroUsize) -> Self {
        Self::with_optional_base(Some(base), max_bytes)
    }

    /// Read a document whose base IRI is not known. A relative IRI outside
    /// the elements where the document sets `xml:base` is refused with
    /// [`Error::RelativeIri`]. The budgets are those of [`Config::new`].
    pub const fn without_base(max_bytes: NonZeroUsize) -> Self {
        Self::with_optional_base(None, max_bytes)
    }

    const fn with_optional_base(base: Option<Iri<String>>, max_bytes: NonZeroUsize) -> Self {
        Self {
            base,
            max_bytes: max_bytes.get(),
            max_event_bytes: 1024 * 1024,
            max_prefixes: 1024,
            max_class_operands: Self::DEFAULT_COUNT,
            max_property_chain: Self::DEFAULT_COUNT,
            max_individuals: Self::DEFAULT_COUNT,
            max_depth: Self::DEFAULT_DEPTH,
            max_axiom_nodes: Self::DEFAULT_COUNT,
            max_axiom_text: 64 * 1024 * 1024,
            blank_node_scope: None,
            memory: budget::MemoryPlan::DEFAULT_PLAN,
            encoding: None,
        }
    }

    /// Set the event byte budget and maximum number of active prefix declarations.
    /// As many XML namespace declarations can be in scope, and never fewer
    /// than 128.
    pub const fn with_state_limits(
        mut self,
        max_event_bytes: NonZeroUsize,
        max_prefixes: NonZeroUsize,
    ) -> Self {
        self.max_event_bytes = max_event_bytes.get();
        self.max_prefixes = max_prefixes.get();
        self
    }

    /// Set the budget of the reader's two working buffers: the input buffer,
    /// and the tables that spare repeated IRIs a second parse. It changes
    /// speed and memory, never which events are read or when one is returned.
    ///
    /// The budget is *not* a cap on the reader's whole heap. What a document
    /// forces the reader to hold comes on top, each part under its own
    /// limit: the current XML event, the axiom being read, open elements,
    /// and namespace, prefix and entity declarations.
    ///
    /// # Errors
    ///
    /// A budget below [`Config::MINIMUM_MEMORY_BUDGET`].
    pub fn with_memory_budget(mut self, budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        self.memory = budget::MemoryPlan::try_new(budget)?;
        Ok(self)
    }

    /// Read the document in `encoding`, which the caller knows from outside
    /// it, such as from the `charset` of an HTTP `Content-Type`. Only a byte
    /// order mark outranks it (RFC 7303, section 3); the encoding that the
    /// XML declaration names is not looked at.
    ///
    /// Text that was decoded before it came here is in
    /// [`CharacterEncoding::UTF_8`], whatever its declaration says.
    #[must_use]
    pub const fn with_encoding(mut self, encoding: CharacterEncoding) -> Self {
        self.encoding = Some(encoding);
        self
    }

    /// Bound nesting and total structural nodes in one axiom (defaults: 64 and 262,144).
    /// A depth above [`Config::MAX_DEPTH`] is lowered to it.
    pub const fn with_structure_limits(mut self, depth: NonZeroUsize, nodes: NonZeroUsize) -> Self {
        self.max_depth = Self::depth(depth);
        self.max_axiom_nodes = nodes.get();
        self
    }

    pub(crate) const fn depth(depth: NonZeroUsize) -> usize {
        if depth.get() < Self::MAX_DEPTH {
            depth.get()
        } else {
            Self::MAX_DEPTH
        }
    }

    /// Bound the bytes of all IRIs, literals and anonymous individuals in
    /// one axiom (default: 64 MiB). A short name can stand for a long
    /// namespace, base or entity, so the axiom can hold far more text than
    /// the document has.
    pub const fn with_axiom_text_limit(mut self, bytes: NonZeroUsize) -> Self {
        self.max_axiom_text = bytes.get();
        self
    }

    /// Supply the caller-owned identity scope for document-local anonymous individuals.
    /// Without this explicit scope, anonymous annotation values are rejected.
    pub fn with_blank_node_scope(mut self, scope: Iri<String>) -> Self {
        self.blank_node_scope = Some(scope);
        self
    }

    /// Set the maximum operands per n-ary class axiom list. The default
    /// is 262,144, and the distinguished DisjointUnion class is separate.
    pub const fn with_class_operand_limit(mut self, limit: NonZeroUsize) -> Self {
        self.max_class_operands = limit.get();
        self
    }

    /// Set the maximum number of members in one object property chain.
    /// The default is 262,144.
    pub const fn with_property_chain_limit(mut self, limit: NonZeroUsize) -> Self {
        self.max_property_chain = limit.get();
        self
    }

    /// Set the maximum number of individuals in one `SameIndividual` or
    /// `DifferentIndividuals` axiom. The default is 262,144.
    pub const fn with_individual_operand_limit(mut self, limit: NonZeroUsize) -> Self {
        self.max_individuals = limit.get();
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

impl From<DoctypeError> for Error {
    fn from(error: DoctypeError) -> Self {
        match error {
            DoctypeError::Syntax(message) => Self::Syntax(message),
            DoctypeError::Unsupported(message) => Self::Unsupported(message),
            DoctypeError::ExternalEntity { name } => Self::ExternalEntity { name },
            DoctypeError::ExternalSubset => Self::ExternalSubset,
            DoctypeError::DepthLimit { limit } => Self::EntityDepthLimit { limit },
            DoctypeError::ExpansionLimit { limit } => Self::EntityExpansionLimit { limit },
            DoctypeError::TagLimit { limit } => Self::EventLimit { limit },
        }
    }
}

/// Terminal failure. Events already pulled remain with the caller.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("OWL/XML input I/O failed: {0}")]
    Io(std::sync::Arc<std::io::Error>),
    /// The characters of the document cannot be read.
    #[error(transparent)]
    Encoding(#[from] EncodingError),
    #[error("XML parsing failed: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("OWL/XML document exceeds the {limit}-byte input budget")]
    InputLimit { limit: usize },
    #[error("OWL/XML XML event exceeds the {limit}-byte budget")]
    EventLimit { limit: usize },
    #[error("OWL/XML element text exceeds the {limit}-byte budget")]
    TextLimit { limit: usize },
    #[error("OWL/XML xml:base resolves to an IRI over the {limit}-byte budget")]
    BaseLimit { limit: usize },
    #[error(transparent)]
    Prefix(#[from] PrefixDeclarationError),
    /// An element of the document that OWL/XML does not allow as it is.
    #[error(transparent)]
    Element(#[from] Box<ElementError>),
    /// Text that is in no element that has text.
    #[error(
        "{}: {text}",
        if *.is_before_root {
            "the document does not start with an element of XML but with text"
        } else {
            "there is text between the elements"
        }
    )]
    StrayText {
        /// The text.
        text: Excerpt,
        /// Whether it is above the ontology.
        is_before_root: bool,
    },
    /// The reader supports references to entities only within texts and
    /// attributes. XML allows elements in an entity.
    #[error(
        "the entity &{};, which stands between the elements, is not supported; write its \
         content there",
        .name.unquoted()
    )]
    EntityBetweenElements {
        /// The name of the entity.
        name: Excerpt,
    },
    /// XML 1.0 does not have this character.
    #[error("a document in XML cannot have the character U+{:04X}", u32::from(*.0))]
    Character(char),
    #[error("OWL/XML class axiom exceeds {limit} list operands")]
    ClassOperandLimit { limit: usize },
    #[error("OWL/XML individual list exceeds {limit} operands")]
    IndividualOperandLimit { limit: usize },
    #[error("OWL/XML object property chain exceeds {limit} members")]
    PropertyChainLimit { limit: usize },
    #[error("OWL/XML elements nest deeper than {limit}")]
    DepthLimit { limit: usize },
    #[error("OWL/XML axiom exceeds {limit} structural nodes")]
    AxiomNodeLimit { limit: usize },
    #[error("OWL/XML axiom exceeds {limit} bytes of text")]
    AxiomTextLimit { limit: usize },
    #[error("OWL/XML names and entities expand to more than {limit} bytes")]
    ExpansionLimit { limit: u64 },
    /// The document uses an entity that is not in it.
    #[error("XML entity {name} is external, and nothing external is ever fetched")]
    ExternalEntity { name: String },
    /// The document uses an entity that it does not declare itself. Its
    /// DOCTYPE names an external DTD or refers to a parameter entity, which
    /// may declare it.
    #[error("undeclared XML entity: the external DTD and parameter entities were not read")]
    ExternalSubset,
    #[error("XML entity references nest deeper than {limit}")]
    EntityDepthLimit { limit: usize },
    #[error("expanded XML entity text exceeds the {limit}-byte budget")]
    EntityExpansionLimit { limit: usize },
    /// More than [`OwlXmlReader::with_comments`] allows.
    #[error("OWL/XML comments that are held exceed {limit} bytes")]
    CommentLimit { limit: usize },
    #[error("the configured blank-node scope exceeds the {limit}-byte event budget")]
    BlankNodeScopeLimit { limit: usize },
    /// A valid relative IRI where no base is in force. Give one to
    /// [`Config::new`] or set `xml:base` in the document. The message shortens a
    /// long IRI.
    #[error("relative IRI <{}> without a base", Shortened(reference))]
    RelativeIri {
        /// The IRI as the document has it, with its entities expanded.
        reference: Box<str>,
    },
    /// The OWL API reads this IRI as another one, and the receiver of
    /// [`OwlXmlReader::with_owl_api_readings`] chose to stop.
    #[error("{0}")]
    IriReadings(Box<IriReadings>),
    /// With [`RelativeIris::OwlApi`], an IRI for which the reading of the OWL API
    /// is not an absolute IRI. It is one by the recommendation of the W3C.
    #[error(
        "the OWL API reads \"{}\" as <{}>, which is not a valid absolute IRI",
        Shortened(&.0.written),
        Shortened(&.0.owl_api)
    )]
    InvalidOwlApiIri(Box<IriReadings>),
    /// With [`RelativeIris::OwlApi`], an entity with a relative IRI and an
    /// `xml:base` of its own. The OWL API cannot read it.
    #[error(
        "the OWL API cannot read the relative IRI \"{}\" in an element for an entity that has its \
         own xml:base; put the xml:base on an element around it, or write the full IRI",
        Shortened(written)
    )]
    EntityBase {
        /// The `IRI` or `abbreviatedIRI`, with its entities expanded.
        written: Box<str>,
    },
    /// With [`RelativeIris::OwlApi`], relative IRIs under two bases.
    #[error("{0}")]
    TwoBases(Box<TwoBases>),
    /// A `Literal` with the datatype `rdf:PlainLiteral` and without
    /// `xml:lang` ends as one with a language does: `pl@fr`.
    #[error("{0}; give the Literal an xml:lang, also an empty one, or another datatypeIRI")]
    PlainLiteral(#[from] rdf_structural_model::AmbiguousPlainLiteral),
    #[error("invalid OWL/XML: {0}")]
    Syntax(&'static str),
    /// An element in the namespace of OWL that is not one of OWL 2 at this
    /// place. A rule of SWRL is `DLSafeRule`.
    #[error("unsupported OWL/XML element <{name}>: not {expected}")]
    UnsupportedElement {
        /// The element.
        name: ElementName,
        /// What can stand there: `an ontology member`, for example.
        expected: &'static str,
    },
    #[error("unsupported OWL/XML construct: {0}")]
    Unsupported(&'static str),
    #[error("a pending read was cancelled after consuming input; the reader cannot resume")]
    Interrupted,
    #[error("the reader already failed and yields no further events")]
    Failed,
}

impl Error {
    pub(crate) fn unsupported_element(name: &str, expected: &'static str) -> Self {
        Self::UnsupportedElement {
            name: ElementName::new(name),
            expected,
        }
    }

    /// Say where the document has the IRI that this is about. Only the reader
    /// knows.
    pub(crate) fn set_position(&mut self, position: DocumentPosition) {
        match self {
            Self::InvalidOwlApiIri(readings) => readings.position = position,
            Self::TwoBases(bases) => bases.second_position = position,
            _ => {}
        }
    }

    /// Whether the error is about the document as a whole: its encoding is not
    /// one that can be read, however much of it was read to see that.
    pub(crate) const fn is_at_start(&self) -> bool {
        matches!(
            self,
            Self::Encoding(
                EncodingError::Unsupported { .. }
                    | EncodingError::Contradiction { .. }
                    | EncodingError::NoByteOrderMark
                    | EncodingError::DeclarationLimit { .. }
            )
        )
    }

    /// Whether the error is about the document, not about reading it.
    pub(crate) const fn is_in_document(&self) -> bool {
        !matches!(
            self,
            Self::Io(_) | Self::BlankNodeScopeLimit { .. } | Self::Interrupted | Self::Failed
        )
    }
}
