use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression,
    ObjectPropertyExpression, OntologyId, OwlLiteral,
};
use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteLimits, read};
use std::{convert::Infallible, num::NonZeroUsize};
fn iri(s: &str) -> Iri<String> {
    Iri::parse_owned(s.to_owned()).unwrap()
}
fn expected() -> Axiom {
    let nested = Annotation::new(iri("urn:source"), AnnotationValue::Iri(iri("urn:document")));
    Axiom::sub_class_of(
        ClassExpression::named(iri("urn:A")),
        ClassExpression::object_some_values_from(
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            ClassExpression::object_all_values_from(
                ObjectPropertyExpression::named(iri("urn:q")),
                ClassExpression::named(iri("urn:B")),
            ),
        ),
    )
    .with_annotations(AxiomAnnotations::new(vec![
        Annotation::new(
            iri("urn:label"),
            AnnotationValue::Literal(OwlLiteral::string("a<&\n")),
        )
        .with_annotations(AxiomAnnotations::new(vec![nested])),
    ]))
}
async fn decoded(xml: &[u8]) -> Result<Vec<OntologyEvent>, owl_xml_codec::Error<Infallible>> {
    let mut events = Vec::new();
    read(
        xml,
        &Config::new(iri("urn:base"), NonZeroUsize::new(65536).unwrap()),
        async |e| {
            events.push(e);
            Ok(())
        },
    )
    .await?;
    Ok(events)
}
#[tokio::test]
async fn reader_preserves_restrictions_and_nested_annotations() {
    let xml=br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Annotation><Annotation><AnnotationProperty IRI="urn:source"/><IRI>urn:document</IRI></Annotation><AnnotationProperty IRI="urn:label"/><Literal>a&lt;&amp;&#10;</Literal></Annotation><Class IRI="urn:A"/><ObjectSomeValuesFrom><ObjectInverseOf><ObjectProperty IRI="urn:p"/></ObjectInverseOf><ObjectAllValuesFrom><ObjectProperty IRI="urn:q"/><Class IRI="urn:B"/></ObjectAllValuesFrom></ObjectSomeValuesFrom></SubClassOf></Ontology>"#;
    assert_eq!(
        decoded(xml).await.unwrap()[1],
        OntologyEvent::Axiom(Box::new(expected()))
    );
}
#[tokio::test]
async fn writer_round_trips_restrictions_and_nested_annotations() {
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(65536).unwrap(),
            prefixes: 8,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    writer
        .write_event(&OntologyEvent::Axiom(Box::new(expected())))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        decoded(&writer.into_inner()).await.unwrap()[1],
        OntologyEvent::Axiom(Box::new(expected()))
    );
}
#[tokio::test]
async fn malformed_restrictions_and_annotation_order_fail() {
    for body in [
        "<ObjectSomeValuesFrom><Class IRI=\"urn:A\"/><ObjectProperty IRI=\"urn:p\"/></ObjectSomeValuesFrom>",
        "<ObjectAllValuesFrom><ObjectProperty IRI=\"urn:p\"/></ObjectAllValuesFrom>",
        "<Class IRI=\"urn:A\"/><Annotation><AnnotationProperty IRI=\"urn:p\"/><IRI>urn:v</IRI></Annotation>",
    ] {
        let xml = format!(
            "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"><SubClassOf><Class IRI=\"urn:A\"/>{body}</SubClassOf></Ontology>"
        );
        assert!(decoded(xml.as_bytes()).await.is_err());
    }
}

#[tokio::test]
async fn has_value_and_self_restrictions_round_trip() {
    for expression in [
        ClassExpression::object_has_value(
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            owl_structural_model::Individual::named(iri("urn:i")),
        ),
        ClassExpression::object_has_self(ObjectPropertyExpression::named(iri("urn:p"))),
    ] {
        let axiom = Axiom::sub_class_of(ClassExpression::thing(), expression);
        let mut w = OwlXmlWriter::new(
            Vec::new(),
            WriteLimits {
                event_bytes: NonZeroUsize::new(4096).unwrap(),
                prefixes: 0,
            },
        );
        w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
            .await
            .unwrap();
        w.write_event(&OntologyEvent::Axiom(Box::new(axiom.clone())))
            .await
            .unwrap();
        w.finish().await.unwrap();
        assert_eq!(
            decoded(&w.into_inner()).await.unwrap()[1],
            OntologyEvent::Axiom(Box::new(axiom))
        );
    }
}
