mod common;

use common::{read_all, read_until_error};
use iri_rfc3987::Iri;
use owl_structural_model::{
    Axiom, AxiomAnnotations, ClassExpression, ObjectPropertyExpression, OntologyId,
};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 2] {
    [
        Axiom::ObjectPropertyDomain {
            property: ObjectPropertyExpression::inverse_of(iri("urn:p")),
            domain: ClassExpression::named(iri("urn:d")),
            annotations: AxiomAnnotations::empty(),
        },
        Axiom::ObjectPropertyRange {
            property: ObjectPropertyExpression::named(iri("urn:q")),
            range: ClassExpression::named(iri("urn:r")),
            annotations: AxiomAnnotations::empty(),
        },
    ]
}

use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits};
#[tokio::test]
async fn domain_and_range_round_trip() {
    let events = axioms().map(|axiom| OntologyEvent::Axiom(Box::new(axiom)));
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
    assert!(text.contains(r#"<ObjectPropertyDomain><ObjectInverseOf><ObjectProperty IRI="urn:p"/></ObjectInverseOf><Class IRI="urn:d"/></ObjectPropertyDomain>"#));
    assert!(text.contains(r#"<ObjectPropertyRange><ObjectProperty IRI="urn:q"/><Class IRI="urn:r"/></ObjectPropertyRange>"#));
    let decoded = read_all(output.as_slice(), &Config::new(iri("urn:base"), n(4096)))
        .await
        .unwrap();
    assert!(matches!(decoded.first(), Some(OntologyEvent::Ontology(_))));
    assert_eq!(decoded[1..], events);
}
#[tokio::test]
async fn domain_and_range_require_one_property_followed_by_one_class() {
    for text in [
        r#"<ObjectPropertyDomain><ObjectProperty IRI="urn:p"/></ObjectPropertyDomain>"#,
        r#"<ObjectPropertyRange><Class IRI="urn:c"/><ObjectProperty IRI="urn:p"/></ObjectPropertyRange>"#,
        r#"<ObjectPropertyRange><ObjectProperty IRI="urn:p"/><Class IRI="urn:c"/><Class IRI="urn:d"/></ObjectPropertyRange>"#,
    ] {
        let input =
            format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">{text}</Ontology>"#);
        let (events, result) =
            read_until_error(input.as_bytes(), &Config::new(iri("urn:base"), n(4096))).await;
        assert!(matches!(result, Err(Error::Element(_))), "{result:?}");
        assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
    }
}
