use std::{convert::Infallible, num::NonZeroUsize, task::Poll};

use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression, KeyProperties,
    ObjectPropertyExpression,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};
use tokio::io::{AsyncWriteExt, duplex};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn config() -> Config {
    Config::new(iri("https://example.org/"), size(4096))
}

async fn decode(source: &[u8]) -> Vec<OntologyEvent> {
    let mut events = Vec::new();
    read(source, &config(), async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    events
}

#[tokio::test]
async fn mixed_and_single_category_keys_round_trip() {
    let events = decode(
        br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
        <Prefix name="ex" IRI="urn:ex:"/>
        <HasKey>
          <Annotation><AnnotationProperty IRI="urn:note"/><IRI>urn:source</IRI></Annotation>
          <ObjectComplementOf><Class abbreviatedIRI="ex:c"/></ObjectComplementOf>
          <ObjectInverseOf><ObjectProperty IRI="urn:q"/></ObjectInverseOf>
          <ObjectProperty IRI="urn:p"/>
          <ObjectProperty IRI="urn:p"/>
          <DataProperty IRI="urn:p"/>
        </HasKey>
        <HasKey><Class abbreviatedIRI="ex:c"/><DataProperty IRI="urn:p"/></HasKey>
        <HasKey><Class abbreviatedIRI="ex:c"/><ObjectProperty IRI="urn:p"/></HasKey>
    </Ontology>"#,
    )
    .await;
    let class = ClassExpression::named(iri("urn:ex:c"));
    let object = ObjectPropertyExpression::named(iri("urn:p"));
    let data = iri("urn:p");
    let expected = [
        Axiom::has_key(
            ClassExpression::object_complement_of(class.clone()),
            KeyProperties::try_new(
                vec![
                    ObjectPropertyExpression::inverse_of(iri("urn:q")),
                    object.clone(),
                    object.clone(),
                ],
                vec![data.clone()],
            )
            .unwrap(),
        )
        .with_annotations(AxiomAnnotations::new(vec![Annotation::new(
            iri("urn:note"),
            AnnotationValue::Iri(iri("urn:source")),
        )])),
        Axiom::has_key(
            class.clone(),
            KeyProperties::try_new(vec![], vec![data]).unwrap(),
        ),
        Axiom::has_key(class, KeyProperties::try_new(vec![object], vec![]).unwrap()),
    ];
    assert_eq!(
        events[2..],
        expected.map(|axiom| OntologyEvent::Axiom(Box::new(axiom)))
    );
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(512),
            prefixes: 1,
        },
    );
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    assert_eq!(decode(&writer.into_inner()).await, events);
}

#[tokio::test]
async fn rejects_key_arity_types_and_order_before_emission() {
    for operands in [
        r#"<Class IRI="urn:c"/>"#,
        r#"<DataProperty IRI="urn:p"/>"#,
        r#"<Class IRI="urn:c"/><DataProperty IRI="urn:d"/><ObjectProperty IRI="urn:p"/>"#,
        r#"<Class IRI="urn:c"/><ObjectPropertyChain/>"#,
        r#"<Class IRI="urn:c"/><Class IRI="urn:d"/>"#,
        r#"<Class IRI="urn:c"/><Annotation><AnnotationProperty IRI="urn:a"/><Literal>late</Literal></Annotation><DataProperty IRI="urn:p"/>"#,
    ] {
        let xml = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><HasKey>{operands}</HasKey></Ontology>"#
        );
        let mut events = Vec::new();
        assert!(
            matches!(
                read(xml.as_bytes(), &config(), async |event| {
                    events.push(event);
                    Ok::<_, Infallible>(())
                })
                .await,
                Err(Error::Syntax(_))
            ),
            "{operands}"
        );
        assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
    }
}

#[tokio::test]
async fn key_size_limit_applies_before_waiting_for_open_operand() {
    let (mut input, source) = duplex(512);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><HasKey><Class IRI="urn:c"/><DataProperty IRI="urn:p"/><DataProperty>"#).await.unwrap();
    let config = config().with_structure_limits(size(8), size(3));
    let mut events = Vec::new();
    {
        let mut reading = std::pin::pin!(read(source, &config, async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        }));
        std::future::poll_fn(|cx| {
            assert!(matches!(
                reading.as_mut().poll(cx),
                Poll::Ready(Err(Error::StructureLimit("axiom nodes")))
            ));
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
}
