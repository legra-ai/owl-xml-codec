use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{
    Axiom, AxiomAnnotations, ObjectPropertyChain, ObjectPropertyExpression, OntologyId,
    SubObjectPropertyExpression, UnorderedPair,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteError, WriteLimits, read};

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

fn binary_axioms() -> [Axiom; 2] {
    [
        Axiom::sub_object_property_of(
            SubObjectPropertyExpression::Property(inverse("urn:prop:sub")),
            named("https://example.org/properties/super"),
        ),
        Axiom::InverseObjectProperties {
            properties: UnorderedPair::new(named("urn:prop:forward"), inverse("urn:prop:backward")),
            annotations: AxiomAnnotations::empty(),
        },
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
    </Ontology>"#;
    let mut events = Vec::new();
    read(source.as_slice(), &config(), async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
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
async fn writes_binary_axioms_and_rejects_chains_before_output() {
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(256),
            prefixes: 0,
        },
    );
    let mut events = vec![OntologyEvent::Ontology(OntologyId::anonymous())];
    writer.write_event(&events[0]).await.unwrap();
    let chain = Axiom::sub_object_property_of(
        SubObjectPropertyExpression::Chain(
            ObjectPropertyChain::try_new(vec![named("urn:a"), named("urn:b")]).unwrap(),
        ),
        named("urn:c"),
    );
    assert!(matches!(
        writer
            .write_event(&OntologyEvent::Axiom(Box::new(chain)))
            .await,
        Err(WriteError::Unsupported("object property chain"))
    ));
    for axiom in binary_axioms() {
        let event = OntologyEvent::Axiom(Box::new(axiom));
        writer.write_event(&event).await.unwrap();
        events.push(event);
    }
    writer.finish().await.unwrap();
    let output = writer.into_inner();
    let text = std::str::from_utf8(&output).unwrap();
    assert!(!text.contains("ObjectPropertyChain"));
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
async fn rejects_wrong_arity_wrong_element_and_unimplemented_chain_before_emission() {
    for (axiom, chain) in [
        (
            r#"<SubObjectPropertyOf><ObjectProperty IRI="urn:a"/></SubObjectPropertyOf>"#,
            false,
        ),
        (
            r#"<InverseObjectProperties><ObjectProperty IRI="urn:a"/><ObjectProperty IRI="urn:b"/><ObjectProperty IRI="urn:c"/></InverseObjectProperties>"#,
            false,
        ),
        (
            r#"<InverseObjectProperties><Class IRI="urn:a"/><ObjectProperty IRI="urn:b"/></InverseObjectProperties>"#,
            false,
        ),
        (
            r#"<SubObjectPropertyOf><ObjectPropertyChain><ObjectProperty IRI="urn:a"/><ObjectProperty IRI="urn:b"/></ObjectPropertyChain><ObjectProperty IRI="urn:c"/></SubObjectPropertyOf>"#,
            true,
        ),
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
            if chain {
                matches!(result, Err(Error::Unsupported("object property chain")))
            } else {
                matches!(result, Err(Error::Syntax(_)))
            },
            "{axiom}: {result:?}"
        );
        assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
    }
}
