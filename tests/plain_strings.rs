//! Writing `xsd:string` without its datatype.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteError, WriteLimits};

fn size(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn limits(event_bytes: usize) -> WriteLimits {
    WriteLimits {
        event_bytes: size(event_bytes),
        prefixes: 8,
    }
}

fn literal(attributes: &str, text: &str) -> String {
    format!(
        "<AnnotationAssertion><AnnotationProperty IRI=\"urn:p\"/><IRI>urn:s</IRI>\
         <Literal{attributes}>{text}</Literal></AnnotationAssertion>\n"
    )
}

const STRING: &str = " datatypeIRI=\"http://www.w3.org/2001/XMLSchema#string\"";
const PLAIN: &str = " datatypeIRI=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#PlainLiteral\"";
const TOKEN: &str = " datatypeIRI=\"http://www.w3.org/2001/XMLSchema#token\"";
const LANGUAGE: &str = " xml:lang=\"en\"";

fn document(literals: [String; 5]) -> String {
    let literals = literals.concat();
    format!("<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n{literals}</Ontology>\n")
}

async fn read(document: &str) -> Vec<OntologyEvent> {
    let config = Config::without_base(size(1 << 20));
    read_all(document.as_bytes(), &config).await.unwrap()
}

fn typed() -> String {
    document([
        literal(STRING, "teapot"),
        literal(STRING, ""),
        literal(PLAIN, "teapot@"),
        literal(TOKEN, "teapot"),
        literal(LANGUAGE, "teapot"),
    ])
}

async fn write(events: &[OntologyEvent], is_plain: bool) -> (String, u64) {
    let mut writer = OwlXmlWriter::new(Vec::new(), limits(1 << 20));
    if is_plain {
        writer = writer.with_plain_strings();
    }
    for event in events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let count = writer.plain_strings();
    (String::from_utf8(writer.into_inner()).unwrap(), count)
}

#[tokio::test]
async fn every_type_is_written_unless_the_caller_chooses_otherwise() {
    let events = read(&typed()).await;
    assert_eq!(write(&events, false).await, (typed(), 0));
}

#[tokio::test]
async fn only_an_xsd_string_loses_its_type_and_reads_back_the_same() {
    let events = read(&typed()).await;
    let plain = document([
        literal("", "teapot"),
        literal("", ""),
        literal(PLAIN, "teapot@"),
        literal(TOKEN, "teapot"),
        literal(LANGUAGE, "teapot"),
    ]);
    assert_eq!(write(&events, true).await, (plain.clone(), 2));
    assert_eq!(read(&plain).await, events);
}

#[tokio::test]
async fn an_event_that_is_refused_does_not_count() {
    let long = "a".repeat(400);
    let text = document([
        literal(STRING, "teapot"),
        literal(STRING, &long),
        literal(STRING, "cup"),
        literal(TOKEN, "a"),
        literal(TOKEN, "b"),
    ]);
    let events = read(&text).await;
    let mut writer = OwlXmlWriter::new(Vec::new(), limits(300)).with_plain_strings();
    let mut refused = 0;
    for event in &events {
        match writer.write_event(event).await {
            Ok(()) => {}
            Err(WriteError::EventLimit { .. }) => refused += 1,
            Err(error) => panic!("{error}"),
        }
    }
    assert_eq!((refused, writer.plain_strings()), (1, 2));
}
