//! Documents in any encoding.

use std::num::NonZeroUsize;

use encoding_rs::Encoding;
use iri_rfc3987::Iri;
use owl_xml_codec::{Config, DocumentPosition, Error, OntologyEvent, OwlXmlReader};

use super::pieces::Pieces;

/// How a test writes a document.
#[derive(Clone, Copy, Debug)]
pub enum Form {
    Utf8,
    Latin1,
    Utf16Be,
    Utf16Le,
    Table(&'static Encoding),
}

impl Form {
    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.into(),
            Self::Latin1 => text.chars().map(|c| u8::try_from(c).unwrap()).collect(),
            Self::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Self::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Table(encoding) => {
                let (bytes, _, unmappable) = encoding.encode(text);
                assert!(!unmappable, "{text}");
                bytes.into_owned()
            }
        }
    }
}

pub fn config() -> Config {
    limited(1 << 20)
}

pub fn limited(max_bytes: usize) -> Config {
    Config::new(
        Iri::parse_owned("http://e.org/".to_owned()).unwrap(),
        NonZeroUsize::new(max_bytes).unwrap(),
    )
}

/// A document with `word` in every place that takes characters.
pub fn document(name: &str, word: &str) -> String {
    format!(
        "<?xml version='1.0' encoding='{name}'?>\r\n<!-- {word} -->\n\
         <!DOCTYPE Ontology [\n<!-- {word} --><!ENTITY e \"{word}&#x20AC;\">\n\
         <!ATTLIST Literal datatypeIRI CDATA 'urn:{word}'>]>\n\
         <Ontology xmlns='http://www.w3.org/2002/07/owl#' ontologyIRI='urn:{word}:&e;'>\n\
         <Prefix name='p{word}' IRI='urn:{word}#'/>\n<Import>urn:{word}</Import>\n\
         <!-- {word}\n{word} --><?p {word}?>\n\
         <Declaration><Class IRI='#{word}'/></Declaration>\n\
         <Declaration><Class abbreviatedIRI='p{word}:{word}'/></Declaration>\n\
         <AnnotationAssertion><AnnotationProperty IRI='#a'/><IRI>#{word}</IRI>\n\
         <Literal>{word}\n&e; {word}<![CDATA[{word}]]>{long}</Literal>\n\
         </AnnotationAssertion>\n</Ontology>\n<!-- {word} -->",
        long = word.repeat(900),
    )
}

/// What a document gives: its events and where they start, the places of its comments, its first
/// instruction and DOCTYPE comment, and how it ends.
#[derive(Debug)]
pub struct Outcome {
    pub events: Vec<OntologyEvent>,
    pub positions: Vec<DocumentPosition>,
    pub comments: Vec<(String, DocumentPosition)>,
    pub instruction: Option<DocumentPosition>,
    pub doctype_comment: Option<DocumentPosition>,
    pub failed_at: Option<DocumentPosition>,
    pub result: Result<(), Error>,
}

pub async fn read(bytes: &[u8], piece: usize, config: Config) -> Outcome {
    let source = Pieces::new(bytes, piece).waiting();
    let mut reader = OwlXmlReader::new(source, config).with_comments(NonZeroUsize::MAX);
    let mut events = Vec::new();
    let mut positions = Vec::new();
    let mut comments = Vec::new();
    let result = loop {
        let event = reader.next_event().await;
        let taken = reader.take_comments().into_iter();
        comments.extend(taken.map(|(_, c)| (c.text().to_owned(), c.position())));
        match event {
            Ok(Some(event)) => {
                events.push(event);
                positions.push(reader.event_position().unwrap());
            }
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    Outcome {
        events,
        positions,
        comments,
        instruction: reader.instructions().first(),
        doctype_comment: reader.doctype_comments().first(),
        failed_at: reader.error_position(),
        result,
    }
}
