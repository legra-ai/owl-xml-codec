//! [`ElementError`]: what is wrong with one element.

use std::fmt;

use iri_namespace::{ExpansionError, LocalNameError};
use iri_rfc3987::IriParseError;

use crate::{ElementName, Error, Excerpt, document::OWL, excerpt::Visible};

/// An element that OWL/XML does not allow as it is.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("<{element}>: {problem}")]
pub struct ElementError {
    /// The element, with the prefix that it has in the document.
    pub element: ElementName,
    /// What is wrong with it.
    pub problem: ElementProblem,
}

/// What can be wrong with an element.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ElementProblem {
    /// It is in no namespace.
    NoNamespace {
        /// Whether it is the first element and has the name `Ontology`, so
        /// that only the namespace is missing.
        is_root: bool,
    },
    /// Nothing declares its prefix.
    UndeclaredPrefix {
        /// The prefix.
        prefix: Excerpt,
    },
    /// It is in this other namespace.
    OtherNamespace(Excerpt),
    /// It is the first element, and that of RDF/XML.
    RdfXml,
    /// It is the first element, and not an `Ontology`.
    NotOntology,
    /// It comes after a part of the ontology that has to be below it.
    TooLate,
    /// It is an annotation below another part of its axiom.
    AnnotationTooLate,
    /// Something else can stand here.
    Misplaced {
        /// What can, such as `a class expression`.
        expected: &'static str,
    },
    /// The element that it is in can only have text.
    WithinText,
    /// The element that it is in has to be empty.
    WithinEmpty,
    /// The element that it is in has all its parts already.
    Surplus {
        /// Those parts, such as `one class expression`.
        parts: &'static str,
    },
    /// It misses some of its parts.
    Incomplete {
        /// All parts that it needs, such as `a class and an individual`.
        needs: &'static str,
    },
    /// It has too few parts of one kind.
    TooFew {
        /// The kind, such as `class expressions`.
        of: &'static str,
        /// The least number.
        needed: usize,
        /// The number that it has.
        found: usize,
    },
    /// It has this many data properties, and a data range that is for one.
    UnaryDataRange {
        /// The number of properties.
        properties: usize,
    },
    /// Its tag cannot be read.
    InvalidTag,
    /// The namespace that this attribute declares has no name or no prefix.
    NamespaceDeclaration(Excerpt),
    /// It has this attribute twice.
    RepeatedAttribute(Excerpt),
    /// OWL/XML does not have this attribute here.
    UnknownAttribute(Excerpt),
    /// The document can have this attribute, but the reader cannot keep what
    /// it says.
    UnsupportedAttribute(Excerpt),
    /// It has no attribute with this name.
    MissingAttribute(&'static str),
    /// It has a `versionIRI` and no `ontologyIRI`.
    VersionWithoutOntology,
    /// It has neither an `IRI` nor an `abbreviatedIRI`.
    NoIri,
    /// It has an `IRI` and an `abbreviatedIRI`.
    TwoIris,
    /// This is not an IRI.
    Iri {
        /// The text.
        value: Excerpt,
        /// The character that cannot stand where it does, if it is one.
        character: Option<char>,
    },
    /// This is not an abbreviated IRI.
    AbbreviatedIri {
        /// The text.
        value: Excerpt,
        /// Why not.
        problem: AbbreviationProblem,
    },
    /// This is not a cardinality.
    Cardinality(Excerpt),
    /// This is not the name of an anonymous individual.
    NodeId(Excerpt),
    /// This is not a language tag.
    LanguageTag(Excerpt),
    /// The datatype is that of text in a language, `rdf:langString`, and there
    /// is none.
    NoLanguage,
    /// It has a language and a datatype of values without one.
    LanguageAndDatatype {
        /// The language.
        language: Excerpt,
        /// The datatype.
        datatype: Excerpt,
    },
}

/// Why a text is not an abbreviated IRI.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AbbreviationProblem {
    /// It has no colon.
    NoColon,
    /// It is a full IRI.
    FullIri,
    /// The document does not declare this prefix.
    UndeclaredPrefix(Excerpt),
    /// This character cannot stand where it does after the prefix.
    Character(char),
    /// It follows other rules.
    Other,
}

impl ElementProblem {
    pub(crate) fn iri(value: &str, error: &IriParseError) -> Self {
        let at = value.floor_char_boundary(error.index());
        Self::Iri {
            value: Excerpt::around(value, at),
            character: value[at..].chars().next(),
        }
    }

    pub(crate) fn abbreviated(value: &str, error: &ExpansionError) -> Self {
        let mut shown = 0;
        let problem = match error {
            ExpansionError::MissingColon => AbbreviationProblem::NoColon,
            ExpansionError::UnknownPrefix { prefix } => {
                if value[prefix.len()..].starts_with("://") {
                    AbbreviationProblem::FullIri
                } else {
                    AbbreviationProblem::UndeclaredPrefix(Excerpt::new(prefix))
                }
            }
            ExpansionError::InvalidLocalName(LocalNameError::InvalidCharacter {
                position,
                character,
                ..
            }) => {
                let local = value.find(':').map_or(0, |colon| colon + 1);
                shown = local + position;
                AbbreviationProblem::Character(*character)
            }
            _ => AbbreviationProblem::Other,
        };
        Self::AbbreviatedIri {
            value: Excerpt::around(value, shown),
            problem,
        }
    }
}

