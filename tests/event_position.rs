//! Where each event starts, whatever the reads of the source.

mod common;

use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use common::pieces::Pieces;
use iri_rfc3987::Iri;
use owl_xml_codec::{Config, DocumentPosition, MemoryBudget, OwlXmlReader};

const OPEN: &str = "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">";

fn config(budget: usize) -> Config {
    let size = NonZeroUsize::new(1 << 24).unwrap();
    Config::new(Iri::parse_owned("urn:document".to_owned()).unwrap(), size)
        .with_blank_node_scope(Iri::parse_owned("urn:scope".to_owned()).unwrap())
        .with_memory_budget(MemoryBudget::new(budget))
        .unwrap()
}

/// The place of every event, asked for after each `step`th of them. Asking
/// twice makes no difference.
async fn positions(mut reader: OwlXmlReader<Pieces<'_>>, step: usize) -> Vec<DocumentPosition> {
    assert_eq!(reader.event_position(), None);
    let mut positions = Vec::new();
    let mut events = 0;
    while reader.next_event().await.unwrap().is_some() {
        events += 1;
        if events % step == 0 {
            let position = reader.event_position().unwrap();
            assert_eq!(reader.event_position(), Some(position));
            positions.push(position);
        }
    }
    if step == 1 {
        assert_eq!(reader.event_position(), positions.last().copied());
    }
    positions
}

/// The places of the events of `document`, however it is delivered.
async fn same_positions(document: &str) -> Vec<DocumentPosition> {
    let bytes = document.as_bytes();
    let reader = |piece, budget| OwlXmlReader::new(Pieces::new(bytes, piece), config(budget));
    let whole = positions(reader(usize::MAX, 1 << 20), 1).await;
    for budget in [512, 1 << 20] {
        for piece in [1, 7, 64, usize::MAX] {
            let context = format!("reads of {piece}, budget {budget}");
            assert_eq!(
                positions(reader(piece, budget), 1).await,
                whole,
                "{context}"
            );
            let commented = reader(piece, budget).with_comments(NonZeroUsize::MAX);
            assert_eq!(positions(commented, 1).await, whole, "{context}");
            let thirds: Vec<_> = whole.iter().copied().skip(2).step_by(3).collect();
            assert_eq!(
                positions(reader(piece, budget), 3).await,
                thirds,
                "{context}"
            );
        }
    }
    whole
}

/// Checks that an event starts at every `§` of `marked`, and no other does.
async fn start_at_marks(marked: &str) {
    let mut expected = Vec::new();
    let mut document = String::new();
    for (index, piece) in marked.split('§').enumerate() {
        if index > 0 {
            expected.push(DocumentPosition::START.after(document.as_bytes()));
        }
        document.push_str(piece);
    }
    assert_eq!(same_positions(&document).await, expected, "{document}");
}

#[tokio::test]
async fn an_event_starts_at_its_start_tag() {
    start_at_marks(
        "<?xml version='1.0'?>\r\n<!-- top\n -->\n<!DOCTYPE Ontology [\n<!ENTITY e 'urn:e#'>]>\n\
         §<Ontology xmlns='http://www.w3.org/2002/07/owl#'\n ontologyIRI='urn:o'>\r\n\
         \t§<Prefix name='' IRI='&e;'/>§<Import>urn:<!-- é\n -->i</Import>\n\
         <!-- é --> §<Annotation>\n<AnnotationProperty IRI='urn:p'/>\
         <Literal>two\nlines<![CDATA[\n]]>&amp;</Literal></Annotation><?p\n?>\n\n\
         §<Declaration><Class IRI='&e;A'/></Declaration>§<Declaration>\n<Class IRI='urn:B'/>\n\
         </Declaration> <!-- beside -->\n  §<SubClassOf\n>\n\
         <Annotation><AnnotationProperty IRI='urn:p'/><IRI>urn:x</IRI></Annotation>\n\
         <Class abbreviatedIRI=':A'/><ObjectUnionOf><Class IRI='urn:B'/>\n\
         <Class IRI='urn:C'/></ObjectUnionOf></SubClassOf>\n</Ontology>\n<!-- end -->\n",
    )
    .await;
    // The header is the first event, also if the root is empty.
    start_at_marks("\u{feff}§<Ontology xmlns='http://www.w3.org/2002/07/owl#'/>\n").await;
    start_at_marks(&format!("§{OPEN}</Ontology>")).await;
}

