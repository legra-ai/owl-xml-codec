//! The datatype and the language of a `Literal`, above all `rdf:PlainLiteral`.

mod common;

use std::num::NonZeroUsize;

use common::{read_all, read_until_error};
use iri_rfc3987::Iri;
use owl_structural_model::{AnnotationSubject, AnnotationValue, Axiom, OwlLiteral};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlReader, OwlXmlWriter, WriteLimits};
use rdf_structural_model::{AmbiguousPlainLiteral, LanguageTag, RDF_PLAIN_LITERAL};

const PLAIN: &str = " datatypeIRI=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#PlainLiteral\"";
const LANG_STRING: &str = " datatypeIRI=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#langString\"";
const STRING: &str = " datatypeIRI=\"http://www.w3.org/2001/XMLSchema#string\"";
const INTEGER: &str = " datatypeIRI=\"http://www.w3.org/2001/XMLSchema#integer\"";
const EN: &str = " xml:lang=\"en\"";
const EMPTY: &str = " xml:lang=\"\"";

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn config() -> Config {
    Config::without_base(size(1 << 16))
}

fn string(text: &str) -> OwlLiteral {
    OwlLiteral::string(text)
}

fn tagged(text: &str, language: &str) -> OwlLiteral {
    let language = LanguageTag::try_new(language.to_owned()).unwrap();
    OwlLiteral::language_tagged(text, language)
}

fn typed(text: &str, datatype: &str) -> OwlLiteral {
    OwlLiteral::typed(text, iri(datatype)).unwrap()
}

fn document(attributes: &str, text: &str) -> String {
    format!(
        "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n<AnnotationAssertion>\
         <AnnotationProperty IRI=\"urn:p\"/><IRI>urn:s</IRI>\n\
         <Literal{attributes}>{text}</Literal></AnnotationAssertion>\n</Ontology>\n"
    )
}

fn assertion(literal: OwlLiteral) -> OntologyEvent {
    let subject = AnnotationSubject::Iri(iri("urn:s"));
    let value = AnnotationValue::Literal(literal);
    OntologyEvent::Axiom(Box::new(Axiom::annotation_assertion(
        iri("urn:p"),
        subject,
        value,
    )))
}

async fn write(events: &[OntologyEvent], is_plain: bool) -> String {
    let limits = WriteLimits {
        event_bytes: size(1 << 12),
        prefixes: 4,
    };
    let mut writer = OwlXmlWriter::new(Vec::new(), limits);
    if is_plain {
        writer = writer.with_plain_strings();
    }
    for event in events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    String::from_utf8(writer.into_inner()).unwrap()
}

#[tokio::test]
async fn each_datatype_and_language_gives_one_literal() {
    let rdf_and_en = [EN, PLAIN].concat();
    let rdf_and_empty = [EMPTY, PLAIN].concat();
    for (attributes, text, expected) in [
        ("", "tea", string("tea")),
        ("", "tea@en", string("tea@en")),
        (EN, "tea", tagged("tea", "en")),
        (EMPTY, "tea", string("tea")),
        // The language is in its attribute, so all of the text is text.
        (&rdf_and_en, "tea", tagged("tea", "en")),
        (&rdf_and_en, "", tagged("", "en")),
        (&rdf_and_en, "tea@en", tagged("tea@en", "en")),
        (&rdf_and_en, "tea@fr", tagged("tea@fr", "en")),
        (
            &rdf_and_en,
            "jane.doe@example.com",
            tagged("jane.doe@example.com", "en"),
        ),
        (&rdf_and_empty, "tea", string("tea")),
        (&rdf_and_empty, "pl@fr", string("pl@fr")),
        (&rdf_and_empty, "tea@", string("tea@")),
        (PLAIN, "tea", string("tea")),
        (PLAIN, "", string("")),
        (
            PLAIN,
            "jane.doe@example.com",
            string("jane.doe@example.com"),
        ),
        (PLAIN, "tea @ noon", string("tea @ noon")),
        (&[EN, LANG_STRING].concat(), "tea", tagged("tea", "en")),
        (&[EMPTY, STRING].concat(), "tea", string("tea")),
        (
            &[EMPTY, INTEGER].concat(),
            "1",
            typed("1", "http://www.w3.org/2001/XMLSchema#integer"),
        ),
    ] {
        let source = document(attributes, text);
        let events = read_all(source.as_bytes(), &config()).await.unwrap();
        assert!(
            events.contains(&assertion(expected)),
            "{source}\n{events:?}"
        );
        for is_plain in [false, true] {
            let output = write(&events, is_plain).await;
            assert!(!output.contains("PlainLiteral"), "{output}");
            let again = read_all(output.as_bytes(), &config()).await.unwrap();
            assert_eq!(again, events, "{output}");
        }
    }
}

