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
        Axiom::object_property_assertion(
            ObjectPropertyExpression::named(iri("urn:p")),
            Individual::Named(iri("urn:source")),
            Individual::Named(iri("urn:target")),
        ),
        Axiom::object_property_assertion(
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            Individual::Named(iri("urn:source")),
            Individual::Named(iri("urn:target")),
        ),
    ]
}

use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};
use std::convert::Infallible;
fn config() -> Config {
    Config::new(iri("urn:base"), n(4096))
}
#[tokio::test]
async fn named_assertions_round_trip_with_ordered_individuals() {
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
    assert!(text.contains(r#"<ObjectPropertyAssertion><ObjectInverseOf><ObjectProperty IRI="urn:p"/></ObjectInverseOf><NamedIndividual IRI="urn:source"/><NamedIndividual IRI="urn:target"/></ObjectPropertyAssertion>"#));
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
#[tokio::test]
async fn assertion_rejects_wrong_order_arity_or_anonymous_individuals() {
    for (axiom, anonymous) in [
        (
            r#"<ClassAssertion><Class IRI="urn:c"/></ClassAssertion>"#,
            false,
        ),
        (
            r#"<ClassAssertion><NamedIndividual IRI="urn:i"/><Class IRI="urn:c"/></ClassAssertion>"#,
            false,
        ),
        (
            r#"<ObjectPropertyAssertion><ObjectProperty IRI="urn:p"/><NamedIndividual IRI="urn:i"/><NamedIndividual IRI="urn:j"/><NamedIndividual IRI="urn:k"/></ObjectPropertyAssertion>"#,
            false,
        ),
        (
            r#"<ObjectPropertyAssertion><ObjectProperty IRI="urn:p"/><NamedIndividual IRI="urn:i"/><AnonymousIndividual nodeID="b"/></ObjectPropertyAssertion>"#,
            true,
        ),
    ] {
        let input =
            format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">{axiom}</Ontology>"#);
        let mut decoded = Vec::new();
        let result = read(input.as_bytes(), &config(), async |event| {
            decoded.push(event);
            Ok::<_, Infallible>(())
        })
        .await;
        assert!(
            if anonymous {
                matches!(result, Err(Error::Unsupported(_)))
            } else {
                matches!(result, Err(Error::Syntax(_)))
            },
            "{axiom}: {result:?}"
        );
        assert!(matches!(decoded.as_slice(), [OntologyEvent::Ontology(_)]));
    }
}
