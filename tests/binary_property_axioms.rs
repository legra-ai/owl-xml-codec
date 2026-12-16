use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{
    Axiom, AxiomAnnotations, ObjectPropertyChain, ObjectPropertyExpression, OntologyId,
    SubObjectPropertyExpression, UnorderedPair,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};

fn size(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn named(raw: &str) -> ObjectPropertyExpression {
    ObjectPropertyExpression::named(iri(raw))
}

fn inverse(raw: &str) -> ObjectPropertyExpression {
    ObjectPropertyExpression::inverse_of(iri(raw))
}

fn config() -> Config {
    Config::new(iri("https://example.org/"), size(4096))
}

fn binary_axioms() -> [Axiom; 3] {
    [
        Axiom::sub_object_property_of(
            SubObjectPropertyExpression::Property(inverse("urn:prop:sub")),
            named("https://example.org/properties/super"),
        ),
        Axiom::InverseObjectProperties {
            properties: UnorderedPair::new(named("urn:prop:forward"), inverse("urn:prop:backward")),
            annotations: AxiomAnnotations::empty(),
        },
        Axiom::sub_object_property_of(
            SubObjectPropertyExpression::Chain(
                ObjectPropertyChain::try_new(vec![
                    named("urn:prop:z"),
                    inverse("urn:prop:a"),
                    named("urn:prop:z"),
                ])
                .unwrap(),
            ),
            named("urn:prop:end"),
        ),
    ]
}

#[tokio::test]
async fn reads_subproperty_and_inverse_axioms_with_scoped_operands() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="p" IRI="urn:prop:"/>
      <SubObjectPropertyOf xml:base="properties/">
        <ObjectInverseOf><ObjectProperty abbreviatedIRI="p:sub"/></ObjectInverseOf>
        <ObjectProperty IRI="super"/>
      </SubObjectPropertyOf>
      <InverseObjectProperties>
        <ObjectProperty abbreviatedIRI="p:forward"/>
        <ObjectInverseOf><ObjectProperty abbreviatedIRI="p:backward"/></ObjectInverseOf>
      </InverseObjectProperties>
        <SubObjectPropertyOf>
          <ObjectPropertyChain><ObjectProperty abbreviatedIRI="p:z"/><ObjectInverseOf><ObjectProperty abbreviatedIRI="p:a"/></ObjectInverseOf><ObjectProperty abbreviatedIRI="p:z"/></ObjectPropertyChain>
          <ObjectProperty abbreviatedIRI="p:end"/>
        </SubObjectPropertyOf>
    </Ontology>"#;
    let mut events = Vec::new();
    read(
        source.as_slice(),
        &config().with_property_chain_limit(size(3)),
        async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert!(matches!(events[0], OntologyEvent::Ontology(_)));
    assert!(matches!(events[1], OntologyEvent::Prefix { .. }));
    assert_eq!(
        events[2..],
        binary_axioms().map(|axiom| OntologyEvent::Axiom(Box::new(axiom)))
    );
}

#[tokio::test]
async fn writes_binary_axioms_and_ordered_chains() {
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(512),
            prefixes: 0,
        },
    );
    let mut events = vec![OntologyEvent::Ontology(OntologyId::anonymous())];
    writer.write_event(&events[0]).await.unwrap();
    for axiom in binary_axioms() {
        let event = OntologyEvent::Axiom(Box::new(axiom));
        writer.write_event(&event).await.unwrap();
        events.push(event);
    }
    writer.finish().await.unwrap();
    let output = writer.into_inner();
    let text = std::str::from_utf8(&output).unwrap();
    assert!(text.contains(r#"<SubObjectPropertyOf><ObjectPropertyChain><ObjectProperty IRI="urn:prop:z"/><ObjectInverseOf><ObjectProperty IRI="urn:prop:a"/></ObjectInverseOf><ObjectProperty IRI="urn:prop:z"/></ObjectPropertyChain><ObjectProperty IRI="urn:prop:end"/></SubObjectPropertyOf>"#));
    assert!(text.contains(r#"<SubObjectPropertyOf><ObjectInverseOf><ObjectProperty IRI="urn:prop:sub"/></ObjectInverseOf><ObjectProperty IRI="https://example.org/properties/super"/></SubObjectPropertyOf>"#));
    assert!(text.contains(r#"<InverseObjectProperties><ObjectProperty IRI="urn:prop:forward"/><ObjectInverseOf><ObjectProperty IRI="urn:prop:backward"/></ObjectInverseOf></InverseObjectProperties>"#));
    let mut decoded = Vec::new();
    read(output.as_slice(), &config(), async |event| {
        decoded.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(decoded, events);
}

#[tokio::test]
async fn rejects_wrong_arity_and_wrong_element_before_emission() {
    for axiom in [
        r#"<EquivalentObjectProperties><ObjectProperty IRI="urn:a"/></EquivalentObjectProperties>"#,
        r#"<DisjointObjectProperties><ObjectProperty IRI="urn:a"/><DataProperty IRI="urn:b"/></DisjointObjectProperties>"#,
        r#"<SubObjectPropertyOf><ObjectProperty IRI="urn:a"/></SubObjectPropertyOf>"#,
        r#"<InverseObjectProperties><ObjectProperty IRI="urn:a"/><ObjectProperty IRI="urn:b"/><ObjectProperty IRI="urn:c"/></InverseObjectProperties>"#,
        r#"<InverseObjectProperties><Class IRI="urn:a"/><ObjectProperty IRI="urn:b"/></InverseObjectProperties>"#,
        r#"<SubObjectPropertyOf><ObjectPropertyChain><ObjectProperty IRI="urn:a"/></ObjectPropertyChain><ObjectProperty IRI="urn:c"/></SubObjectPropertyOf>"#,
        r#"<SubObjectPropertyOf><ObjectProperty IRI="urn:a"/><ObjectPropertyChain><ObjectProperty IRI="urn:b"/><ObjectProperty IRI="urn:c"/></ObjectPropertyChain></SubObjectPropertyOf>"#,
    ] {
        let input =
            format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">{axiom}</Ontology>"#);
        let mut events = Vec::new();
        let result = read(input.as_bytes(), &config(), async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        })
        .await;
        assert!(
            matches!(result, Err(Error::Syntax(_))),
            "{axiom}: {result:?}"
        );
        assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
    }
}

#[tokio::test]
async fn chain_limit_refuses_excess_while_source_stays_open() {
    use std::task::Poll;
    use tokio::io::{AsyncWriteExt, duplex};

    let (mut input, source) = duplex(256);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubObjectPropertyOf><ObjectPropertyChain><ObjectProperty IRI="urn:a"/><ObjectProperty IRI="urn:b"/><ObjectInverseOf>"#).await.unwrap();
    let config = config().with_property_chain_limit(size(2));
    let mut events = Vec::new();
    {
        let mut reading = std::pin::pin!(read(source, &config, async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        }));
        std::future::poll_fn(|cx| {
            assert!(matches!(
                reading.as_mut().poll(cx),
                Poll::Ready(Err(Error::PropertyChainLimit { limit: 2 }))
            ));
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
}

#[tokio::test]
async fn object_property_lists_preserve_annotations_and_repeated_operands() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
        <EquivalentObjectProperties>
          <Annotation><AnnotationProperty IRI="urn:note"/><Literal>source</Literal></Annotation>
          <ObjectProperty IRI="urn:p"/>
          <ObjectInverseOf><ObjectProperty IRI="urn:q"/></ObjectInverseOf>
          <ObjectProperty IRI="urn:p"/>
        </EquivalentObjectProperties>
        <DisjointObjectProperties>
          <ObjectInverseOf><ObjectProperty IRI="urn:q"/></ObjectInverseOf>
          <ObjectProperty IRI="urn:p"/>
        </DisjointObjectProperties>
    </Ontology>"#;
    let mut events = Vec::new();
    read(source.as_slice(), &config(), async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    let annotations = AxiomAnnotations::new(vec![owl_structural_model::Annotation::new(
        iri("urn:note"),
        owl_structural_model::AnnotationValue::Literal(owl_structural_model::OwlLiteral::string(
            "source",
        )),
    )]);
    let expected = [
        Axiom::equivalent_object_properties(vec![named("urn:p"), inverse("urn:q"), named("urn:p")])
            .unwrap()
            .with_annotations(annotations),
        Axiom::disjoint_object_properties(vec![inverse("urn:q"), named("urn:p")]).unwrap(),
    ];
    assert_eq!(
        events[1..],
        expected.map(|axiom| OntologyEvent::Axiom(Box::new(axiom)))
    );
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(512),
            prefixes: 0,
        },
    );
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let bytes = writer.into_inner();
    let mut decoded = Vec::new();
    read(bytes.as_slice(), &config(), async |event| {
        decoded.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(decoded, events);
}

#[tokio::test]
async fn object_property_list_limit_fails_before_waiting_for_the_next_operand() {
    use std::task::Poll;
    use tokio::io::{AsyncWriteExt, duplex};

    let (mut input, source) = duplex(256);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><DisjointObjectProperties><ObjectProperty IRI="urn:a"/><ObjectProperty IRI="urn:b"/><ObjectInverseOf>"#).await.unwrap();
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