impl fmt::Display for ElementProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoNamespace { is_root: true } => {
                write!(f, "it has no namespace; add xmlns=\"{OWL}\"")
            }
            Self::NoNamespace { is_root: false } => {
                write!(f, "it has no namespace; those of OWL/XML are in {OWL}")
            }
            Self::UndeclaredPrefix { prefix } => {
                write!(f, "nothing declares its prefix {prefix}")
            }
            Self::OtherNamespace(namespace) => write!(
                f,
                "its namespace is {namespace}; elements of OWL/XML are in {OWL}"
            ),
            Self::RdfXml => f.write_str("the document is RDF/XML, not OWL/XML"),
            Self::NotOntology => {
                write!(f, "the first element has to be <Ontology xmlns=\"{OWL}\">")
            }
            Self::TooLate => f.write_str(
                "it comes too late: first every Prefix, then every Import, then the \
                 annotations of the ontology, and then the axioms",
            ),
            Self::AnnotationTooLate => {
                f.write_str("it has to come before the other parts of the axiom")
            }
            Self::Misplaced { expected } => write!(f, "it cannot stand here; expected {expected}"),
            Self::WithinText => f.write_str("it cannot stand here; only text can"),
            Self::WithinEmpty => {
                f.write_str("it cannot stand here; the element around it has to be empty")
            }
            Self::Surplus { parts } => {
                write!(f, "it is one too many; the element around it takes {parts}")
            }
            Self::Incomplete { needs } => write!(f, "it is not complete; it needs {needs}"),
            Self::TooFew { of, needed, found } => {
                write!(f, "it needs at least {needed} {of}, and has {found}")
            }
            Self::UnaryDataRange { properties } => write!(
                f,
                "it has {properties} data properties, and DataOneOf and DatatypeRestriction are \
                 for one"
            ),
            Self::InvalidTag => f.write_str("its attributes are not written as XML wants"),
            Self::NamespaceDeclaration(name) => {
                write!(f, "{name} has to give a prefix a namespace")
            }
            Self::RepeatedAttribute(name) => write!(f, "it has the attribute {name} twice"),
            Self::UnknownAttribute(name) => write!(f, "OWL/XML has no attribute {name} here"),
            Self::UnsupportedAttribute(name) => {
                write!(f, "the attribute {name} is not supported here")
            }
            Self::MissingAttribute(name) => write!(f, "it needs the attribute {name}"),
            Self::VersionWithoutOntology => {
                f.write_str("it has a versionIRI, and so it needs an ontologyIRI too")
            }
            Self::NoIri => f.write_str("it needs an IRI or an abbreviatedIRI"),
            Self::TwoIris => {
                f.write_str("it has an IRI and an abbreviatedIRI, and can have only one of them")
            }
            Self::Iri { value, character } => match character {
                Some(' ') => write!(f, "{value} is not an IRI; write a space as %20"),
                Some(it) => write!(
                    f,
                    "{value} is not an IRI: '{}' cannot stand there",
                    Visible(*it)
                ),
                None => write!(f, "{value} is not an IRI"),
            },
            Self::AbbreviatedIri { value, problem } => match problem {
                AbbreviationProblem::NoColon => write!(
                    f,
                    "{value} is not an abbreviated IRI: it has no prefix with a colon"
                ),
                AbbreviationProblem::FullIri => {
                    write!(f, "{value} is a full IRI; write it as an IRI")
                }
                AbbreviationProblem::UndeclaredPrefix(prefix) => write!(
                    f,
                    "no Prefix element declares the prefix {prefix} of {value}"
                ),
                AbbreviationProblem::Character(it) => write!(
                    f,
                    "{value} is not an abbreviated IRI: '{}' cannot stand there; write the \
                     full IRI",
                    Visible(*it)
                ),
                AbbreviationProblem::Other => write!(f, "{value} is not an abbreviated IRI"),
            },
            Self::Cardinality(value) => {
                write!(f, "the cardinality {value} is not a whole number from 0 up")
            }
            Self::NodeId(value) => write!(
                f,
                "the nodeID {value} is not a name: it has to start with a letter or '_', and \
                 can have letters, digits, '.', '-' and '_'"
            ),
            Self::LanguageTag(value) => write!(
                f,
                "the xml:lang {value} is not a language tag, such as \"en\" or \"de-CH\""
            ),
            Self::NoLanguage => {
                f.write_str("its datatype is that of text in a language, so it needs an xml:lang")
            }
            Self::LanguageAndDatatype { language, datatype } => write!(
                f,
                "it has the xml:lang {language} and the datatypeIRI {datatype}, and can have \
                 only one of them"
            ),
        }
    }
}

/// Where it is found, nobody knows the element: `Error::about` adds it.
impl From<ElementProblem> for Error {
    fn from(problem: ElementProblem) -> Self {
        Self::Element(Box::new(ElementError {
            element: ElementName::new(""),
            problem,
        }))
    }
}

impl Error {
    /// The same error about the element with this name, unless it has one.
    #[cold]
    pub(crate) fn about(mut self, name: &str) -> Self {
        if let Self::Element(error) = &mut self
            && error.element.as_str().is_empty()
        {
            error.element = ElementName::new(name);
        }
        self
    }

    pub(crate) fn misplaced(expected: &'static str) -> Self {
        ElementProblem::Misplaced { expected }.into()
    }

    pub(crate) fn surplus(parts: &'static str) -> Self {
        ElementProblem::Surplus { parts }.into()
    }

    pub(crate) fn incomplete(needs: &'static str) -> Self {
        ElementProblem::Incomplete { needs }.into()
    }

    pub(crate) fn too_few(of: &'static str, needed: usize, found: usize) -> Self {
        ElementProblem::TooFew { of, needed, found }.into()
    }
}
