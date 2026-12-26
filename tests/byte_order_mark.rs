//! A byte order mark at the start of a document is not a part of it.

mod common;

use std::num::NonZeroUsize;

use common::pieces::Pieces;
use iri_rfc3987::Iri;
use owl_xml_codec::{Config, OwlXmlReader};

const DOCUMENT: &str = "<?xml version=\"1.0\"?>\n\
    <Ontology xmlns=\"http://www.w3.org/2002/07/owl#\" ontologyIRI=\"urn:o\">\n\
    <Declaration><Class IRI=\"urn:é\"/></Declaration>\n</Ontology>\n";

/// The events of a document that must be read to its end.
async fn events(source: Pieces<'_>) -> Vec<String> {
    let scope = Iri::parse_owned("urn:document".to_owned()).unwrap();
    let config = Config::new(scope, NonZeroUsize::new(1 << 12).unwrap());
    let mut reader = OwlXmlReader::new(source, config);
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        events.push(format!("{event:?}"));
    }
    events
}

#[tokio::test]
async fn a_mark_at_the_start_is_skipped() {
    let expected = events(Pieces::new(DOCUMENT.as_bytes(), usize::MAX)).await;
    assert!(expected.len() >= 2, "{expected:?}");
    let marked = format!("\u{FEFF}{DOCUMENT}");
    for size in [1, 2, 3, 4, usize::MAX] {
        let seen = events(Pieces::new(marked.as_bytes(), size).waiting()).await;
        assert_eq!(seen, expected, "reads of {size}");
    }
}