#[tokio::test]
async fn a_text_with_two_readings_is_refused_with_its_place() {
    let french = AmbiguousPlainLiteral::Language(LanguageTag::try_new("fr".to_owned()).unwrap());
    for (text, expected) in [
        ("pl@fr", french),
        ("tea@", AmbiguousPlainLiteral::EmptyLanguage),
    ] {
        let source = document(PLAIN, text);
        let mut reader = OwlXmlReader::new(source.as_bytes(), config());
        let error = loop {
            match reader.next_event().await {
                Ok(Some(OntologyEvent::Axiom(_)) | None) => panic!("{text} was read"),
                Ok(_) => {}
                Err(error) => break error,
            }
        };
        assert!(error.to_string().ends_with(
            "; give the Literal an xml:lang, also an empty one, or another datatypeIRI"
        ));
        let Error::PlainLiteral(found) = error else {
            panic!("{error}");
        };
        assert_eq!(found, expected);
        assert_eq!(reader.error_position().unwrap().line().get(), 3);
    }
}

#[tokio::test]
async fn a_language_and_a_datatype_that_contradict_each_other_are_refused() {
    for attributes in [
        [EN, STRING].concat(),
        [EN, INTEGER].concat(),
        [EMPTY, LANG_STRING].concat(),
        LANG_STRING.to_owned(),
        [" xml:lang=\"not a tag\"", PLAIN].concat(),
    ] {
        let source = document(&attributes, "1");
        let (_, result) = read_until_error(source.as_bytes(), &config()).await;
        assert!(matches!(result, Err(Error::Element(_))), "{attributes}");
    }
}

/// A program can still make a literal with the datatype.
#[tokio::test]
async fn a_literal_with_the_datatype_is_written_as_what_it_stands_for() {
    let source = document("", "");
    let mut events = read_all(source.as_bytes(), &config()).await.unwrap();
    let place = events
        .iter()
        .position(|event| matches!(event, OntologyEvent::Axiom(_)))
        .unwrap();
    for (lexical, expected) in [
        ("tea@en", tagged("tea", "en")),
        ("tea@", string("tea")),
        ("tea", string("tea")),
    ] {
        events[place] = assertion(typed(lexical, RDF_PLAIN_LITERAL));
        let output = write(&events, false).await;
        assert!(!output.contains("PlainLiteral"), "{output}");
        events[place] = assertion(expected);
        let again = read_all(output.as_bytes(), &config()).await.unwrap();
        assert_eq!(again, events, "{output}");
    }
}

#[tokio::test]
async fn the_datatype_itself_stays() {
    let source = format!(
        "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n<DataPropertyRange>\
         <DataProperty IRI=\"urn:p\"/><Datatype IRI=\"{RDF_PLAIN_LITERAL}\"/>\
         </DataPropertyRange>\n</Ontology>\n"
    );
    let events = read_all(source.as_bytes(), &config()).await.unwrap();
    assert!(write(&events, false).await.contains(RDF_PLAIN_LITERAL));
}