/// The members of the ontology in this document are its only elements that
/// are indented by three spaces. It has all kinds but those of the next test.
#[tokio::test]
async fn every_construct_has_its_place() {
    let document = include_str!("w3c/primer-section-13.owl.xml");
    let root = document.find("<Ontology").unwrap();
    let is_member = |line: &str| {
        let element = line.strip_prefix("   <");
        element.is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_uppercase()))
    };
    let mut at = root;
    let mut expected = vec![DocumentPosition::START.after(&document.as_bytes()[..root])];
    for line in document[root..].split_inclusive('\n') {
        if is_member(line) {
            expected.push(DocumentPosition::START.after(&document.as_bytes()[..at + 3]));
        }
        at += line.len();
    }
    assert_eq!(expected.len(), 117);
    assert_eq!(same_positions(document).await, expected);
}

#[tokio::test]
async fn the_other_constructs_have_their_place() {
    start_at_marks(&format!(
        "§{OPEN}\n§<Annotation><AnnotationProperty IRI='urn:p'/><IRI>urn:x</IRI></Annotation>\n\
         §<DisjointUnion><Class IRI='urn:A'/><Class IRI='urn:B'/><Class IRI='urn:C'/>\n\
         </DisjointUnion> §<SubDataPropertyOf>\n<DataProperty IRI='urn:d'/>\
         <DataProperty IRI='urn:e'/></SubDataPropertyOf>§<DisjointDataProperties>\
         <DataProperty IRI='urn:d'/>\n<DataProperty IRI='urn:e'/></DisjointDataProperties>\n\n\
         §<SubAnnotationPropertyOf><AnnotationProperty IRI='urn:p'/>\n\
         <AnnotationProperty IRI='urn:q'/></SubAnnotationPropertyOf>\n\
         §<AnnotationPropertyDomain><AnnotationProperty IRI='urn:p'/>\n<IRI>urn:x</IRI>\n\
         </AnnotationPropertyDomain>§<AnnotationPropertyRange>\n\
         <AnnotationProperty IRI='urn:p'/><IRI>urn:x</IRI></AnnotationPropertyRange>\n\
         </Ontology>"
    ))
    .await;
}

/// Events that start in, before and behind an input buffer, with a literal
/// that is longer than several of them.
#[tokio::test]
async fn long_and_short_events() {
    let long = "a text of\nseveral lines ".repeat(1000);
    let short = "§<Declaration><Class IRI='urn:c'/></Declaration>\n".repeat(400);
    start_at_marks(&format!(
        "§{OPEN}{short}§<AnnotationAssertion><AnnotationProperty IRI='urn:p'/><IRI>urn:a</IRI>\
         <Literal>{long}</Literal></AnnotationAssertion>{short}</Ontology>"
    ))
    .await;
}

#[tokio::test]
async fn a_reader_that_failed_or_was_cancelled_has_no_event() {
    let document = format!("{OPEN}\n<Import>urn:a</Import>\n<Unknown/></Ontology>");
    let mut reader = OwlXmlReader::new(Pieces::new(document.as_bytes(), 7), config(512));
    for line in 1..=2 {
        assert!(reader.next_event().await.unwrap().is_some());
        assert_eq!(reader.event_position().unwrap().line().get(), line);
    }
    assert!(reader.next_event().await.is_err());
    assert_eq!(reader.event_position(), None);

    let source = Pieces::new(document.as_bytes(), 60).waiting();
    let mut reader = OwlXmlReader::new(source, config(512));
    assert!(reader.next_event().await.unwrap().is_some());
    assert!(reader.event_position().is_some());
    let polled = pin!(reader.next_event())
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()));
    assert!(matches!(polled, Poll::Pending));
    assert_eq!(reader.event_position(), None);
}
