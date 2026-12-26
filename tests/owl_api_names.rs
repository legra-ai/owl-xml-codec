//! Names as the OWL API writes them, in documents such as those of the OBO
//! Foundry.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use owl_structural_model::{AnnotationSubject, AnnotationValue, Axiom, BlankNodeId, Individual};
use owl_xml_codec::{Config, Error, OntologyEvent};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

async fn read(axioms: &str) -> Result<Vec<Axiom>, Error> {
    let document = format!(
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
        <Prefix name="dc" IRI="http://purl.org/dc/elements/1.1/"/>
        <Prefix name="" IRI="urn:default:"/>
        {axioms}</Ontology>"#
    );
    let config = Config::new(
        iri("https://example.org/"),
        NonZeroUsize::new(4096).unwrap(),
    )
    .with_blank_node_scope(iri("urn:document"));
    let events = read_all(document.as_bytes(), &config).await?;
    Ok(events
        .into_iter()
        .filter_map(|event| match event {
            OntologyEvent::Axiom(axiom) => Some(*axiom),
            _ => None,
        })
        .collect())
}

fn blank(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:document"), label.to_owned()).unwrap()
}

/// The type of an abbreviated IRI is `PNAME_LN | PNAME_NS` in the OWL/XML
/// schema, so the local name can be empty.
#[tokio::test]
async fn an_abbreviated_iri_can_be_a_prefix_alone() {
    let seen = read(
        r#"<AnnotationAssertion>
          <AnnotationProperty abbreviatedIRI="dc:source"/>
          <AbbreviatedIRI>:</AbbreviatedIRI>
          <AbbreviatedIRI>dc:</AbbreviatedIRI>
        </AnnotationAssertion>
        <ClassAssertion><Class abbreviatedIRI="dc:"/><NamedIndividual abbreviatedIRI=":"/></ClassAssertion>"#,
    )
    .await
    .unwrap();
    let namespace = iri("http://purl.org/dc/elements/1.1/");
    let expected = [
        Axiom::annotation_assertion(
            iri("http://purl.org/dc/elements/1.1/source"),
            AnnotationSubject::Iri(iri("urn:default:")),
            AnnotationValue::Iri(namespace.clone()),
        ),
        Axiom::class_assertion(
            owl_structural_model::ClassExpression::named(namespace),
            Individual::named(iri("urn:default:")),
        ),
    ];
    assert_eq!(seen, expected);
    assert!(matches!(
        read(r#"<Declaration><Class abbreviatedIRI="other:"/></Declaration>"#).await,
        Err(Error::AbbreviatedIri(_))
    ));
}

/// `nodeID` is an `NCName`, but the OWL API writes the label with `_:`. Both
/// forms name the same individual.
#[tokio::test]
async fn a_node_id_can_start_as_a_blank_node_label() {
    let seen = read(
        r#"<SameIndividual>
          <AnonymousIndividual nodeID="_:genid2147483648"/>
          <NamedIndividual IRI="urn:i"/>
        </SameIndividual>
        <AnnotationAssertion>
          <AnnotationProperty IRI="urn:p"/>
          <AnonymousIndividual nodeID="_:genid2147483648"/>
          <AnonymousIndividual nodeID="genid2147483648"/>
        </AnnotationAssertion>"#,
    )
    .await
    .unwrap();
    let node = blank("genid2147483648");
    let expected = [
        Axiom::same_individual(vec![
            Individual::Anonymous(node.clone()),
            Individual::named(iri("urn:i")),
        ])
        .unwrap(),
        Axiom::annotation_assertion(
            iri("urn:p"),
            AnnotationSubject::AnonymousIndividual(node.clone()),
            AnnotationValue::AnonymousIndividual(node),
        ),
    ];
    assert_eq!(seen, expected);
    for wrong in ["_:", "_:_:a", "_:1", "a:b", ""] {
        let axiom = format!(
            r#"<ClassAssertion><Class IRI="urn:c"/><AnonymousIndividual nodeID="{wrong}"/></ClassAssertion>"#
        );
        assert!(
            matches!(
                read(&axiom).await,
                Err(Error::Syntax("nodeID must be an XML NCName"))
            ),
            "{wrong}"
        );
    }
}
