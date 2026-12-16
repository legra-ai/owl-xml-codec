use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression, DataRange, OntologyId,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};
use std::{convert::Infallible, num::NonZeroUsize};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn limit(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

#[tokio::test]
async fn data_property_schema_axioms_round_trip() {
    let property = iri("urn:p");
    let expected = [
        Axiom::data_property_domain(property.clone(), ClassExpression::named(iri("urn:class"))),
        Axiom::data_property_range(
            property.clone(),
            DataRange::Datatype(iri("http://www.w3.org/2001/XMLSchema#string")),
        ),
        Axiom::functional_data_property(property),
    ]
    .map(|axiom| {
        OntologyEvent::Axiom(Box::new(axiom.with_annotations(AxiomAnnotations::new(
            vec![Annotation::new(
                iri("urn:annotation"),
                AnnotationValue::Iri(iri("urn:source")),
            )],
        ))))
    });
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: limit(1024),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for event in &expected {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let xml = writer.into_inner();
    let mut events = Vec::new();
    read(
        xml.as_slice(),
        &Config::new(iri("urn:base"), limit(4096)),
        async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(events[1..], expected);
}

#[tokio::test]
async fn refuses_malformed_schema_axiom_operands() {
    for axiom in [
        r#"<DataPropertyDomain><Class IRI="urn:c"/><DataProperty IRI="urn:p"/></DataPropertyDomain>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><Class IRI="urn:c"/></DataPropertyRange>"#,
        r#"<FunctionalDataProperty><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/></FunctionalDataProperty>"#,
    ] {
        let xml = format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">{axiom}</Ontology>"#);
        assert!(matches!(
            read(
                xml.as_bytes(),
                &Config::new(iri("urn:base"), limit(4096)),
                async |_| Ok::<_, Infallible>(())
            )
            .await,
            Err(Error::Syntax(_))
        ));
    }
}
