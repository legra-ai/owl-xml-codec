use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{
    Axiom, BlankNodeId, ClassExpression, Individual, ObjectPropertyExpression, OwlLiteral,
};
use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteLimits, read};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

async fn decode(source: &[u8]) -> Vec<OntologyEvent> {
    let config = Config::new(iri("https://example.org/"), size(4096))
        .with_blank_node_scope(iri("urn:document"));
    let mut events = Vec::new();
    read(source, &config, async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    events
}

#[tokio::test]
async fn anonymous_individual_identity_is_shared_across_axiom_operands() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <ClassAssertion><ObjectOneOf><AnonymousIndividual nodeID="x"/></ObjectOneOf><AnonymousIndividual nodeID="x"/></ClassAssertion>
      <ObjectPropertyAssertion><ObjectProperty IRI="urn:p"/><AnonymousIndividual nodeID="x"/><NamedIndividual IRI="urn:y"/></ObjectPropertyAssertion>
      <DataPropertyAssertion><DataProperty IRI="urn:d"/><AnonymousIndividual nodeID="x"/><Literal>value</Literal></DataPropertyAssertion>
      <SameIndividual><AnonymousIndividual nodeID="x"/><NamedIndividual IRI="urn:y"/></SameIndividual>
      <SubClassOf><Class IRI="urn:c"/><ObjectHasValue><ObjectProperty IRI="urn:p"/><AnonymousIndividual nodeID="x"/></ObjectHasValue></SubClassOf>
    </Ontology>"#;
    let blank =
        Individual::Anonymous(BlankNodeId::try_new(iri("urn:document"), "x".to_owned()).unwrap());
    let named = Individual::named(iri("urn:y"));
    let property = ObjectPropertyExpression::named(iri("urn:p"));
    let expected = [
        Axiom::class_assertion(
            ClassExpression::object_one_of(vec![blank.clone()]).unwrap(),
            blank.clone(),
        ),
        Axiom::object_property_assertion(property.clone(), blank.clone(), named.clone()),
        Axiom::data_property_assertion(iri("urn:d"), blank.clone(), OwlLiteral::string("value")),
        Axiom::same_individual(vec![blank.clone(), named]).unwrap(),
        Axiom::sub_class_of(
            ClassExpression::named(iri("urn:c")),
            ClassExpression::object_has_value(property, blank),
        ),
    ];
    let events = decode(source).await;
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
    assert_eq!(decode(&writer.into_inner()).await, events);
}
