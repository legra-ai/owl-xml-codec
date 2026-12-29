//! What a `Literal` element says, apart from its text.

use iri_rfc3987::Iri;
use owl_structural_model::OwlLiteral;
use rdf_structural_model::{LanguageTag, RDF_LANG_STRING, RDF_PLAIN_LITERAL};

use crate::{ElementProblem, Error, Excerpt};

/// How the text of a `Literal` becomes a literal, by its `datatypeIRI` and
/// `xml:lang`.
///
/// The OWL/XML recommendation has no text about the two. Its schema (§3.4)
/// allows both on one element, and §1 says that the elements mirror the
/// structural specification. There (§5.7) `"tea"@en` stands for
/// `"tea@en"^^rdf:PlainLiteral`. An empty `xml:lang` is no language, as in
/// XML 1.0, §2.12.
pub(super) enum LiteralForm {
    /// A text without a language.
    Text,
    /// A text in a language.
    Language(String),
    /// The form of a datatype.
    Typed(Iri<String>),
    /// An `rdf:PlainLiteral` that does not say whether it has a language.
    PlainLiteral,
}

impl LiteralForm {
    pub(super) fn new(
        datatype: Option<Iri<String>>,
        language: Option<String>,
    ) -> Result<Self, Error> {
        let is = |name| datatype.as_ref().is_some_and(|it| it.as_str() == name);
        match language {
            None if is(RDF_PLAIN_LITERAL) => Ok(Self::PlainLiteral),
            Some(language) if language.is_empty() && is(RDF_PLAIN_LITERAL) => Ok(Self::Text),
            Some(language)
                if !language.is_empty()
                    && (datatype.is_none() || is(RDF_PLAIN_LITERAL) || is(RDF_LANG_STRING)) =>
            {
                Ok(Self::Language(language))
            }
            Some(language) if !language.is_empty() => {
                let datatype = datatype.as_ref().map_or("", |it| it.as_str());
                Err(ElementProblem::LanguageAndDatatype {
                    language: Excerpt::new(&language),
                    datatype: Excerpt::new(datatype),
                }
                .into())
            }
            _ => Ok(datatype.map_or(Self::Text, Self::Typed)),
        }
    }

    /// The literal with `text`.
    pub(super) fn literal(self, text: String) -> Result<OwlLiteral, Error> {
        match self {
            Self::Text => Ok(OwlLiteral::string(text)),
            Self::Language(language) => {
                let shown = Excerpt::new(&language);
                LanguageTag::try_new(language)
                    .map(|language| OwlLiteral::language_tagged(text, language))
                    .map_err(|_| ElementProblem::LanguageTag(shown).into())
            }
            Self::Typed(datatype) => {
                OwlLiteral::typed(text, datatype).map_err(|_| ElementProblem::NoLanguage.into())
            }
            Self::PlainLiteral => Ok(OwlLiteral::from_plain_literal_without_language(text)?),
        }
    }
}
