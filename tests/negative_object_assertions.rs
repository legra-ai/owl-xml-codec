use iri_rfc3987::Iri;
use owl_structural_model::{
    Axiom, ClassExpression, Individual, ObjectPropertyExpression, OntologyId,
};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 3] {
    [
        Axiom::class_assertion(
            ClassExpression::named(iri("urn:class")),
            Individual::Named(iri("urn:source")),
        ),
        Axiom::negative_object_property_assertion(
            ObjectPropertyExpression::named(iri("urn:p")),
            Individual::Named(iri("urn:source")),
            Individual::Named(iri("urn:target")),
        ),
        Axiom::negative_object_property_assertion(
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            Individual::Named(iri("urn:source")),
            Individual::Named(iri("urn:target")),
        ),
    ]
}

use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteLimits, read};
use std::convert::Infallible;
fn config() -> Config {
    Config::new(iri("urn:base"), n(4096))
}
#[tokio::test]
async fn negative_object_assertions_round_trip_with_ordered_individuals() {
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
    let text = str::from_utf8(&output).unwrap();
    assert!(text.contains(r#"<ClassAssertion><Class IRI="urn:class"/><NamedIndividual IRI="urn:source"/></ClassAssertion>"#));
    assert!(text.contains(r#"<NegativeObjectPropertyAssertion><ObjectInverseOf><ObjectProperty IRI="urn:p"/></ObjectInverseOf><NamedIndividual IRI="urn:source"/><NamedIndividual IRI="urn:target"/></NegativeObjectPropertyAssertion>"#));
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
