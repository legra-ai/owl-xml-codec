use std::{convert::Infallible, num::NonZeroUsize, task::Poll};

use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, AxiomAnnotations, BlankNodeId, OwlLiteral,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteError, WriteLimits, read};
use tokio::io::{AsyncWriteExt, duplex};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn config() -> Config {
    Config::new(iri("https://example.org/"), size(4096)).with_blank_node_scope(iri("urn:document"))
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

const DOCUMENT: &[u8] =
    br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="https://example.org/base/">
    <Prefix name="ex" IRI="urn:ex:"/>
    <Import>imports</Import>
    <Annotation>
      <Annotation><AnnotationProperty abbreviatedIRI="ex:note"/><IRI>source</IRI></Annotation>
      <AnnotationProperty abbreviatedIRI="ex:p"/><AnonymousIndividual nodeID="x"/>
    </Annotation>
    <Annotation><AnnotationProperty abbreviatedIRI="ex:p"/><Literal>second</Literal></Annotation>
    <Declaration><Class IRI="urn:c"/></Declaration>
</Ontology>"#;

#[tokio::test]
async fn ontology_annotations_are_distinct_ordered_events() {
    let events = decode(DOCUMENT).await;
    let first = Annotation::new(
        iri("urn:ex:p"),
        AnnotationValue::AnonymousIndividual(
            BlankNodeId::try_new(iri("urn:document"), "x".to_owned()).unwrap(),
        ),
    )
    .with_annotations(AxiomAnnotations::new(vec![Annotation::new(
        iri("urn:ex:note"),
        AnnotationValue::Iri(iri("https://example.org/base/source")),
    )]));
    let second = Annotation::new(
        iri("urn:ex:p"),
        AnnotationValue::Literal(OwlLiteral::string("second")),
    );
    assert!(matches!(
        events.as_slice(),
        [
            OntologyEvent::Ontology(_),
            OntologyEvent::Prefix { .. },
            OntologyEvent::Import(_),
            OntologyEvent::OntologyAnnotation(_),
            OntologyEvent::OntologyAnnotation(_),
            OntologyEvent::Axiom(_),
        ]
    ));
    assert_eq!(
        events[3],
        OntologyEvent::OntologyAnnotation(Box::new(first))
    );
    assert_eq!(
        events[4],
        OntologyEvent::OntologyAnnotation(Box::new(second))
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
    assert!(matches!(
        writer.write_event(&events[4]).await,
        Err(WriteError::Order)
    ));
    writer.finish().await.unwrap();
    assert_eq!(decode(&writer.into_inner()).await, events);
}

#[tokio::test]
async fn sink_stop_at_ontology_annotation_does_not_wait_for_next_member() {
    let (mut input, source) = duplex(512);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Annotation><AnnotationProperty IRI="urn:p"/><IRI>urn:v</IRI></Annotation>"#).await.unwrap();
    let config = config();
    let mut reading = std::pin::pin!(read(source, &config, async |event| {
        match event {
            OntologyEvent::Ontology(_) => Ok(()),
            OntologyEvent::OntologyAnnotation(_) => Err("stop"),
            other => panic!("unexpected event: {other:?}"),
        }
    }));
    std::future::poll_fn(|cx| {
        assert!(matches!(
            reading.as_mut().poll(cx),
            Poll::Ready(Err(owl_xml_codec::Error::Sink("stop")))
        ));
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn rejects_ontology_annotations_and_imports_out_of_order() {
    let annotation =
        r#"<Annotation><AnnotationProperty IRI="urn:p"/><IRI>urn:v</IRI></Annotation>"#;
    for members in [
        format!(r#"<Declaration><Class IRI="urn:c"/></Declaration>{annotation}"#),
        format!("{annotation}<Import>urn:i</Import>"),
    ] {
        let source =
            format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">{members}</Ontology>"#);
        let mut count = 0;
        assert!(matches!(
            read(source.as_bytes(), &config(), async |_| {
                count += 1;
                Ok::<_, Infallible>(())
            })
            .await,
            Err(Error::Syntax("out-of-order ontology member"))
        ));
        assert_eq!(count, 2);
    }
}
