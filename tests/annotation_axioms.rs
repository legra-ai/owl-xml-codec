use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationSubject, AnnotationValue, Axiom, AxiomAnnotations, BlankNodeId,
    OwlLiteral,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn size(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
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

#[tokio::test]
async fn annotation_axioms_round_trip_with_typed_operands() {
    let events = decode(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="https://example.org/base/">
      <Prefix name="ex" IRI="urn:ex:"/>
      <AnnotationAssertion>
        <Annotation><AnnotationProperty abbreviatedIRI="ex:note"/><IRI>source</IRI></Annotation>
        <AnnotationProperty abbreviatedIRI="ex:p"/>
        <AnonymousIndividual nodeID="x"/><Literal>value</Literal>
      </AnnotationAssertion>
      <AnnotationAssertion>
        <AnnotationProperty abbreviatedIRI="ex:p"/>
        <AbbreviatedIRI>ex:id</AbbreviatedIRI><AnonymousIndividual nodeID="x"/>
      </AnnotationAssertion>
      <SubAnnotationPropertyOf><AnnotationProperty abbreviatedIRI="ex:p"/><AnnotationProperty IRI="urn:q"/></SubAnnotationPropertyOf>
      <AnnotationPropertyDomain><AnnotationProperty abbreviatedIRI="ex:p"/><IRI>class</IRI></AnnotationPropertyDomain>
      <AnnotationPropertyRange><AnnotationProperty abbreviatedIRI="ex:p"/><AbbreviatedIRI>ex:range</AbbreviatedIRI></AnnotationPropertyRange>
    </Ontology>"#).await;
    let blank = BlankNodeId::try_new(iri("urn:document"), "x".to_owned()).unwrap();
    let expected = [
        Axiom::annotation_assertion(
            iri("urn:ex:p"),
            AnnotationSubject::AnonymousIndividual(blank.clone()),
            AnnotationValue::Literal(OwlLiteral::string("value")),
        )
        .with_annotations(AxiomAnnotations::new(vec![Annotation::new(
            iri("urn:ex:note"),
            AnnotationValue::Iri(iri("https://example.org/base/source")),
        )])),
        Axiom::annotation_assertion(
            iri("urn:ex:p"),
            AnnotationSubject::Iri(iri("urn:ex:id")),
            AnnotationValue::AnonymousIndividual(blank),
        ),
        Axiom::sub_annotation_property_of(iri("urn:ex:p"), iri("urn:q")),
        Axiom::annotation_property_domain(iri("urn:ex:p"), iri("https://example.org/base/class")),
        Axiom::annotation_property_range(iri("urn:ex:p"), iri("urn:ex:range")),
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
async fn invalid_annotation_axioms_do_not_emit_partial_events() {
    for axiom in [
        r#"<AnnotationAssertion><AnnotationProperty IRI="urn:p"/><Literal>bad subject</Literal><IRI>urn:o</IRI></AnnotationAssertion>"#,
        r#"<AnnotationAssertion><AnnotationProperty IRI="urn:p"/><IRI>urn:s</IRI></AnnotationAssertion>"#,
        r#"<SubAnnotationPropertyOf><AnnotationProperty IRI="urn:p"/><IRI>urn:q</IRI></SubAnnotationPropertyOf>"#,
        r#"<AnnotationPropertyDomain><AnnotationProperty IRI="urn:p"/><AnonymousIndividual nodeID="x"/></AnnotationPropertyDomain>"#,
        r#"<AnnotationPropertyRange><AnnotationProperty IRI="urn:p"/><IRI>urn:r</IRI><IRI>urn:s</IRI></AnnotationPropertyRange>"#,
    ] {
        let xml = format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">{axiom}</Ontology>"#);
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
            "{axiom}"
        );
        assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
    }
}
