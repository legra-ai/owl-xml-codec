use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteLimits, read};
use std::convert::Infallible;
fn config() -> Config {
    Config::new(iri("urn:base"), n(4096))
}
use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, Individual, OntologyId};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 1] {
    [Axiom::NegativeDataPropertyAssertion {
        property: iri("urn:p"),
        source: Individual::Named(iri("urn:source")),
        value: owl_structural_model::OwlLiteral::string("héllo \"world\" \\ &\r"),
        annotations: owl_structural_model::AxiomAnnotations::empty(),
    }]
}

#[tokio::test]
async fn negative_data_assertion_round_trips_escaped_literal() {
    let events = axioms().map(|a| OntologyEvent::Axiom(Box::new(a)));
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: n(256),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let output = writer.into_inner();
    let mut decoded = Vec::new();
    read(output.as_slice(), &config(), async |event| {
        decoded.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert!(matches!(decoded.first(), Some(OntologyEvent::Ontology(_))));
    assert_eq!(decoded[1..], events);
}
