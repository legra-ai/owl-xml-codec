//! Where the reader says that a document could not be read.

mod common;

use std::num::NonZeroUsize;

use common::pieces::Pieces;
use iri_rfc3987::Iri;
use owl_xml_codec::{Config, DocumentPosition, Error, MemoryBudget, OwlXmlReader};

const OPEN: &str =
    "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"\r\n ontologyIRI=\"urn:o\">\n";

fn size(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn config() -> Config {
    limited(1 << 20)
}

fn limited(max_bytes: usize) -> Config {
    Config::new(
        Iri::parse_owned("urn:document".to_owned()).unwrap(),
        size(max_bytes),
    )
}

/// Reads until the reader fails, checking that it keeps failing.
async fn failure(source: Pieces<'_>, config: Config) -> (Error, Option<DocumentPosition>) {
    let mut reader = OwlXmlReader::new(source, config);
    let error = loop {
        assert_eq!(reader.error_position(), None);
        match reader.next_event().await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("the document was read"),
            Err(error) => break error,
        }
    };
    let position = reader.error_position();
    assert!(matches!(reader.next_event().await, Err(Error::Failed)));
    assert_eq!(reader.error_position(), position);
    (error, position)
}

/// Checks that `marked` fails at its `§`, however it is delivered.
async fn fails_at_mark(marked: &str, config: &Config) -> String {
    let (before, after) = marked.split_once('§').unwrap();
    let document = format!("{before}{after}");
    let expected = DocumentPosition::START.after(before.as_bytes());
    let mut errors = Vec::new();
    for budget in [512, 1 << 20] {
        for piece in [1, 2, 7, document.len()] {
            let config = config
                .clone()
                .with_memory_budget(MemoryBudget::new(budget))
                .unwrap();
            let (error, position) = failure(Pieces::new(document.as_bytes(), piece), config).await;
            assert_eq!(position, Some(expected), "{error}: {marked}");
            errors.push(error.to_string());
        }
    }
    errors.dedup();
    assert_eq!(errors.len(), 1, "{errors:?}");
    errors.remove(0)
}

#[tokio::test]
async fn an_error_has_the_place_of_its_xml_event() {
    for marked in [
        // The first byte, and the end of an empty document.
        "§<Unknown/>",
        "§",
        "\u{feff}§<Unknown/>",
        // Malformed markup, a wrong end tag, an unfinished tag.
        &format!("{OPEN}<Declaration>\n§</Class>"),
        &format!("{OPEN}<Declaration>\n§<Class IRI='urn:a'"),
        &format!("{OPEN}§<!-- a -- b -->"),
        &format!("{OPEN}<Declaration>§</Declaration'></Ontology>"),
        // Refused by the grammar.
        &format!("{OPEN}<Declaration>\n\n§<Unknown/></Declaration></Ontology>"),
        &format!("{OPEN}<Import>urn:a§&none;</Import></Ontology>"),
        &format!("{}§\ntext</Ontology>", OPEN.trim_end()),
        // Completed by its end tag only.
        &format!("{OPEN}<Declaration>§</Declaration></Ontology>"),
        // The end of the document.
        &format!("{OPEN}\n§"),
        &format!("{OPEN}</Ontology>\n§<Ontology/>"),
    ] {
        fails_at_mark(marked, &config()).await;
    }
}

#[tokio::test]
async fn an_error_after_many_blocks_has_the_right_line() {
    let members = "<Declaration>\n<Class IRI=\"urn:a\"/>\r\n</Declaration>\n".repeat(700);
    let marked = format!("{OPEN}{members}<Declaration>§<Unknown/>");
    fails_at_mark(&marked, &config()).await;
}

#[tokio::test]
async fn the_input_limit_has_the_place_of_the_unfinished_event() {
    let marked = format!("{OPEN}<Declaration>\n§<Class IRI='urn:a'/></Declaration></Ontology>");
    let limit = marked.find("urn:a").unwrap();
    assert_eq!(
        fails_at_mark(&marked, &limited(limit)).await,
        Error::InputLimit { limit }.to_string()
    );
}

/// Read-ahead says nothing about the events before the limit.
#[tokio::test]
async fn events_before_the_input_limit_are_read() {
    let document = format!("{OPEN}<Import>urn:a</Import>{}", " ".repeat(100));
    let config = limited(document.len() - 50);
    for piece in [1, document.len()] {
        let source = Pieces::new(document.as_bytes(), piece);
        let mut reader = OwlXmlReader::new(source, config.clone());
        assert!(reader.next_event().await.unwrap().is_some());
        assert!(reader.next_event().await.unwrap().is_some());
        assert!(matches!(
            reader.next_event().await,
            Err(Error::InputLimit { .. })
        ));
    }
    // A document of exactly the limit is read.
    let document = format!("{OPEN}</Ontology>");
    let mut reader = OwlXmlReader::new(document.as_bytes(), limited(document.len()));
    assert!(reader.next_event().await.unwrap().is_some());
    assert!(reader.next_event().await.unwrap().is_none());
}

#[tokio::test]
async fn other_failures_have_no_place() {
    let source = Pieces::new(OPEN.as_bytes(), 9).failing();
    let (error, position) = failure(source, config()).await;
    assert!(matches!(error, Error::Io(_)));
    assert_eq!(position, None);
}
